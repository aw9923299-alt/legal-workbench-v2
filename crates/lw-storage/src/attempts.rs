use super::{Error, Result, Store, ledger};
use lw_kernel::{Hash, sha256};
use sqlx::Connection;

pub struct Lease {
    run: String,
    number: i64,
    token: [u8; 16],
    manifest: Hash,
}
impl Store {
    pub async fn claim(
        &self,
        run: &str,
        manifest: Hash,
        token: [u8; 16],
        now: i64,
        until: i64,
    ) -> Result<Lease> {
        if until <= now {
            return Err(Error::Invalid);
        }
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let (current, state): (i64, String) = sqlx::query_as(
            "SELECT current_attempt,state FROM agent_runs
            WHERE id=? AND manifest_hash=? AND state IN ('queued','running')",
        )
        .bind(run)
        .bind(manifest.as_slice())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::Conflict)?;
        if state == "running" {
            let result=sqlx::query("UPDATE agent_attempts SET state='expired' WHERE run_id=? AND attempt=? AND state='running' AND expires_at<=?")
                .bind(run).bind(current).bind(now).execute(&mut *tx).await?;
            if result.rows_affected() != 1 {
                return Err(Error::Conflict);
            }
        }
        let number = current.checked_add(1).ok_or(Error::Invalid)?;
        sqlx::query("INSERT INTO agent_attempts VALUES(?,?,?,?,'running')")
            .bind(run)
            .bind(number)
            .bind(token.as_slice())
            .bind(until)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE agent_runs SET current_attempt=?,state='running' WHERE id=?")
            .bind(number)
            .bind(run)
            .execute(&mut *tx)
            .await?;
        ledger::append(&mut tx, now, "attempt.claimed", sha256(&token)).await?;
        tx.commit().await?;
        Ok(Lease {
            run: run.into(),
            number,
            token,
            manifest,
        })
    }
    pub async fn complete(
        &self,
        lease: &Lease,
        revalidated_manifest: Hash,
        now: i64,
    ) -> Result<()> {
        if lease.manifest != revalidated_manifest {
            return Err(Error::Conflict);
        }
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let changed = sqlx::query(
            "UPDATE agent_attempts SET state='succeeded' WHERE run_id=? AND attempt=?
            AND lease_token=? AND state='running' AND expires_at>?",
        )
        .bind(&lease.run)
        .bind(lease.number)
        .bind(lease.token.as_slice())
        .bind(now)
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() != 1 {
            return Err(Error::Conflict);
        }
        let run=sqlx::query("UPDATE agent_runs SET state='succeeded' WHERE id=? AND state='running' AND current_attempt=? AND manifest_hash=?")
            .bind(&lease.run).bind(lease.number).bind(lease.manifest.as_slice()).execute(&mut *tx).await?;
        if run.rows_affected() != 1 {
            return Err(Error::Conflict);
        }
        ledger::append(&mut tx, now, "attempt.completed", sha256(&lease.token)).await?;
        tx.commit().await?;
        Ok(())
    }
}
