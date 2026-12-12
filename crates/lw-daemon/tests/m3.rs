#![cfg(target_os = "macos")]
use lw_kernel::*;
use lw_storage::{Store, Vault};
use std::sync::Arc;

#[tokio::test]
async fn pdf_and_vision_real_fts_and_preview() {
    let temp = tempfile::tempdir().unwrap();
    let db = Store::open(&temp.path().join("store"), 1).await.unwrap();
    let v = Vault::open(&temp.path().join("vault")).unwrap();
    let backend = Arc::new(lw_macos::Native);
    for (kind, name) in [(0, "文字.pdf"), (1, "扫描.png"), (2, "空白.png")] {
        let file = temp.path().join("vault/workspace/dropzone").join(name);
        std::fs::write(&file, lw_macos::synthetic_document(kind)).unwrap();
        let version = db
            .ingest(&v, name, 2, Some(backend.clone()), None)
            .await
            .unwrap_or_else(|e| panic!("{name} {e:?}"))
            .version;
        if kind == 2 {
            assert!(version.low_confidence);
            continue;
        }
        let result = db
            .search_knowledge(
                &Search {
                    query: "责任上限".into(),
                    historical_as_of: None,
                    token_budget: 2000,
                },
                2,
            )
            .await
            .unwrap();
        let hit = &result.pending_leads[0];
        let id = format!("{}.0", version.meta.version_id);
        assert!(
            hit.sources.contains(&version.meta.version_id)
                || hit.chunk_id == id
                || hit.sources.contains(&id),
            "{:?}",
            hit.sources
        );
        let page = db
            .page_image(&v, &id, backend.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(page.page_index, 0);
        assert_eq!(
            page.extraction_kind,
            if kind == 0 { "pdf_text" } else { "vision_ocr" }
        );
        assert!(page.png.starts_with("iVBOR") && page.png.len() <= 1600000);
        assert!(!page.bboxes.is_empty());
        for b in page.bboxes {
            assert!(
                b.x >= 0.
                    && b.y >= 0.
                    && b.w > 0.
                    && b.h > 0.
                    && b.x + b.w <= 1.000001
                    && b.y + b.h <= 1.000001
            )
        }
    }
    assert!(
        db.verify_audit_ledger()
            .await
            .unwrap()
            .first_invalid
            .is_none()
    );
}
#[test]
fn local_receipt_bound_to_action_and_expiry() {
    struct Fixed;
    impl Clock for Fixed {
        fn unix_ms(&self) -> i64 {
            100
        }
    }
    let issue = || {
        FakeAuthProvider
            .authenticate("test", Store::challenge("a", false), &Fixed)
            .unwrap()
    };
    assert!(issue().check(Store::challenge("a", true), 100).is_err());
    assert!(issue().check(Store::challenge("b", false), 100).is_err());
    assert!(issue().check(Store::challenge("a", false), 60101).is_err());
    assert!(issue().check(Store::challenge("a", false), 99).is_err());
}

#[tokio::test]
async fn personal_scan_and_manual_pdf_stay_scoped_until_individual_consent() {
    let dir = tempfile::tempdir().unwrap();
    let db = Store::open(&dir.path().join("db"), 1).await.unwrap();
    let vault = Vault::open(&dir.path().join("vault")).unwrap();
    let rng = lw_macos::SystemRng;
    let cipher =
        lw_crypto::TokenCipher::new(lw_macos::InMemoryKeyProvider::new(&rng).unwrap(), rng);
    let b = db
        .grant(
            [1; 16],
            "test",
            "test",
            &Redacted::new(vec![1; 32].into()),
            &cipher,
            1,
        )
        .await
        .unwrap();
    db.discover(b, &lw_integrations::Fake::default().discover().unwrap(), 2)
        .await
        .unwrap();
    let scope = db
        .scopes(&Page::default())
        .await
        .unwrap()
        .items
        .remove(0)
        .id;
    db.set_scope(
        &Approval {
            id: scope.clone(),
            version: 1,
            state: ScopeState::Allowed,
            days: 7,
        },
        3,
    )
    .await
    .unwrap();
    let mut lease = db.claim_sync(&scope, [9; 16], 200).await.unwrap();
    let files = vec![
        RemoteFile {
            key: "A".into(),
            name: "扫描.png".into(),
            data: Some(lw_macos::synthetic_document(1)),
        },
        RemoteFile {
            key: "B".into(),
            name: "手动.pdf".into(),
            data: None,
        },
        RemoteFile {
            key: "C".into(),
            name: "损坏.pdf".into(),
            data: Some(vec![1, 2, 3]),
        },
    ];
    let item = Incoming {
        files,
        documents: vec![],
        ..lw_integrations::sample()
    };
    db.apply_page(
        &vault,
        &mut lease,
        Batch {
            items: vec![item],
            next: None,
        },
        201,
    )
    .await
    .unwrap();
    let source = SourceRef {
        scope: scope.clone(),
        message: "m1".into(),
        revision: 1,
    };
    let native = Arc::new(lw_macos::Native);
    db.index_personal_visuals(&vault, &scope, 202, native.clone())
        .await
        .unwrap();
    let l = db.source(&source, 203).await.unwrap().0;
    let files = l.message.materials;
    assert_eq!(l.status, "attention");
    assert!(files[0].available && !files[1].available && !files[2].available);
    assert!(
        db.authorize(
            &Authorization {
                source: source.clone(),
                material: files[1].clone(),
                allow: true
            },
            204
        )
        .await
        .is_err()
    );
    std::fs::write(
        dir.path().join("vault/workspace/dropzone/手动.pdf"),
        lw_macos::synthetic_document(0),
    )
    .unwrap();
    db.ingest(&vault, "手动.pdf", 205, Some(native), Some((&source, "B")))
        .await
        .unwrap();
    let files = db.source(&source, 206).await.unwrap().0.message.materials;
    assert!(files[1].available && files.iter().all(|f| !f.authorized));
    db.authorize(
        &Authorization {
            source: source.clone(),
            material: files[1].clone(),
            allow: true,
        },
        207,
    )
    .await
    .unwrap();
    let files = db.source(&source, 208).await.unwrap().0.message.materials;
    assert!(!files[0].authorized && files[1].authorized);
    assert!(
        db.list_knowledge_versions(&Page::default(), 209)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    let hits = db
        .search_knowledge(
            &Search {
                query: "责任上限".into(),
                historical_as_of: None,
                token_budget: 500,
            },
            210,
        )
        .await
        .unwrap();
    assert!(hits.pending_leads.is_empty() && hits.verified_current.is_empty());
    assert!(
        db.verify_audit_ledger()
            .await
            .unwrap()
            .first_invalid
            .is_none()
    );
}
