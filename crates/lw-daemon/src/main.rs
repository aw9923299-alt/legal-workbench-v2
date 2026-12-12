#[tokio::main(worker_threads = 2)]
async fn main() -> std::process::ExitCode {
    match lw_daemon::run(lw_macos::KeychainKek).await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("lw-daemon: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
