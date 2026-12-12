//! The only entropy source inside a scenario is SplitMix64. Independent seeds
//! may run concurrently, but a scenario always has one ordered event queue.
mod m3;
mod m4;
mod m5;
use lw_crypto::TokenCipher;
use lw_integrations::{Fake, sample, sync};
use lw_kernel::*;
use lw_macos::{Calendar, InMemoryKeyProvider, RecordingNotifier};
use lw_runtime::{CassetteRunner, pins};
use lw_storage::{Error, Result, Store, Vault};
use std::{
    sync::{
        Arc,
        atomic::{AtomicI64, AtomicU64, Ordering::SeqCst},
    },
    time::Instant,
};
const H: i64 = 3600000;
#[derive(Clone)]
struct Virtual(Arc<AtomicI64>, Arc<AtomicU64>);
impl Virtual {
    fn next(&self) -> u64 {
        let k = 0x9e3779b97f4a7c15;
        let mut n = self.1.fetch_add(k, SeqCst).wrapping_add(k);
        n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
        n ^ (n >> 31)
    }
    fn token<const N: usize>(&self) -> [u8; N] {
        let mut t = [0; N];
        self.fill(&mut t).unwrap();
        t
    }
    fn advance(&self, by: i64) {
        self.0.fetch_add(by, SeqCst);
    }
}
impl RngSource for Virtual {
    fn fill(&self, out: &mut [u8]) -> std::result::Result<(), PortError> {
        for b in out.chunks_mut(8) {
            b.copy_from_slice(&self.next().to_le_bytes()[..b.len()])
        }
        Ok(())
    }
}
impl Clock for Virtual {
    fn unix_ms(&self) -> i64 {
        self.0.load(SeqCst)
    }
}
fn first() -> Page {
    Page {
        cursor: None,
        limit: 100,
    }
}
async fn scenario(seed: u64) -> Result<()> {
    m3::simulate(seed).await?;
    m5::pages(seed).await?;
    let c = Virtual(
        Arc::new(AtomicI64::new(1797000000000)),
        Arc::new(AtomicU64::new(seed)),
    );
    let now = || c.unix_ms();
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("data");
    let mut db = Store::open(&path, now()).await?;
    let vault = Vault::open(&dir.path().join("vault"))?;
    let cipher = TokenCipher::new(InMemoryKeyProvider::new(&c).unwrap(), c.clone());
    let token = Redacted::new(c.token::<32>().to_vec().into());
    let b = db
        .grant(c.token(), "tenant", "open", &token, &cipher, now())
        .await?;
    let account = hex::encode(b.identity_id);
    let fake = Arc::new(Fake::default());
    db.discover(b, &fake.discover().unwrap(), now()).await?;
    let s = db.scopes(&first()).await?.items.remove(0);
    let id = &s.id;
    assert_eq!(s.state, ScopeState::Unapproved);
    assert!(db.claim_sync(id, c.token(), now()).await.is_err());
    let approve = |state| Approval {
        id: id.clone(),
        version: 1,
        days: [7, 30, 90][c.next() as usize % 3],
        state,
    };
    let mut a = approve(ScopeState::Allowed);
    db.set_scope(&a, now()).await?;
    let mut states = [ScopeState::Paused, ScopeState::Excluded];
    if c.next().is_multiple_of(2) {
        states.reverse()
    }
    for state in states {
        let mut lease = db.claim_sync(id, c.token(), now()).await?;
        assert_eq!(
            lease.window.end - lease.window.start,
            a.days as i64 * 24 * H
        );
        let mut stale = sample();
        stale.id = "stale".into();
        a.version += 1;
        a.state = state;
        db.set_scope(&a, now()).await?;
        assert!(
            db.apply_page(
                &vault,
                &mut lease,
                Batch {
                    items: vec![stale],
                    next: None
                },
                now()
            )
            .await
            .is_err()
        );
        a.version += 1;
        a.state = ScopeState::Allowed;
        db.set_scope(&a, now()).await?;
    }
    fake.0
        .lock()
        .unwrap()
        .push_back(Err(TransportError::RateLimited));
    let lease = db.claim_sync(id, c.token(), now()).await?;
    assert!(sync(&db, &vault, lease, fake.clone(), &c).await.is_err());
    assert!(db.claim_sync(id, c.token(), now()).await.is_err());
    c.advance(60001);
    for t in ["one", "two", "one"] {
        fake.0.lock().unwrap().push_back(Ok(Batch {
            items: vec![],
            next: Some(t.into()),
        }))
    }
    let lease = db.claim_sync(id, c.token(), now()).await?;
    assert!(matches!(
        sync(&db, &vault, lease, fake.clone(), &c).await,
        Err(Error::Cursor)
    ));
    c.advance(6000);
    let lease = db.claim_sync(id, c.token(), now()).await?;
    assert_eq!(lease.window.cursor.as_deref(), Some("two"));
    for j in 0..10 {
        fake.0.lock().unwrap().push_back(Ok(Batch {
            items: vec![],
            next: Some(j.to_string()),
        }))
    }
    sync(&db, &vault, lease, fake.clone(), &c).await?;
    c.advance(6000);
    let mut lease = db.claim_sync(id, c.token(), now()).await?;
    assert_eq!(lease.window.cursor.as_deref(), Some("9"));
    let msg = |key: &str| Incoming {
        id: key.into(),
        files: vec![],
        documents: vec![],
        ..sample()
    };
    let mut events = vec![
        Incoming {
            recalled: true,
            ..msg("early")
        },
        msg("early"),
        Incoming {
            body: "RECALLED".into(),
            parent: Some("root".into()),
            ..msg("child")
        },
        Incoming {
            recalled: true,
            ..msg("root")
        },
        msg("cache"),
    ];
    // Shuffle the edit/delivery streams, preserving each stream's causal order.
    let mut streams = vec![
        vec![
            sample(),
            Incoming {
                documents: vec![Document {
                    id: "D".into(),
                    title: "合成云文档".into(),
                    body: "B".into(),
                    revision: 2,
                }],
                ..sample()
            },
            Incoming {
                documents: vec![Document {
                    id: "D".into(),
                    title: "合成云文档".into(),
                    body: "A".into(),
                    revision: 3,
                }],
                ..sample()
            },
        ],
        vec![
            Incoming {
                updated: 300,
                body: "latest".into(),
                ..msg("edit")
            },
            Incoming {
                updated: 200,
                body: "older".into(),
                ..msg("edit")
            },
        ],
        std::mem::take(&mut events),
    ];
    while !streams.is_empty() {
        let i = c.next() as usize % streams.len();
        events.push(streams[i].remove(0));
        if streams[i].is_empty() {
            streams.remove(i);
        }
    }
    let restart = c.next() as usize % events.len();
    for (i, m) in events.into_iter().enumerate() {
        c.advance((c.next() % 500) as i64);
        if i == restart {
            drop(db);
            db = Store::open(&path, now()).await?;
            db.recover(now()).await?;
            assert_eq!(db.verify_audit_ledger().await?.first_invalid, None);
            assert!(db.claim_sync(id, c.token(), now()).await.is_err());
            c.advance(121000);
            db.recover(now()).await?;
            lease = db.claim_sync(id, c.token(), now()).await?;
        }
        db.apply_page(
            &vault,
            &mut lease,
            Batch {
                items: vec![m],
                next: if i == 9 {
                    None
                } else {
                    Some(format!("event-{i}"))
                },
            },
            now(),
        )
        .await?;
    }
    let messages = db.messages(id, &first()).await?.items;
    assert_eq!(messages.len(), 3);
    assert!(messages.iter().any(|v| v.body == "latest"));
    let m = messages.iter().find(|v| v.source.message == "m1").unwrap();
    let name = "01-合作与采购合同审查规范.md";
    std::fs::write(
        dir.path().join("vault/workspace/dropzone").join(name),
        include_bytes!(
            "../../../fixtures/synthetic_corpus_v1/公司制度/01-合作与采购合同审查规范.md"
        ),
    )?;
    let mut meta = db
        .import_dropzone_file(&vault, name, now())
        .await?
        .version
        .meta;
    meta.category = Category::CompanyPolicy;
    meta.role = Role::Formal;
    meta.pool = AuthorityPool::VerifiedCurrent;
    meta.valid_from = Some("2024-01-01".into());
    meta.verified_by = Some("人工核验".into());
    db.update_knowledge_metadata(&meta, now()).await?;
    let stage = Stage::ContractReview;
    let q = Question {
        stage,
        matter: "合成演示".into(),
        question: "责任上限".into(),
    };
    db.link_matter(&m.source, &q.matter, now()).await?;
    let mut sel = Selection {
        supersedes_package_id: None,
        ranges: None,
        case_files: None,
        replace_ticket: None,
        matter_id: None,
        question: q.clone(),
        messages: vec![m.source.clone()],
        references: vec![],
    };
    sel.question.matter = "其他事项".into();
    assert!(
        db.preview_codex_manifest(sel.clone(), pins(stage), false, now())
            .await
            .is_err()
    );
    sel.question = q.clone();
    let (p, preview) = db
        .preview_codex_manifest(sel.clone(), pins(stage), false, now())
        .await?;
    assert_eq!(
        (
            preview.message_count,
            preview.files.len(),
            preview.excluded.len()
        ),
        (1, 0, 2)
    );
    assert!(
        !std::str::from_utf8(p.input().context.expose())
            .unwrap()
            .contains("attachment-test-only")
    );
    let mut auth = Authorization {
        source: m.source.clone(),
        material: m.materials[0].clone(),
        allow: true,
    };
    auth.source.revision += 1;
    assert!(db.authorize(&auth, now()).await.is_err());
    auth.source = m.source.clone();
    db.authorize(&auth, now()).await?;
    assert!(db.validate_prepared(&p, now()).await.is_err());
    let (approved, preview) = db
        .preview_codex_manifest(sel, pins(stage), false, now())
        .await?;
    assert_eq!(preview.files, vec!["合成附件.txt"]);
    db.sim_restrict(&meta.version_id, true).await?;
    assert!(db.validate_prepared(&approved, now()).await.is_err());
    db.sim_restrict(&meta.version_id, false).await?;
    let plain = db.prepare_opinion(q, pins(stage), true, now()).await?;
    let input = plain.input();
    let output = CassetteRunner::bundled()
        .unwrap()
        .execute(&input.manifest, &input.context)
        .unwrap();
    let value = serde_json::from_slice(output.expose())?;
    let nonce = c.token();
    let old = db.begin_opinion(&plain, nonce, now()).await?;
    let run = hex::encode(&nonce[..16]);
    let digest = input.manifest.digest();
    assert!(
        db.claim(&run, digest, c.token(), now(), now() + 5000)
            .await
            .is_err()
    );
    c.advance(5001 + (c.next() % 1000) as i64);
    let fresh = db
        .claim(&run, digest, c.token(), now(), now() + 5000)
        .await?;
    assert!(
        db.finish_opinion(&plain, &old, &value, &vault, &c)
            .await
            .is_err()
    );
    db.heartbeat(&fresh, now()).await?;
    let claim = c.token();
    db.claim_refresh(b, claim, now()).await?;
    assert!(db.claim_refresh(b, c.token(), now()).await.is_err());
    let lease = db.claim_sync(id, c.token(), now()).await?;
    let revoked = db.disconnect(b, now()).await?;
    assert!(db.check_sync(&lease, now()).await.is_err());
    assert!(db.validate_prepared(&approved, now()).await.is_err());
    assert!(db.messages(id, &first()).await.is_err());
    assert!(db.active(&account).await.is_err());
    assert!(db.read_token(revoked, &cipher).await.is_err());
    c.advance((c.next() % 2000) as i64);
    assert!(db.rotate(b, &token, &cipher, now(), claim).await.is_err());
    let next = db
        .grant(c.token(), "tenant", "open", &token, &cipher, now())
        .await?;
    assert_eq!(next.identity_id, b.identity_id);
    assert!(
        next.auth_generation > b.auth_generation
            && next.revocation_fence > revoked.revocation_fence
    );
    assert!(db.rotate(b, &token, &cipher, now(), claim).await.is_err());
    assert_eq!(db.accounts().await?.len(), 1);
    db.disconnect(next, now()).await?;
    assert!(db.cleanup_disconnected(&account, now()).await? > 0);
    assert_eq!(
        vault.get(sha256(b"attachment-test-only")).unwrap().expose(),
        b"attachment-test-only"
    );
    let hours = if seed.is_multiple_of(2) { 6 } else { 36 };
    let due = now() + if hours == 6 { 4 * H } else { 25 * H };
    tokio::try_join!(
        db.sim_batch(0, 501, due),
        db.sim_batch(501, 500, due),
        db.sim_batch(1001, 500, due),
        db.sim_batch(1501, 500, due)
    )?;
    for i in 1..=2 {
        db.extend(
            &Ack {
                id: if i == 1 {
                    "soft".into()
                } else {
                    "soft-1".into()
                },
                revision: i,
            },
            &format!("soft-{i}"),
            due - 20000 + i as i64 * 1000,
            now(),
        )
        .await?;
    }
    let cal = Calendar::default();
    let notices = RecordingNotifier::default();
    db.enqueue(JobKind::VerifyLedger, "safe", "", now()).await?;
    let job = db
        .claim_job("fast_io", None, c.token(), now())
        .await?
        .unwrap();
    db.will_sleep(now()).await?;
    db.enqueue(JobKind::ScanDeadlines, "scan", "", now())
        .await?;
    assert!(
        db.claim_job("fast_io", None, c.token(), now())
            .await?
            .is_none()
    );
    c.advance(hours * H);
    if c.next().is_multiple_of(2) {
        drop(db);
        db = Store::open(&path, now()).await?
    }
    db.did_wake(&cal, &notices, now()).await?;
    db.recover(now()).await?;
    db.finish_job(&job, None, now()).await?;
    assert!(db.heartbeat(&fresh, now()).await.is_err());
    db.did_wake(&cal, &notices, now()).await?;
    db.scan_deadlines(&cal, &notices, now()).await?;
    assert_eq!(
        *notices.0.lock().unwrap(),
        vec![Notice {
            id: "d0".into(),
            tier: "overdue_wake".into(),
            revision: 1,
            scheduled: due,
            missed: true
        }]
    );
    let mut p = first();
    let mut visible = vec![];
    loop {
        let page = db.deadlines(&p, &cal, now()).await?;
        if visible.is_empty() {
            assert!(page.items[0].overdue && page.items[0].missed)
        }
        visible.extend(page.items.into_iter().map(|d| d.id));
        p.cursor = page.next_cursor;
        if p.cursor.is_none() {
            break;
        }
    }
    assert_eq!(visible.len(), 2001);
    assert_eq!(visible, db.sim_check(due).await?);
    db.ack(
        &Ack {
            id: "d0".into(),
            revision: 1,
        },
        now(),
    )
    .await?;
    assert!(db.deadlines(&first(), &cal, now()).await?.items[0].overdue);
    assert_eq!(db.verify_audit_ledger().await?.first_invalid, None);
    Ok(())
}
async fn run(start: u64, n: u64) {
    use futures_util::FutureExt;
    use futures_util::{StreamExt, stream};
    use std::panic::AssertUnwindSafe;
    let t = Instant::now();
    stream::iter(0..n)
        .for_each_concurrent(4, |i| async move {
            let seed = start.wrapping_add(i);
            match AssertUnwindSafe(scenario(seed)).catch_unwind().await {
                Ok(Ok(())) => (),
                other => panic!("reproduce: lw sim --seed {seed} {other:?}"),
            }
        })
        .await;
    println!(
        "seeds={n} first={start} passed={n} invariants={} deadlines={} elapsed_ms={}",
        21 * n,
        2001 * n,
        t.elapsed().as_millis()
    );
}
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let usage = || -> ! {
        eprintln!("lw sim --seed <u64> | --seeds <1..10000>");
        std::process::exit(2)
    };
    if args.len() != 2 {
        usage()
    }
    let value = args[1].parse().unwrap_or_else(|_| usage());
    match args[0].as_str() {
        "--seed" => run(value, 1).await,
        "--seeds" if (1..=10000).contains(&value) => run(0, value).await,
        _ => usage(),
    }
}
#[tokio::test]
async fn thirty_deterministic_histories() {
    run(0, 30).await
}
