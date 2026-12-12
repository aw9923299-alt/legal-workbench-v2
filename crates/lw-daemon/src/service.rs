use super::*;
use lw_crypto::Binding;
use lw_integrations::{Client, Fake, Personal};
use lw_kernel::{
    Accounts, DeadlineNotifier, FeishuTransport, Page, PortError, Preview, Redacted, ScopeState,
    SecretKey, Selection,
};
use lw_macos::{Calendar, RecordingNotifier, SystemRng};
use lw_storage::{Job, Prepared};
use std::collections::HashMap;
use tokio::sync::{Mutex, Semaphore};
type Reply = Result<Response, Fault>;
#[derive(Clone)]
pub(super) struct Keys(pub Arc<dyn KeyProvider>);
impl KeyProvider for Keys {
    fn kek(&self) -> Result<SecretKey, PortError> {
        self.0.kek()
    }
}
pub(super) struct Services {
    keys: Keys,
    cipher: TokenCipher<Keys, SystemRng>,
    pub feishu: Option<Arc<Personal>>,
    pub offline: bool,
    pub samples: bool,
    pub auth: Arc<dyn lw_kernel::BiometricAuth>,
    pub visual: Semaphore,
    pub cal: Calendar,
    pub notifier: Box<dyn DeadlineNotifier>,
    fast: Semaphore,
    sync: Semaphore,
    exec: Arc<Semaphore>,
    pub cancels: Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>,
    intake: Mutex<HashMap<String, (i64, lw_parser::intake::Intake)>>,
    pub(super) tickets: Mutex<HashMap<String, (i64, Prepared)>>,
}
impl Services {
    pub fn new(keys: Keys) -> Self {
        Self {
            cipher: TokenCipher::new(keys.clone(), SystemRng),
            keys,
            offline: true,
            samples: false,
            auth: Arc::new(lw_macos::Native),
            visual: Semaphore::new(1),
            feishu: None,
            cal: Calendar::default(),
            notifier: Box::<RecordingNotifier>::default(),
            fast: Semaphore::new(2),
            sync: Semaphore::new(2),
            exec: Arc::new(Semaphore::new(1)),
            cancels: Mutex::default(),
            intake: Mutex::default(),
            tickets: Mutex::default(),
        }
    }
}
const DEMO: [u8; 16] = [0xfa; 16];
impl Engine {
    fn nonce<const N: usize>(&self) -> Result<[u8; N], Fault> {
        let mut token = [0; N];
        self.rng.fill(&mut token).map_err(|_| Fault::Runtime)?;
        Ok(token)
    }
    pub(super) async fn wake(&self) -> Result<(), Fault> {
        let now = self.clock.unix_ms();
        self.db
            .did_wake(&self.services.cal, self.services.notifier.as_ref(), now)
            .await
            .map_err(map_storage)?;
        self.db.recover(now).await.map_err(map_storage)
    }
    pub(super) async fn client(
        &self,
        id: &str,
    ) -> Result<(Binding, Arc<dyn FeishuTransport>), Fault> {
        let s = &self.services;
        let mut b = self.db.active(id).await.map_err(map_storage)?;
        if s.offline && b.identity_id == DEMO {
            let fake = Fake::default();
            if s.samples {
                let first = lw_integrations::sample();
                let second = lw_kernel::Incoming {
                    id: "supplement".into(),
                    body: "补交合成验收单".into(),
                    files: vec![],
                    documents: vec![],
                    ..first.clone()
                };
                let time = self.clock.unix_ms();
                fake.0.lock().unwrap().push_back(Ok(lw_kernel::Batch {
                    items: vec![
                        lw_kernel::Incoming {
                            updated: time - 1,
                            ..first
                        },
                        lw_kernel::Incoming {
                            updated: time - 2,
                            ..second
                        },
                    ],
                    next: None,
                }));
            }
            return Ok((b, Arc::new(fake)));
        }
        let api = s
            .feishu
            .clone()
            .filter(|_| b.identity_id != DEMO)
            .ok_or(Fault::Denied)?;
        let current = self
            .db
            .read_token(b, &s.cipher)
            .await
            .map_err(map_storage)?;
        let mut client = Client::open(&current).map_err(|_| Fault::Denied)?;
        let now = self.clock.unix_ms();
        if client.expiring(now) {
            let claim = self.nonce()?;
            self.db
                .claim_refresh(b, claim, now)
                .await
                .map_err(map_storage)?;
            let updated = tokio::task::spawn_blocking(move || api.refresh(&client, now))
                .await
                .map_err(|_| Fault::Runtime)?
                .map_err(|_| Fault::Denied)?;
            b = self
                .db
                .rotate(b, &updated, &s.cipher, self.clock.unix_ms(), claim)
                .await
                .map_err(map_storage)?;
            client = Client::open(&updated).map_err(|_| Fault::Denied)?;
        }
        Ok((b, Arc::new(client)))
    }
    async fn discover(&self, id: &str) -> Reply {
        let s = &self.services;
        let mut account = id.to_owned();
        if s.offline && id.is_empty() {
            account = hex::encode(DEMO);
            if self.db.active(&account).await.is_err() {
                self.db
                    .grant(
                        DEMO,
                        "offline",
                        "fixture",
                        &Redacted::new(b"demo".to_vec().into()),
                        &s.cipher,
                        self.clock.unix_ms(),
                    )
                    .await
                    .map_err(map_storage)?;
            }
        }
        let (b, transport) = self.client(&account).await?;
        let list = tokio::task::spawn_blocking(move || transport.discover())
            .await
            .map_err(|_| Fault::Runtime)?
            .map_err(|_| Fault::Unavailable)?;
        self.db
            .discover(b, &list, self.clock.unix_ms())
            .await
            .map_err(map_storage)?;
        Ok(Response::Done(list.len() as u32))
    }
    async fn pull(&self, scope: &str) -> Reply {
        let id = self.db.scope_account(scope).await.map_err(map_storage)?;
        let (b, remote) = self.client(&id).await?;
        let lease = self
            .db
            .claim_sync(scope, self.nonce()?, self.clock.unix_ms())
            .await
            .map_err(map_storage)?;
        if lease.binding != b {
            return Err(Fault::Conflict);
        }
        lw_integrations::sync(&self.db, &self.vault, lease, remote, self.clock)
            .await
            .map_err(map_storage)?;
        let _permit = self
            .services
            .visual
            .acquire()
            .await
            .map_err(|_| Fault::Runtime)?;
        self.db
            .index_personal_visuals(
                &self.vault,
                scope,
                self.clock.unix_ms(),
                Arc::new(lw_macos::Native),
            )
            .await
            .map_err(map_storage)?;
        Ok(Response::Done(1))
    }
    pub(super) async fn prepare(&self, selection: Selection) -> Result<(Prepared, Preview), Fault> {
        if !selection.messages.is_empty()
            && !self.services.offline
            && (self.services.feishu.is_none() || self.services.keys.kek().is_err())
        {
            return Err(Fault::Denied);
        }
        self.check_sources(&selection.messages).await?;
        let pins = if self.live.is_some() {
            lw_runtime::live_pins(selection.question.stage)
        } else {
            lw_runtime::pins(selection.question.stage)
        };
        self.db
            .preview_codex_manifest(selection, pins, self.live.is_some(), self.clock.unix_ms())
            .await
            .map_err(map_storage)
    }
    pub(super) async fn local(self: &Arc<Self>, r: Request) -> Reply {
        let s = &self.services;
        let now = self.clock.unix_ms();
        match r {
            Request::FeishuStatus => {
                let mode = if s.offline {
                    "offline"
                } else if s.feishu.is_some() {
                    "personal"
                } else {
                    "disabled"
                };
                return Ok(Response::Accounts(Accounts {
                    mode: mode.into(),
                    locked: s.feishu.is_some() && s.keys.kek().is_err(),
                    accounts: self.db.accounts().await.map_err(map_storage)?,
                }));
            }
            Request::StartOauth => {
                return s
                    .feishu
                    .as_ref()
                    .ok_or(Fault::Denied)?
                    .start(self.rng.as_ref(), now)
                    .map(Response::OAuthStart)
                    .map_err(|_| Fault::Denied);
            }
            Request::FinishOauth(cb) => {
                let api = s.feishu.clone().ok_or(Fault::Denied)?;
                let (tenant, id, token) = tokio::task::spawn_blocking(move || api.finish(cb, now))
                    .await
                    .map_err(|_| Fault::Runtime)?
                    .map_err(|_| Fault::Denied)?;
                self.db
                    .grant(
                        self.nonce()?,
                        &tenant,
                        &id,
                        &token,
                        &s.cipher,
                        self.clock.unix_ms(),
                    )
                    .await
                    .map(|_| Response::Done(1))
            }
            Request::RegisterDirect(d) => {
                if !d.chat_id.starts_with("oc_")
                    || d.chat_id.len() <= 3
                    || !d
                        .chat_id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    || d.name.trim().is_empty()
                {
                    return Err(Fault::Input);
                }
                let b = self.db.active(&d.account).await.map_err(map_storage)?;
                self.db
                    .discover(
                        b,
                        &[lw_kernel::Conversation {
                            id: d.chat_id,
                            kind: "p2p".into(),
                            name: d.name,
                        }],
                        now,
                    )
                    .await
                    .map(|_| Response::Done(1))
            }
            Request::DiscoverScopes(id) => return self.discover(&id).await,
            Request::ListScopes(p) => self.db.scopes(&p).await.map(Response::Scopes),
            Request::SetScope(a) => self.db.set_scope(&a, now).await.map(|_| Response::Done(1)),
            Request::SyncScope(scope) => {
                let _permit = s.sync.try_acquire().map_err(|_| Fault::Conflict)?;
                self.db.scope_account(&scope).await.map_err(map_storage)?;
                let key = format!("sync-{scope}");
                let job = self
                    .request_job(JobKind::SyncScope, &key, &scope, "feishu_sync")
                    .await?;
                return self.perform(job).await;
            }
            Request::Disconnect(id) => {
                let b = self.db.active(&id).await.map_err(map_storage)?;
                self.db.disconnect(b, now).await.map_err(map_storage)?;
                s.tickets.lock().await.clear();
                return Ok(Response::Done(1));
            }
            Request::CleanCache(id) => self
                .db
                .cleanup_disconnected(&id, now)
                .await
                .map(Response::Done),
            Request::ListMessages(inbox) => self
                .db
                .messages(&inbox.scope, &inbox.page)
                .await
                .map(Response::Messages),
            Request::LinkMatter(arg) => self
                .db
                .link_case(&arg.source, &arg.matter, arg.matter_id.as_deref(), now)
                .await
                .map(|_| Response::Done(1)),
            Request::AuthorizeMaterial(arg) => self
                .db
                .authorize(&arg, now)
                .await
                .map(|_| Response::Done(1)),
            Request::ListDeadlines(p) => self
                .db
                .deadlines(&p, &s.cal, now)
                .await
                .map(Response::Deadlines),
            Request::AckDeadline(a) => self.db.ack(&a, now).await.map(|_| Response::Done(1)),
            Request::PreviewCodexManifest(selection) => {
                if let Some(old) = &selection.replace_ticket {
                    s.tickets.lock().await.remove(old);
                }
                let (p, mut summary) = self.prepare(selection).await?;
                let now = self.clock.unix_ms();
                let mut tickets = s.tickets.lock().await;
                tickets.retain(|_, (until, _)| *until > now);
                summary.ticket = hex::encode(self.nonce::<32>()?);
                if tickets.len() >= 16 || tickets.contains_key(&summary.ticket) {
                    return Err(Fault::Limit);
                }
                tickets.insert(summary.ticket.clone(), (now + 120000, p));
                return Ok(Response::Preview(summary));
            }
            Request::ConfirmOpinion(ticket) => {
                let (expiry, p) = s
                    .tickets
                    .lock()
                    .await
                    .remove(&ticket)
                    .ok_or(Fault::TicketExpired)?;
                if expiry <= now {
                    return Err(Fault::TicketExpired);
                }
                return self.launch_analysis(p).await;
            }
            _ => return Err(Fault::Protocol),
        }
        .map_err(map_storage)
    }
    async fn request_job(
        &self,
        kind: JobKind,
        key: &str,
        scope: &str,
        lane: &str,
    ) -> Result<Job, Fault> {
        let now = self.clock.unix_ms();
        self.db
            .enqueue(kind, key, scope, now)
            .await
            .map_err(map_storage)?;
        self.db
            .claim_job(lane, Some(key), self.nonce()?, now)
            .await
            .map_err(map_storage)?
            .ok_or(Fault::Conflict)
    }
    pub(super) async fn confirm(&self, p: Prepared) -> Reply {
        self.check_sources(p.messages()).await?;
        let _permit = self
            .services
            .exec
            .try_acquire()
            .map_err(|_| Fault::Conflict)?;
        self.db
            .validate_prepared(&p, self.clock.unix_ms())
            .await
            .map_err(map_storage)?;
        let p = p.confirm().map_err(map_storage)?;
        let key = format!("codex-{}", hex::encode(self.nonce::<16>()?));
        let job = self
            .request_job(JobKind::CodexOpinion, &key, "", "codex_exec")
            .await?;
        let res = self.opinion(p).await;
        self.end(job, res).await
    }
    async fn end(&self, j: Job, res: Reply) -> Reply {
        let error = res.as_ref().err().map(|_| "interrupted");
        self.db
            .finish_job(&j, error, self.clock.unix_ms())
            .await
            .map_err(map_storage)?;
        res
    }
    async fn perform(&self, j: Job) -> Reply {
        let result = match j.kind {
            JobKind::SyncScope => self.pull(&j.scope).await,
            JobKind::CodexOpinion => Err(Fault::Denied),
            k => self.execute(k).await,
        };
        self.end(j, result).await
    }
    pub(super) async fn fast(&self, k: JobKind) -> Reply {
        let _permit = self
            .services
            .fast
            .acquire()
            .await
            .map_err(|_| Fault::Unavailable)?;
        self.execute(k).await
    }
    async fn periodic(&self, lane: &str, tick: u64) -> Result<(), Fault> {
        let now = self.clock.unix_ms();
        if lane == "fast_io" {
            self.db.recover(now).await.map_err(map_storage)?;
            for (k, every) in [
                (JobKind::ScanDeadlines, 1),
                (JobKind::RecoverArchives, 12),
                (JobKind::VerifyLedger, 60),
            ] {
                if tick.is_multiple_of(every) {
                    self.db
                        .enqueue(k, k.key(), "", now)
                        .await
                        .map_err(map_storage)?
                }
            }
        } else if tick.is_multiple_of(12) && self.services.feishu.is_some() {
            if self.services.keys.kek().is_err() {
                return Ok(());
            }
            let mut p = Page::default();
            loop {
                let scopes = self.db.scopes(&p).await.map_err(map_storage)?;
                for item in scopes
                    .items
                    .into_iter()
                    .filter(|v| v.state == ScopeState::Allowed)
                {
                    self.db
                        .enqueue(
                            JobKind::SyncScope,
                            &format!("sync-{}", item.id),
                            &item.id,
                            now,
                        )
                        .await
                        .map_err(map_storage)?;
                }
                p.cursor = scopes.next_cursor;
                if p.cursor.is_none() {
                    break;
                }
            }
        }
        Ok(())
    }
    pub(super) async fn scheduler(self: Arc<Self>, lane: &'static str) {
        let mut tick = 0;
        let mut active = tokio::task::JoinSet::new();
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            while active.try_join_next().is_some() {}
            tick += 1;
            if self.periodic(lane, tick).await.is_err() {
                continue;
            }
            for _ in active.len()..2 {
                let Ok(token) = self.nonce() else { break };
                let Ok(Some(j)) = self
                    .db
                    .claim_job(lane, None, token, self.clock.unix_ms())
                    .await
                else {
                    break;
                };
                let engine = self.clone();
                active.spawn(async move {
                    let sem = if lane == "fast_io" {
                        &engine.services.fast
                    } else {
                        &engine.services.sync
                    };
                    if let Ok(_permit) = sem.acquire().await {
                        let _ = engine.perform(j).await;
                    }
                });
            }
        }
    }
}

