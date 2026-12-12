mod launch;
use lw_rpc::{
    AuthorityPool, Category, Fault, Question, Request, Response, Role, Search, Stage, call, home,
};
use std::{
    io::{IsTerminal, Write},
    process::ExitCode,
};
fn prompt(label: &str) -> Result<String, Fault> {
    eprint!("{label} > ");
    std::io::stderr().flush()?;
    let mut s = String::new();
    std::io::stdin().read_line(&mut s)?;
    Ok(s.trim().to_owned())
}
async fn verify(id: &str, options: &[&str]) -> Result<Request, Fault> {
    let mut page = lw_rpc::Page::default();
    let v = loop {
        let Response::Versions(vs) = call(
            &home()?,
            Request::ListKnowledgeVersions(page.clone().into()),
        )
        .await?
        else {
            return Err(Fault::Protocol);
        };
        if let Some(v) = vs.items.into_iter().find(|v| v.meta.version_id == id) {
            break v;
        }
        page.cursor = Some(vs.next_cursor.ok_or(Fault::Input)?);
    };
    let mut m = v.meta;
    if v.superseded
        || matches!(
            m.category,
            Category::ContractTemplate | Category::InternalPrecedent
        )
    {
        return Err(Fault::Input);
    }
    let (category, from, actor) = match options {
        ["--category", cat, "--from", date, "--by", actor] => {
            (cat.to_string(), date.to_string(), actor.to_string())
        }
        [] if std::io::stdin().is_terminal() => {
            eprintln!("核验文件 {} · SHA256 {}", v.source_filename, v.blob_hash);
            (
                prompt("正式分类 statute / company_policy / business_rule")?,
                prompt("生效日 YYYY-MM-DD")?,
                prompt("确认已核验，请输入核验人")?,
            )
        }
        _ => {
            eprintln!("lw kb verify <id> --category <category> --from YYYY-MM-DD --by <actor>");
            return Err(Fault::Input);
        }
    };
    m.category = Category::parse(&category).ok_or(Fault::Input)?;
    m.pool = AuthorityPool::VerifiedCurrent;
    m.role = Role::Formal;
    m.valid_from = Some(from);
    m.verified_by = Some(actor);
    Ok(Request::UpdateKnowledgeMetadata(m))
}
fn backup_input(path: &str) -> Result<lw_rpc::BackupInput, Fault> {
    use std::io::BufRead;
    struct Echo(libc::termios);
    impl Drop for Echo {
        fn drop(&mut self) {
            unsafe {
                libc::tcsetattr(0, libc::TCSANOW, &self.0);
            }
            eprintln!();
        }
    }
    let stdin = std::io::stdin();
    let _echo = if stdin.is_terminal() {
        eprint!("恢复口令（至少 12 字节） > ");
        std::io::stderr().flush()?;
        let mut attr = std::mem::MaybeUninit::uninit();
        if unsafe { libc::tcgetattr(0, attr.as_mut_ptr()) } != 0 {
            return Err(Fault::Input);
        }
        let mut attr = unsafe { attr.assume_init() };
        let guard = Echo(attr);
        attr.c_lflag &= !libc::ECHO;
        if unsafe { libc::tcsetattr(0, libc::TCSANOW, &attr) } != 0 {
            return Err(Fault::Input);
        }
        Some(guard)
    } else {
        None
    };
    let mut passphrase = lw_rpc::RecoveryPass(String::new());
    std::io::Read::take(stdin.lock(), 1027).read_line(&mut passphrase.0)?;
    while passphrase.0.ends_with(['\r', '\n']) {
        passphrase.0.pop();
    }
    if !(12..=1024).contains(&passphrase.0.len()) {
        return Err(Fault::Input);
    }
    Ok(lw_rpc::BackupInput {
        path: path.to_string(),
        passphrase,
    })
}
async fn parse(args: &[&str]) -> Result<Option<Request>, Fault> {
    Ok(Some(match args {
        ["kb", "import-dir", sub] => Request::ImportDir(sub.to_string()),
        ["redline", "export"] => Request::ExportDocxRedline(
            serde_json::from_reader(std::io::Read::take(
                std::io::stdin().lock(),
                lw_rpc::MAX_FRAME as u64,
            ))
            .map_err(|_| Fault::Input)?,
        ),
        ["checkpoint", "create", dir] => Request::CreateLedgerCheckpoint(dir.to_string()),
        ["doctor", "--verify-ledger", "--checkpoint-dir", dir] => {
            Request::VerifyLedgerCheckpoints(dir.to_string())
        }
        ["backup", "list"] => Request::ListBackupRecords,
        ["backup", "create"] | ["backup", "create", _] => {
            Request::CreateEncryptedBackup(backup_input(args.get(2).unwrap_or(&""))?)
        }
        ["backup", "verify", f] => Request::VerifyEncryptedBackup(backup_input(f)?),
        ["backup", "restore", f, "--target", t]
        | [
            "backup",
            "restore",
            f,
            "--target",
            t,
            "--clear-feishu-tokens",
        ] => Request::RestoreEncryptedBackup(lw_rpc::RestoreInput {
            backup: backup_input(f)?,
            target: t.to_string(),
        }),
        ["work"] => Request::Work(Box::new(
            serde_json::from_reader(std::io::stdin().lock()).map_err(|_| Fault::Input)?,
        )),
        ["feishu", "status"] => Request::FeishuStatus,
        ["feishu", "scopes"] | ["feishu", "scopes", _] => Request::ListScopes(lw_rpc::Page {
            cursor: args.get(2).map(|v| v.to_string()),
            ..Default::default()
        }),
        ["feishu", "discover"] | ["feishu", "discover", _] => {
            Request::DiscoverScopes(args.get(2).unwrap_or(&"").to_string())
        }
        ["feishu", "direct", account, chat, name] => Request::RegisterDirect(lw_rpc::DirectChat {
            account: account.to_string(),
            chat_id: chat.to_string(),
            name: name.to_string(),
        }),
        ["feishu", "sync", id] => Request::SyncScope(id.to_string()),
        ["feishu", "scope", id, version, state, days] => Request::SetScope(lw_rpc::Approval {
            id: id.to_string(),
            version: version.parse().map_err(|_| Fault::Input)?,
            days: days.parse().map_err(|_| Fault::Input)?,
            state: lw_rpc::ScopeState::parse(state).ok_or(Fault::Input)?,
        }),
        ["feishu", "messages", scope] => Request::ListMessages(lw_rpc::Inbox {
            scope: scope.to_string(),
            page: Default::default(),
        }),
        ["feishu", "disconnect", id] => Request::Disconnect(id.to_string()),
        ["feishu", "clean-cache", id, "--confirm"] => Request::CleanCache(id.to_string()),
        ["deadlines", "list"] | ["deadlines", "list", _] => Request::ListDeadlines(lw_rpc::Page {
            cursor: args.get(2).map(|v| v.to_string()),
            ..Default::default()
        }),
        ["deadlines", "ack", id, revision] => Request::AckDeadline(lw_rpc::Ack {
            id: id.to_string(),
            revision: revision.parse().map_err(|_| Fault::Input)?,
        }),
        ["status"] => Request::Health,
        ["doctor", "--verify-ledger"] => Request::Ledger,
        ["kb", "list"] => Request::ListKnowledgeVersions(Default::default()),
        ["kb", "list", cursor] => Request::ListKnowledgeVersions(lw_rpc::KnowledgeQuery {
            cursor: Some(cursor.to_string()),
            ..Default::default()
        }),
        ["kb", "import", file] => Request::ImportDropzoneFile(file.to_string()),
        ["kb", "search", q] | ["kb", "search", q, "--as-of", _] => {
            Request::SearchKnowledge(Search {
                query: q.to_string(),
                historical_as_of: args.get(4).map(|d| d.to_string()),
                token_budget: 4096,
            })
        }
        ["kb", "verify", id, opts @ ..] => verify(id, opts).await?,
        ["kb", "rebuild-fts"] => Request::RebuildFts,
        ["opinion", "run", stage, matter, q] => Request::RunLocalOpinion(Question {
            stage: Stage::parse(stage).ok_or(Fault::Input)?,
            matter: matter.to_string(),
            question: q.to_string(),
        }),
        ["opinion", "detail", id] => Request::GetOpinionDetail(id.to_string()),
        ["opinion", "excerpt", id, chunk] => Request::GetCitationExcerpt {
            artifact_id: id.to_string(),
            chunk_id: chunk.to_string(),
        },
        _ => return Ok(None),
    }))
}
async fn sync_allowed() -> Result<(), Fault> {
    let mut page = lw_rpc::Page::default();
    let root = home()?;
    let mut count = 0;
    loop {
        let Response::Scopes(scopes) = call(&root, Request::ListScopes(page.clone())).await? else {
            return Err(Fault::Protocol);
        };
        for scope in scopes
            .items
            .into_iter()
            .filter(|v| v.state == lw_rpc::ScopeState::Allowed)
        {
            call(&root, Request::SyncScope(scope.id)).await?;
            count += 1;
        }
        page.cursor = scopes.next_cursor;
        if page.cursor.is_none() {
            break;
        }
    }
    println!("{}", serde_json::json!({"synced":count}));
    Ok(())
}
#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args == ["feishu", "sync"] {
        return match sync_allowed().await {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("lw sync: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if args.first().is_some_and(|a| a == "sim") {
        let exe = std::env::current_exe().map(|p| p.with_file_name("lw-sim"));
        return if exe
            .and_then(|p| std::process::Command::new(p).args(&args[1..]).status())
            .is_ok_and(|s| s.success())
        {
            ExitCode::SUCCESS
        } else {
            eprintln!("lw sim failed, ensure lw-sim is installed beside lw");
            ExitCode::FAILURE
        };
    }
    if args.first().is_some_and(|a| a == "daemon") {
        return match launch::manage(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("lw daemon: {e}");
                ExitCode::FAILURE
            }
        };
    }
    let result = match parse(&args.iter().map(String::as_str).collect::<Vec<_>>()).await {
        Ok(Some(request)) => run(request).await,
        Ok(None) => {
            eprintln!(
                "usage: lw status | redline export | backup create/verify/restore/list | checkpoint create DIR | doctor --verify-ledger [--checkpoint-dir DIR] | kb list/import/import-dir/search/verify/rebuild-fts | opinion run/detail/excerpt | sim --seeds N | feishu status/scopes/sync | deadlines list/ack | daemon render-launchd"
            );
            return ExitCode::from(2);
        }
        Err(e) => Err(e),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(3),
        Err(e) => {
            eprintln!("lw: {e}");
            if matches!(
                e,
                Fault::RollbackDetected | Fault::LedgerDiverged | Fault::CheckpointInvalid
            ) {
                ExitCode::from(3)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}
async fn run(request: Request) -> Result<bool, Fault> {
    let root = home()?;
    let health = request == Request::Health;
    let response = call(&root, request).await?;
    if health {
        let vault = call(&root, Request::Vault).await?;
        println!("{}", serde_json::json!([response, vault]));
    } else {
        println!("{}", serde_json::json!(response))
    }
    Ok(!matches!(response,Response::Ledger(v) if v.first_invalid.is_some()))
}
