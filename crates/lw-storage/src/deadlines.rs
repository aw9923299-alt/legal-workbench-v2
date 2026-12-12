use super::{Error, Result, Store, ledger};
use lw_kernel::{Ack, Deadline, DeadlineNotifier, Notice, Page, PageResult, WorkCalendar, sha256};
use sqlx::{Connection, Row};
const H: i64 = 3600000;
impl Store {
    pub async fn deadlines(
        &self,
        p: &Page,
        cal: &dyn WorkCalendar,
        now: i64,
    ) -> Result<PageResult<Deadline>> {
        let (at, key) = match &p.cursor {
            None => (i64::MIN, ""),
            Some(s) => {
                let (a, k) = s.split_once(':').ok_or(Error::Input)?;
                (a.parse().map_err(|_| Error::Input)?, k)
            }
        };
        let rows=sqlx::query("SELECT id,matter_id,revision,due_at,acked_at IS NOT NULL AS acked,EXISTS(SELECT 1 FROM deadline_notifications WHERE deadline_id=d.id AND deadline_revision=d.revision AND missed_during_sleep=1 AND suppressed=0) missed FROM deadlines d WHERE active=1 AND kind='hard' AND (due_at,id)>(?,?) ORDER BY due_at,id LIMIT ?")
 .bind(at).bind(key).bind(p.size().map_err(|_|Error::Input)?).fetch_all(&self.readers).await?;
        let mut items: Vec<(i64, Deadline)> = vec![];
        let mut cursor = None;
        for r in rows {
            if items.len() == p.limit as usize {
                let (t, d) = items.last().ok_or(Error::Invalid)?;
                cursor = Some(format!("{t}:{}", d.id));
                break;
            }
            let due: i64 = r.try_get("due_at")?;
            let acked: bool = r.try_get("acked")?;
            items.push((
                due,
                Deadline {
                    id: r.try_get("id")?,
                    matter: r.try_get("matter_id")?,
                    revision: r.try_get("revision")?,
                    due: cal.display(due),
                    pre: cal.previous_reminder(due).map(|v| cal.display(v)),
                    overdue: !acked && due <= now,
                    missed: r.try_get("missed")?,
                    acked,
                },
            ));
        }
        Ok(PageResult {
            items: items.into_iter().map(|(_, v)| v).collect(),
            next_cursor: cursor,
        })
    }
    pub async fn ack(&self, a: &Ack, now: i64) -> Result<()> {
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let n=sqlx::query("UPDATE deadlines SET acked_at=? WHERE id=? AND revision=? AND active=1 AND kind='hard' AND acked_at IS NULL").bind(now).bind(&a.id).bind(a.revision).execute(&mut *tx).await?;
        if n.rows_affected() != 1 {
            return Err(Error::Conflict);
        }
        sqlx::query("UPDATE deadline_notifications SET acked_at=? WHERE deadline_id=? AND deadline_revision=?").bind(now).bind(&a.id).bind(a.revision).execute(&mut *tx).await?;
        ledger::append(
            &mut tx,
            now,
            "deadline.acked",
            sha256(&serde_json::to_vec(a)?),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn extend(&self, a: &Ack, new_id: &str, due: i64, now: i64) -> Result<()> {
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let n = sqlx::query(
            "UPDATE deadlines SET active=0 WHERE id=? AND revision=? AND active=1 AND due_at<?",
        )
        .bind(&a.id)
        .bind(a.revision)
        .bind(due)
        .execute(&mut *tx)
        .await?;
        if n.rows_affected() != 1 {
            return Err(Error::Conflict);
        }
        sqlx::query("INSERT INTO deadlines SELECT ?,matter_id,work_item_id,source_key,revision+1,?,kind,1,NULL FROM deadlines WHERE id=?").bind(new_id).bind(due).bind(&a.id).execute(&mut *tx).await?;
        ledger::append(
            &mut tx,
            now,
            "deadline.extended",
            sha256(&serde_json::to_vec(&(a, new_id, due))?),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn clicked(&self, key: &str, now: i64) -> Result<()> {
        sqlx::query("UPDATE deadline_notifications SET clicked_at=coalesce(clicked_at,?) WHERE deadline_id||'|'||deadline_revision||'|'||tier=?").bind(now).bind(key).execute(&mut *self.writer.lock().await).await?;
        Ok(())
    }
    pub async fn will_sleep(&self, now: i64) -> Result<()> {
        sqlx::query("UPDATE power_state SET slept_at=coalesce(slept_at,?)")
            .bind(now)
            .execute(&mut *self.writer.lock().await)
            .await?;
        Ok(())
    }
    pub async fn did_wake(
        &self,
        cal: &dyn WorkCalendar,
        out: &dyn DeadlineNotifier,
        now: i64,
    ) -> Result<()> {
        self.scan(cal, out, now, true).await
    }
    pub async fn scan_deadlines(
        &self,
        cal: &dyn WorkCalendar,
        out: &dyn DeadlineNotifier,
        now: i64,
    ) -> Result<()> {
        self.scan(cal, out, now, false).await
    }
    async fn scan(
        &self,
        cal: &dyn WorkCalendar,
        out: &dyn DeadlineNotifier,
        now: i64,
        wake: bool,
    ) -> Result<()> {
        let _delivery = self.delivery.lock().await;
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let sleep: Option<i64> = sqlx::query_scalar("SELECT slept_at FROM power_state")
            .fetch_one(&mut *tx)
            .await?;
        if let Some(start) = sleep {
            if !wake {
                return Ok(());
            }
            sqlx::query("UPDATE jobs SET lease_expires_at=lease_expires_at+? WHERE lane='fast_io' AND state='claimed' AND lease_expires_at>?").bind((now-start).clamp(0,36*H)).bind(start).execute(&mut *tx).await?;
            sqlx::query("UPDATE power_state SET slept_at=NULL,last_wake=?")
                .bind(now)
                .execute(&mut *tx)
                .await?;
        }
        let rows:Vec<(String,u32,i64)>=sqlx::query_as("SELECT id,revision,due_at FROM deadlines WHERE active=1 AND kind='hard' AND acked_at IS NULL ORDER BY due_at,id").fetch_all(&mut *tx).await?;
        for (id, revision, due) in rows {
            let mut tiers = vec![
                (due.saturating_sub(72 * H), "h72"),
                (due.saturating_sub(24 * H), "h24"),
                (due.saturating_sub(2 * H), "h2"),
                (due, "due"),
            ];
            if let Some(pre) = cal.previous_reminder(due) {
                tiers.insert(0, (pre, "workday_pre"))
            }
            tiers.retain(|(t, _)| *t <= now);
            if tiers.is_empty() {
                continue;
            }
            let mut chosen = *tiers.iter().max_by_key(|(t, _)| *t).ok_or(Error::Invalid)?;
            let missed = sleep.is_some_and(|s| chosen.0 >= s);
            if let Some(s) = sleep.filter(|_| missed) {
                chosen = *tiers
                    .iter()
                    .rev()
                    .find(|(t, _)| *t >= s)
                    .ok_or(Error::Invalid)?;
            }
            let mut newly = false;
            for &(t, tier) in &tiers {
                let winner = (t, tier) == chosen;
                let name = if tier == "due" && missed && due < now {
                    "overdue_wake"
                } else {
                    tier
                };
                let res=sqlx::query("INSERT OR IGNORE INTO deadline_notifications(deadline_id,deadline_revision,tier,scheduled_at,missed_during_sleep,suppressed) SELECT ?,?,?,?,?,? WHERE ? NOT IN ('due','overdue_wake') OR NOT EXISTS(SELECT 1 FROM deadline_notifications WHERE deadline_id=? AND deadline_revision=? AND tier IN ('due','overdue_wake'))")
 .bind(&id).bind(revision).bind(name).bind(t).bind(missed).bind(!winner).bind(name).bind(&id).bind(revision).execute(&mut *tx).await?;
                newly |= winner && res.rows_affected() == 1;
            }
            if newly {
                sqlx::query("UPDATE deadline_notifications SET suppressed=1 WHERE deadline_id=? AND deadline_revision=? AND delivered_at IS NULL AND scheduled_at<?").bind(&id).bind(revision).bind(chosen.0).execute(&mut *tx).await?;
            }
        }
        let pending:Vec<(String,u32,String,i64,bool)>=sqlx::query_as("SELECT id,revision,tier,scheduled_at,missed_during_sleep FROM deadline_notifications n JOIN deadlines d ON d.id=n.deadline_id AND d.revision=n.deadline_revision WHERE n.suppressed=0 AND n.delivered_at IS NULL AND d.active=1 AND d.acked_at IS NULL ORDER BY scheduled_at,id").fetch_all(&mut *tx).await?;
        tx.commit().await?;
        drop(w);
        for (id, revision, tier, scheduled, missed) in pending {
            // Don't hold the sole SQL writer during a native notification callback.
            let active:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM deadlines WHERE id=? AND revision=? AND active=1 AND acked_at IS NULL AND (SELECT slept_at FROM power_state) IS NULL)").bind(&id).bind(revision).fetch_one(&self.readers).await?;
            if !active {
                continue;
            }
            let notice = Notice {
                id,
                revision,
                tier,
                scheduled,
                missed,
            };
            if out.deliver(&notice).is_ok() {
                sqlx::query("UPDATE deadline_notifications SET delivered_at=? WHERE deadline_id=? AND deadline_revision=? AND tier=?").bind(now).bind(&notice.id).bind(revision).bind(&notice.tier).execute(&mut *self.writer.lock().await).await?;
            }
        }
        Ok(())
    }
}
impl Store {
    pub async fn add_deadline(&self, title: &str, due: i64, now: i64) -> Result<String> {
        self.case_deadline(title, None, due, now).await
    }
    pub async fn case_deadline(
        &self,
        title: &str,
        explicit: Option<&str>,
        due: i64,
        now: i64,
    ) -> Result<String> {
        if title.trim().is_empty() || title.len() > 256 || due <= 0 {
            return Err(Error::Input);
        }
        let mut w = self.writer.lock().await;
        let mut t = w.begin().await?;
        let id = super::work::uid(&mut t).await?;
        let matter = super::cases::resolve(&mut t, title, explicit, "local", now).await?;
        let r=sqlx::query("INSERT INTO deadlines(id,matter_id,source_key,revision,due_at,kind,active) SELECT ?1,id,?1,1,?2,'hard',1 FROM legal_matters WHERE id=?3 AND state='open' AND owner='self'").bind(&id).bind(due).bind(&matter).execute(&mut *t).await?;
        if r.rows_affected() != 1 {
            return Err(Error::Conflict);
        }
        ledger::append(
            &mut t,
            now,
            "deadline.created",
            sha256(&serde_json::to_vec(&(&id, matter, due))?),
        )
        .await?;
        t.commit().await?;
        Ok(id)
    }
}
