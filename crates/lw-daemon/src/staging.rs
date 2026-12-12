//! Separate, explicit hardware probes. Never selected by offline mode.
use super::*;
use lw_kernel::{
    AuthorityPool, BiometricAuth, Callback, Category, PdfOcrBackend, Question, Role, Selection,
    Stage,
};
use lw_macos::{InMemoryKeyProvider, Native, PowerEvent, PowerMonitor, SystemClock, SystemRng};
use std::io::{IsTerminal, Read};

fn env(k: &str) -> Result<String, Fault> {
    std::env::var(k).map_err(|_| Fault::Input)
}
fn answer(prompt: &str) -> Result<String, Fault> {
    if !io::stdin().is_terminal() {
        return Err(Fault::Denied);
    }
    eprintln!("{prompt}");
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(line.trim().into())
}
pub fn run(args: &[String]) -> Result<(), Fault> {
    let home = PathBuf::from(env("HOME")?).join(".lw-v2-staging");
    if rpc::home()? != home || home.canonicalize()? != home {
        return Err(Fault::Denied);
    }
    rpc::check_home(&home)?;
    let cmd = args.first().ok_or(Fault::Input)?;
    match cmd.as_str() {
        "checkpoint-key" => {
            use lw_crypto::CheckpointSigner;
            let signer = lw_macos::KeychainCheckpointSigner::staging();
            let key = signer.public_key().map_err(|_| Fault::Denied)?;
            let mut cp = lw_kernel::Checkpoint {
                checkpoint_version: 1,
                db_id: "00".repeat(32),
                seq: 1,
                at_ms: 0,
                event_hash: "01".repeat(32),
                schema_version: 5,
                prev_checkpoint_hash: "00".repeat(32),
                public_key_hex: String::new(),
                signature_hex: String::new(),
            };
            lw_crypto::sign_checkpoint(&mut cp, &signer).map_err(|_| Fault::CheckpointInvalid)?;
            lw_crypto::verify_checkpoint(&cp, &key).map_err(|_| Fault::CheckpointInvalid)?;
            println!("隔离签名与验签成功，公钥 {}", hex::encode(key));
        }
        "redline-open" => {
            use std::io::Write;
            let (sample, edits) = lw_parser::redline::sample();
            let output = lw_parser::redline::export_docx_redline(&sample, &edits)
                .map_err(|_| Fault::RoundTrip)?;
            let d = tempfile::Builder::new()
                .prefix("redline-")
                .tempdir_in(&home)?;
            for (name, bytes) in [
                ("合成合同.docx", sample.as_slice()),
                ("合成合同-法务修订.docx", output.docx.as_slice()),
                ("对照表.md", output.markdown.as_bytes()),
            ] {
                let mut f = fs::File::create_new(d.path().join(name))?;
                f.write_all(bytes)?;
                f.set_permissions(fs::Permissions::from_mode(0o444))?;
                f.sync_all()?;
            }
            println!(
                "请人工打开合成副本检查四处修改和一处跳过  {}",
                d.keep().display()
            );
        }
        "keychain" => {
            lw_macos::probe_staging_kek().map_err(|_| Fault::Denied)?;
            println!("隔离密钥已创建、回读比对并清理。")
        }
        "touchid" => {
            Native
                .verify("确认合成法务回复（本机验证，不发送）")
                .map_err(|e| match e {
                    lw_kernel::AuthError::AuthCancelled => Fault::AuthCancelled,
                    _ => Fault::AuthFailed,
                })?;
            println!("本机认证成功。")
        }
        "ocr" => {
            let path = Path::new(args.get(1).ok_or(Fault::Input)?);
            let mut f = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(path)?;
            if !f.metadata()?.is_file() {
                return Err(Fault::Input);
            }
            let mut bytes = vec![];
            (&mut f)
                .take(lw_parser::MAX_VISUAL as u64 + 1)
                .read_to_end(&mut bytes)?;
            let pages = Native
                .extract(
                    &bytes,
                    path.extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("pdf")),
                )
                .map_err(|_| Fault::InvalidDocument)?;
            println!(
                "{}",
                serde_json::to_string(&pages).map_err(|_| Fault::Runtime)?
            )
        }
        "feishu" => {
            let id = args
                .get(1)
                .filter(|v| {
                    v.starts_with("oc_")
                        && v.len() > 3
                        && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                })
                .ok_or(Fault::Input)?;
            if answer("请再次键入唯一合成测试会话 ID。")? != *id {
                return Err(Fault::Denied);
            }
            let api = lw_integrations::Personal::new(
                env("LW_FEISHU_APP_ID")?,
                env("LW_FEISHU_APP_SECRET")?,
                env("LW_FEISHU_REDIRECT")?,
            )
            .map_err(|_| Fault::Input)?;
            println!(
                "{}",
                api.start(&SystemRng, SystemClock.unix_ms())
                    .map_err(|_| Fault::Runtime)?
                    .url
            );
            let cb = Callback {
                state: answer("输入回调 state")?,
                code: answer("输入回调 code")?,
            };
            let (_, _, token) = api
                .finish(cb, SystemClock.unix_ms())
                .map_err(|_| Fault::Denied)?;
            let client = lw_integrations::Client::open(&token).map_err(|_| Fault::Denied)?;
            let n = client.probe_chat(id).map_err(|_| Fault::Denied)?;
            println!("个人授权及指定会话只读点查成功，返回 {n} 条。未保存正文和令牌。");
        }
        "codex" | "notify" => {
            let mut token = [0; 8];
            SystemRng.fill(&mut token).map_err(|_| Fault::Runtime)?;
            let session = home.join(hex::encode(token));
            fs::DirBuilder::new().mode(0o700).create(&session)?;
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?;
            let mut daemon = runtime.block_on(Daemon::bind(
                &session,
                &SystemClock,
                InMemoryKeyProvider::new(&SystemRng).map_err(|_| Fault::Runtime)?,
                SystemRng,
            ))?;
            let engine = Arc::get_mut(&mut daemon.engine).ok_or(Fault::Runtime)?;
            engine.services.offline = false;
            engine.services.auth = Arc::new(Native);
            if cmd == "codex" {
                configure_live(engine)?;
                return runtime.block_on(codex(&daemon.engine));
            }
            engine.services.notifier = Box::new(Native);
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            Native
                .subscribe(Box::new(move |e| {
                    let _ = tx.send(e);
                }))
                .map_err(|_| Fault::Runtime)?;
            let now = SystemClock.unix_ms();
            for name in ["合成期限甲", "合成期限乙"] {
                runtime
                    .block_on(engine.db.add_deadline(name, now, now))
                    .map_err(map_storage)?;
            }
            let engine = daemon.engine.clone();
            let serve = runtime.spawn(daemon.serve());
            let start = std::time::Instant::now();
            let mut seen = std::collections::HashSet::new();
            let mut window = None;
            while start.elapsed() < Duration::from_secs(150) {
                lw_macos::pump();
                if serve.is_finished() {
                    return Err(Fault::Runtime);
                }
                if let Ok(PowerEvent::Clicked(k)) = rx.try_recv() {
                    runtime
                        .block_on(engine.db.clicked(&k, SystemClock.unix_ms()))
                        .map_err(map_storage)?;
                    seen.insert(k);
                    println!(
                        "通知回跳已登记，共 {} 条。请在今日核对两项期限。",
                        seen.len()
                    );
                    if window.is_none() {
                        window = Some(
                            std::process::Command::new(env("LW_STAGING_DESKTOP")?)
                                .env("LW_HOME", &session)
                                .spawn()?,
                        );
                    }
                }
                if let Some(child) = &mut window
                    && child.try_wait()?.is_some()
                {
                    window = None;
                    if seen.len() == 2 {
                        break;
                    }
                }
            }
            serve.abort();
            if seen.len() != 2 {
                return Err(Fault::Timeout);
            }
        }
        _ => return Err(Fault::Input),
    }
    Ok(())
}

