mod native;
use lw_rpc::{self as rpc, Fault, Health, LedgerStatus, Request, Response, VaultStatus};
use native::{choose_file, dropped_file, reveal_copy, save_delivery_copy};
use specta_typescript::Typescript;
use tauri_specta::{Builder, collect_commands};

#[tauri::command]
async fn work(mut arg: rpc::Work) -> Result<rpc::Report, Fault> {
    if matches!(arg, rpc::Work::SaveDeliveryCopy { .. }) {
        return Err(Fault::Denied);
    }
    if let rpc::Work::AttachCaseFile { path, .. } = &mut arg {
        *path = native::take(path)?;
    }
    if let rpc::Work::PreviewIntake { channel, content } = &mut arg
        && channel == "email"
    {
        *content = native::take(content)?;
    }
    match rpc::call(&rpc::home()?, Request::Work(Box::new(arg))).await? {
        Response::Report(v) => Ok(*v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn find_docx_paragraphs(arg: rpc::ParagraphQuery) -> Result<Vec<rpc::ParagraphHit>, Fault> {
    match rpc::call(&rpc::home()?, Request::FindDocxParagraphs(arg)).await? {
        Response::Paragraphs(p) => Ok(p),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn export_docx_redline(arg: rpc::RedlinePlan) -> Result<rpc::RedlineResult, Fault> {
    match rpc::call(&rpc::home()?, Request::ExportDocxRedline(arg)).await? {
        Response::Redline(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn create_encrypted_backup(arg: rpc::BackupInput) -> Result<rpc::BackupRecord, Fault> {
    match rpc::call(&rpc::home()?, Request::CreateEncryptedBackup(arg)).await? {
        Response::Backup(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn verify_encrypted_backup(arg: rpc::BackupInput) -> Result<rpc::DrillReport, Fault> {
    match rpc::call(&rpc::home()?, Request::VerifyEncryptedBackup(arg)).await? {
        Response::Drill(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn list_backup_records() -> Result<Vec<rpc::BackupRecord>, Fault> {
    match rpc::call(&rpc::home()?, Request::ListBackupRecords).await? {
        Response::Backups(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn create_ledger_checkpoint(arg: String) -> Result<rpc::ProofReport, Fault> {
    match rpc::call(&rpc::home()?, Request::CreateLedgerCheckpoint(arg)).await? {
        Response::Proof(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn verify_ledger_checkpoints(arg: String) -> Result<rpc::ProofReport, Fault> {
    match rpc::call(&rpc::home()?, Request::VerifyLedgerCheckpoints(arg)).await? {
        Response::Proof(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn health() -> Result<Health, Fault> {
    match rpc::call(&rpc::home()?, Request::Health).await? {
        Response::Health(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn vault() -> Result<VaultStatus, Fault> {
    match rpc::call(&rpc::home()?, Request::Vault).await? {
        Response::Vault(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn ledger() -> Result<LedgerStatus, Fault> {
    match rpc::call(&rpc::home()?, Request::Ledger).await? {
        Response::Ledger(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn import_dropzone_file(filename: String) -> Result<rpc::Change, Fault> {
    match rpc::call(&rpc::home()?, Request::ImportDropzoneFile(filename)).await? {
        Response::Changed(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn import_dir(sub: String) -> Result<Vec<rpc::BatchItem>, Fault> {
    match rpc::call(&rpc::home()?, Request::ImportDir(sub)).await? {
        Response::Batch(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn list_knowledge_versions(page: rpc::KnowledgeQuery) -> Result<rpc::KnowledgeList, Fault> {
    match rpc::call(&rpc::home()?, Request::ListKnowledgeVersions(page)).await? {
        Response::Versions(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn update_knowledge_metadata(metadata: rpc::Metadata) -> Result<rpc::Change, Fault> {
    match rpc::call(&rpc::home()?, Request::UpdateKnowledgeMetadata(metadata)).await? {
        Response::Changed(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn search_knowledge(search: rpc::Search) -> Result<rpc::Matches, Fault> {
    match rpc::call(&rpc::home()?, Request::SearchKnowledge(search)).await? {
        Response::Matches(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn run_local_opinion(question: rpc::Question) -> Result<rpc::Detail, Fault> {
    match rpc::call(&rpc::home()?, Request::RunLocalOpinion(question)).await? {
        Response::Opinion(v) => Ok(*v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn get_opinion_detail(artifact_id: String) -> Result<rpc::Detail, Fault> {
    match rpc::call(&rpc::home()?, Request::GetOpinionDetail(artifact_id)).await? {
        Response::Opinion(v) => Ok(*v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn get_citation_excerpt(
    artifact_id: String,
    chunk_id: String,
) -> Result<rpc::Excerpt, Fault> {
    match rpc::call(
        &rpc::home()?,
        Request::GetCitationExcerpt {
            artifact_id,
            chunk_id,
        },
    )
    .await?
    {
        Response::Excerpt(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn feishu_status() -> Result<rpc::Accounts, Fault> {
    match rpc::call(&rpc::home()?, Request::FeishuStatus).await? {
        Response::Accounts(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn start_oauth() -> Result<rpc::OAuthStart, Fault> {
    match rpc::call(&rpc::home()?, Request::StartOauth).await? {
        Response::OAuthStart(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn finish_oauth(arg: rpc::Callback) -> Result<u32, Fault> {
    match rpc::call(&rpc::home()?, Request::FinishOauth(arg)).await? {
        Response::Done(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn register_direct(arg: rpc::DirectChat) -> Result<u32, Fault> {
    match rpc::call(&rpc::home()?, Request::RegisterDirect(arg)).await? {
        Response::Done(n) => Ok(n),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn discover_scopes(arg: String) -> Result<u32, Fault> {
    match rpc::call(&rpc::home()?, Request::DiscoverScopes(arg)).await? {
        Response::Done(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn list_scopes(arg: rpc::Page) -> Result<rpc::PageResult<rpc::Scope>, Fault> {
    match rpc::call(&rpc::home()?, Request::ListScopes(arg)).await? {
        Response::Scopes(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn set_scope(arg: rpc::Approval) -> Result<u32, Fault> {
    match rpc::call(&rpc::home()?, Request::SetScope(arg)).await? {
        Response::Done(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn sync_scope(arg: String) -> Result<u32, Fault> {
    match rpc::call(&rpc::home()?, Request::SyncScope(arg)).await? {
        Response::Done(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn disconnect(arg: String) -> Result<u32, Fault> {
    match rpc::call(&rpc::home()?, Request::Disconnect(arg)).await? {
        Response::Done(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn clean_cache(arg: String) -> Result<u32, Fault> {
    match rpc::call(&rpc::home()?, Request::CleanCache(arg)).await? {
        Response::Done(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn list_messages(arg: rpc::Inbox) -> Result<rpc::PageResult<rpc::Message>, Fault> {
    match rpc::call(&rpc::home()?, Request::ListMessages(arg)).await? {
        Response::Messages(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn authorize_material(arg: rpc::Authorization) -> Result<u32, Fault> {
    match rpc::call(&rpc::home()?, Request::AuthorizeMaterial(arg)).await? {
        Response::Done(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn link_matter(arg: rpc::Link) -> Result<u32, Fault> {
    match rpc::call(&rpc::home()?, Request::LinkMatter(arg)).await? {
        Response::Done(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn list_deadlines(arg: rpc::Page) -> Result<rpc::PageResult<rpc::Deadline>, Fault> {
    match rpc::call(&rpc::home()?, Request::ListDeadlines(arg)).await? {
        Response::Deadlines(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn ack_deadline(arg: rpc::Ack) -> Result<u32, Fault> {
    match rpc::call(&rpc::home()?, Request::AckDeadline(arg)).await? {
        Response::Done(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn preview_codex_manifest(arg: rpc::Selection) -> Result<rpc::Preview, Fault> {
    match rpc::call(&rpc::home()?, Request::PreviewCodexManifest(arg)).await? {
        Response::Preview(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn confirm_opinion(arg: String) -> Result<rpc::AnalysisStarted, Fault> {
    match rpc::call(&rpc::home()?, Request::ConfirmOpinion(arg)).await? {
        Response::AnalysisStarted(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
fn commands() -> Builder<tauri::Wry> {
    Builder::<tauri::Wry>::new().commands(collect_commands![
        work,
        choose_file,
        save_delivery_copy,
        reveal_copy,
        dropped_file,
        find_docx_paragraphs,
        export_docx_redline,
        create_encrypted_backup,
        verify_encrypted_backup,
        list_backup_records,
        create_ledger_checkpoint,
        verify_ledger_checkpoints,
        health,
        vault,
        ledger,
        import_dropzone_file,
        list_knowledge_versions,
        import_dir,
        update_knowledge_metadata,
        search_knowledge,
        run_local_opinion,
        get_opinion_detail,
        get_citation_excerpt,
        feishu_status,
        start_oauth,
        finish_oauth,
        register_direct,
        discover_scopes,
        list_scopes,
        set_scope,
        sync_scope,
        disconnect,
        clean_cache,
        list_messages,
        authorize_material,
        link_matter,
        list_deadlines,
        ack_deadline,
        preview_codex_manifest,
        confirm_opinion
    ])
}
const BINDINGS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../apps/web/src/bindings.ts");
fn main() {
    let builder = commands();
    if std::env::args().nth(1).as_deref() == Some("--export-bindings") {
        builder
            .export(Typescript::default(), BINDINGS)
            .expect("export bindings");
        return;
    }
    let app = tauri::Builder::default()
        .on_window_event(|_, event| native::drop_event(event))
        .invoke_handler(builder.invoke_handler());
    #[cfg(debug_assertions)]
    let app = if std::env::args().nth(1).as_deref() == Some("--smoke-window") {
        app.setup(|app|{
            use tauri::Manager;
            let view=app.get_webview_window("main").ok_or("main webview missing")?;
            let handle=app.handle().clone();
            std::thread::spawn(move||{
                for _ in 0..80 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    let win=&view;
                    if !win.is_visible().unwrap_or(false){continue}
                    let Ok(size)=win.inner_size() else{continue};
                    if size.width==0 || size.height==0 {continue}
                    let (send,recv)=std::sync::mpsc::sync_channel(1);
                    // Inspect the actual WKWebView without capturing any document contents.
                    let js=r#"(()=>{
 const labels=['今日','收件','事项','复核与交付','知识与先例','设置与诊断'];
 const t=document.body?.innerText??'';
 const click=label=>Array.from(document.querySelectorAll('aside nav button')).find(b=>b.innerText===label)?.click();
 if(!labels.every(label=>t.includes(label)))return false;
 if(t.includes('加密备份与演练')&&t.includes('外部账本检查点'))return true;
 if(t.includes('生成汇报') && document.querySelector('button[aria-label="全局搜索"]') && document.querySelector('button[aria-label="分析任务"]'))click('设置与诊断');
 else if(t.includes('硬期限'))click('事项');
 return false;
 })()"#;
                    if view.eval_with_callback(js,move|v|{let _=send.send(v);}).is_ok() &&
                     recv.recv_timeout(std::time::Duration::from_millis(300)).as_deref()==Ok("true"){
                      println!("WKWebView visible {}x{}; six entries, global search, jobs, reports and preservation controls visible",size.width,size.height);
                      handle.exit(0);return;
                    }
                }
                eprintln!("native window readiness failed");
                handle.exit(1);
            });
            Ok(())
        })
    } else {
        app
    };
    app.run(tauri::generate_context!())
        .expect("desktop startup");
}
#[test]
fn typescript_is_current() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("bindings.ts");
    commands().export(Typescript::default(), &out).unwrap();
    assert_eq!(
        std::fs::read_to_string(out).unwrap(),
        std::fs::read_to_string(BINDINGS).unwrap()
    );
}
