mod calendar;
pub use calendar::{Calendar, RecordingNotifier};
pub use lw_kernel::DeadlineNotifier;
use lw_kernel::{Clock, Hash, KeyProvider, Notice, PortError, Redacted, RngSource, SecretKey};
use std::{
    ffi::{CStr, CString, c_char},
    sync::OnceLock,
    time::{SystemTime, UNIX_EPOCH},
};
pub struct SystemClock;
impl Clock for SystemClock {
    fn unix_ms(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64
    }
}
#[derive(Clone)]
pub struct SystemRng;
impl RngSource for SystemRng {
    fn fill(&self, out: &mut [u8]) -> Result<(), PortError> {
        getrandom::fill(out).map_err(|_| PortError::Unavailable)
    }
}
pub struct InMemoryKeyProvider(SecretKey);
impl InMemoryKeyProvider {
    pub fn new(r: &dyn RngSource) -> Result<Self, PortError> {
        let mut key = [0; 32];
        r.fill(&mut key)?;
        Ok(Self(Redacted::new(key.into())))
    }
}
impl KeyProvider for InMemoryKeyProvider {
    fn kek(&self) -> Result<SecretKey, PortError> {
        Ok(Redacted::new(self.0.expose().clone()))
    }
}
pub struct KeychainKekProvider;
impl KeychainKekProvider {
    pub const SERVICE: &str = "local.legal-workbench.v2";
    pub const ACCOUNT: &str = "vault-kek-v1";
}
impl KeyProvider for KeychainKekProvider {
    fn kek(&self) -> Result<SecretKey, PortError> {
        let mut key: zeroize::Zeroizing<[u8; 32]> = [0; 32].into();
        #[cfg(target_os = "macos")]
        // Security.framework writes exactly 32 bytes on success. Access is noninteractive.
        if unsafe { lw_kek(key.as_mut_ptr(), 1) } == 0 {
            return Ok(Redacted::new(key));
        }
        Err(PortError::Unavailable)
    }
}
pub enum PowerEvent {
    WillSleep,
    DidWake,
    Clicked(String),
}
pub trait PowerMonitor {
    fn subscribe(&self, callback: Box<dyn Fn(PowerEvent) + Send + Sync>) -> Result<(), PortError>;
}
pub struct Native;
#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn lw_kek(out: *mut u8, create: i32) -> i32;
    fn lw_start(cb: extern "C" fn(i32, *const c_char));
    fn lw_pump();
    fn lw_notice(key: *const c_char, body: *const c_char) -> i32;
}
static EVENTS: OnceLock<Box<dyn Fn(PowerEvent) + Send + Sync>> = OnceLock::new();
extern "C" fn event(kind: i32, id: *const c_char) {
    if let Some(send) = EVENTS.get() {
        let e = match kind {
            0 => PowerEvent::WillSleep,
            1 => PowerEvent::DidWake,
            2 if !id.is_null() => {
                PowerEvent::Clicked(unsafe { CStr::from_ptr(id) }.to_string_lossy().into_owned())
            }
            _ => return,
        };
        send(e)
    }
}
impl PowerMonitor for Native {
    fn subscribe(&self, callback: Box<dyn Fn(PowerEvent) + Send + Sync>) -> Result<(), PortError> {
        EVENTS.set(callback).map_err(|_| PortError::Unavailable)?;
        #[cfg(target_os = "macos")]
        unsafe {
            lw_start(event)
        }
        Ok(())
    }
}
pub fn pump() {
    #[cfg(target_os = "macos")]
    unsafe {
        lw_pump()
    }
}
impl DeadlineNotifier for Native {
    fn deliver(&self, n: &Notice) -> Result<(), PortError> {
        let id = CString::new(format!("{}|{}|{}", n.id, n.revision, n.tier))
            .map_err(|_| PortError::Rejected)?;
        let label = match n.tier.as_str() {
            "h72" => "距到期 72 小时",
            "h24" => "距到期 24 小时",
            "h2" => "距到期 2 小时",
            "workday_pre" => "节假日或周末前预提醒",
            "due" => "已到期",
            _ => "已逾期",
        };
        let body = CString::new(format!(
            "{}{}，请在工作台核对并确认。",
            if n.missed {
                "休眠期间错过原定提醒。"
            } else {
                ""
            },
            label
        ))
        .unwrap();
        #[cfg(target_os = "macos")]
        if unsafe { lw_notice(id.as_ptr(), body.as_ptr()) } == 0 {
            return Ok(());
        }
        Err(PortError::Unavailable)
    }
}
pub trait Vision {
    fn locate(&self, blob: Hash) -> Result<Vec<[f32; 4]>, PortError>;
}
mod visual;
pub use visual::*;
pub fn probe_staging_kek() -> Result<(), PortError> {
    #[cfg(target_os = "macos")]
    unsafe {
        unsafe extern "C" {
            fn lw_probe_kek() -> i32;
        }
        if lw_probe_kek() == 0 {
            return Ok(());
        }
    }
    Err(PortError::Unavailable)
}

pub struct KeychainCheckpointSigner {
    staging: bool,
}
impl KeychainCheckpointSigner {
    pub fn production() -> Self {
        Self { staging: false }
    }
    pub fn staging() -> Self {
        Self { staging: true }
    }
    fn load(&self) -> Result<lw_crypto::InMemoryEd25519Signer, lw_crypto::CryptoError> {
        #[cfg(target_os = "macos")]
        {
            unsafe extern "C" {
                fn lw_ledger_key(out: *mut u8, staging: i32) -> i32;
            }
            let mut buf = zeroize::Zeroizing::new([0u8; 32]);
            // Native code writes exactly one Ed25519 seed and never prompts.
            if unsafe { lw_ledger_key(buf.as_mut_ptr(), self.staging.into()) } == 0 {
                return Ok(lw_crypto::InMemoryEd25519Signer::from_seed(&buf));
            }
        }
        Err(lw_crypto::CryptoError::Invalid)
    }
}
impl lw_crypto::CheckpointSigner for KeychainCheckpointSigner {
    fn public_key(&self) -> Result<Hash, lw_crypto::CryptoError> {
        self.load()?.public_key()
    }
    fn sign(&self, msg: &[u8]) -> Result<[u8; 64], lw_crypto::CryptoError> {
        self.load()?.sign(msg)
    }
}
