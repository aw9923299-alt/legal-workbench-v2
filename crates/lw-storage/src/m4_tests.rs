use super::*;
use lw_crypto::{InMemoryEd25519Signer, KdfProfile::TestOnly};
use lw_kernel::{Checkpoint, RecoveryPass, RedlinePlan};
use std::{fs, os::unix::fs::PermissionsExt};
struct Random;
impl lw_kernel::RngSource for Random {
    fn fill(&self, out: &mut [u8]) -> std::result::Result<(), lw_kernel::PortError> {
        getrandom::fill(out).map_err(|_| lw_kernel::PortError::Unavailable)
    }
}
fn pass() -> RecoveryPass {
    RecoveryPass("synthetic-restore-2026".into())
}

#[tokio::test]
async fn pending_proofs_survive_offline_volume_crash_and_tampering() -> Result<()> {
    let d = tempfile::tempdir()?;
    let path = d.path().join("engine.sqlite");
    let db = Store::open(&path, 0).await?;
    let signer = InMemoryEd25519Signer::from_seed(&[5; 32]);
    let ext = d.path().join("proofs");
    let offline = d.path().join("unmounted");
    let first = db.create_ledger_checkpoint(&ext, &signer, 1).await?;
    assert_eq!(first.latest_seq, SCHEMA.to_string());
    let pin = sqlx::query("UPDATE engine_identity SET db_id=randomblob(32)")
        .execute(&mut *db.writer.lock().await)
        .await;
    assert!(pin.is_err());
    fs::rename(&ext, &offline)?;
    for (i, action) in [
        "review.as_is",
        "review.edited",
        "delivery.accepted",
        "backup.created",
    ]
    .iter()
    .enumerate()
    {
        ledger::append(&mut *db.writer.lock().await, 5 + i as i64, action, [1; 32]).await?;
    }
    assert!(db.retry_checkpoints(&signer).await.is_err());
    assert_eq!(db.verify_ledger().await?.checked, i64::from(SCHEMA) + 4);
    drop(db);
    fs::rename(offline, &ext)?;
    let db = Store::open(&path, 2).await?;
    assert_eq!(db.verify_ledger_against_checkpoints(&ext).await?.pending, 4);
    assert!(
        db.retry_checkpoints(&InMemoryEd25519Signer::from_seed(&[2; 32]))
            .await
            .is_err()
    );
    db.retry_checkpoints(&signer).await?;
    let last = ext.join(format!("{:020}.json", SCHEMA + 4));
    assert_eq!(last.metadata()?.mode() & 0o777, 0o444);
    let b = fs::read(&last)?;
    sqlx::query("UPDATE ledger_checkpoints SET published=0,checkpoint_hash=NULL,signed_json=NULL WHERE seq=?").bind(SCHEMA+4).execute(&mut *db.writer.lock().await).await?;
    db.retry_checkpoints(&signer).await?;
    assert_eq!(fs::read(&last)?, b);
    let verified = db.verify_ledger_against_checkpoints(&ext).await?;
    assert_eq!((verified.pending, verified.verified), (0, 5));
    let mut value: serde_json::Value = serde_json::from_slice(&b)?;
    value["filename"] = "private".into();
    assert!(serde_json::from_value::<Checkpoint>(value).is_err());
    let mut forged: Checkpoint = serde_json::from_slice(&b)?;
    forged.at_ms += 1;
    fs::remove_file(&last)?;
    assert!(matches!(
        db.verify_ledger_against_checkpoints(&ext).await,
        Err(Error::CheckpointInvalid)
    ));
    fs::write(&last, serde_json::to_vec(&forged)?)?;
    assert!(matches!(
        db.verify_ledger_against_checkpoints(&ext).await,
        Err(Error::CheckpointInvalid)
    ));
    Ok(())
}

#[tokio::test]
async fn verified_pair_replays_and_corrupt_cas_aborts_backup() -> Result<()> {
    let d = tempfile::tempdir()?;
    let db = Store::open(&d.path().join("engine.sqlite"), 0).await?;
    let v = Vault::open(&d.path().join("vault"))?;
    let (original, edits) = lw_parser::redline::sample();
    let src = v.root.join("workspace/dropzone/c.docx");
    fs::write(&src, &original)?;
    let version = db.import_dropzone_file(&v, "c.docx", 2).await?.version;
    let result = db
        .export_docx_redline(
            &v,
            RedlinePlan {
                matter_id: None,
                confirmed: None,
                version_id: version.meta.version_id,
                edits,
            },
            3,
        )
        .await?;
    let file = v.root.join("archive").join(result.docx);
    let md = v.root.join("archive").join(result.markdown);
    let bytes = fs::read(&file)?;
    fs::remove_file(&file)?;
    fs::remove_file(&md)?;
    db.recover_redlines(&v).await?;
    assert_eq!(fs::read(file)?, bytes);
    assert_eq!(fs::read_to_string(&md)?, result.preview);
    assert_eq!(fs::read(src)?, original);
    let cas = v.root.join("cas").join(version.blob_hash);
    fs::remove_file(&cas)?;
    fs::write(&cas, b"corrupt")?;
    fs::set_permissions(&cas, fs::Permissions::from_mode(0o444))?;
    assert!(
        db.backup_create(
            &v,
            Path::new(""),
            pass(),
            4,
            TestOnly,
            std::sync::Arc::new(Random)
        )
        .await
        .is_err()
    );
    assert!(db.list_backup_records().await?.is_empty());
    assert!(d.path().join("backups").read_dir()?.next().is_none());
    Ok(())
}

#[tokio::test]
async fn retention_only_removes_tracked_managed_snapshots() -> Result<()> {
    let d = tempfile::tempdir()?;
    let db = Store::open(&d.path().join("engine.sqlite"), 0).await?;
    let v = Vault::open(&d.path().join("vault"))?;
    let managed = d.path().join("backups");
    let outside = d.path().join("copies");
    vault::ensure_dir(&outside)?;
    let user = db
        .backup_create(
            &v,
            &outside,
            pass(),
            1,
            TestOnly,
            std::sync::Arc::new(Random),
        )
        .await?;
    let saved = outside.join(&user.filename);
    let moved = outside.join("moved.lwbak");
    let mut names = vec![];
    for n in 0..9 {
        let r = db
            .backup_create(
                &v,
                Path::new(""),
                pass(),
                n + 2,
                TestOnly,
                std::sync::Arc::new(Random),
            )
            .await?;
        if n == 0 {
            fs::rename(managed.join(&r.filename), &moved)?;
            fs::write(managed.join("untracked.lwbak"), b"not-owned")?;
        }
        names.push(r.filename);
    }
    assert_eq!(db.list_backup_records().await?.len(), 8);
    assert!(!managed.join(&names[1]).exists());
    assert!(names[2..].iter().all(|n| managed.join(n).is_file()));
    assert_eq!(fs::read(managed.join("untracked.lwbak"))?, b"not-owned");
    for p in [saved, moved] {
        assert_eq!(
            db.backup_verify(&v, &p, pass(), 99, TestOnly)
                .await?
                .objects,
            1
        );
    }
    assert!(db.verify_ledger().await?.first_invalid.is_none());
    Ok(())
}
