use super::{Error, Result, Store, ledger};
use lw_kernel::{Hash, sha256};
use sqlx::Connection;

pub struct Lease {
    pub(crate) run: String,
    number: i64,
    token: [u8; 16],
    pub(crate) manifest: Hash,
}
impl Lease {
    pub fn run_id(&self) -> &str {
        &self.run
    }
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
            WHERE (SELECT slept_at FROM power_state) IS NULL AND id=? AND manifest_hash=? AND state IN ('queued','running')",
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
        lease.commit(&mut tx, now).await?;
        tx.commit().await.map_err(Error::from)
    }
    pub async fn heartbeat(&self, l: &Lease, now: i64) -> Result<()> {
        let n=sqlx::query("UPDATE agent_attempts SET expires_at=? WHERE run_id=? AND attempt=? AND lease_token=? AND state='running' AND expires_at>? AND EXISTS(SELECT 1 FROM agent_runs WHERE id=? AND current_attempt=? AND state='running' AND manifest_hash=?)")
     .bind(now+5000).bind(&l.run).bind(l.number).bind(l.token.as_slice()).bind(now).bind(&l.run).bind(l.number).bind(l.manifest.as_slice())
     .execute(&mut *self.writer.lock().await).await?;
        if n.rows_affected() != 1 {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    pub async fn fail(&self, l: &Lease, now: i64) -> Result<()> {
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let n=sqlx::query("UPDATE agent_attempts SET state='failed' WHERE run_id=? AND attempt=? AND lease_token=? AND state='running'").bind(&l.run).bind(l.number).bind(l.token.as_slice()).execute(&mut *tx).await?;
        if n.rows_affected() != 1 {
            return Err(Error::Conflict);
        }
        sqlx::query("UPDATE agent_runs SET state='failed' WHERE id=? AND current_attempt=? AND state='running'").bind(&l.run).bind(l.number).execute(&mut *tx).await?;
        ledger::append(&mut tx, now, "attempt.failed", sha256(&l.token)).await?;
        tx.commit().await?;
        Ok(())
    }
}
impl Lease {
    pub(crate) async fn require_live(
        &self,
        tx: &mut sqlx::SqliteConnection,
        now: i64,
    ) -> Result<()> {
        let active:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM agent_attempts a JOIN agent_runs r
       ON a.run_id=r.id AND a.attempt=r.current_attempt WHERE a.run_id=? AND a.attempt=? AND a.lease_token=?
       AND a.state='running' AND a.expires_at>? AND r.state='running' AND r.manifest_hash=?)")
       .bind(&self.run).bind(self.number).bind(self.token.as_slice()).bind(now).bind(self.manifest.as_slice())
       .fetch_one(tx).await?;
        if !active {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    pub(crate) async fn commit(&self, tx: &mut sqlx::SqliteConnection, now: i64) -> Result<()> {
        let lease = self;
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
        ledger::append(tx, now, "attempt.completed", sha256(&lease.token)).await?;
        Ok(())
    }
}
