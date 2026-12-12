use lw_daemon::Daemon;
use lw_kernel::{Clock, KeyProvider, PortError, Redacted, RngSource, SecretKey};
use lw_rpc::{Fault, Request, Response, SOCKET, call};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
};
use tokio::{io::AsyncWriteExt, net::UnixStream};

struct Memory;
impl KeyProvider for Memory {
    fn kek(&self) -> Result<SecretKey, PortError> {
        Ok(Redacted::new([42; 32].into()))
    }
}
#[derive(Clone)]
struct Fixed;
impl Clock for Fixed {
    fn unix_ms(&self) -> i64 {
        42
    }
}
impl RngSource for Fixed {
    fn fill(&self, b: &mut [u8]) -> Result<(), PortError> {
        b.fill(67);
        Ok(())
    }
}
#[tokio::test]
async fn local_rpc_permissions_singleton_bad_frames_and_disconnect() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("run");
    let sock = home.join(SOCKET);
    let d = Daemon::bind(&home, &Fixed, Memory, Fixed).await.unwrap();
    assert_eq!(home.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(sock.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    assert!(Daemon::bind(&home, &Fixed, Memory, Fixed).await.is_err());
    let task = tokio::spawn(d.serve());
    let mut s = UnixStream::connect(&sock).await.unwrap();
    s.write_u32(u32::MAX).await.unwrap();
    assert_eq!(
        lw_rpc::read::<Response>(&mut s).await.unwrap(),
        Response::Error(Fault::Protocol)
    );
    let (health, vault, ledger) = tokio::join!(
        call(&home, Request::Health),
        call(&home, Request::Vault),
        call(&home, Request::Ledger)
    );
    assert!(matches!(health,Ok(Response::Health(h)) if h.wal && h.schema==lw_storage::SCHEMA));
    assert!(matches!(vault,Ok(Response::Vault(v)) if v.cas && v.archive && v.workspace));
    assert!(
        matches!(ledger,Ok(Response::Ledger(l)) if l.checked==lw_storage::SCHEMA.to_string() && l.first_invalid.is_none())
    );
    fs::set_permissions(&sock, fs::Permissions::from_mode(0o666)).unwrap();
    assert_eq!(call(&home, Request::Health).await, Err(Fault::Denied));
    fs::set_permissions(&sock, fs::Permissions::from_mode(0o600)).unwrap();
    task.abort();
    let _ = task.await;
    assert!(!sock.exists());
    assert_eq!(call(&home, Request::Health).await, Err(Fault::Unavailable));
}
#[tokio::test]
async fn refuses_unsafe_root_and_never_unlinks_a_regular_file() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("run");
    fs::create_dir(&home).unwrap();
    fs::set_permissions(&home, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(
        Daemon::bind(&home, &Fixed, Memory, Fixed).await,
        Err(Fault::Denied)
    ));
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(home.join(SOCKET), b"preserve").unwrap();
    assert!(Daemon::bind(&home, &Fixed, Memory, Fixed).await.is_err());
    assert_eq!(fs::read(home.join(SOCKET)).unwrap(), b"preserve");
    let alias = tmp.path().join("alias");
    symlink(&home, &alias).unwrap();
    assert!(matches!(
        Daemon::bind(&alias, &Fixed, Memory, Fixed).await,
        Err(Fault::Denied)
    ));
}
