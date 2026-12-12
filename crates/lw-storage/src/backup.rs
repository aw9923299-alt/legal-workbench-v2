//! LWBK v1 payload: manifest name, big-endian length, canonical JSON, then
//! the exact bytes of each listed file. No paths from a general archive format.
use super::{Error, Result, Store, Vault, checkpoint::owned_directory, ledger, vault, zh};
use lw_crypto::{KdfProfile, Opener, Sealer};
use lw_kernel::{BackupRecord, DrillReport, Hash, RecoveryPass, sha256};
use serde::{Deserialize, Serialize};
use sqlx::{Connection, Row, SqliteConnection, sqlite::SqliteConnectOptions};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Instant,
};
use tempfile::TempDir;
const DB: &str = "engine.sqlite";
const MANIFEST: &[u8] = b"backup_manifest.json\0";
const MAX_MANIFEST: usize = 64 * 1024 * 1024;
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Entry {
    path: String,
    size: u64,
    sha256: String,
}
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Manifest {
    backup_version: u32,
    db_id: String,
    schema_version: u32,
    created_at_ms: i64,
    audit_head_seq: i64,
    audit_head_hash: String,
    files: Vec<Entry>,
    digest: String,
}
fn require(ok: bool) -> Result<()> {
    if ok { Ok(()) } else { Err(Error::BadBackup) }
}
fn hex64(h: &str) -> bool {
    h.len() == 64
        && h.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn valid(e: &Entry) -> bool {
    if !hex64(&e.sha256) {
        return false;
    }
    if e.path == DB {
        return true;
    }
    if let Some(h) = e.path.strip_prefix("vault/cas/") {
        return h == e.sha256;
    }
    if let Some(n) = e.path.strip_prefix("vault/archive/") {
        return n
            .strip_suffix(".md")
            .or_else(|| n.strip_suffix(".docx"))
            .unwrap_or(n)
            == e.sha256;
    }
    false
}
async fn connection(path: &Path, ro: bool) -> Result<SqliteConnection> {
    let mut c = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .read_only(ro)
            .immutable(ro)
            .foreign_keys(true),
    )
    .await?;
    zh::register(&mut c).await?;
    Ok(c)
}
async fn inspect(c: &mut SqliteConnection) -> Result<(String, i64, String)> {
    require(
        (5..=i64::from(super::SCHEMA)).contains(
            &sqlx::query_scalar::<_, i64>("PRAGMA user_version")
                .fetch_one(&mut *c)
                .await?,
        ),
    )?;
    require(
        sqlx::query_scalar::<_, String>("PRAGMA integrity_check")
            .fetch_all(&mut *c)
            .await?
            == ["ok"],
    )?;
    require(
        sqlx::query("PRAGMA foreign_key_check")
            .fetch_optional(&mut *c)
            .await?
            .is_none(),
    )?;
    let l = ledger::verify(c).await?;
    require(l.first_invalid.is_none())?;
    let (id,h):(Vec<u8>,Vec<u8>)=sqlx::query_as("SELECT db_id,event_hash FROM engine_identity CROSS JOIN audit_events ORDER BY seq DESC LIMIT 1").fetch_one(c).await?;
    Ok((hex::encode(id), l.checked, hex::encode(h)))
}
async fn inventory(db: &Path, v: &Vault, now: i64) -> Result<Manifest> {
    v.inspect()?;
    let mut c = connection(db, true).await?;
    let (db_id, audit_head_seq, audit_head_hash) = inspect(&mut c).await?;
    let mut files = BTreeMap::new();
    let mut add = |path: String, size: u64, sha256: String| {
        files.insert(path.clone(), Entry { path, size, sha256 });
    };
    add(
        DB.into(),
        db.metadata()?.len(),
        hex::encode(vault::hash_file(db)?),
    );
    for (h, size) in sqlx::query_as::<_, (Vec<u8>, i64)>("SELECT sha256,byte_size FROM blobs")
        .fetch_all(&mut c)
        .await?
    {
        let s = hex::encode(&h);
        let path = v.root.join("cas").join(&s);
        vault::verify(&path, h.try_into().map_err(|_| Error::Invalid)?)?;
        require(path.metadata()?.len() == size as u64)?;
        add(format!("vault/cas/{s}"), size as u64, s);
    }
    // Include the original CAS object of every delivery projection as well.
    for entry in fs::read_dir(v.root.join("archive"))? {
        let item = entry?;
        let name = item.file_name().into_string().map_err(|_| Error::Invalid)?;
        if name.starts_with('.') {
            continue;
        }
        let h = name
            .strip_suffix(".md")
            .or_else(|| name.strip_suffix(".docx"))
            .unwrap_or(&name);
        require(hex64(h))?;
        let hash: Hash = hex::decode(h)
            .map_err(|_| Error::Invalid)?
            .try_into()
            .map_err(|_| Error::Invalid)?;
        vault::verify(&item.path(), hash)?;
        vault::verify(&v.root.join("cas").join(h), hash)?;
        let size = item.metadata()?.len();
        add(format!("vault/cas/{h}"), size, h.into());
        add(format!("vault/archive/{name}"), size, h.into());
    }
    for n in sqlx::query_scalar::<_,String>("SELECT lower(hex(doc_hash))||'.docx' FROM redline_exports UNION SELECT lower(hex(table_hash))||'.md' FROM redline_exports UNION SELECT lower(hex(d.body_hash))||'.md' FROM local_opinions o JOIN draft_artifacts d ON d.id=o.artifact_id WHERE o.archived=1").fetch_all(&mut c).await?{
 require(files.contains_key(&format!("vault/archive/{n}")))?;
 }
    super::dispatch::verify_delivery_archives(&mut c, v).await?;
    let schema_version = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut c)
        .await?;
    c.close().await?;
    let mut m = Manifest {
        backup_version: 1,
        db_id,
        schema_version,
        created_at_ms: now,
        audit_head_seq,
        audit_head_hash,
        files: files.into_values().collect(),
        digest: String::new(),
    };
    m.digest = hex::encode(sha256(&serde_json::to_vec(&m)?));
    Ok(m)
}
fn pack(
    dir: &Path,
    stage: &Path,
    v: &Vault,
    m: &Manifest,
    pass: &RecoveryPass,
    profile: KdfProfile,
    rng: &dyn lw_kernel::RngSource,
) -> Result<(tempfile::NamedTempFile, Hash)> {
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    let mut stream = io::BufWriter::with_capacity(
        256 * 1024,
        Sealer::start(&mut tmp, pass.0.as_bytes(), rng, profile)?,
    );
    let json = serde_json::to_vec(m)?;
    require(json.len() <= MAX_MANIFEST)?;
    stream.write_all(MANIFEST)?;
    stream.write_all(&(json.len() as u32).to_be_bytes())?;
    stream.write_all(&json)?;
    let mut buf = zeroize::Zeroizing::new(vec![0; 256 * 1024]);
    for e in &m.files {
        use sha2::{Digest, Sha256};
        let p = if e.path == DB {
            stage.join(DB)
        } else {
            v.root
                .join(e.path.strip_prefix("vault/").ok_or(Error::Invalid)?)
        };
        let mut input = vault::regular(&p)?.take(e.size + 1);
        let mut h = Sha256::new();
        let mut size = 0;
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
            size += n as u64;
            stream.write_all(&buf[..n])?;
        }
        require(size == e.size && hex::encode(h.finalize()) == e.sha256)?;
    }
    stream
        .into_inner()
        .map_err(|e| e.into_error())?
        .finish()?
        .as_file()
        .sync_all()?;
    let hash = vault::hash_file(tmp.path())?;
    Ok((tmp, hash))
}
fn unpack(input: File, stage: &Path, pass: &RecoveryPass, profile: KdfProfile) -> Result<Manifest> {
    let mut s = Opener::start(input, pass.0.as_bytes(), profile)?;
    let mut magic = [0; MANIFEST.len()];
    s.read_exact(&mut magic)?;
    require(magic == MANIFEST)?;
    let mut len = [0; 4];
    s.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    require(len <= MAX_MANIFEST)?;
    let mut b = vec![0; len];
    s.read_exact(&mut b)?;
    let m: Manifest = serde_json::from_slice(&b)?;
    require(
        m.backup_version == 1
            && (5..=super::SCHEMA).contains(&m.schema_version)
            && m.files.first().is_some_and(|e| e.path == DB)
            && m.files.windows(2).all(|p| p[0].path < p[1].path),
    )?;
    for e in &m.files {
        require(valid(e))?;
        let path = stage.join(&e.path);
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        require(io::copy(&mut s.by_ref().take(e.size), &mut f)? == e.size)?;
        if e.path != DB {
            f.set_permissions(fs::Permissions::from_mode(0o444))?
        }
        f.sync_all()?;
        require(hex::encode(vault::hash_file(&path)?) == e.sha256)?;
    }
    s.finish()?;
    for e in &m.files {
        if e.path.starts_with("vault/archive/") {
            let p = stage.join(&e.path);
            let src = stage.join("vault/cas").join(&e.sha256);
            require(src.is_file())?;
            fs::remove_file(&p)?;
            fs::hard_link(src, p)?;
        }
    }
    Ok(m)
}
fn private(parent: &Path) -> Result<TempDir> {
    let dir = tempfile::Builder::new()
        .prefix(".lw-drill-")
        .tempdir_in(parent)?;
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))?;
    Ok(dir)
}
async fn revoke(db: &Path, now: i64, m: &Manifest) -> Result<u32> {
    let mut c = connection(db, false).await?;
    let mut tx = c.begin_with("BEGIN IMMEDIATE").await?;
    for statement in "DELETE FROM token_envelopes;
 UPDATE sync_scopes SET state=CASE WHEN state='allowed' THEN 'paused' ELSE state END,sync_fence=sync_fence+1,scope_version=scope_version+1 WHERE identity_id IN(SELECT identity_id FROM identities WHERE identity_kind='feishu_personal');
 DELETE FROM sync_checkpoints;
 UPDATE jobs SET state='suppressed',lease_token=NULL WHERE kind='sync_scope';
 UPDATE engine_identity SET checkpoint_dir=NULL;
 UPDATE backup_records SET managed=0".split(';'){sqlx::query(statement).execute(&mut *tx).await?;}
    let count=sqlx::query("UPDATE identities SET state='revoked',revocation_fence=revocation_fence+1,refresh_claim_token=NULL,refresh_claim_expires_at=NULL WHERE identity_kind='feishu_personal'").execute(&mut *tx).await?.rows_affected() as u32;
    ledger::append(
        &mut tx,
        now,
        "backup.restored_tokens_cleared",
        sha256(m.digest.as_bytes()),
    )
    .await?;
    tx.commit().await?;
    let (id, seq, _) = inspect(&mut c).await?;
    require(id == m.db_id && seq == m.audit_head_seq + 1)?;
    sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(&mut c)
        .await?;
    c.close().await?;
    File::open(db)?.sync_all()?;
    Ok(count)
}
fn empty_target(p: &Path, v: &Vault) -> Result<PathBuf> {
    if !p.is_absolute()
        || p.file_name().is_none()
        || p.symlink_metadata().is_ok_and(|m| !m.is_dir())
        || p.try_exists()? && fs::read_dir(p)?.next().is_some()
    {
        return Err(Error::NonEmpty);
    }
    let parent = p.parent().ok_or(Error::NonEmpty)?.canonicalize()?;
    let t = parent.join(p.file_name().ok_or(Error::NonEmpty)?);
    if t.starts_with(v.root.canonicalize()?)
        || std::env::var_os("HOME").is_some_and(|h| t == PathBuf::from(h).join(".lw-v2"))
    {
        return Err(Error::NonEmpty);
    }
    Ok(t)
}
impl Store {
    pub async fn backup_create(
        &self,
        v: &Vault,
        output: &Path,
        pass: RecoveryPass,
        now: i64,
        profile: KdfProfile,
        rng: std::sync::Arc<dyn lw_kernel::RngSource>,
    ) -> Result<BackupRecord> {
        let _guard = self.preservation.lock().await;
        let home = v.root.parent().ok_or(Error::Input)?;
        let managed = output.as_os_str().is_empty();
        let dir = if managed {
            let d = home.join("backups");
            vault::ensure_dir(&d)?;
            d
        } else {
            owned_directory(output)?
        };
        if dir.starts_with(v.root.canonicalize()?) {
            return Err(Error::Input);
        }
        let stage = private(home)?;
        let db = stage.path().join(DB);
        {
            let mut w = self.writer.lock().await;
            sqlx::query("VACUUM INTO ?")
                .bind(db.to_str().ok_or(Error::Input)?)
                .execute(&mut *w)
                .await?;
        }
        let m = inventory(&db, v, now).await?;
        let dest = dir.clone();
        let vault = v.clone();
        let (tmp, file_hash, m) = tokio::task::spawn_blocking(move || -> Result<_> {
            let (tmp, h) = pack(
                &dest,
                stage.path(),
                &vault,
                &m,
                &pass,
                profile,
                rng.as_ref(),
            )?;
            Ok((tmp, h, m))
        })
        .await
        .map_err(|_| Error::BadBackup)??;
        let filename = format!("lw-{now}-{}.lwbak", &hex::encode(file_hash)[..24]);
        let path = dir.join(&filename);
        tmp.persist_noclobber(&path).map_err(|e| e.error)?;
        File::open(&dir)?.sync_all()?;
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        sqlx::query("INSERT INTO backup_records(filename,created_at,digest,managed,file_hash,object_count,head) VALUES(?,?,?,?,?,?,?)").bind(&filename).bind(now).bind(&m.digest).bind(managed).bind(file_hash.as_slice()).bind(m.files.len() as i64).bind(m.audit_head_seq).execute(&mut *tx).await?;
        ledger::append(&mut tx, now, "backup.created", file_hash).await?;
        tx.commit().await?;
        drop(w);
        if managed {
            self.prune(&dir, now).await?
        }
        Ok(BackupRecord {
            filename,
            created_at_ms: now.to_string(),
            digest: m.digest,
            managed,
            verified_at_ms: None,
            objects: m.files.len() as u32,
            head_seq: m.audit_head_seq.to_string(),
        })
    }
    async fn prune(&self, dir: &Path, now: i64) -> Result<()> {
        for (id,name,hash) in sqlx::query_as::<_,(i64,String,Vec<u8>)>("SELECT id,filename,file_hash FROM backup_records WHERE managed=1 AND removed_at IS NULL ORDER BY id DESC LIMIT -1 OFFSET 7").fetch_all(&self.readers).await?{
 if !name.starts_with("lw-")||!name.ends_with(".lwbak")||name.contains('/') {continue}
 let p=dir.join(name);
 if p.try_exists()?{
 if vault::hash_file(&p)?.as_slice()!=hash{continue}
 fs::remove_file(&p)?;
 }
 sqlx::query("UPDATE backup_records SET removed_at=? WHERE id=?").bind(now).bind(id).execute(&mut *self.writer.lock().await).await?;
 }
        Ok(())
    }
    pub async fn list_backup_records(&self) -> Result<Vec<BackupRecord>> {
        Ok(sqlx::query(
            "SELECT * FROM backup_records WHERE removed_at IS NULL ORDER BY id DESC LIMIT 100",
        )
        .fetch_all(&self.readers)
        .await?
        .into_iter()
        .map(|r| BackupRecord {
            filename: r.get("filename"),
            created_at_ms: r.get::<i64, _>("created_at").to_string(),
            digest: r.get("digest"),
            managed: r.get("managed"),
            verified_at_ms: r
                .get::<Option<i64>, _>("verified_at")
                .map(|v| v.to_string()),
            objects: r.get("object_count"),
            head_seq: r.get::<i64, _>("head").to_string(),
        })
        .collect())
    }
    pub async fn backup_verify(
        &self,
        v: &Vault,
        file: &Path,
        pass: RecoveryPass,
        now: i64,
        profile: KdfProfile,
    ) -> Result<DrillReport> {
        let result = self.drill(v, file, pass, None, now, profile).await;
        if result.is_err() {
            let mut w = self.writer.lock().await;
            let mut tx = w.begin().await?;
            ledger::append(
                &mut tx,
                now,
                "backup.verify_failed",
                sha256(b"verification failed"),
            )
            .await?;
            tx.commit().await?;
        }
        result
    }
    pub async fn backup_restore(
        &self,
        v: &Vault,
        file: &Path,
        pass: RecoveryPass,
        target: &Path,
        now: i64,
        profile: KdfProfile,
    ) -> Result<DrillReport> {
        self.drill(v, file, pass, Some(target), now, profile).await
    }
    async fn drill(
        &self,
        v: &Vault,
        file: &Path,
        pass: RecoveryPass,
        target: Option<&Path>,
        now: i64,
        profile: KdfProfile,
    ) -> Result<DrillReport> {
        let start = Instant::now();
        let _guard = self.preservation.lock().await;
        let home = v.root.parent().ok_or(Error::Input)?;
        let target = target.map(|p| empty_target(p, v)).transpose()?;
        let stage = private(target.as_deref().and_then(Path::parent).unwrap_or(home))?;
        let copy = Vault::open(&stage.path().join("vault"))?;
        let path = if file.is_absolute() {
            file.to_owned()
        } else {
            if file.file_name() != Some(file.as_os_str())
                || !file.to_string_lossy().ends_with(".lwbak")
            {
                return Err(Error::Input);
            }
            let d = home.join("backups");
            vault::check_dir(&d)?;
            d.join(file)
        };
        let input = vault::regular(&path)?;
        let (stage, m) = tokio::task::spawn_blocking(move || {
            unpack(input, stage.path(), &pass, profile).map(|m| (stage, m))
        })
        .await
        .map_err(|_| Error::BadBackup)?
        .map_err(|_| Error::BadBackup)?;
        let db = stage.path().join(DB);
        require(inventory(&db, &copy, m.created_at_ms).await? == m)?;
        let mut revoked = 0;
        if let Some(t) = &target {
            revoked = revoke(&db, now, &m).await?;
            empty_target(t, v)?;
            fs::rename(stage.path(), t).map_err(|_| Error::NonEmpty)?;
            File::open(t.parent().ok_or(Error::Invalid)?)?.sync_all()?;
        } else {
            stage.close()?;
            let mut w = self.writer.lock().await;
            let mut tx = w.begin().await?;
            sqlx::query("UPDATE backup_records SET verified_at=? WHERE digest=?")
                .bind(now)
                .bind(&m.digest)
                .execute(&mut *tx)
                .await?;
            ledger::append(&mut tx, now, "backup.verified", sha256(m.digest.as_bytes())).await?;
            tx.commit().await?;
        }
        Ok(DrillReport {
            rto_ms: start.elapsed().as_millis().to_string(),
            objects: m.files.len() as u32,
            head_seq: m.audit_head_seq.to_string(),
            head_hash: m.audit_head_hash,
            db_id: m.db_id,
            restored: target.is_some(),
            revoked,
        })
    }
}