async fn codex(engine: &Arc<Engine>) -> Result<(), Fault> {
    let name = "01-合作与采购合同审查规范.md";
    let data = include_bytes!(
        "../../../fixtures/synthetic_corpus_v1/公司制度/01-合作与采购合同审查规范.md"
    );
    let path = engine.home.join("vault/workspace/dropzone").join(name);
    use std::io::Write;
    File::create_new(path)?.write_all(data)?;
    let Response::Changed(change) = engine
        .request(Request::ImportDropzoneFile(name.into()))
        .await?
    else {
        return Err(Fault::Protocol);
    };
    let mut m = change.version.meta;
    m.category = Category::CompanyPolicy;
    m.role = Role::Formal;
    m.pool = AuthorityPool::VerifiedCurrent;
    m.valid_from = Some("2024-01-01".into());
    m.verified_by = Some("合成联调".into());
    engine.request(Request::UpdateKnowledgeMetadata(m)).await?;
    let question = Question {
        matter: "合成演示".into(),
        question: "责任上限".into(),
        stage: Stage::ContractReview,
    };
    let Response::Preview(preview) = engine
        .request(Request::PreviewCodexManifest(Selection {
            supersedes_package_id: None,
            ranges: None,
            case_files: None,
            replace_ticket: None,
            matter_id: None,
            question,
            messages: vec![],
            references: vec![],
        }))
        .await?
    else {
        return Err(Fault::Protocol);
    };
    if !preview.live
        || preview.message_count != 0
        || !preview.files.is_empty()
        || preview.versions.is_empty()
    {
        return Err(Fault::Denied);
    }
    println!(
        "合成演示 · 责任上限\n来源 {name}\n摘要 {}\n现行版本 {:?}\n共 {} 字节",
        hex::encode(lw_kernel::sha256(data)),
        preview.versions,
        preview.bytes
    );
    if answer("本次将发送合成材料至外部 Codex。两分钟内键入 CONFIRM 执行一次，否则取消。")?
        != "CONFIRM"
    {
        return Err(Fault::Denied);
    }
    let Response::AnalysisStarted(job) = engine
        .request(Request::ConfirmOpinion(preview.ticket))
        .await?
    else {
        return Err(Fault::Protocol);
    };
    for _ in 0..660 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if let lw_kernel::Report::OpinionJobs(rows) =
            engine.db.analysis_jobs().await.map_err(map_storage)?
            && let Some(r) = rows
                .iter()
                .find(|r| r.job_id == job.job_id && r.finished_at.is_some())
        {
            println!("{}", r.stage_label);
            return if r.stage == "succeeded" {
                Ok(())
            } else {
                Err(Fault::Runtime)
            };
        }
    }
    Err(Fault::Timeout)
}
