use lw_daemon::Daemon;
use lw_kernel::*;
use lw_macos::{InMemoryKeyProvider, SystemRng};
use lw_rpc::{Fault, Inbox, Link, Request as Q, Response as R, call};
use std::sync::atomic::{AtomicI64, Ordering};
struct Manual(AtomicI64);
impl Clock for Manual {
    fn unix_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}
#[tokio::test]
async fn preview_once_before_dispatch_permissions_and_recall() {
    static CLOCK: Manual = Manual(AtomicI64::new(1797000000000));
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("run");
    let mut d = Daemon::bind(
        &home,
        &CLOCK,
        InMemoryKeyProvider::new(&SystemRng).unwrap(),
        SystemRng,
    )
    .await
    .unwrap();
    d.inject_offline_providers(true, std::sync::Arc::new(FakeAuthProvider));
    let task = tokio::spawn(d.serve());
    let ask = |q| call(&home, q);
    let name = "01-合作与采购合同审查规范.md";
    std::fs::write(
        home.join("vault/workspace/dropzone").join(name),
        include_bytes!(
            "../../../fixtures/synthetic_corpus_v1/公司制度/01-合作与采购合同审查规范.md"
        ),
    )
    .unwrap();
    let R::Changed(change) = ask(Q::ImportDropzoneFile(name.into())).await.unwrap() else {
        panic!()
    };
    let mut meta = change.version.meta;
    meta.pool = AuthorityPool::VerifiedCurrent;
    meta.role = Role::Formal;
    meta.category = Category::CompanyPolicy;
    meta.valid_from = Some("2024-01-01".into());
    meta.verified_by = Some("人工核验".into());
    ask(Q::UpdateKnowledgeMetadata(meta)).await.unwrap();
    let mut data = Selection {
        supersedes_package_id: None,
        ranges: None,
        case_files: None,
        replace_ticket: None,
        matter_id: None,
        question: Question {
            stage: Stage::ContractReview,
            matter: "合成演示".into(),
            question: "责任上限".into(),
        },
        messages: vec![],
        references: vec![],
    };
    let preview = |q| ask(Q::PreviewCodexManifest(q));
    let R::Preview(first) = preview(data.clone()).await.unwrap() else {
        panic!()
    };
    assert!(!first.live);
    assert_eq!(first.versions.len(), 1);
    CLOCK.0.fetch_add(120001, Ordering::SeqCst);
    assert_eq!(
        ask(Q::ConfirmOpinion(first.ticket)).await,
        Err(Fault::TicketExpired)
    );
    let R::Preview(next) = preview(data.clone()).await.unwrap() else {
        panic!()
    };
    let confirm = Q::ConfirmOpinion(next.ticket);
    let R::AnalysisStarted(first) = ask(confirm.clone()).await.unwrap() else {
        panic!()
    };
    let work = |w| ask(Q::Work(Box::new(w)));
    let wait = |key: String| async move {
        for _ in 0..200 {
            if let R::Report(r) = work(Work::OpinionJobs).await.unwrap()
                && let Report::OpinionJobs(rows) = *r
                && let Some(j) = rows
                    .into_iter()
                    .find(|j| j.job_id == key && j.finished_at.is_some())
            {
                return j;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        panic!("analysis timeout")
    };
    let job = wait(first.job_id).await;
    assert_eq!(job.stage, "succeeded");
    let R::Report(r) = work(Work::Packet(job.package_id.clone().unwrap()))
        .await
        .unwrap()
    else {
        panic!()
    };
    let Report::Packet(packet) = *r else { panic!() };
    assert!(packet.source.as_ref().unwrap().replayed);
    let R::Preview(more) = preview(data.clone()).await.unwrap() else {
        panic!()
    };
    let R::AnalysisStarted(second) = ask(Q::ConfirmOpinion(more.ticket)).await.unwrap() else {
        panic!()
    };
    work(Work::CancelJob(second.job_id.clone())).await.unwrap();
    assert_eq!(wait(second.job_id).await.stage, "cancelled");
    tokio::time::sleep(std::time::Duration::from_millis(1550)).await;
    assert_eq!(ask(confirm).await, Err(Fault::TicketExpired));
    let R::Accounts(accounts) = ask(Q::FeishuStatus).await.unwrap() else {
        panic!()
    };
    assert!(accounts.accounts.is_empty());
    assert_eq!(accounts.mode, "offline");
    assert_eq!(ask(Q::StartOauth).await, Err(Fault::Denied));
    ask(Q::DiscoverScopes(String::new())).await.unwrap();
    let R::Scopes(mut p) = ask(Q::ListScopes(Page::default())).await.unwrap() else {
        panic!()
    };
    let s = p.items.remove(0);
    let direct = |key: &str| {
        Q::RegisterDirect(lw_rpc::DirectChat {
            account: s.account.clone(),
            name: "单聊".into(),
            chat_id: key.into(),
        })
    };
    assert_eq!(ask(direct("../chat")).await, Err(Fault::Input));
    ask(direct("oc_direct")).await.unwrap();
    let R::Scopes(scopes) = ask(Q::ListScopes(Page::default())).await.unwrap() else {
        panic!()
    };
    assert!(
        scopes
            .items
            .iter()
            .any(|v| v.name == "单聊" && v.state == ScopeState::Unapproved)
    );
    assert_eq!(ask(Q::SyncScope(s.id.clone())).await, Err(Fault::Denied));
    let mut a = Approval {
        id: s.id.clone(),
        days: 7,
        version: s.version,
        state: ScopeState::Allowed,
    };
    ask(Q::SetScope(a.clone())).await.unwrap();
    ask(Q::SyncScope(s.id.clone())).await.unwrap();
    let inbox = Q::ListMessages(Inbox {
        scope: s.id.clone(),
        page: Page::default(),
    });
    let R::Messages(mut page) = ask(inbox.clone()).await.unwrap() else {
        panic!()
    };
    let mut m = page.items.remove(0);
    data.messages.push(m.source.clone());
    assert_eq!(preview(data.clone()).await, Err(Fault::Denied));
    ask(Q::LinkMatter(Link {
        matter_id: None,
        source: m.source.clone(),
        matter: data.question.matter.clone(),
    }))
    .await
    .unwrap();
    let R::Preview(draft) = preview(data.clone()).await.unwrap() else {
        panic!()
    };
    assert_eq!(draft.excluded.len(), 2);
    assert!(draft.files.is_empty());
    let auth = Authorization {
        source: m.source,
        material: m.materials.remove(0),
        allow: true,
    };
    ask(Q::AuthorizeMaterial(auth.clone())).await.unwrap();
    assert_eq!(ask(Q::AuthorizeMaterial(auth)).await, Err(Fault::Denied));
    assert_eq!(
        ask(Q::ConfirmOpinion(draft.ticket)).await,
        Err(Fault::Denied)
    );
    let R::Preview(allowed) = preview(data.clone()).await.unwrap() else {
        panic!()
    };
    assert_eq!(allowed.files, vec!["合成附件.txt"]);
    a.version += 1;
    a.state = ScopeState::Excluded;
    ask(Q::SetScope(a)).await.unwrap();
    assert_eq!(
        ask(Q::ConfirmOpinion(allowed.ticket)).await,
        Err(Fault::Denied)
    );
    assert_eq!(ask(inbox).await, Err(Fault::Denied));
    ask(Q::Disconnect(s.account.clone())).await.unwrap();
    assert_eq!(ask(Q::CleanCache(s.account)).await, Ok(R::Done(1)));
    data.messages.clear();
    data.question.matter = "access_token=hidden".into();
    assert_eq!(preview(data).await, Err(Fault::Denied));
    task.abort();
}
