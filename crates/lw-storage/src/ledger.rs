use super::{Error, Result, Store};
use lw_kernel::Hash;
use sha2::{Digest, Sha256};
use sqlx::{Row, SqliteConnection};

#[derive(Debug, PartialEq, Eq)]
pub struct Ledger {
    pub checked: i64,
    pub first_invalid: Option<i64>,
}
fn event_hash(prev: &[u8], seq: i64, at: i64, action: &str, object: &[u8]) -> Hash {
    Sha256::new()
        .chain_update(b"lw.audit.v1")
        .chain_update(prev)
        .chain_update(seq.to_be_bytes())
        .chain_update(at.to_be_bytes())
        .chain_update((action.len() as u64).to_be_bytes())
        .chain_update(action.as_bytes())
        .chain_update(object)
        .finalize()
        .into()
}
pub(crate) async fn append(
    conn: &mut SqliteConnection,
    now: i64,
    action: &str,
    object: Hash,
) -> Result<()> {
    let (last, prev) = sqlx::query_as::<_, (i64, Vec<u8>)>(
        "SELECT seq,event_hash FROM audit_events ORDER BY seq DESC LIMIT 1",
    )
    .fetch_optional(&mut *conn)
    .await?
    .unwrap_or((0, vec![0; 32]));
    let seq = last.checked_add(1).ok_or(Error::Invalid)?;
    let digest = event_hash(&prev, seq, now, action, &object);
    let result = sqlx::query(
        "INSERT INTO audit_events(at_ms,action,object_hash,prev_hash,event_hash) VALUES(?,?,?,?,?)",
    )
    .bind(now)
    .bind(action)
    .bind(object.as_slice())
    .bind(prev)
    .bind(digest.as_slice())
    .execute(conn)
    .await?;
    if result.last_insert_rowid() != seq {
        return Err(Error::Invalid);
    }
    Ok(())
}
impl Store {
    pub async fn verify_ledger(&self) -> Result<Ledger> {
        let mut tx = self.readers.begin().await?;
        let high: i64 = sqlx::query_scalar(
            "SELECT coalesce((SELECT seq FROM sqlite_sequence WHERE name='audit_events'),0)",
        )
        .fetch_one(&mut *tx)
        .await?;
        let mut prev = [0u8; 32];
        let mut count = 0i64;
        loop {
            let rows = sqlx::query("SELECT * FROM audit_events WHERE seq>? ORDER BY seq LIMIT 256")
                .bind(count)
                .fetch_all(&mut *tx)
                .await?;
            if rows.is_empty() {
                break;
            }
            for row in rows {
                let seq: i64 = row.try_get("seq")?;
                let hash = event_hash(
                    &prev,
                    seq,
                    row.try_get("at_ms")?,
                    row.try_get("action")?,
                    row.try_get("object_hash")?,
                );
                if seq != count + 1
                    || row.try_get::<&[u8], _>("prev_hash")? != prev
                    || row.try_get::<&[u8], _>("event_hash")? != hash
                {
                    return Ok(Ledger {
                        checked: count,
                        first_invalid: Some(count + 1),
                    });
                }
                prev = hash;
                count = seq;
            }
        }
        tx.commit().await?;
        Ok(Ledger {
            checked: count,
            first_invalid: (count == 0 || count != high).then_some(count + 1),
        })
    }
}
