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
pub struct Daemon<K, R> {
    listener: UnixListener,
    _endpoint: Endpoint,
    engine: Arc<Engine>,
    // Construct lazily: all M0 commands are diagnostic, so no KEK is requested.
    _cipher: TokenCipher<K, R>,
}
struct Engine {
    db: Store,
    vault: Vault,
}
impl<K: KeyProvider, R: RngSource> Daemon<K, R> {
    pub async fn bind(home: &Path, clock: &dyn Clock, keys: K, rng: R) -> Result<Self, Fault> {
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
            engine: Arc::new(Engine { db, vault }),
            _cipher: TokenCipher::new(keys, rng),
        })
    }
    pub async fn serve(self) -> Result<(), Fault> {
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                _=connections.join_next(),if !connections.is_empty()=>(),
                conn=self.listener.accept(),if connections.len()<16=>{
                    let (stream,_)=conn?;
                    if rpc::authenticate(&stream).is_err(){continue}
                    let engine=self.engine.clone();
                    connections.spawn(timeout(Duration::from_secs(5),handle(stream,engine)));
                }
            }
        }
    }
}
async fn handle(mut stream: UnixStream, engine: Arc<Engine>) -> Result<(), Fault> {
    let response = match rpc::read::<Request>(&mut stream).await {
        Ok(Request::Health) => engine
            .db
            .health()
            .await
            .map(|_| {
                Response::Health(Health {
                    version: env!("CARGO_PKG_VERSION").into(),
                    schema: 1,
                    wal: true,
                })
            })
            .map_err(|_| Fault::Storage),
        Ok(Request::Vault) => engine.execute(JobKind::InspectVault).await,
        Ok(Request::Ledger) => engine.execute(JobKind::VerifyLedger).await,
        Err(e) => Err(e),
    };
    rpc::write(&mut stream, response.unwrap_or_else(Response::Error)).await
}
impl Engine {
    async fn execute(&self, kind: JobKind) -> Result<Response, Fault> {
        match kind {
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
pub async fn run(keys: impl KeyProvider) -> Result<(), Fault> {
    let daemon = Daemon::bind(
        &rpc::home()?,
        &lw_macos::SystemClock,
        keys,
        lw_macos::SystemRng,
    )
    .await?;
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        r=daemon.serve()=>r,
        _=terminate.recv()=>Ok(()),
        r=tokio::signal::ctrl_c()=>Ok(r?),
    }
}
