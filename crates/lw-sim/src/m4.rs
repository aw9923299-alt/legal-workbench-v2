use super::*;
use lw_crypto::{InMemoryEd25519Signer, KdfProfile::TestOnly};
use std::{fs, os::unix::fs::MetadataExt, path::Path};

pub async fn simulate(db: &Store, v: &Vault, root: &Path, c: &Virtual, seed: u64) -> Result<()> {
    let now = c.unix_ms();
    let (original, edits) = lw_parser::redline::sample();
    let dropzone = root.join("vault/workspace/dropzone/合成合同.docx");
    fs::write(&dropzone, &original)?;
    let version = db
        .import_dropzone_file(v, "合成合同.docx", now)
        .await?
        .version;
    let cas = root.join("vault/cas").join(&version.blob_hash);
    let out = db
        .export_docx_redline(
            v,
            RedlinePlan {
                matter_id: None,
                confirmed: None,
                version_id: version.meta.version_id,
                edits,
            },
            now,
        )
        .await?;
    assert_eq!((out.applied, out.skipped_edits.len()), (4, 1));
    let archive = root.join("vault/archive");
    let doc = archive.join(&out.docx);
    let table = archive.join(&out.markdown);
    for p in [&doc, &table] {
        let m = p.metadata()?;
        assert_eq!(m.mode() & 0o777, 0o444);
        assert!(m.nlink() >= 2);
    }
    assert!(fs::read_to_string(&table)?.contains("w:sdt"));
    assert_eq!(fs::read(&cas)?, original);
    assert_eq!(fs::read(dropzone)?, original);
    assert_ne!(cas.metadata()?.ino(), doc.metadata()?.ino());
    let a = lw_parser::parse("source.docx", &original)?;
    let b = lw_parser::parse(&out.docx, &fs::read(&doc)?)?;
    assert_eq!(a.baseline_text, b.baseline_text);
    assert!(
        b.insertions.contains(&a.insertions[0])
            && b.deletions.contains(&a.deletions[0])
            && b.comments.contains(&a.comments[0])
    );
    assert!(b.active_text.contains("已付款项") && b.active_text.contains("保密控件"));

    db.sim_m4_deadline(now).await?;
    let key = || RecoveryPass("offline-only-synthetic".into());
    let record = db
        .backup_create(v, Path::new(""), key(), now, TestOnly, Arc::new(c.clone()))
        .await?;
    let path = root.join("backups").join(&record.filename);
    let mut bytes = fs::read(&path)?;
    let idx = (seed.wrapping_mul(8191) as usize) % bytes.len();
    bytes[idx] ^= 1;
    let damaged = root.join("tampered.lwbak");
    fs::write(&damaged, bytes)?;
    assert!(matches!(
        db.backup_verify(v, &damaged, key(), now, TestOnly).await,
        Err(Error::BadBackup)
    ));
    assert!(matches!(
        db.backup_verify(
            v,
            &path,
            RecoveryPass("wrong-recovery-key".into()),
            now,
            TestOnly
        )
        .await,
        Err(Error::BadBackup)
    ));
    let drill = db.backup_verify(v, &path, key(), now, TestOnly).await?;
    assert_eq!(drill.objects, record.objects);
    assert!(!drill.restored);
    assert!(fs::read_dir(root)?.all(|e| {
        !e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".lw-drill-")
    }));
    let target = root.join("new-machine");
    fs::create_dir(&target)?;
    let guard = target.join("keep");
    fs::write(&guard, "safe")?;
    assert!(matches!(
        db.backup_restore(v, &path, key(), &target, now, TestOnly)
            .await,
        Err(Error::NonEmpty)
    ));
    assert_eq!(fs::read_to_string(&guard)?, "safe");
    fs::remove_file(&guard)?;
    let restored = db
        .backup_restore(v, &path, key(), &target, now, TestOnly)
        .await?;
    assert_eq!(restored.revoked, 1);
    let other = Store::open(&target.join("engine.sqlite"), now).await?;
    db.sim_compare(&other, record.head_seq.parse().unwrap())
        .await?;
    assert_eq!(other.verify_ledger().await?.first_invalid, None);
    assert!(
        target
            .join("vault/workspace/dropzone")
            .read_dir()?
            .next()
            .is_none()
    );
    for zone in ["vault/cas", "vault/archive"] {
        for entry in fs::read_dir(root.join(zone))? {
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            let p = target.join(zone).join(entry.file_name());
            assert_eq!(p.metadata()?.mode() & 0o777, 0o444);
            assert_eq!(fs::read(entry.path())?, fs::read(p)?);
        }
    }
    let proof = Store::open(&root.join("proof.db"), now).await?;
    let ext = root.join("external");
    let old = root.join("old.sqlite");
    let signer = InMemoryEd25519Signer::new(c).unwrap();
    proof.create_ledger_checkpoint(&ext, &signer, now).await?;
    proof.sim_snapshot(&old).await?;
    proof.sim_append(5).await?;
    proof
        .create_ledger_checkpoint(&ext, &signer, now + 1)
        .await?;
    assert_eq!(
        proof
            .verify_ledger_against_checkpoints(&ext)
            .await?
            .verified,
        2
    );
    for entry in fs::read_dir(&ext)? {
        let json = fs::read_to_string(entry?.path())?;
        assert!(!json.contains("private.fixture") && !json.contains("合成") && !json.contains('/'));
        let _: Checkpoint = serde_json::from_str(&json)?;
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&json)?
                .as_object()
                .unwrap()
                .len(),
            9
        );
    }
    let old = Store::open(&old, now).await?;
    assert!(matches!(
        old.verify_ledger_against_checkpoints(&ext).await,
        Err(Error::RollbackDetected)
    ));
    proof.sim_rehash().await?;
    assert_eq!(proof.verify_ledger().await?.first_invalid, None);
    assert!(matches!(
        proof.verify_ledger_against_checkpoints(&ext).await,
        Err(Error::LedgerDiverged)
    ));
    Ok(())
}