impl Engine {
    pub(super) async fn preview_intake(
        &self,
        channel: &str,
        content: String,
    ) -> Result<lw_kernel::Report, Fault> {
        let vault = self.vault.clone();
        let raw = match channel {
            "wechat" => lw_parser::intake::wechat(&content).map_err(|_| Fault::Input)?,
            "email" => tokio::task::spawn_blocking(move || vault.read_mail(Path::new(&content)))
                .await
                .map_err(|_| Fault::Input)?
                .map_err(map_storage)?,
            _ => return Err(Fault::Input),
        };
        let ticket = hex::encode(self.nonce::<32>()?);
        let preview = lw_kernel::IntakePreview {
            ticket: ticket.clone(),
            info: raw.info.clone(),
            date: raw.date.clone(),
            attachments: raw.files.iter().map(|v| v.0.clone()).collect(),
            notes: raw.notes.clone(),
        };
        let mut tickets = self.services.intake.lock().await;
        let now = self.clock.unix_ms();
        tickets.retain(|_, (until, _)| *until > now);
        if tickets.len() >= 4 {
            let id = tickets.iter().min_by_key(|(_, v)| v.0).unwrap().0.clone();
            tickets.remove(&id);
        }
        tickets.insert(ticket, (now + 600000, raw));
        Ok(lw_kernel::Report::Intake(preview))
    }
    pub(super) async fn accept_intake(
        &self,
        ticket: String,
        info: lw_kernel::CaseInfo,
    ) -> Result<lw_kernel::Report, Fault> {
        let (expiry, raw) = self
            .services
            .intake
            .lock()
            .await
            .remove(&ticket)
            .ok_or(Fault::TicketExpired)?;
        let now = self.clock.unix_ms();
        if expiry <= now {
            return Err(Fault::TicketExpired);
        }
        self.db
            .accept_intake(&self.vault, raw, &info, Arc::new(lw_macos::Native), now)
            .await
            .map_err(map_storage)
    }
    async fn launch_analysis(self: &Arc<Self>, p: Prepared) -> Reply {
        self.check_sources(p.messages()).await?;
        let permit = self
            .services
            .exec
            .clone()
            .try_acquire_owned()
            .map_err(|_| Fault::Conflict)?;
        self.db
            .validate_prepared(&p, self.clock.unix_ms())
            .await
            .map_err(map_storage)?;
        let p = p.confirm().map_err(map_storage)?;
        let id = format!("codex-{}", hex::encode(self.nonce::<16>()?));
        let nonce = self.nonce()?;
        let job = self
            .request_job(JobKind::CodexOpinion, &id, "", "codex_exec")
            .await?;
        let lease = match self
            .db
            .begin_tracked(&p, nonce, self.clock.unix_ms(), Some(&id))
            .await
        {
            Ok(l) => l,
            Err(e) => return self.end(job, Err(map_storage(e))).await,
        };
        let (signal, rx) = tokio::sync::watch::channel(false);
        self.services
            .cancels
            .lock()
            .await
            .insert(id.clone(), signal);
        let started = rpc::AnalysisStarted {
            job_id: id.clone(),
            run_id: lease.run_id().into(),
        };
        let engine = self.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let result = engine.execute_opinion(&p, &lease, rx, true).await;
            if let Err(e) = &result {
                let _ = engine.db.fail(&lease, engine.clock.unix_ms()).await;
                let _ = engine
                    .db
                    .analysis_stage(
                        lease.run_id(),
                        "failed",
                        &e.to_string(),
                        engine.clock.unix_ms(),
                    )
                    .await;
            }
            let _ = engine.end(job, result).await;
            engine.services.cancels.lock().await.remove(&id);
        });
        Ok(Response::AnalysisStarted(started))
    }
}
