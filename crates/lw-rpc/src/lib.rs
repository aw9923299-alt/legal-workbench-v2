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

pub use lw_kernel::{
    Accounts, Ack, AnalysisStarted, Approval, AuthorityPool, Authorization, BackupInput,
    BackupRecord, BatchItem, Callback, Category, Change, Deadline, Detail, DrillReport, Excerpt,
    KnowledgeList, KnowledgeQuery, Matches, Message, Metadata, OAuthStart, Page, PageResult,
    ParagraphHit, ParagraphQuery, Preview, ProofReport, Question, RecoveryPass, RedlinePlan,
    RedlineResult, Report, RestoreInput, Role, Scope, ScopeState, Search, Selection, SourceRef,
    Stage, Version, Work,
};
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct DirectChat {
    pub account: String,
    pub chat_id: String,
    pub name: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Inbox {
    pub scope: String,
    pub page: Page,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Link {
    pub matter_id: Option<String>,
    pub source: SourceRef,
    pub matter: String,
}
pub const VERSION: u8 = 1;
pub const MAX_FRAME: usize = 64 * 1024;
pub const MAX_RESPONSE: usize = 2 * 1024 * 1024;
pub const SOCKET: &str = "engine.sock";
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    FindDocxParagraphs(ParagraphQuery),
    ExportDocxRedline(RedlinePlan),
    ImportDir(String),
    CreateEncryptedBackup(BackupInput),
    VerifyEncryptedBackup(BackupInput),
    RestoreEncryptedBackup(RestoreInput),
    ListBackupRecords,
    CreateLedgerCheckpoint(String),
    VerifyLedgerCheckpoints(String),
    Work(Box<Work>),
    FeishuStatus,
    StartOauth,
    FinishOauth(Callback),
    DiscoverScopes(String),
    RegisterDirect(DirectChat),
    ListScopes(Page),
    SetScope(Approval),
    SyncScope(String),
    Disconnect(String),
    CleanCache(String),
    ListMessages(Inbox),
    AuthorizeMaterial(Authorization),
    LinkMatter(Link),
    ListDeadlines(Page),
    AckDeadline(Ack),
    PreviewCodexManifest(Selection),
    ConfirmOpinion(String),
    Health,
    Vault,
    Ledger,
    ImportDropzoneFile(String),
    ListKnowledgeVersions(KnowledgeQuery),
    UpdateKnowledgeMetadata(Metadata),
    SearchKnowledge(Search),
    RebuildFts,
    RunLocalOpinion(Question),
    GetOpinionDetail(String),
    GetCitationExcerpt {
        artifact_id: String,
        chunk_id: String,
    },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct Health {
    pub version: String,
    pub schema: u32,
    pub wal: bool,
    pub live_runtime: bool,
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum Fault {
    #[error("RollbackDetected")]
    RollbackDetected,
    #[error("LedgerDiverged")]
    LedgerDiverged,
    #[error("invalid checkpoint chain or key")]
    CheckpointInvalid,
    #[error("invalid backup or passphrase")]
    BadBackup,
    #[error("restore target must be empty")]
    NonEmpty,
    #[error("protected document")]
    Protected,
    #[error("document verification failed")]
    RoundTrip,
    #[error("authentication cancelled")]
    AuthCancelled,
    #[error("authentication failed")]
    AuthFailed,
    #[error("verify original first")]
    SpotRequired,
    #[error("permission denied")]
    Denied,
    #[error("engine unavailable")]
    Unavailable,
    #[error("invalid RPC frame")]
    Protocol,
    #[error("request timed out")]
    Timeout,
    #[error("preview expired")]
    TicketExpired,
    #[error("storage check failed")]
    Storage,
    #[error("invalid input or ineligible authority")]
    Input,
    #[error("stale revision or lease")]
    Conflict,
    #[error("ambiguous title {0:?}")]
    Ambiguous(Vec<(String, String)>),
    #[error("encrypted document")]
    Encrypted,
    #[error("macros prohibited")]
    Macro,
    #[error("resource limit reached")]
    Limit,
    #[error("malformed or unsupported document")]
    InvalidDocument,
    #[error("no matching offline cassette")]
    CassetteMiss,
    #[error("no verified current evidence")]
    NoEvidence,
    #[error("citation validation failed")]
    Ungrounded,
    #[error("runtime failure")]
    Runtime,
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
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Response {
    Paragraphs(Vec<ParagraphHit>),
    Redline(RedlineResult),
    Batch(Vec<BatchItem>),
    Backup(BackupRecord),
    Backups(Vec<BackupRecord>),
    Drill(DrillReport),
    Proof(ProofReport),
    Report(Box<Report>),
    Accounts(Accounts),
    OAuthStart(OAuthStart),
    Done(u32),
    Scopes(PageResult<Scope>),
    Messages(PageResult<Message>),
    Deadlines(PageResult<Deadline>),
    Preview(Preview),
    Health(Health),
    Vault(VaultStatus),
    Ledger(LedgerStatus),
    Error(Fault),
    Changed(Change),
    Versions(KnowledgeList),
    Matches(Matches),
    Rebuilt(u32),
    AnalysisStarted(AnalysisStarted),
    Opinion(Box<Detail>),
    Excerpt(Excerpt),
}
#[derive(Serialize, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct Frame<T> {
    pub version: u8,
    pub payload: T,
}

pub async fn read<T: DeserializeOwned>(stream: &mut (impl AsyncRead + Unpin)) -> Result<T, Fault> {
    read_limit(stream, MAX_FRAME).await
}
async fn read_limit<T: DeserializeOwned>(
    stream: &mut (impl AsyncRead + Unpin),
    limit: usize,
) -> Result<T, Fault> {
    let n = stream.read_u32().await? as usize;
    if !(1..=limit).contains(&n) {
        return Err(Fault::Protocol);
    }
    let mut body = zeroize::Zeroizing::new(vec![0; n]);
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
    write_limit(stream, payload, MAX_FRAME).await
}
pub async fn write_response(
    stream: &mut (impl AsyncWrite + Unpin),
    reply: Response,
) -> Result<(), Fault> {
    write_limit(stream, reply, MAX_RESPONSE).await
}
async fn write_limit<T: Serialize>(
    stream: &mut (impl AsyncWrite + Unpin),
    payload: T,
    limit: usize,
) -> Result<(), Fault> {
    let body = serde_json::to_vec(&Frame {
        version: VERSION,
        payload,
    })
    .map_err(|_| Fault::Protocol)?;
    let body = zeroize::Zeroizing::new(body);
    if body.len() > limit {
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
    let seconds = match request {
        Request::PreviewCodexManifest(_) => 300,
        Request::RunLocalOpinion(_)
        | Request::ConfirmOpinion(_)
        | Request::SyncScope(_)
        | Request::DiscoverScopes(_)
        | Request::FinishOauth(_) => 635,
        Request::FindDocxParagraphs(_)
        | Request::ImportDir(_)
        | Request::ExportDocxRedline(_)
        | Request::CreateEncryptedBackup(_)
        | Request::VerifyEncryptedBackup(_)
        | Request::RestoreEncryptedBackup(_)
        | Request::CreateLedgerCheckpoint(_)
        | Request::VerifyLedgerCheckpoints(_)
        | Request::Work(_)
        | Request::ImportDropzoneFile(_)
        | Request::RebuildFts => 635,
        _ => 6,
    };
    timeout(Duration::from_secs(seconds), async {
        check_home(dir)?;
        let path = dir.join(SOCKET);
        check_socket(&path)?;
        let mut s = UnixStream::connect(path).await?;
        authenticate(&s)?;
        write(&mut s, &request).await?;
        let reply = read_limit(&mut s, MAX_RESPONSE).await?;
        match (request, &reply) {
            (_, Response::Error(f)) => Err(f.clone()),
            (Request::FindDocxParagraphs(_), Response::Paragraphs(_))
            | (Request::Work(_), Response::Report(_))
            | (Request::ImportDir(_), Response::Batch(_))
            | (Request::ExportDocxRedline(_), Response::Redline(_))
            | (Request::CreateEncryptedBackup(_), Response::Backup(_))
            | (Request::ListBackupRecords, Response::Backups(_))
            | (
                Request::VerifyEncryptedBackup(_) | Request::RestoreEncryptedBackup(_),
                Response::Drill(_),
            )
            | (
                Request::CreateLedgerCheckpoint(_) | Request::VerifyLedgerCheckpoints(_),
                Response::Proof(_),
            )
            | (Request::Health, Response::Health(_))
            | (Request::Vault, Response::Vault(_))
            | (Request::ListKnowledgeVersions(_), Response::Versions(_))
            | (Request::SearchKnowledge(_), Response::Matches(_))
            | (
                Request::ImportDropzoneFile(_) | Request::UpdateKnowledgeMetadata(_),
                Response::Changed(_),
            )
            | (Request::RunLocalOpinion(_) | Request::GetOpinionDetail(_), Response::Opinion(_))
            | (Request::GetCitationExcerpt { .. }, Response::Excerpt(_))
            | (Request::RebuildFts, Response::Rebuilt(_))
            | (Request::FeishuStatus, Response::Accounts(_))
            | (Request::StartOauth, Response::OAuthStart(_))
            | (Request::FinishOauth(_), Response::Done(_))
            | (Request::DiscoverScopes(_) | Request::RegisterDirect(_), Response::Done(_))
            | (Request::ListScopes(_), Response::Scopes(_))
            | (Request::SetScope(_), Response::Done(_))
            | (Request::SyncScope(_), Response::Done(_))
            | (Request::Disconnect(_), Response::Done(_))
            | (Request::CleanCache(_), Response::Done(_))
            | (Request::ListMessages(_), Response::Messages(_))
            | (Request::AuthorizeMaterial(_), Response::Done(_))
            | (Request::LinkMatter(_), Response::Done(_))
            | (Request::ListDeadlines(_), Response::Deadlines(_))
            | (Request::AckDeadline(_), Response::Done(_))
            | (Request::PreviewCodexManifest(_), Response::Preview(_))
            | (Request::ConfirmOpinion(_), Response::AnalysisStarted(_))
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
    async fn directional_frame_bounds() {
        let payload = "中".repeat(600000);
        let mut buf = vec![];
        write_limit(&mut buf, &payload, MAX_RESPONSE).await.unwrap();
        assert_eq!(
            read_limit::<String>(&mut buf.as_slice(), MAX_RESPONSE)
                .await
                .unwrap(),
            payload
        );
        assert_eq!(
            read::<String>(&mut buf.as_slice()).await,
            Err(Fault::Protocol)
        );
        assert_eq!(
            read_limit::<String>(
                &mut ((MAX_RESPONSE + 1) as u32).to_be_bytes().as_slice(),
                MAX_RESPONSE
            )
            .await,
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
