use super::{Error, Result, Store, ledger, vault};
use lw_crypto::{CheckpointSigner, sign_checkpoint, verify_checkpoint};
use lw_kernel::{Checkpoint, Hash, ProofReport, sha256};
use sqlx::{Connection, Row};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};

pub(crate) fn owned_directory(path: &Path) -> Result<PathBuf> {
    let m = path.symlink_metadata()?;
    if !path.is_absolute()
        || !m.is_dir()
        || m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o022 != 0
    {
        return Err(Error::Input);
    }
    Ok(path.canonicalize()?)
}
fn publish(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    f.write_all(bytes)?;
    f.as_file()
        .set_permissions(fs::Permissions::from_mode(0o444))?;
    f.as_file().sync_all()?;
    fs::hard_link(f.path(), dir.join(name))?;
    fs::File::open(dir)?.sync_all()?;
    Ok(())
}
struct Chain {
    report: ProofReport,
    files: BTreeMap<i64, Hash>,
}
fn filename(seq: i64) -> String {
    format!("{seq:020}.json")
}
impl Store {
    async fn chain(&self, path: &Path) -> Result<Chain> {
        let dir = owned_directory(path)?;
        let mut tx = self.readers.begin().await?;
        let (id, key): (Vec<u8>, Option<Vec<u8>>) =
            sqlx::query_as("SELECT db_id,signing_key FROM engine_identity")
                .fetch_one(&mut *tx)
                .await?;
        let key: Hash = key
            .ok_or(Error::CheckpointInvalid)?
            .try_into()
            .map_err(|_| Error::CheckpointInvalid)?;
        let db_id = hex::encode(id);
        let mut paths = fs::read_dir(dir)?
            .map(|p| p.map(|e| e.path()))
            .collect::<std::io::Result<Vec<_>>>()?;
        paths.sort();
        let ledger = ledger::verify(&mut tx).await?;
        let mut files = BTreeMap::new();
        let mut anchors = Vec::new();
        let mut prev = [0; 32];
        let mut last = 0;
        for p in paths {
            if p.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let mut bytes = Vec::new();
            vault::regular(&p)?.take(2049).read_to_end(&mut bytes)?;
            let c: Checkpoint =
                serde_json::from_slice(&bytes).map_err(|_| Error::CheckpointInvalid)?;
            if bytes.len() > 2048
                || serde_json::to_vec(&c)? != bytes
                || p.file_name() != Some(filename(c.seq).as_ref())
                || c.db_id != db_id
                || c.seq <= last
                || c.prev_checkpoint_hash != hex::encode(prev)
            {
                return Err(Error::CheckpointInvalid);
            }
            verify_checkpoint(&c, &key).map_err(|_| Error::CheckpointInvalid)?;
            anchors.push((c.seq, c.event_hash));
            prev = sha256(&bytes);
            last = c.seq;
            files.insert(last, prev);
        }
        if ledger.first_invalid.is_some() {
            return Err(Error::LedgerDiverged);
        }
        if last > ledger.checked {
            return Err(Error::RollbackDetected);
        }
        for (seq, expected) in anchors {
            let hash: Vec<u8> =
                sqlx::query_scalar("SELECT event_hash FROM audit_events WHERE seq=?")
                    .bind(seq)
                    .fetch_one(&mut *tx)
                    .await?;
            if hex::encode(hash) != expected {
                return Err(Error::LedgerDiverged);
            }
        }
        let mut pending = 0;
        for row in sqlx::query("SELECT * FROM ledger_checkpoints ORDER BY seq")
            .fetch_all(&mut *tx)
            .await?
        {
            let seq: i64 = row.get("seq");
            if row.get::<bool, _>("published") {
                if files.get(&seq).map(|h| h.as_slice())
                    != row.get::<Option<&[u8]>, _>("checkpoint_hash")
                {
                    return Err(Error::CheckpointInvalid);
                }
            } else {
                pending += 1;
            }
        }
        tx.commit().await?;
        Ok(Chain {
            report: ProofReport {
                db_id,
                latest_seq: last.to_string(),
                public_key_hex: hex::encode(key),
                verified: files.len() as u32,
                pending,
            },
            files,
        })
    }
    pub async fn verify_ledger_against_checkpoints(&self, dir: &Path) -> Result<ProofReport> {
        let _gate = self.proofs.lock().await;
        let result = self.chain(dir).await?.report;
        if result.verified == 0 {
            return Err(Error::CheckpointInvalid);
        }
        Ok(result)
    }
    pub async fn create_ledger_checkpoint(
        &self,
        dir: &Path,
        signer: &dyn CheckpointSigner,
        now: i64,
    ) -> Result<ProofReport> {
        let _gate = self.proofs.lock().await;
        let key = signer.public_key()?;
        if !dir.is_absolute() {
            return Err(Error::Input);
        }
        if !dir.try_exists()? {
            vault::ensure_dir(dir)?
        }
        let dir = owned_directory(dir)?;
        let s = dir.to_str().ok_or(Error::Input)?;
        // Reject a mismatched or populated destination before pinning its path.
        let pinned =
            sqlx::query_scalar::<_, Option<Vec<u8>>>("SELECT signing_key FROM engine_identity")
                .fetch_one(&self.readers)
                .await?;
        if pinned.is_none() {
            for item in fs::read_dir(&dir)? {
                if item?.path().extension().is_some_and(|ext| ext == "json") {
                    return Err(Error::CheckpointInvalid);
                }
            }
        } else {
            self.chain(&dir).await?;
        }
        {
            let mut w = self.writer.lock().await;
            let mut tx = w.begin().await?;
            let r=sqlx::query("UPDATE engine_identity SET checkpoint_dir=?, signing_key=? WHERE (signing_key IS NULL OR signing_key=?) AND (checkpoint_dir IS NULL OR checkpoint_dir=?)").bind(s).bind(key.as_slice()).bind(key.as_slice()).bind(s).execute(&mut *tx).await?;
            if r.rows_affected() != 1 {
                return Err(Error::CheckpointInvalid);
            }
            sqlx::query("INSERT OR IGNORE INTO ledger_checkpoints(seq,at_ms) SELECT seq,? FROM audit_events ORDER BY seq DESC LIMIT 1").bind(now).execute(&mut *tx).await?;
            tx.commit().await?;
        }
        self.flush(&dir, signer).await?;
        self.chain(&dir).await.map(|c| c.report)
    }
    pub async fn retry_checkpoints(&self, signer: &dyn CheckpointSigner) -> Result<()> {
        let _gate = self.proofs.lock().await;
        let dir:Option<String>=sqlx::query_scalar("SELECT checkpoint_dir FROM engine_identity WHERE checkpoint_dir IS NOT NULL AND EXISTS(SELECT 1 FROM ledger_checkpoints WHERE published=0)").fetch_optional(&self.readers).await?;
        if let Some(d) = dir {
            self.flush(Path::new(&d), signer).await?
        }
        Ok(())
    }
    async fn flush(&self, dir: &Path, signer: &dyn CheckpointSigner) -> Result<()> {
        let mut chain = self.chain(dir).await?;
        if chain.report.public_key_hex != hex::encode(signer.public_key()?) {
            return Err(Error::CheckpointInvalid);
        }
        let rows=sqlx::query("SELECT seq,c.at_ms,event_hash FROM ledger_checkpoints c JOIN audit_events USING(seq) WHERE published=0 ORDER BY seq").fetch_all(&self.readers).await?;
        for r in rows {
            let seq = r.get("seq");
            let prev = chain
                .files
                .range(..seq)
                .next_back()
                .map(|(_, h)| *h)
                .unwrap_or_default();
            let mut cp = Checkpoint {
                checkpoint_version: 1,
                db_id: chain.report.db_id.clone(),
                seq,
                at_ms: r.get("at_ms"),
                event_hash: hex::encode(r.get::<&[u8], _>("event_hash")),
                schema_version: super::SCHEMA,
                prev_checkpoint_hash: hex::encode(prev),
                public_key_hex: String::new(),
                signature_hex: String::new(),
            };
            sign_checkpoint(&mut cp, signer)?;
            let json = serde_json::to_string(&cp)?;
            let digest = sha256(json.as_bytes());
            // A crash after link(2) but before the SQL commit must never fork the chain.
            if let Some(h) = chain.files.get(&seq) {
                if h != &digest {
                    return Err(Error::CheckpointInvalid);
                }
            } else if chain.files.range(seq..).next().is_some() {
                return Err(Error::CheckpointInvalid);
            } else {
                publish(dir, &filename(seq), json.as_bytes())?;
                chain.files.insert(seq, digest);
            }
            sqlx::query("UPDATE ledger_checkpoints SET signed_json=?, checkpoint_hash=?,published=1 WHERE seq=? AND published=0").bind(json).bind(digest.as_slice()).bind(seq).execute(&mut *self.writer.lock().await).await?;
        }
        Ok(())
    }
}
