//! Test composition root for the subprocess smoke suite.
use lw_kernel::{KeyProvider, PortError, Redacted, SecretKey};
struct Memory;
impl KeyProvider for Memory {
    fn kek(&self) -> Result<SecretKey, PortError> {
        Ok(Redacted::new([23; 32].into()))
    }
}
#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), lw_rpc::Fault> {
    lw_daemon::run(Memory).await
}
