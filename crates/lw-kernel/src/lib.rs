//! Pure values and ports. No global clock, entropy, database or transport.
#![forbid(unsafe_code)]
mod preservation;
pub use preservation::*;
mod knowledge;
pub use knowledge::*;
mod review;
pub use review::*;
use sha2::{Digest, Sha256};
use std::fmt;
use thiserror::Error;
use zeroize::Zeroizing;

pub type Hash = [u8; 32];
pub fn sha256(bytes: &[u8]) -> Hash {
    Sha256::digest(bytes).into()
}

/// Secrets require explicit access. No Deref, Serialize or inner Debug bound.
/// ```compile_fail
/// use lw_kernel::Redacted;
/// serde_json::to_string(&Redacted::new("secret")).unwrap();
/// ```
/// ```compile_fail
/// let secret=lw_kernel::Redacted::new(String::from("secret"));
/// let _: &String=&secret;
/// ```
/// ```compile_fail
/// let secret=lw_kernel::Redacted::new(String::from("secret"));
/// let _: &String=secret.as_ref();
/// ```
pub struct Redacted<T>(T);
impl<T> Redacted<T> {
    pub fn new(value: T) -> Self {
        Self(value)
    }
    pub fn expose(&self) -> &T {
        &self.0
    }
}
impl<T> fmt::Debug for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}
impl<T> fmt::Display for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum PortError {
    #[error("unavailable")]
    Unavailable,
    #[error("invalid or unauthorized input")]
    Rejected,
    #[error("integrity check failed")]
    Integrity,
}
pub type SecretKey = Redacted<Zeroizing<[u8; 32]>>;
pub type SecretBytes = Redacted<Zeroizing<Vec<u8>>>;
pub trait KeyProvider: Send + Sync {
    fn kek(&self) -> Result<SecretKey, PortError>;
}
pub trait Clock: Send + Sync {
    fn unix_ms(&self) -> i64;
}
pub trait RngSource: Send + Sync {
    fn fill(&self, dest: &mut [u8]) -> Result<(), PortError>;
}
pub trait BlobStore: Send + Sync {
    fn put(&self, content: &[u8]) -> Result<Hash, PortError>;
    fn get(&self, id: Hash) -> Result<Redacted<Vec<u8>>, PortError>;
}
pub trait AgentBackend: Send + Sync {
    fn execute(
        &self,
        input: &EvidenceManifest<()>,
        authorized_json: &Redacted<Vec<u8>>,
    ) -> Result<Redacted<Vec<u8>>, PortError>;
}
#[derive(Debug, PartialEq, Eq)]
pub enum Delivery {
    Accepted,
    DefinitelyNotSent,
    Unknown,
}
impl Delivery {
    pub fn may_requeue_after_review(&self) -> bool {
        matches!(self, Self::DefinitelyNotSent)
    }
}
/// ```compile_fail
/// use lw_kernel::{InternalOpinion,DispatchTransport};
/// fn leak(t:&dyn DispatchTransport, internal:InternalOpinion) { t.dispatch(internal); }
/// ```
/// ```compile_fail
/// use lw_kernel::{ExternalDraft,DispatchTransport};
/// fn bypass(t:&dyn DispatchTransport, draft:ExternalDraft) { t.dispatch(draft); }
/// ```
pub trait DispatchTransport: Send + Sync {
    fn dispatch(&self, approved: ApprovedExternalDispatch) -> Delivery;
}

/// Only jobs with a registered handler are admitted. No generic event string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobKind {
    VerifyLedger,
    InspectVault,
    RecoverArchives,
    ScanDeadlines,
    SyncScope,
    CodexOpinion,
}
impl JobKind {
    pub const fn key(self) -> &'static str {
        match self {
            Self::VerifyLedger => "verify_ledger",
            Self::InspectVault => "inspect_vault",
            Self::RecoverArchives => "recover_archives",
            Self::ScanDeadlines => "scan_deadlines",
            Self::SyncScope => "sync_scope",
            Self::CodexOpinion => "codex_opinion",
        }
    }
}
mod local;
pub use local::*;
mod work;
pub use work::*;
