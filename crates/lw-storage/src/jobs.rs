use super::{Error, Result, Store};
use lw_kernel::JobKind;
use sqlx::Connection;
pub struct Job {
    pub id: String,
    pub kind: JobKind,
    pub scope: String,
    token: [u8; 16],
}
const KINDS: [JobKind; 6] = [
    JobKind::VerifyLedger,
    JobKind::InspectVault,
    JobKind::RecoverArchives,
    JobKind::ScanDeadlines,
    JobKind::SyncScope,
    JobKind::CodexOpinion,
];
pub fn lane(k: JobKind) -> &'static str {
    match k {
        JobKind::VerifyLedger
        | JobKind::InspectVault
        | JobKind::RecoverArchives
        | JobKind::ScanDeadlines => "fast_io",
        JobKind::SyncScope => "feishu_sync",
        JobKind::CodexOpinion => "codex_exec",
    }
}
impl Store {
    pub async fn recover_startup(&self, now: i64) -> Result<()> {
        self.recover(now).await?;
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        sqlx::query("UPDATE agent_attempts SET state='cancelled' WHERE state='running' AND run_id IN(SELECT run_id FROM opinion_jobs WHERE finished_at IS NULL)").execute(&mut *tx).await?;
        sqlx::query("UPDATE agent_runs SET state='cancelled' WHERE state='running' AND id IN(SELECT run_id FROM opinion_jobs WHERE finished_at IS NULL)").execute(&mut *tx).await?;
        sqlx::query("UPDATE opinion_jobs SET stage='failed',stage_label='引擎已重启',error_message='请重新预览',finished_at=? WHERE finished_at IS NULL").bind(now).execute(&mut *tx).await?;
        // A user confirmation is only valid inside its original process.
        sqlx::query("UPDATE jobs SET state='suppressed',lease_token=NULL,lease_expires_at=NULL,last_error='confirmation lost' WHERE lane='codex_exec' AND state IN ('requested','claimed','retry_wait')").execute(&mut *tx).await?;
        sqlx::query("UPDATE agent_runs SET state='cancelled' WHERE state='queued' AND manifest_hash IN(SELECT manifest_hash FROM opinion_contexts)").execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn recover(&self, now: i64) -> Result<()> {
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        for sql in [
            "UPDATE jobs SET state=CASE lane WHEN 'codex_exec' THEN 'suppressed' ELSE 'retry_wait' END,lease_token=NULL,lease_expires_at=NULL,last_error='lease expired' WHERE state='claimed' AND lease_expires_at<=? AND (SELECT slept_at FROM power_state) IS NULL",
            "UPDATE sync_checkpoints SET lease_token=NULL,lease_expires_at=NULL WHERE lease_expires_at<=?",
            "UPDATE agent_attempts SET state='expired' WHERE state='running' AND expires_at<=?",
        ] {
            sqlx::query(sql).bind(now).execute(&mut *tx).await?;
        }
        sqlx::query("UPDATE agent_runs SET state='failed' WHERE state='running' AND EXISTS(SELECT 1 FROM agent_attempts a WHERE a.run_id=agent_runs.id AND a.attempt=agent_runs.current_attempt AND a.state='expired')").execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn enqueue(&self, k: JobKind, key: &str, scope: &str, now: i64) -> Result<()> {
        sqlx::query("INSERT INTO jobs(id,idempotency_key,kind,lane,available_at,state,payload_json) VALUES(?,?,?,?,?,'requested',json_object('scope',?)) ON CONFLICT(idempotency_key) DO UPDATE SET available_at=excluded.available_at,state='requested',last_error=NULL WHERE jobs.kind=excluded.kind AND jobs.state IN ('succeeded','suppressed','terminal') AND jobs.lane!='codex_exec'")
 .bind(key).bind(key).bind(k.key()).bind(lane(k)).bind(now).bind(scope).execute(&mut *self.writer.lock().await).await?;
        Ok(())
    }
    pub async fn claim_job(
        &self,
        lane: &str,
        id: Option<&str>,
        token: [u8; 16],
        now: i64,
    ) -> Result<Option<Job>> {
        let row:Option<(String,String,Option<String>)>=sqlx::query_as("UPDATE jobs SET state='claimed',attempt=attempt+1,lease_token=?,lease_expires_at=? WHERE id=(SELECT id FROM jobs WHERE lane=? AND (? IS NULL OR id=?) AND state IN ('requested','retry_wait') AND available_at<=? AND (SELECT slept_at FROM power_state) IS NULL ORDER BY available_at,id LIMIT 1) RETURNING id,kind,json_extract(payload_json,'$.scope')")
 .bind(token.as_slice()).bind(now+if lane=="fast_io"{60_000}else{660_000}).bind(lane).bind(id).bind(id).bind(now).fetch_optional(&mut *self.writer.lock().await).await?;
        row.map(|(id, k, s)| {
            Ok(Job {
                id,
                kind: KINDS
                    .into_iter()
                    .find(|v| v.key() == k)
                    .ok_or(Error::Invalid)?,
                scope: s.unwrap_or_default(),
                token,
            })
        })
        .transpose()
    }
    pub async fn finish_job(&self, j: &Job, err: Option<&str>, now: i64) -> Result<()> {
        let n=sqlx::query("UPDATE jobs SET lease_token=NULL,lease_expires_at=NULL,last_error=?,state=CASE WHEN ? IS NULL THEN 'succeeded' WHEN lane='codex_exec' THEN 'terminal' ELSE 'retry_wait' END,available_at=? WHERE id=? AND lease_token=? AND state='claimed' AND lease_expires_at>?")
 .bind(err).bind(err).bind(now+60000).bind(&j.id).bind(j.token.as_slice()).bind(now).execute(&mut *self.writer.lock().await).await?;
        if n.rows_affected() != 1 {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    pub async fn scope_account(&self, scope: &str) -> Result<String> {
        sqlx::query_scalar("SELECT lower(hex(identity_id)) FROM sync_scopes JOIN identities USING(identity_id) WHERE scope_id=? AND sync_scopes.state='allowed' AND identity_kind='feishu_personal' AND identities.state='active'").bind(scope).fetch_optional(&self.readers).await?.ok_or(Error::Denied)
    }
}

use lw_kernel::{AnalysisJob, Report, sha256};
use sqlx::Row;
impl Store {
    pub async fn analysis_jobs(&self) -> Result<Report> {
        let rows=sqlx::query("SELECT j.*,c.matter_id,m.title,o.package_id FROM opinion_jobs j JOIN run_coverage c USING(run_id) JOIN legal_matters m ON m.id=c.matter_id LEFT JOIN local_opinions o USING(run_id) WHERE m.owner='self' ORDER BY j.finished_at IS NULL DESC,j.started_at DESC,j.rowid DESC LIMIT 30").fetch_all(&self.readers).await?;
        Ok(Report::OpinionJobs(
            rows.into_iter()
                .map(|r| {
                    Ok(AnalysisJob {
                        job_id: r.try_get("job_id")?,
                        run_id: r.try_get("run_id")?,
                        title: r.try_get("title")?,
                        matter_id: r.try_get("matter_id")?,
                        stage: r.try_get("stage")?,
                        stage_label: r.try_get("stage_label")?,
                        error_message: r.try_get("error_message")?,
                        started_at: r.try_get::<i64, _>("started_at")?.to_string(),
                        finished_at: r
                            .try_get::<Option<i64>, _>("finished_at")?
                            .map(|n| n.to_string()),
                        package_id: r.try_get("package_id")?,
                    })
                })
                .collect::<Result<_>>()?,
        ))
    }
    pub async fn retry_params(&self, id: &str) -> Result<Report> {
        let raw:String=sqlx::query_scalar("SELECT preview_params_json FROM opinion_jobs j JOIN run_coverage c USING(run_id) JOIN legal_matters m ON m.id=c.matter_id WHERE m.owner='self' AND job_id=? AND stage IN ('failed','cancelled')").bind(id).fetch_one(&self.readers).await?;
        Ok(Report::RetryParams(serde_json::from_str(&raw)?))
    }
    pub async fn analysis_stage(
        &self,
        id: &str,
        stage: &str,
        message: &str,
        now: i64,
    ) -> Result<()> {
        let label = match stage {
            "running" => "正在分析",
            "validating" => "核验引用",
            "failed" => "任务失败",
            _ => return Err(Error::Input),
        };
        let changed=sqlx::query("UPDATE opinion_jobs SET stage=?,stage_label=?,error_message=?,finished_at=CASE WHEN ?='failed' THEN ? END WHERE run_id=? AND finished_at IS NULL").bind(stage).bind(label).bind(message).bind(stage).bind(now).bind(id).execute(&mut *self.writer.lock().await).await?;
        super::work::require(changed.rows_affected() == 1)
    }
    pub async fn cancel_analysis(&self, id: &str, now: i64) -> Result<()> {
        let mut w = self.writer.lock().await;
        let mut tx = w.begin_with("BEGIN IMMEDIATE").await?;
        let run:String=sqlx::query_scalar("UPDATE opinion_jobs SET stage='cancelled',stage_label='已中止',finished_at=? WHERE job_id=? AND finished_at IS NULL RETURNING run_id").bind(now).bind(id).fetch_optional(&mut *tx).await?.ok_or(Error::Conflict)?;
        let changed = sqlx::query(
            "UPDATE agent_runs SET state='cancelled' WHERE id=? AND state IN ('queued','running')",
        )
        .bind(&run)
        .execute(&mut *tx)
        .await?;
        super::work::require(changed.rows_affected() == 1)?;
        sqlx::query(
            "UPDATE agent_attempts SET state='cancelled' WHERE run_id=? AND state='running'",
        )
        .bind(&run)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE jobs SET state='suppressed',lease_token=NULL,lease_expires_at=NULL,last_error='cancelled' WHERE id=?").bind(id).execute(&mut *tx).await?;
        super::ledger::append(&mut tx, now, "opinion.cancelled", sha256(run.as_bytes())).await?;
        tx.commit().await?;
        Ok(())
    }
}
