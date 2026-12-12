//! System ports. M0 never calls Security.framework or prompts for credentials.
use lw_kernel::{Clock, Hash, KeyProvider, PortError, RngSource, SecretKey};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct SystemClock;
impl Clock for SystemClock {
    fn unix_ms(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64
    }
}
pub struct SystemRng;
impl RngSource for SystemRng {
    fn fill(&self, out: &mut [u8]) -> Result<(), PortError> {
        getrandom::fill(out).map_err(|_| PortError::Unavailable)
    }
}
/// One Keychain item for this installation. No fallback to files or ephemeral KEKs.
pub struct KeychainKek;
impl KeychainKek {
    pub const SERVICE: &str = "local.legal-workbench.v2";
    pub const ACCOUNT: &str = "vault-kek-v1";
}
impl KeyProvider for KeychainKek {
    fn kek(&self) -> Result<SecretKey, PortError> {
        Err(PortError::Unavailable)
    }
}

pub enum PowerEvent {
    WillSleep,
    DidWake,
}
pub trait PowerMonitor {
    fn subscribe(&self, callback: Box<dyn Fn(PowerEvent) + Send>) -> Result<(), PortError>;
}
pub trait DeadlineNotifier {
    fn schedule(&self, deadline_id: &str, at_ms: i64) -> Result<(), PortError>;
}
pub trait Vision {
    fn locate(&self, blob: Hash, page: u32) -> Result<Vec<[f32; 4]>, PortError>;
}
