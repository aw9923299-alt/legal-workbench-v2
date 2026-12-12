use lw_kernel::*;
use lw_runtime::{AgentRuntime, CassetteRunner, CodexCliRunner, Failure, Heartbeat, pins};
use lw_storage::{Error, Prepared, Store, Vault};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};
use tokio::sync::watch;
const NOW: i64 = 1797000000000;
struct At(i64);
impl Clock for At {
    fn unix_ms(&self) -> i64 {
        self.0
    }
}
struct Pulse(AtomicUsize);
impl Heartbeat for Pulse {
    async fn renew(&self) -> bool {
        self.0.fetch_sub(1, Ordering::Relaxed) > 0
    }
}
fn live() -> Pulse {
    Pulse(AtomicUsize::new(usize::MAX))
}
struct Case {
    root: tempfile::TempDir,
    store: Store,
    vault: Vault,
}
impl Case {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(&root.path().join("db"), NOW).await.unwrap();
        let vault = Vault::open(&root.path().join("vault")).unwrap();
        fs::create_dir(root.path().join("scratch")).unwrap();
        Self { root, store, vault }
    }
    fn zone(&self) -> PathBuf {
        self.root.path().join("vault/workspace/dropzone")
    }
    async fn import(&self, i: &str) -> Version {
        let file = fs::read_dir("../../fixtures/synthetic_corpus_v1")
            .unwrap()
            .flat_map(|d| fs::read_dir(d.unwrap().path()).unwrap())
            .flatten()
            .find(|f| f.file_name().to_string_lossy().starts_with(i))
            .unwrap();
        let name = file.file_name();
        fs::copy(file.path(), self.zone().join(&name)).unwrap();
        let mut m = self
            .store
            .import_dropzone_file(&self.vault, name.to_str().unwrap(), NOW)
            .await
            .unwrap()
            .version
            .meta;
        m.category = if matches!(i, "04" | "06") {
            Category::BusinessRule
        } else {
            Category::CompanyPolicy
        };
        m.pool = AuthorityPool::VerifiedCurrent;
        m.role = Role::Formal;
        m.valid_from = Some("2024-01-01".into());
        m.verified_by = Some("人工核验".into());
        self.store
            .update_knowledge_metadata(&m, NOW)
            .await
            .unwrap()
            .version
    }
    async fn prepare(&self, stage: Stage, term: &str) -> Prepared {
        self.store
            .prepare_opinion(
                Question {
                    matter: "合成演示".into(),
                    stage,
                    question: term.into(),
                },
                pins(stage),
                true,
                NOW,
            )
            .await
            .unwrap()
    }
    async fn sample(&self) -> Prepared {
        self.import("01").await;
        self.prepare(Stage::ContractReview, "责任上限").await
    }
    fn stub(&self, body: &str, ms: u64) -> CodexCliRunner {
        let binary = self.root.path().join("stub");
        fs::write(
            &binary,
            format!(
                "#!/bin/sh\nset -eu\nroot='{}'\n{}\n",
                self.root.path().display(),
                body
            ),
        )
        .unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
        CodexCliRunner {
            binary,
            scratch: self.root.path().join("scratch"),
            deadline: Duration::from_millis(ms),
            output_limit: 32768,
            api_key: None,
        }
    }
    fn clean(&self) {
        assert_eq!(
            fs::read_dir(self.root.path().join("scratch"))
                .unwrap()
                .count(),
            0
        )
    }
}
async fn replay(p: &Prepared) -> Opinion {
    let (_tx, rx) = watch::channel(false);
    CassetteRunner::bundled()
        .unwrap()
        .run(p.input(), &live(), rx)
        .await
        .unwrap()
}
#[tokio::test]
async fn all_five_cassettes_strict_miss_and_roundtrip() {
    let c = Case::new().await;
    let mut recorder = CassetteRunner::default();
    for (i, s, t) in [
        ("01", Stage::ContractReview, "责任上限"),
        ("03", Stage::LaborEmployment, "民主程序"),
        ("04", Stage::DisputeComplaint, "异议提出时间"),
        ("05", Stage::IpCopyright, "授权链"),
        ("06", Stage::LegalConsultation, "对外承诺"),
    ] {
        c.import(i).await;
        let old = c
            .store
            .prepare_opinion(
                Question {
                    matter: "合成演示".into(),
                    stage: s,
                    question: t.into(),
                },
                lw_runtime::historical_replay_pins(s),
                true,
                NOW,
            )
            .await
            .unwrap();
        let previous = replay(&old).await;
        assert!(previous.clause_edit_proposals.is_empty());
        previous.validate(s, old.sources()).unwrap();
        let p = c.prepare(s, t).await;
        let o = replay(&p).await;
        let ids = o.validate(s, p.sources()).unwrap();
        assert!(
            p.sources()
                .iter()
                .filter(|h| ids.contains(&h.chunk_id))
                .all(|h| h.version.source_filename.starts_with(i))
        );
        recorder.record(p.input(), o.clone()).unwrap();
        assert!(recorder.record(p.input(), o).is_err());
    }
    assert_eq!(
        serde_json::to_string_pretty(&recorder).unwrap(),
        include_str!("../../lw-runtime/cassettes/m1.json").trim()
    );
    let p = c.prepare(Stage::ContractReview, "责任上限在哪里").await;
    let (_tx, rx) = watch::channel(false);
    assert!(matches!(
        recorder.run(p.input(), &live(), rx).await,
        Err(Failure::Miss)
    ));
}
#[tokio::test]
async fn low_confidence_and_missing_information_cannot_launder_references() {
    let c = Case::new().await;
    let p = c.sample().await;
    let mut o = replay(&p).await;
    o.confidence_percent = 50;
    o.missing_information = vec!["缺少正式依据".into()];
    for cat in [
        Category::InternalPrecedent,
        Category::ContractTemplate,
        Category::Unknown,
    ] {
        let mut hits = p.sources().to_vec();
        for h in &mut hits {
            h.version.meta.category = cat;
            h.version.meta.role = Role::Reference
        }
        assert!(o.validate(Stage::ContractReview, &hits).is_err());
    }
    for pool in [AuthorityPool::PendingLead, AuthorityPool::HistoricalOnly] {
        let mut hits = p.sources().to_vec();
        for h in &mut hits {
            h.version.meta.pool = pool
        }
        assert!(o.validate(Stage::ContractReview, &hits).is_err());
    }
    let lease = c.store.begin_opinion(&p, [42; 32], NOW).await.unwrap();
    o.risks[0].source_refs.push("undeclared".into());
    assert!(matches!(
        c.store
            .finish_opinion(&p, &lease, &o, &c.vault, &At(NOW))
            .await,
        Err(Error::Ungrounded)
    ));
    let mut m = p.sources()[0].version.meta.clone();
    m.pool = AuthorityPool::HistoricalOnly;
    c.store.update_knowledge_metadata(&m, NOW).await.unwrap();
    assert!(matches!(
        c.store
            .finish_opinion(&p, &lease, &replay(&p).await, &c.vault, &At(NOW))
            .await,
        Err(Error::Ungrounded)
    ));
    assert!(
        c.store
            .find_impacted_opinions_by_knowledge_version(&m.version_id)
            .await
            .unwrap()
            .is_empty()
    );
}
#[tokio::test]
async fn archive_citation_and_invalidation_are_linked() {
    let c = Case::new().await;
    let p = c.sample().await;
    let o = replay(&p).await;
    let lease = c.store.begin_opinion(&p, [33; 32], NOW).await.unwrap();
    let d = c
        .store
        .finish_opinion(&p, &lease, &o, &c.vault, &At(NOW + 1))
        .await
        .unwrap();
    let archive = c
        .root
        .path()
        .join("vault/archive")
        .join(format!("{}.md", d.archive_hash));
    assert!(d.archived && d.replayed);
    assert_eq!(archive.metadata().unwrap().mode() & 0o777, 0o444);
    assert!(
        fs::read_to_string(archive)
            .unwrap()
            .contains("累计责任上限")
    );
    assert_eq!(fs::read_dir(c.zone()).unwrap().count(), 1);
    assert_eq!(fs::read_dir(c.zone().parent().unwrap()).unwrap().count(), 1);
    let mut m = p.sources()[0].version.meta.clone();
    assert_eq!(
        fs::read(c.zone().join(&p.sources()[0].version.source_filename)).unwrap(),
        include_bytes!(
            "../../../fixtures/synthetic_corpus_v1/公司制度/01-合作与采购合同审查规范.md"
        )
    );
    m.pool = AuthorityPool::HistoricalOnly;
    let affected = c
        .store
        .update_knowledge_metadata(&m, NOW + 2)
        .await
        .unwrap()
        .impacted;
    assert_eq!(
        affected,
        c.store
            .find_impacted_opinions_by_knowledge_version(&m.version_id)
            .await
            .unwrap()
    );
    assert_eq!(affected[0].artifact_id, d.artifact_id);
    assert_eq!(affected[0].package_id, d.package_id);
    let k = &d.citations[0].chunk_id;
    let ex = c
        .store
        .get_citation_excerpt(&d.artifact_id, k, NOW + 2)
        .await
        .unwrap();
    assert!(!ex.citation.current);
    assert_eq!(ex.citation.cited_pool, AuthorityPool::VerifiedCurrent);
    assert_eq!(
        hex::encode(sha256(ex.text.as_bytes())),
        ex.citation.text_sha256
    );
    let range = &ex.highlights[0];
    assert_eq!(
        &ex.text[range.byte_start as usize..range.byte_end as usize],
        "责任上限"
    );
    assert!(
        !c.store
            .get_opinion_detail(&d.artifact_id, NOW + 2)
            .await
            .unwrap()
            .citations[0]
            .current
    );
    assert!(
        c.store
            .verify_ledger()
            .await
            .unwrap()
            .first_invalid
            .is_none()
    );
}
#[tokio::test]
async fn sibling_repair_once_and_late_result_discarded() {
    let c = Case::new().await;
    let p = c.sample().await;
    let lease = c.store.begin_opinion(&p, [55; 32], NOW).await.unwrap();
    let o = replay(&p).await;
    fs::write(c.root.path().join("reply"), serde_json::to_vec(&o).unwrap()).unwrap();
    let runner = c.stub(
        r#"cat >/dev/null
echo "$PWD" >> "$root/dirs"
test "$(stat -f %Lp context.json)" = 444
test "$(stat -f %Lp schema.json)" = 444
if test -e "$root/seen"; then
 cmp context.json "$root/seen"
 cat "$root/reply"
else
 cp context.json "$root/seen"
 echo bad
fi"#,
        3000,
    );
    let (_tx, rx) = watch::channel(false);
    let value = runner.run(p.input(), &live(), rx.clone()).await.unwrap();
    assert_eq!(value, o);
    let paths = fs::read_to_string(c.root.path().join("dirs")).unwrap();
    let dirs = paths.lines().map(Path::new).collect::<Vec<_>>();
    assert_eq!(dirs.len(), 2);
    assert_ne!(dirs[0], dirs[1]);
    assert_eq!(dirs[0].parent(), dirs[1].parent());
    c.clean();
    assert!(matches!(
        c.store
            .finish_opinion(&p, &lease, &value, &c.vault, &At(NOW + 5000))
            .await,
        Err(Error::Conflict)
    ));
    assert!(
        c.store
            .find_impacted_opinions_by_knowledge_version(&p.sources()[0].version.meta.version_id)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        fs::read_dir(c.root.path().join("vault/archive"))
            .unwrap()
            .count(),
        0
    );
    let runner = c.stub(
        "cat >/dev/null; echo bad >> \"$root/count\"; echo bad",
        2000,
    );
    assert!(matches!(
        runner.run(p.input(), &live(), rx).await,
        Err(Failure::Invalid)
    ));
    assert_eq!(
        fs::read_to_string(c.root.path().join("count"))
            .unwrap()
            .lines()
            .count(),
        2
    );
    c.clean();
}
#[tokio::test]
async fn timeout_cancel_lost_lease_and_future_drop_leave_no_grandchild() {
    let c = Case::new().await;
    let p = c.sample().await;
    for mode in 0..4 {
        let runner = c.stub(
            r#"trap '' TERM
sleep 60 &
echo "$!" > "$root/pid"
wait"#,
            if mode == 0 { 2500 } else { 8000 },
        );
        let (tx, rx) = watch::channel(false);
        let pulse = live();
        let path = c.root.path().join("pid");
        let ready = async {
            while !fs::metadata(&path).is_ok_and(|m| m.len() > 0) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        match mode {
            0 => assert!(matches!(
                runner.run(p.input(), &pulse, rx).await,
                Err(Failure::Timeout)
            )),
            1 => {
                let send = async {
                    ready.await;
                    tx.send(true).unwrap()
                };
                let (_, r) = tokio::time::timeout(Duration::from_secs(10), async {
                    tokio::join!(send, runner.run(p.input(), &pulse, rx))
                })
                .await
                .unwrap();
                assert!(matches!(r, Err(Failure::Cancelled)))
            }
            2 => {
                struct UntilStarted(PathBuf);
                impl Heartbeat for UntilStarted {
                    async fn renew(&self) -> bool {
                        !fs::metadata(&self.0).is_ok_and(|m| m.len() > 0)
                    }
                }
                assert!(matches!(
                    runner.run(p.input(), &UntilStarted(path.clone()), rx).await,
                    Err(Failure::LeaseLost)
                ));
            }
            _ => tokio::select! {
              result=runner.run(p.input(),&pulse,rx)=>panic!("unexpected early result {result:?}"),
              ()=ready=>()
            },
        }
        let pid = fs::read_to_string(&path)
            .unwrap()
            .trim()
            .parse::<i32>()
            .unwrap();
        fs::remove_file(&path).unwrap();
        for _ in 0..60 {
            if unsafe { libc::kill(pid, 0) } != 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await
        }
        assert_eq!(
            unsafe { libc::kill(pid, 0) },
            -1,
            "surviving grandchild in mode {mode}"
        );
        c.clean();
    }
}
#[tokio::test]
async fn pipe_limit_and_schema_enforced() {
    let c = Case::new().await;
    let p = c.sample().await;
    let (_tx, rx) = watch::channel(false);
    let runner = c.stub("cat >/dev/null; head -c 70000 /dev/zero >&2", 2000);
    assert!(matches!(
        runner.run(p.input(), &live(), rx).await,
        Err(Failure::Limit)
    ));
    c.clean();
    for s in [
        Stage::ContractReview,
        Stage::LegalConsultation,
        Stage::LaborEmployment,
        Stage::DisputeComplaint,
        Stage::IpCopyright,
        Stage::LegalButler,
    ] {
        let schema: serde_json::Value = serde_json::from_slice(&lw_runtime::schema(s)).unwrap();
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(
            schema["definitions"]["Section"]["properties"]["field"]["enum"],
            serde_json::json!(s.fields())
        );
    }
}

#[tokio::test]
async fn negative_tapes_reject_actual_template_precedent_and_repealed_version() {
    let c = Case::new().await;
    let p = c.sample().await;
    let tapes: std::collections::BTreeMap<String, CassetteRunner> =
        serde_json::from_str(include_str!("../../lw-runtime/cassettes/rejected.json")).unwrap();
    assert_eq!(tapes.len(), 3);
    for (i, tape) in tapes {
        let file = fs::read_dir("../../fixtures/synthetic_corpus_v1")
            .unwrap()
            .flat_map(|d| fs::read_dir(d.unwrap().path()).unwrap())
            .flatten()
            .find(|f| f.file_name().to_string_lossy().starts_with(&i))
            .unwrap();
        let name = file.file_name();
        fs::copy(file.path(), c.zone().join(&name)).unwrap();
        let mut m = c
            .store
            .import_dropzone_file(&c.vault, name.to_str().unwrap(), NOW)
            .await
            .unwrap()
            .version
            .meta;
        if i == "08" {
            m.valid_from = Some("2024-01-01".into());
            m.valid_until = Some("2025-01-01".into());
            m.pool = AuthorityPool::HistoricalOnly;
            c.store.update_knowledge_metadata(&m, NOW).await.unwrap();
        }
        let (_tx, rx) = watch::channel(false);
        let o = tape.run(p.input(), &live(), rx).await.unwrap();
        assert_eq!(o.confidence_percent, 50);
        assert_eq!(
            o.formal_legal_basis[0].source_refs,
            [format!("{}.0", m.version_id)]
        );
        let lease = c
            .store
            .begin_opinion(&p, [i.parse::<u8>().unwrap(); 32], NOW)
            .await
            .unwrap();
        assert!(matches!(
            c.store
                .finish_opinion(&p, &lease, &o, &c.vault, &At(NOW))
                .await,
            Err(Error::Ungrounded)
        ));
        c.store.fail(&lease, NOW).await.unwrap();
    }
    assert_eq!(
        fs::read_dir(c.root.path().join("vault/archive"))
            .unwrap()
            .count(),
        0
    );
}
#[tokio::test]
async fn long_paragraph_keeps_chunk_hash_and_translates_relative_highlights() {
    let c = Case::new().await;
    let sample = c.sample().await;
    let mut o = replay(&sample).await;
    let line = format!("{}竞业限制须复核。", "长段落🍐".repeat(180));
    fs::write(c.zone().join("long.md"), format!("# 长条款\n{line}")).unwrap();
    let mut m = c
        .store
        .import_dropzone_file(&c.vault, "long.md", NOW)
        .await
        .unwrap()
        .version
        .meta;
    m.category = Category::CompanyPolicy;
    m.pool = AuthorityPool::VerifiedCurrent;
    m.role = Role::Formal;
    m.valid_from = Some("2024-01-01".into());
    m.verified_by = Some("合成".into());
    c.store.update_knowledge_metadata(&m, NOW).await.unwrap();
    let p = c.prepare(Stage::ContractReview, "竞业限制").await;
    o.clause_edit_proposals.clear();
    let h = &p.sources()[0];
    for g in [
        &mut o.facts,
        &mut o.analysis,
        &mut o.formal_legal_basis,
        &mut o.risks,
        &mut o.recommended_actions,
        &mut o.issues,
        &mut o.specialist[0].items,
    ] {
        for item in g {
            item.text = "合成测试".into();
            item.source_refs = vec![h.chunk_id.clone()]
        }
    }
    let lease = c.store.begin_opinion(&p, [67; 32], NOW).await.unwrap();
    let d = c
        .store
        .finish_opinion(&p, &lease, &o, &c.vault, &At(NOW))
        .await
        .unwrap();
    let e = c
        .store
        .get_citation_excerpt(&d.artifact_id, &h.chunk_id, NOW)
        .await
        .unwrap();
    assert_eq!(e.text, line);
    assert!(e.byte_start > e.paragraph_start);
    let pinned = &e.text
        [(e.byte_start - e.paragraph_start) as usize..(e.byte_end - e.paragraph_start) as usize];
    assert_eq!(
        hex::encode(sha256(pinned.as_bytes())),
        e.citation.text_sha256
    );
    let span = &e.highlights[0];
    assert_eq!(
        &e.text[span.byte_start as usize..span.byte_end as usize],
        "竞业限制"
    );
}

#[tokio::test]
async fn m2_multi_term_pages_and_cross_filename_impact() {
    let c = Case::new().await;
    let p = c.sample().await;
    let lease = c.store.begin_opinion(&p, [91; 32], NOW).await.unwrap();
    let detail = c
        .store
        .finish_opinion(&p, &lease, &replay(&p).await, &c.vault, &At(NOW))
        .await
        .unwrap();
    c.import("05").await;
    let combined = c
        .prepare(Stage::ContractReview, "责任上限与授权链如何核验")
        .await;
    for term in ["责任上限", "授权链"] {
        assert!(
            combined
                .sources()
                .iter()
                .any(|h| h.text_content.contains(term))
        );
    }
    let mut page = Page {
        cursor: None,
        limit: 1,
    };
    let a = c.store.list_knowledge_versions(&page, NOW).await.unwrap();
    page.cursor = a.next_cursor;
    assert!(page.cursor.is_some());
    let b = c.store.list_knowledge_versions(&page, NOW).await.unwrap();
    assert_ne!(a.items[0].meta.version_id, b.items[0].meta.version_id);
    assert!(b.next_cursor.is_none());
    fs::write(c.zone().join("规范-2026版.md"), "第8.2条 责任上限与授权链").unwrap();
    let mut m = c
        .store
        .import_dropzone_file(&c.vault, "规范-2026版.md", NOW)
        .await
        .unwrap()
        .version
        .meta;
    m.supersedes_version_id = Some(p.sources()[0].version.meta.version_id.clone());
    m.category = Category::CompanyPolicy;
    m.role = Role::Formal;
    m.pool = AuthorityPool::VerifiedCurrent;
    m.valid_from = Some("2026-01-01".into());
    m.verified_by = Some("法务".into());
    let changed = c.store.update_knowledge_metadata(&m, NOW).await.unwrap();
    assert_eq!(changed.impacted[0].artifact_id, detail.artifact_id);
    assert!(
        !c.store
            .get_opinion_detail(&detail.artifact_id, NOW)
            .await
            .unwrap()
            .citations[0]
            .current
    );
}
