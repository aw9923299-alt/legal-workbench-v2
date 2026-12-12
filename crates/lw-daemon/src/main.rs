use lw_macos::{InMemoryKeyProvider, KeychainKekProvider, Native, PowerMonitor, SystemRng};
use lw_rpc::Fault;
fn main() -> Result<(), Fault> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.first().is_some_and(|s| s == "--staging") {
        return lw_daemon::staging::run(&args[1..]);
    }
    let flag = |s: &str| args.iter().any(|v| v == s);
    if args.iter().any(|s| {
        !matches!(
            s.as_str(),
            "--native" | "--use-keychain" | "--personal" | "--offline"
        )
    }) {
        return Err(Fault::Input);
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()?;
    if flag("--offline") {
        if args.len() != 1 {
            return Err(Fault::Input);
        }
        return rt.block_on(lw_daemon::run(
            InMemoryKeyProvider::new(&SystemRng).map_err(|_| Fault::Runtime)?,
        ));
    }
    let power = if flag("--native") {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        Native
            .subscribe(Box::new(move |v| {
                let _ = tx.send(v);
            }))
            .map_err(|_| Fault::Runtime)?;
        Some(rx)
    } else {
        None
    };
    let live = std::env::var("LW_RUNTIME").as_deref() == Ok("codex");
    let api = if flag("--personal") {
        if !flag("--use-keychain") {
            return Err(Fault::Denied);
        }
        let env = |k| std::env::var(k).map_err(|_| Fault::Input);
        Some(
            lw_integrations::Personal::new(
                env("LW_FEISHU_APP_ID")?,
                env("LW_FEISHU_APP_SECRET")?,
                env("LW_FEISHU_REDIRECT")?,
            )
            .map_err(|_| Fault::Input)?,
        )
    } else {
        None
    };
    let api = api.map(|mut p| {
        p.send_enabled = std::env::var("LW_ENABLE_FEISHU_SEND").as_deref() == Ok("1");
        p
    });
    let keychain = flag("--use-keychain");
    let handle = std::thread::spawn(move || {
        if keychain {
            rt.block_on(lw_daemon::serve_configured(
                KeychainKekProvider,
                live,
                api,
                power,
                false,
                keychain,
            ))
        } else {
            rt.block_on(lw_daemon::serve_configured(
                InMemoryKeyProvider::new(&SystemRng).map_err(|_| Fault::Runtime)?,
                live,
                None,
                power,
                false,
                keychain,
            ))
        }
    });
    if flag("--native") {
        while !handle.is_finished() {
            lw_macos::pump()
        }
    }
    handle.join().map_err(|_| Fault::Runtime)?
}
