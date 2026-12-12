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
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let home = lw_rpc::home()?;
    if home
        .parent()
        .ok_or(lw_rpc::Fault::Denied)?
        .canonicalize()?
        .parent()
        != Some(
            std::env::current_dir()?
                .join(".local/tmp")
                .canonicalize()?
                .as_path(),
        )
        || !matches!(
            home.file_name().and_then(|s| s.to_str()),
            Some("run" | "state")
        )
    {
        return Err(lw_rpc::Fault::Denied);
    }
    if std::env::args().any(|a| a == "--m5-stress") {
        use lw_kernel::Clock;
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(&home)?;
        let now = lw_macos::SystemClock.unix_ms();
        let db = lw_storage::Store::open(&home.join("engine.sqlite"), now)
            .await
            .unwrap();
        let v = lw_storage::Vault::open(&home.join("vault")).unwrap();
        db.sim_m5_load(&v, now).await.unwrap();
    }
    let mut daemon = lw_daemon::Daemon::bind(
        &lw_rpc::home()?,
        &lw_macos::SystemClock,
        Memory,
        lw_macos::SystemRng,
    )
    .await?;
    let sample = std::env::args().nth(1).as_deref() == Some("--synthetic-pdf");
    daemon.inject_offline_providers(sample, std::sync::Arc::new(lw_kernel::FakeAuthProvider));
    if sample {
        std::fs::write(
            home.join("vault/workspace/dropzone/合成合同.docx"),
            lw_parser::redline::sample().0,
        )?;
        std::fs::write(
            home.join("vault/workspace/dropzone/合成页.pdf"),
            lw_macos::synthetic_document(0),
        )?;
    }
    tokio::select! {result=daemon.serve()=>result,_=term.recv()=>Ok(())}
}
