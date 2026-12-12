//! Single exchange per UDS connection, big-endian length and versioned JSON.
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use specta::Type;
use std::{
    io,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::UnixStream,
    time::timeout,
};

pub const VERSION: u8 = 1;
pub const MAX_FRAME: usize = 64 * 1024;
pub const SOCKET: &str = "engine.sock";
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    Health,
    Vault,
    Ledger,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct Health {
    pub version: String,
    pub schema: u32,
    pub wal: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct VaultStatus {
    pub cas: bool,
    pub archive: bool,
    pub workspace: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct LedgerStatus {
    pub checked: String,
    pub first_invalid: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum Fault {
    #[error("permission denied")]
    Denied,
    #[error("engine unavailable")]
    Unavailable,
    #[error("invalid RPC frame")]
    Protocol,
    #[error("request timed out")]
    Timeout,
    #[error("storage check failed")]
    Storage,
}
impl From<io::Error> for Fault {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::PermissionDenied => Self::Denied,
            io::ErrorKind::UnexpectedEof => Self::Protocol,
            _ => Self::Unavailable,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Response {
    Health(Health),
    Vault(VaultStatus),
    Ledger(LedgerStatus),
    Error(Fault),
}
#[derive(Serialize, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct Frame<T> {
    pub version: u8,
    pub payload: T,
}

pub async fn read<T: DeserializeOwned>(stream: &mut (impl AsyncRead + Unpin)) -> Result<T, Fault> {
    let n = stream.read_u32().await? as usize;
    if !(1..=MAX_FRAME).contains(&n) {
        return Err(Fault::Protocol);
    }
    let mut body = vec![0; n];
    stream.read_exact(&mut body).await?;
    let frame: Frame<T> = serde_json::from_slice(&body).map_err(|_| Fault::Protocol)?;
    if frame.version != VERSION {
        return Err(Fault::Protocol);
    }
    Ok(frame.payload)
}
pub async fn write<T: Serialize>(
    stream: &mut (impl AsyncWrite + Unpin),
    payload: T,
) -> Result<(), Fault> {
    let body = serde_json::to_vec(&Frame {
        version: VERSION,
        payload,
    })
    .map_err(|_| Fault::Protocol)?;
    if body.len() > MAX_FRAME {
        return Err(Fault::Protocol);
    }
    stream.write_u32(body.len() as u32).await?;
    stream.write_all(&body).await?;
    Ok(())
}
pub fn home() -> Result<PathBuf, Fault> {
    let p = std::env::var_os("LW_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".lw-v2")))
        .ok_or(Fault::Unavailable)?;
    if !p.is_absolute() {
        return Err(Fault::Denied);
    }
    Ok(p)
}
pub fn uid() -> u32 {
    // geteuid has no preconditions or failure sentinel.
    unsafe { libc::geteuid() }
}
pub fn check_home(dir: &Path) -> Result<(), Fault> {
    let m = dir.symlink_metadata()?;
    if !m.is_dir() || m.uid() != uid() || m.mode() & 0o777 != 0o700 {
        return Err(Fault::Denied);
    }
    Ok(())
}
pub fn check_socket(path: &Path) -> Result<(), Fault> {
    let m = path.symlink_metadata()?;
    if !m.file_type().is_socket() || m.uid() != uid() || m.mode() & 0o777 != 0o600 {
        return Err(Fault::Denied);
    }
    Ok(())
}
fn same_user(peer: u32) -> Result<(), Fault> {
    if peer != uid() {
        Err(Fault::Denied)
    } else {
        Ok(())
    }
}
pub fn authenticate(s: &UnixStream) -> Result<(), Fault> {
    same_user(s.peer_cred()?.uid())
}
pub async fn call(dir: &Path, request: Request) -> Result<Response, Fault> {
    timeout(Duration::from_secs(6), async {
        check_home(dir)?;
        let path = dir.join(SOCKET);
        check_socket(&path)?;
        let mut s = UnixStream::connect(path).await?;
        authenticate(&s)?;
        write(&mut s, request).await?;
        let reply = read(&mut s).await?;
        match (request, &reply) {
            (_, Response::Error(f)) => Err(*f),
            (Request::Health, Response::Health(_))
            | (Request::Vault, Response::Vault(_))
            | (Request::Ledger, Response::Ledger(_)) => Ok(reply),
            _ => Err(Fault::Protocol),
        }
    })
    .await
    .map_err(|_| Fault::Timeout)?
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn reject_invalid_lengths_truncation_version_and_unknown_fields() {
        for n in [0, MAX_FRAME as u32 + 1, u32::MAX, 2] {
            assert_eq!(
                read::<Request>(&mut n.to_be_bytes().as_slice()).await,
                Err(Fault::Protocol)
            );
        }
        for json in [
            r#"{"version":2,"payload":"health"}"#,
            r#"{"version":1,"payload":"send"}"#,
            r#"{"version":1,"payload":"health","extra":1}"#,
            "broken",
        ] {
            let packet = [&(json.len() as u32).to_be_bytes()[..], json.as_bytes()].concat();
            assert_eq!(
                read::<Request>(&mut packet.as_slice()).await,
                Err(Fault::Protocol)
            );
        }
        assert_eq!(
            write(&mut Vec::new(), "x".repeat(MAX_FRAME)).await,
            Err(Fault::Protocol)
        );
    }
    #[tokio::test]
    async fn peer_and_fragmented_exchange() {
        assert_eq!(same_user(uid() ^ 1), Err(Fault::Denied));
        let (a, b) = UnixStream::pair().unwrap();
        authenticate(&a).unwrap();
        authenticate(&b).unwrap();
        let (mut x, mut y) = tokio::io::duplex(1);
        let (sent, got) = tokio::join!(write(&mut x, Request::Vault), read::<Request>(&mut y));
        sent.unwrap();
        assert_eq!(got.unwrap(), Request::Vault);
    }
}
