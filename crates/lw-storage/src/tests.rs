use super::*;
use lw_crypto::TokenCipher;
use lw_kernel::{
    BlobStore, JobKind, KeyProvider, PortError, Redacted, RngSource, SecretBytes, SecretKey, sha256,
};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    sync::atomic::{AtomicU8, Ordering},
};
use zeroize::Zeroizing;
struct Memory;
impl KeyProvider for Memory {
    fn kek(&self) -> std::result::Result<SecretKey, PortError> {
        Ok(Redacted::new(Zeroizing::new([42; 32])))
    }
}
#[derive(Default)]
struct Tape(AtomicU8);
impl RngSource for Tape {
    fn fill(&self, b: &mut [u8]) -> std::result::Result<(), PortError> {
        b.fill(self.0.fetch_add(1, Ordering::SeqCst));
        Ok(())
    }
}
fn token(n: u8) -> SecretBytes {
    Redacted::new(Zeroizing::new(vec![n; 48]))
}
async fn db() -> (tempfile::TempDir, Store) {
    let tmp = tempfile::tempdir().unwrap();
    let s = Store::open(&tmp.path().join("db"), 101).await.unwrap();
    (tmp, s)
}
#[tokio::test]
async fn migration_is_repeatable_readers_are_read_only_and_wal_is_live() {
    let (tmp, s) = db().await;
    s.health().await.unwrap();
    let tables: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'knowledge_chunks_fts%' AND name NOT LIKE 'matter_fts%' AND name NOT LIKE 'case_file_chunks%'",
    )
    .fetch_one(&s.readers)
    .await
    .unwrap();
    assert_eq!(tables, 55);
    assert!(
        sqlx::query("INSERT INTO jobs(id,kind,idempotency_key,available_at,attempt,state) VALUES('x','verify_ledger','x',0,0,'requested')")
            .execute(&s.readers)
            .await
            .is_err()
    );
    let mut w = s.writer.lock().await;
    let mut tx = w.begin().await.unwrap();
    for k in [JobKind::InspectVault, JobKind::VerifyLedger] {
        sqlx::query("INSERT INTO jobs(id,kind,idempotency_key,available_at,attempt,state) VALUES(?1,?1,?1,0,0,'requested')")
            .bind(k.key())
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    assert!(
        sqlx::query("INSERT INTO jobs(id,kind,idempotency_key,available_at,attempt,state) VALUES('x','unhandled','x',0,0,'requested')")
            .execute(&mut *tx)
            .await
            .is_err()
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM jobs")
            .fetch_one(&s.readers)
            .await
            .unwrap(),
        0
    );
    tx.commit().await.unwrap();
    drop(w);
    drop(s);
    let s = Store::open(&tmp.path().join("db"), 102).await.unwrap();
    assert_eq!(s.verify_ledger().await.unwrap().checked, i64::from(SCHEMA));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM jobs")
            .fetch_one(&s.readers)
            .await
            .unwrap(),
        2
    );
}
#[tokio::test]
async fn disconnect_fences_late_refresh_and_reconnect_preserves_identity() {
    let (_tmp, s) = db().await;
    let c = TokenCipher::new(Memory, Tape::default());
    let b = s
        .first_grant([1; 16], "t", "a", &token(3), &c, 1)
        .await
        .unwrap();
    assert!(
        s.first_grant([2; 16], "t", "a", &token(4), &c, 1)
            .await
            .is_err()
    );
    let sealed: Vec<u8> = sqlx::query_scalar("SELECT ciphertext FROM token_envelopes")
        .fetch_one(&s.readers)
        .await
        .unwrap();
    let revoked = s.disconnect(b, 2).await.unwrap();
    assert_eq!(revoked.revocation_fence, 1);
    assert!(c.open(revoked, &sealed).is_err());
    assert!(s.read_token(b, &c).await.is_err());
    for old in [b, revoked] {
        assert!(matches!(
            s.finish_refresh(old, &token(5), &c, 3).await,
            Err(Error::Conflict)
        ));
    }
    let fresh = s.reauthorize(revoked, &token(4), &c, 4).await.unwrap();
    assert_eq!(fresh.identity_id, b.identity_id);
    assert_eq!((fresh.auth_generation, fresh.revocation_fence), (2, 2));
    assert!(s.finish_refresh(b, &token(5), &c, 5).await.is_err());
    assert_eq!(
        s.read_token(fresh, &c).await.unwrap().expose(),
        token(4).expose()
    );
    let t = token(6);
    let (one, two) = tokio::join!(
        s.finish_refresh(fresh, &t, &c, 6),
        s.finish_refresh(fresh, &t, &c, 6)
    );
    assert_ne!(one.is_ok(), two.is_ok());
    assert_eq!(
        s.verify_ledger().await.unwrap(),
        Ledger {
            checked: i64::from(SCHEMA) + 4,
            first_invalid: None
        }
    );
}
#[tokio::test]
async fn audit_failure_rolls_back_token_changes() {
    let (_tmp, s) = db().await;
    let c = TokenCipher::new(Memory, Tape::default());
    let b = s
        .first_grant([1; 16], "t", "a", &token(3), &c, 1)
        .await
        .unwrap();
    sqlx::query(
        "CREATE TRIGGER broken BEFORE INSERT ON audit_events BEGIN SELECT RAISE(ABORT,'test'); END",
    )
    .execute(&mut *s.writer.lock().await)
    .await
    .unwrap();
    assert!(s.disconnect(b, 4).await.is_err());
    assert!(s.read_token(b, &c).await.is_ok());
}
#[tokio::test]
async fn only_current_unexpired_owner_can_commit_the_frozen_input() {
    let (_tmp, s) = db().await;
    sqlx::raw_sql(
        "INSERT INTO identities(identity_id,tenant_key,open_id,auth_generation,revocation_fence,state) VALUES(x'01010101010101010101010101010101','t','o',1,0,'active');
        INSERT INTO evidence_manifests VALUES(zeroblob(32),x'01010101010101010101010101010101',NULL,'{}',0);
        INSERT INTO agent_runs VALUES('run',NULL,zeroblob(32),0,'queued','key');",
    )
    .execute(&mut *s.writer.lock().await)
    .await
    .unwrap();
    let old = s.claim("run", [0; 32], [1; 16], 1, 10).await.unwrap();
    assert!(s.claim("run", [0; 32], [2; 16], 9, 20).await.is_err());
    assert!(
        sqlx::query("INSERT INTO agent_attempts VALUES('run',2,zeroblob(16),20,'running')")
            .execute(&mut *s.writer.lock().await)
            .await
            .is_err()
    );
    assert!(
        sqlx::query("UPDATE evidence_manifests SET frozen_json='[]'")
            .execute(&mut *s.writer.lock().await)
            .await
            .is_err()
    );
    assert!(s.complete(&old, [0; 32], 10).await.is_err());
    let new = s.claim("run", [0; 32], [2; 16], 10, 20).await.unwrap();
    assert!(s.complete(&old, [0; 32], 9).await.is_err());
    assert!(s.complete(&new, [3; 32], 11).await.is_err());
    s.complete(&new, [0; 32], 11).await.unwrap();
    assert!(s.complete(&new, [0; 32], 12).await.is_err());
    assert_eq!(
        s.verify_ledger().await.unwrap().checked,
        i64::from(SCHEMA) + 3
    );
}
#[tokio::test]
async fn trigger_and_hash_chain_detect_edit_gap_and_tail_loss() {
    for (corruption, first) in [
        ("UPDATE audit_events SET at_ms=99 WHERE seq=2", 2),
        ("DELETE FROM audit_events WHERE seq=2", 2),
        ("DELETE FROM audit_events WHERE seq=258", 258),
        (
            "UPDATE audit_events SET prev_hash=zeroblob(32) WHERE seq=258",
            258,
        ),
    ] {
        let (_tmp, s) = db().await;
        let mut w = s.writer.lock().await;
        let mut tx = w.begin().await.unwrap();
        for t in i64::from(SCHEMA)..=258 {
            ledger::append(&mut tx, t, "test", [1; 32]).await.unwrap()
        }
        tx.commit().await.unwrap();
        assert_eq!(s.verify_ledger().await.unwrap().checked, 259);
        assert!(sqlx::query(corruption).execute(&mut *w).await.is_err());
        sqlx::raw_sql("DROP TRIGGER audit_no_update; DROP TRIGGER audit_no_delete;")
            .execute(&mut *w)
            .await
            .unwrap();
        sqlx::query(corruption).execute(&mut *w).await.unwrap();
        assert_eq!(s.verify_ledger().await.unwrap().first_invalid, Some(first));
    }
}
#[tokio::test]
async fn independent_hard_dates_survive_soft_replacement_and_limit() {
    let (_tmp, s) = db().await;
    sqlx::raw_sql("INSERT INTO legal_matters(id,owner,state,version,confirmed_fields) VALUES('m','u','open',1,'{}'),('private','another','open',1,'{}');
        WITH RECURSIVE n(i) AS (VALUES (1) UNION ALL SELECT i+1 FROM n WHERE i<2001)
        INSERT INTO deadlines(id,matter_id,work_item_id,source_key,revision,due_at,kind,active) SELECT CAST(i AS TEXT),'m',NULL,CAST(i AS TEXT),1,3000-i,'hard',1 FROM n;
        INSERT INTO deadlines(id,matter_id,work_item_id,source_key,revision,due_at,kind,active) VALUES ('soft','m',NULL,'2001',1,1,'soft',1),('hidden','private',NULL,'x',1,0,'hard',1);
        UPDATE deadlines SET active=0 WHERE kind='soft';
        INSERT INTO deadlines(id,matter_id,work_item_id,source_key,revision,due_at,kind,active) VALUES ('soft2','m',NULL,'2001',2,2,'soft',1);").execute(&mut *s.writer.lock().await).await.unwrap();
    assert_eq!(
        s.next_hard_deadlines("u", 1).await.unwrap(),
        vec![("2001".into(), 999)]
    );
    assert_eq!(s.next_hard_deadlines("u", 3000).await.unwrap().len(), 2001);
}
#[test]
fn vault_cow_import_and_no_clobber() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("vault");
    let v = Vault::open(&root).unwrap();
    let src = root.join("workspace/dropzone/note");
    fs::write(&src, b"evidence").unwrap();
    let id = v.import_drop("note").unwrap();
    assert_eq!(id, sha256(b"evidence"));
    assert_eq!(v.put(b"evidence").unwrap(), id);
    v.archive(id).unwrap();
    v.archive(id).unwrap();
    let cas = root.join("cas").join(hex::encode(id));
    let archive = root.join("archive").join(hex::encode(id));
    for p in [&cas, &archive] {
        assert_eq!(p.metadata().unwrap().mode() & 0o777, 0o444)
    }
    assert_ne!(src.metadata().unwrap().ino(), cas.metadata().unwrap().ino());
    assert_ne!(
        archive.metadata().unwrap().ino(),
        cas.metadata().unwrap().ino()
    );
    fs::write(&src, b"user edit").unwrap();
    assert_eq!(v.get(id).unwrap().expose(), b"evidence");
    fs::set_permissions(&cas, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&cas, b"tampered").unwrap();
    fs::set_permissions(&cas, fs::Permissions::from_mode(0o444)).unwrap();
    assert!(v.put(b"evidence").is_err());
    assert!(v.get(id).is_err());
    assert!(v.archive(id).is_err());
    assert_eq!(fs::read(archive).unwrap(), b"evidence");
    assert_eq!(fs::read(src).unwrap(), b"user edit");
}
#[test]
fn vault_refuses_traversal_symlinks_and_replaced_zone() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("vault");
    let v = Vault::open(&root).unwrap();
    fs::write(root.join("workspace/secret"), b"user note").unwrap();
    symlink("../secret", root.join("workspace/dropzone/link")).unwrap();
    for name in ["../secret", "link", "/etc/passwd", "..", ""] {
        assert!(v.import_drop(name).is_err())
    }
    fs::remove_dir(root.join("cas")).unwrap();
    symlink("workspace", root.join("cas")).unwrap();
    assert!(v.put(b"x").is_err());
    assert!(Vault::open(&root).is_err());
}

