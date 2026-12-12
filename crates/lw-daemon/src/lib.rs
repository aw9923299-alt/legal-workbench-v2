use lw_crypto::TokenCipher;
use lw_kernel::{Clock, JobKind, KeyProvider, RngSource};
use lw_rpc::{self as rpc, Fault, Health, LedgerStatus, Request, Response, VaultStatus};
use lw_storage::{Store, Vault};
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::{UnixListener, UnixStream},
    task::JoinSet,
    time::timeout,
};

struct Endpoint {
    path: PathBuf,
    inode: u64,
    _lock: File,
}
impl Drop for Endpoint {
    fn drop(&mut self) {
        if self
            .path
            .symlink_metadata()
            .is_ok_and(|m| m.ino() == self.inode)
            && rpc::check_socket(&self.path).is_ok()
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}
mod service;
mod work;
use service::{Keys, Services};
pub struct Daemon {
    listener: UnixListener,
    _endpoint: Endpoint,
    engine: Arc<Engine>,
}
struct Engine {
    signer: Arc<dyn lw_crypto::CheckpointSigner>,
    services: Services,
    clock: &'static dyn Clock,
    rng: Arc<dyn RngSource>,
    live: Option<lw_runtime::CodexCliRunner>,
    home: PathBuf,
    db: Store,
    vault: Vault,
}
impl Daemon {
    pub fn inject_offline_providers(
        &mut self,
        samples: bool,
        auth: Arc<dyn lw_kernel::BiometricAuth>,
    ) {
        if let Some(e) = Arc::get_mut(&mut self.engine) {
            e.services.samples = samples;
            e.services.auth = auth;
        }
    }
    pub async fn bind<K: KeyProvider + 'static, R: RngSource + Clone + 'static>(
        home: &Path,
        clock: &'static dyn Clock,
        keys: K,
        rng: R,
    ) -> Result<Self, Fault> {
        match fs::DirBuilder::new().mode(0o700).create(home) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e.into()),
            _ => (),
        }
        rpc::check_home(home)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(home.join("daemon.lock"))?;
        lock.try_lock().map_err(|_| Fault::Unavailable)?;
        let path = home.join(rpc::SOCKET);
        match path.symlink_metadata() {
            Ok(_) => {
                rpc::check_socket(&path)?;
                match std::os::unix::net::UnixStream::connect(&path) {
                    Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
                        fs::remove_file(&path)?
                    }
                    _ => return Err(Fault::Unavailable),
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
        let vault = Vault::open(&home.join("vault"))?;
        let db = Store::open(&home.join("engine.sqlite"), clock.unix_ms())
            .await
            .map_err(|_| Fault::Storage)?;
        db.recover_sending(clock.unix_ms())
            .await
            .map_err(map_storage)?;
        db.recover_redlines(&vault).await.map_err(map_storage)?;
        db.recover_archives(&vault).await.map_err(map_storage)?;
        let listener = UnixListener::bind(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        rpc::check_socket(&path)?;
        let inode = path.symlink_metadata()?.ino();
        Ok(Self {
            listener,
            _endpoint: Endpoint {
                path,
                inode,
                _lock: lock,
            },
            engine: Arc::new(Engine {
                services: Services::new(Keys(Arc::new(keys))),
                db,
                vault,
                clock,
                rng: Arc::new(rng.clone()),
                signer: Arc::new(
                    lw_crypto::InMemoryEd25519Signer::new(&rng).map_err(|_| Fault::Runtime)?,
                ),
                live: None,
                home: home.to_owned(),
            }),
        })
    }
    pub async fn serve(self) -> Result<(), Fault> {
        let mut connections = JoinSet::new();
        self.engine.wake().await?;
        self.engine
            .db
            .recover_startup(self.engine.clock.unix_ms())
            .await
            .map_err(map_storage)?;
        let mut workers = JoinSet::new();
        let proofs = self.engine.clone();
        workers.spawn(async move {
            loop {
                let _ = proofs.db.retry_checkpoints(proofs.signer.as_ref()).await;
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
        });
        for lane in ["fast_io", "feishu_sync"] {
            let e = self.engine.clone();
            workers.spawn(async move {
                e.scheduler(lane).await;
            });
        }

        loop {
            tokio::select! {
                _=workers.join_next()=>return Err(Fault::Runtime),
                _=connections.join_next(),if !connections.is_empty()=>(),
                conn=self.listener.accept(),if connections.len()<16=>{
                    let (stream,_)=conn?;
                    if rpc::authenticate(&stream).is_err(){continue}
                    let engine=self.engine.clone();
                    connections.spawn(timeout(Duration::from_secs(630),handle(stream,engine)));
                }
            }
        }
    }
}
async fn handle(mut stream: UnixStream, engine: Arc<Engine>) -> Result<(), Fault> {
    let response = match timeout(Duration::from_secs(5), rpc::read::<Request>(&mut stream))
        .await
        .map_err(|_| Fault::Timeout)?
    {
        Ok(Request::Health) => engine
            .db
            .health()
            .await
            .map(|_| {
                Response::Health(Health {
                    version: env!("CARGO_PKG_VERSION").into(),
                    schema: lw_storage::SCHEMA,
                    wal: true,
                    live_runtime: engine.live.is_some(),
                })
            })
            .map_err(|_| Fault::Storage),
        Ok(Request::Vault) => engine.fast(JobKind::InspectVault).await,
        Ok(Request::Ledger) => engine.fast(JobKind::VerifyLedger).await,
        // A client disconnect after physical approval must not abandon a
        // sending row. Complete the bounded exchange and persist its outcome.
        Ok(Request::Work(arg)) if matches!(*arg, lw_kernel::Work::Deliver { .. }) => {
            engine.request(Request::Work(arg)).await
        }
        Ok(req @ Request::ConfirmOpinion(_)) => engine.request(req).await,
        Ok(req) => {
            use tokio::io::AsyncReadExt;
            let mut tail = [0u8; 1];
            tokio::select! {
             result=engine.request(req)=>result,
             _=stream.read(&mut tail)=>return Err(Fault::Unavailable)
            }
        }
        Err(e) => Err(e),
    };
    match rpc::write_response(&mut stream, response.unwrap_or_else(Response::Error)).await {
        Err(Fault::Protocol) => {
            rpc::write_response(&mut stream, Response::Error(Fault::Limit)).await
        }
        r => r,
    }
}
impl Engine {
    async fn execute(&self, kind: JobKind) -> Result<Response, Fault> {
        match kind {
            JobKind::ScanDeadlines => {
                self.db
                    .scan_deadlines(
                        &self.services.cal,
                        self.services.notifier.as_ref(),
                        self.clock.unix_ms(),
                    )
                    .await
                    .map_err(map_storage)?;
                Ok(Response::Done(0))
            }
            JobKind::RecoverArchives => {
                self.db
                    .recover_archives(&self.vault)
                    .await
                    .map_err(map_storage)?;
                Ok(Response::Done(0))
            }
            JobKind::SyncScope | JobKind::CodexOpinion => Err(Fault::Protocol),
            JobKind::InspectVault => {
                self.vault.inspect()?;
                Ok(Response::Vault(VaultStatus {
                    cas: true,
                    archive: true,
                    workspace: true,
                }))
            }
            JobKind::VerifyLedger => {
                let check = self.db.verify_ledger().await.map_err(|_| Fault::Storage)?;
                Ok(Response::Ledger(LedgerStatus {
                    checked: check.checked.to_string(),
                    first_invalid: check.first_invalid.map(|x| x.to_string()),
                }))
            }
        }
    }
}
pub async fn run(keys: impl KeyProvider + 'static) -> Result<(), Fault> {
    serve_configured(keys, false, None, None, true, false).await
}
pub async fn serve_configured(
    keys: impl KeyProvider + 'static,
    live: bool,
    feishu: Option<lw_integrations::Personal>,
    power: Option<tokio::sync::mpsc::UnboundedReceiver<lw_macos::PowerEvent>>,
    offline: bool,
    use_keychain: bool,
) -> Result<(), Fault> {
    if offline && (use_keychain || live || feishu.is_some() || power.is_some()) {
        return Err(Fault::Denied);
    }
    let mut daemon = Daemon::bind(
        &rpc::home()?,
        &lw_macos::SystemClock,
        keys,
        lw_macos::SystemRng,
    )
    .await?;
    if use_keychain {
        Arc::get_mut(&mut daemon.engine)
            .ok_or(Fault::Runtime)?
            .signer = Arc::new(lw_macos::KeychainCheckpointSigner::production());
    }
    let s = &mut Arc::get_mut(&mut daemon.engine)
        .ok_or(Fault::Runtime)?
        .services;

    s.offline = offline;
    s.feishu = feishu.map(Arc::new);
    // Outside simulation an unconfigured Notification Center must never
    // acknowledge a delivery. Pending rows will retry when native is enabled.
    if !offline || power.is_some() {
        s.notifier = Box::new(lw_macos::Native);
    }
    if !offline && let Some(path) = std::env::var_os("LW_CALENDAR") {
        s.cal = lw_macos::Calendar::parse(&fs::read_to_string(path)?).map_err(|_| Fault::Input)?;
    }
    if live {
        let engine = Arc::get_mut(&mut daemon.engine).ok_or(Fault::Runtime)?;
        configure_live(engine)?;
    }
    let engine = daemon.engine.clone();
    let monitor = async move {
        if let Some(mut rx) = power {
            while let Some(e) = rx.recv().await {
                match e {
                    lw_macos::PowerEvent::WillSleep => engine
                        .db
                        .will_sleep(engine.clock.unix_ms())
                        .await
                        .map_err(map_storage)?,
                    lw_macos::PowerEvent::DidWake => engine.wake().await?,
                    lw_macos::PowerEvent::Clicked(k) => engine
                        .db
                        .clicked(&k, engine.clock.unix_ms())
                        .await
                        .map_err(map_storage)?,
                }
            }
        }
        std::future::pending::<Result<(), Fault>>().await
    };
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        r=daemon.serve()=>r,r=monitor=>r,
        _=terminate.recv()=>Ok(()),
        r=tokio::signal::ctrl_c()=>Ok(r?),
    }
}
fn map_storage(e: lw_storage::Error) -> Fault {
    use lw_parser::ParseError as P;
    use lw_storage::Error as E;
    match e {
        E::BadBackup => Fault::BadBackup,
        E::NonEmpty => Fault::NonEmpty,
        E::RollbackDetected => Fault::RollbackDetected,
        E::LedgerDiverged => Fault::LedgerDiverged,
        E::CheckpointInvalid => Fault::CheckpointInvalid,
        E::Parse(P::Protected) => Fault::Protected,
        E::Parse(P::RoundTrip) => Fault::RoundTrip,
        E::Parse(P::Encrypted) => Fault::Encrypted,
        E::Parse(P::Macro) => Fault::Macro,
        E::Parse(P::FileLimit | P::Depth | P::ZipLimit | P::TextLimit) => Fault::Limit,
        E::Parse(_) => Fault::InvalidDocument,
        E::Denied => Fault::Denied,
        E::Ambiguous(v) => Fault::Ambiguous(v),
        E::Conflict => Fault::Conflict,
        E::Input => Fault::Input,
        E::SpotRequired => Fault::SpotRequired,
        E::Cursor => Fault::Conflict,
        E::Crypto(_) => Fault::Denied,
        E::Ungrounded => Fault::Ungrounded,
        E::NoEvidence => Fault::NoEvidence,
        E::Io(e) if e.kind() == io::ErrorKind::PermissionDenied => Fault::Denied,
        _ => Fault::Storage,
    }
}
struct Pulse<'a>(&'a Engine, &'a lw_storage::Lease, &'a lw_storage::Prepared);
impl lw_runtime::Heartbeat for Pulse<'_> {
    async fn renew(&self) -> bool {
        if self
            .0
            .db
            .validate_prepared(self.2, self.0.clock.unix_ms())
            .await
            .is_err()
        {
            return false;
        }
        self.0
            .db
            .heartbeat(self.1, self.0.clock.unix_ms())
            .await
            .is_ok()
    }
}
impl Engine {
    async fn request(self: &Arc<Self>, r: Request) -> Result<Response, Fault> {
        let now = self.clock.unix_ms();
        match r {
            Request::FindDocxParagraphs(q) => self
                .db
                .find_docx_paragraphs(&self.vault, q, now)
                .await
                .map(Response::Paragraphs),
            Request::ExportDocxRedline(plan) => self
                .db
                .export_docx_redline(&self.vault, plan, now)
                .await
                .map(Response::Redline),
            Request::ImportDir(sub) => {
                let _permit = self
                    .services
                    .visual
                    .acquire()
                    .await
                    .map_err(|_| Fault::Runtime)?;
                self.db
                    .import_dir(&self.vault, &sub, now, Some(Arc::new(lw_macos::Native)))
                    .await
                    .map(Response::Batch)
            }
            Request::ListBackupRecords => {
                self.db.list_backup_records().await.map(Response::Backups)
            }
            Request::CreateEncryptedBackup(a) => {
                let result = self
                    .db
                    .backup_create(
                        &self.vault,
                        Path::new(&a.path),
                        a.passphrase,
                        now,
                        lw_crypto::KdfProfile::Production,
                        self.rng.clone(),
                    )
                    .await;
                if result.is_ok() {
                    let _ = self.db.retry_checkpoints(self.signer.as_ref()).await;
                }
                result.map(Response::Backup)
            }
            Request::VerifyEncryptedBackup(a) => self
                .db
                .backup_verify(
                    &self.vault,
                    Path::new(&a.path),
                    a.passphrase,
                    now,
                    lw_crypto::KdfProfile::Production,
                )
                .await
                .map(Response::Drill),
            Request::RestoreEncryptedBackup(a) => self
                .db
                .backup_restore(
                    &self.vault,
                    Path::new(&a.backup.path),
                    a.backup.passphrase,
                    Path::new(&a.target),
                    now,
                    lw_crypto::KdfProfile::Production,
                )
                .await
                .map(Response::Drill),
            Request::CreateLedgerCheckpoint(d) => {
                let p = Path::new(&d);
                if p.starts_with(&self.home)
                    || p.canonicalize().is_ok_and(|p| p.starts_with(&self.home))
                {
                    return Err(Fault::Input);
                }
                self.db
                    .create_ledger_checkpoint(p, self.signer.as_ref(), now)
                    .await
                    .map(Response::Proof)
            }
            Request::VerifyLedgerCheckpoints(d) => self
                .db
                .verify_ledger_against_checkpoints(Path::new(&d))
                .await
                .map(Response::Proof),
            Request::Work(arg) => {
                let report = self.work(*arg).await?;
                let _ = self.db.retry_checkpoints(self.signer.as_ref()).await;
                return Ok(Response::Report(Box::new(report)));
            }
            Request::ListKnowledgeVersions(page) => self
                .db
                .knowledge_page(&page, now)
                .await
                .map(Response::Versions),
            Request::ImportDropzoneFile(n) => {
                let _permit = self
                    .services
                    .visual
                    .acquire()
                    .await
                    .map_err(|_| Fault::Runtime)?;
                self.db
                    .ingest(&self.vault, &n, now, Some(Arc::new(lw_macos::Native)), None)
                    .await
                    .map(Response::Changed)
            }
            Request::UpdateKnowledgeMetadata(m) => self
                .db
                .update_knowledge_metadata(&m, now)
                .await
                .map(Response::Changed),
            Request::SearchKnowledge(s) => self
                .db
                .search_knowledge(&s, now)
                .await
                .map(Response::Matches),
            Request::RebuildFts => self.db.rebuild_fts_index(now).await.map(Response::Rebuilt),
            Request::GetOpinionDetail(id) => self
                .db
                .get_opinion_detail(&id, now)
                .await
                .map(|v| Response::Opinion(Box::new(v))),
            Request::GetCitationExcerpt {
                artifact_id,
                chunk_id,
            } => self
                .db
                .get_citation_excerpt(&artifact_id, &chunk_id, now)
                .await
                .map(Response::Excerpt),
            Request::RunLocalOpinion(q) => {
                if self.live.is_some() {
                    return Err(Fault::Denied);
                }
                let (p, _) = self
                    .prepare(lw_kernel::Selection {
                        supersedes_package_id: None,
                        ranges: None,
                        case_files: None,
                        replace_ticket: None,
                        matter_id: None,
                        question: q,
                        messages: vec![],
                        references: vec![],
                    })
                    .await?;
                return self.confirm(p).await;
            }
            request @ (Request::FeishuStatus
            | Request::StartOauth
            | Request::FinishOauth(_)
            | Request::DiscoverScopes(_)
            | Request::RegisterDirect(_)
            | Request::ListScopes(_)
            | Request::SetScope(_)
            | Request::SyncScope(_)
            | Request::Disconnect(_)
            | Request::CleanCache(_)
            | Request::ListMessages(_)
            | Request::AuthorizeMaterial(_)
            | Request::LinkMatter(_)
            | Request::ListDeadlines(_)
            | Request::AckDeadline(_)
            | Request::PreviewCodexManifest(_)
            | Request::ConfirmOpinion(_)) => return self.local(request).await,
            Request::Health | Request::Vault | Request::Ledger => return Err(Fault::Protocol),
        }
        .map_err(map_storage)
    }
    async fn opinion(&self, p: lw_storage::Prepared) -> Result<Response, Fault> {
        let mut nonce = [0; 32];
        self.rng.fill(&mut nonce).map_err(|_| Fault::Runtime)?;
        let lease = self
            .db
            .begin_opinion(&p, nonce, self.clock.unix_ms())
            .await
            .map_err(map_storage)?;
        let (_tx, cancel) = tokio::sync::watch::channel(false);
        self.execute_opinion(&p, &lease, cancel, false).await
    }
    async fn execute_opinion(
        &self,
        p: &lw_storage::Prepared,
        lease: &lw_storage::Lease,
        cancel: tokio::sync::watch::Receiver<bool>,
        tracked: bool,
    ) -> Result<Response, Fault> {
        use lw_runtime::{AgentRuntime, CassetteRunner, Failure};
        let pulse = Pulse(self, lease, p);
        if tracked {
            self.db
                .analysis_stage(lease.run_id(), "running", "", self.clock.unix_ms())
                .await
                .map_err(map_storage)?;
        }
        if tracked && self.services.samples && self.live.is_none() {
            // Only the synthetic desktop harness needs a visible cancellable replay window.
            let mut stopped = cancel.clone();
            tokio::select! {
                _=stopped.wait_for(|stop| *stop)=>return Err(Fault::Runtime),
                _=tokio::time::sleep(Duration::from_millis(3500))=>{}
            }
        }

        let result = match &self.live {
            Some(live) => {
                let phase = if p.input().stage == lw_kernel::Stage::LegalButler {
                    lw_runtime::Phase::Synthesis
                } else {
                    lw_runtime::Phase::Specialist
                };
                let b = phase.configured().map_err(|_| Fault::Input)?;
                let runner = lw_runtime::CodexCliRunner {
                    binary: live.binary.clone(),
                    scratch: live.scratch.clone(),
                    api_key: live
                        .api_key
                        .as_ref()
                        .map(|k| lw_kernel::Redacted::new(k.expose().clone())),
                    deadline: b.timeout,
                    output_limit: b.output,
                };
                self.db
                    .validate_prepared(p, self.clock.unix_ms())
                    .await
                    .map_err(map_storage)?;
                runner.run(p.input(), &pulse, cancel).await
            }
            None => {
                CassetteRunner::bundled()
                    .map_err(|_| Fault::Runtime)?
                    .run(p.input(), &pulse, cancel)
                    .await
            }
        };
        if tracked && result.is_ok() {
            self.db
                .analysis_stage(lease.run_id(), "validating", "", self.clock.unix_ms())
                .await
                .map_err(map_storage)?;
        }
        let done = match result {
            Ok(o) => self
                .db
                .finish_opinion(p, lease, &o, &self.vault, self.clock)
                .await
                .map(|d| Response::Opinion(Box::new(d)))
                .map_err(map_storage),
            Err(f) => Err(match f {
                Failure::Timeout => Fault::Timeout,
                Failure::Miss => Fault::CassetteMiss,
                Failure::LeaseLost => Fault::Conflict,
                _ => Fault::Runtime,
            }),
        };
        if done.is_err() {
            let _ = self.db.fail(lease, self.clock.unix_ms()).await;
        }
        done
    }
}

fn configure_live(engine: &mut Engine) -> Result<(), Fault> {
    let binary = PathBuf::from(std::env::var_os("LW_CODEX_BIN").ok_or(Fault::Runtime)?);
    if !binary.is_absolute() || !binary.is_file() {
        return Err(Fault::Runtime);
    }
    let key = std::env::var("CODEX_API_KEY").map_err(|_| Fault::Runtime)?;
    if key.trim().is_empty() {
        return Err(Fault::Runtime);
    }
    let budget = lw_runtime::Phase::Specialist
        .configured()
        .map_err(|_| Fault::Input)?;
    lw_runtime::Phase::Synthesis
        .configured()
        .map_err(|_| Fault::Input)?;
    engine.live = Some(lw_runtime::CodexCliRunner {
        binary,
        scratch: engine.home.clone(),
        deadline: budget.timeout,
        output_limit: budget.output,
        api_key: Some(lw_kernel::Redacted::new(key)),
    });
    Ok(())
}
pub mod staging;