#[tokio::test]
async fn approved_final_and_only_that_target_can_be_queued_once() {
    let (_tmp, s) = db().await;
    let mut w = s.writer.lock().await;
    sqlx::raw_sql("
        INSERT INTO identities(identity_id,tenant_key,open_id,auth_generation,revocation_fence,state) VALUES(x'01010101010101010101010101010101','t','o',1,0,'active');
        INSERT INTO evidence_manifests VALUES(zeroblob(32),x'01010101010101010101010101010101',NULL,'{}',0);
        INSERT INTO agent_runs VALUES('run',NULL,zeroblob(32),0,'succeeded','key');
        INSERT INTO blobs VALUES(zeroblob(32),1,1,0);
        INSERT INTO draft_artifacts(id,run_id,revision,body_hash) VALUES('a','run',1,zeroblob(32));
        INSERT INTO review_packages(id,artifact_id,manifest_hash,version,purpose,target_hash,target_json) VALUES('private','a',zeroblob(32),1,'internal',NULL,NULL),
            ('public','a',zeroblob(32),1,'external',lw_sha256(json_object('name','n','kind','p2p','tail','123','target_type','reply')),json_object('name','n','kind','p2p','tail','123','target_type','reply'));
        INSERT INTO review_records(id,package_id,purpose,actor,decided_at,decision,final_hash,diff_summary,approval_hash) VALUES('r1','private','internal','u',1,'as_is',zeroblob(32),NULL,zeroblob(32));
    ").execute(&mut *w).await.unwrap();
    assert!(sqlx::query("INSERT INTO review_records(id,package_id,purpose,actor,decided_at,decision,final_hash,diff_summary,approval_hash) VALUES('r2','public','external','u',1,'edited',zeroblob(32),'same',zeroblob(32))")
        .execute(&mut *w).await.is_err());
    sqlx::query("INSERT INTO review_records(id,package_id,purpose,actor,decided_at,decision,final_hash,diff_summary,approval_hash) VALUES('r2','public','external','u',1,'as_is',zeroblob(32),NULL,zeroblob(32))")
        .execute(&mut *w).await.unwrap();
    for (id, pkg, target, body) in [
        ("r1", "private", 0, 0),
        ("r2", "public", 1, 0),
        ("r2", "public", 0, 1),
    ] {
        assert!(sqlx::query("INSERT INTO communications(id,review_id,package_id,purpose,approval_hash,final_hash,target_hash,receipt,state) VALUES('c',?,?,'external',zeroblob(32),?,?,NULL,'queued')")
            .bind(id).bind(pkg).bind(vec![body as u8;32]).bind(vec![target as u8;32]).execute(&mut *w).await.is_err());
    }
    sqlx::raw_sql("INSERT INTO communications(id,review_id,package_id,purpose,approval_hash,final_hash,target_hash,receipt,state) VALUES('c','r2','public','external',zeroblob(32),zeroblob(32),lw_sha256(json_object('name','n','kind','p2p','tail','123','target_type','reply')),NULL,'queued');
        UPDATE communications SET state='sending'; UPDATE communications SET state='unknown';").execute(&mut *w).await.unwrap();
    for stmt in [
        "UPDATE communications SET state='queued'",
        "UPDATE communications SET state='sending'",
        "UPDATE review_records SET actor='new'",
        "DELETE FROM review_records",
        "UPDATE review_packages SET version=2",
    ] {
        assert!(sqlx::query(stmt).execute(&mut *w).await.is_err());
    }
    sqlx::raw_sql("UPDATE communications SET state='not_sent',reconciliation_note='未送出';")
        .execute(&mut *w)
        .await
        .unwrap();
}

#[test]
fn concurrent_cas_writers_converge_and_corrupt_archive_is_never_replaced() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("vault");
    let vault = Vault::open(&root).unwrap();
    let id = sha256(b"document");
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| assert_eq!(vault.put(b"document").unwrap(), id));
        }
    });
    assert_eq!(fs::read_dir(root.join("cas")).unwrap().count(), 1);
    let dest = root.join("archive").join(hex::encode(id));
    fs::write(&dest, b"preserve").unwrap();
    assert!(vault.archive(id).is_err());
    assert_eq!(fs::read(dest).unwrap(), b"preserve");
}
