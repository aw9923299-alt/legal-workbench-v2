use super::{Error, Result, Store, ledger};
use lw_kernel::{
    Ack, Deadline, DeadlineNotifier, Milestone, Notice, Page, PageResult, Report, Work,
    WorkCalendar, sha256,
};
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
        let rows=sqlx::query("SELECT id,matter_id,revision,title,(SELECT title FROM legal_matters WHERE id=d.matter_id) case_title,due_at,acked_at IS NOT NULL legacy,acknowledged_at IS NOT NULL AS acked,EXISTS(SELECT 1 FROM deadline_notifications WHERE deadline_id=d.id AND deadline_revision=d.revision AND missed_during_sleep=1 AND suppressed=0) missed FROM deadlines d WHERE active=1 AND kind='hard' AND (due_at,id)>(?,?) ORDER BY due_at,id LIMIT ?")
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
                    case_title: r.try_get("case_title")?,
                    id: r.try_get("id")?,
                    matter: r.try_get("matter_id")?,
                    revision: r.try_get("revision")?,
                    due: cal.display(due),
                    pre: cal.previous_reminder(due).map(|v| cal.display(v)),
                    title: r.try_get("title")?,
                    legacy_ack: r.try_get("legacy")?,
                    overdue: due <= now,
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
        let n=sqlx::query("UPDATE deadlines SET acknowledged_at=? WHERE id=? AND revision=? AND active=1 AND kind='hard' AND acknowledged_at IS NULL").bind(now).bind(&a.id).bind(a.revision).execute(&mut *tx).await?;
        if n.rows_affected() != 1 {
            return Err(Error::Conflict);
        }
        sqlx::query("UPDATE deadline_notifications SET acked_at=? WHERE deadline_id=? AND deadline_revision=?").bind(now).bind(&a.id).bind(a.revision).execute(&mut *tx).await?;
        event(&mut tx, a, "知悉", "", "", now).await?;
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
        self.revise(a, Some(new_id), due, "延期", now)
            .await
            .map(|_| ())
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
        let rows:Vec<(String,u32,i64)>=sqlx::query_as("SELECT id,revision,due_at FROM deadlines d WHERE active=1 AND kind='hard' AND EXISTS(SELECT 1 FROM legal_matters m WHERE m.id=d.matter_id AND m.state='open') AND coalesce(snooze_until,0)<=? ORDER BY due_at,id").bind(now).fetch_all(&mut *tx).await?;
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
        let pending:Vec<(String,u32,String,i64,bool)>=sqlx::query_as("SELECT id,revision,tier,scheduled_at,missed_during_sleep FROM deadline_notifications n JOIN deadlines d ON d.id=n.deadline_id AND d.revision=n.deadline_revision WHERE n.suppressed=0 AND n.delivered_at IS NULL AND d.active=1 AND coalesce(d.snooze_until,0)<=? AND EXISTS(SELECT 1 FROM legal_matters m WHERE m.id=d.matter_id AND m.state='open') ORDER BY scheduled_at,id").bind(now).fetch_all(&mut *tx).await?;
        tx.commit().await?;
        drop(w);
        for (id, revision, tier, scheduled, missed) in pending {
            // Don't hold the sole SQL writer during a native notification callback.
            let active:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM deadlines WHERE id=? AND revision=? AND active=1 AND EXISTS(SELECT 1 FROM legal_matters m WHERE m.id=deadlines.matter_id AND m.state='open') AND coalesce(snooze_until,0)<=?3 AND (SELECT slept_at FROM power_state) IS NULL)").bind(&id).bind(revision).bind(now).fetch_one(&self.readers).await?;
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
        self.new_deadline(title, explicit, "硬期限", due, now).await
    }
    pub async fn register_deadline(
        &self,
        id: &str,
        name: &str,
        due: i64,
        now: i64,
    ) -> Result<String> {
        let title: String = sqlx::query_scalar("SELECT title FROM legal_matters WHERE id=?")
            .bind(id)
            .fetch_one(&self.readers)
            .await?;
        self.new_deadline(&title, Some(id), name, due, now).await
    }
    async fn new_deadline(
        &self,
        title: &str,
        explicit: Option<&str>,
        name: &str,
        due: i64,
        now: i64,
    ) -> Result<String> {
        if name.trim().is_empty()
            || name.len() > 512
            || title.trim().is_empty()
            || title.len() > 256
            || due <= 0
        {
            return Err(Error::Input);
        }
        let mut w = self.writer.lock().await;
        let mut t = w.begin().await?;
        let id = super::work::uid(&mut t).await?;
        let matter = super::cases::resolve(&mut t, title, explicit, "local", now).await?;
        let r=sqlx::query("INSERT INTO deadlines(id,matter_id,source_key,revision,due_at,kind,active,title) SELECT ?1,id,?1,1,?2,'hard',1,?4 FROM legal_matters WHERE id=?3 AND state='open' AND owner='self'").bind(&id).bind(due).bind(&matter).bind(name).execute(&mut *t).await?;
        if r.rows_affected() != 1 {
            return Err(Error::Conflict);
        }
        event(
            &mut t,
            &Ack {
                id: id.clone(),
                revision: 1,
            },
            "登记",
            name,
            "",
            now,
        )
        .await?;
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

async fn event(
    c: &mut sqlx::SqliteConnection,
    a: &Ack,
    kind: &str,
    note: &str,
    evidence: &str,
    now: i64,
) -> Result<()> {
    sqlx::query("INSERT INTO deadline_events(deadline_id,revision,kind,note,evidence,at_ms) VALUES(?,?,?,?,?,?)")
 .bind(&a.id).bind(a.revision).bind(kind).bind(note).bind(evidence).bind(now).execute(&mut *c).await?;
    sqlx::query("UPDATE legal_matters SET updated_at=? WHERE id=(SELECT matter_id FROM deadlines WHERE id=?)").bind(now).bind(&a.id).execute(c).await?;
    Ok(())
}
fn note_ok(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 2048
}
impl Store {
    async fn revise(
        &self,
        a: &Ack,
        new_id: Option<&str>,
        due: i64,
        reason: &str,
        now: i64,
    ) -> Result<Report> {
        if due <= 0 || !note_ok(reason) {
            return Err(Error::Input);
        }
        let _guard = self.delivery.lock().await;
        let mut w = self.writer.lock().await;
        let mut t = w.begin().await?;
        let next = match new_id {
            Some(s) => s.to_string(),
            None => super::cases::random(&mut t).await?,
        };
        let old:i64=sqlx::query_scalar("SELECT due_at FROM deadlines WHERE id=? AND revision=? AND active=1 AND EXISTS(SELECT 1 FROM legal_matters WHERE id=deadlines.matter_id AND state='open')").bind(&a.id).bind(a.revision).fetch_optional(&mut *t).await?.ok_or(Error::Conflict)?;
        if old == due || new_id.is_some() && old > due {
            return Err(Error::Input);
        }
        sqlx::query("UPDATE deadlines SET active=0,status='superseded',resolution_note=?,resolved_at=? WHERE id=?").bind(reason).bind(now).bind(&a.id).execute(&mut *t).await?;
        sqlx::query("INSERT INTO deadlines(id,matter_id,work_item_id,source_key,revision,due_at,kind,active,title) SELECT ?,matter_id,work_item_id,source_key,revision+1,?,kind,1,title FROM deadlines WHERE id=?").bind(&next).bind(due).bind(&a.id).execute(&mut *t).await?;
        event(&mut t, a, "旧版停用", reason, "", now).await?;
        event(
            &mut t,
            &Ack {
                id: next.clone(),
                revision: a.revision + 1,
            },
            if old < due { "延期" } else { "提前纠错" },
            reason,
            "",
            now,
        )
        .await?;
        ledger::append(
            &mut t,
            now,
            "deadline.revise",
            sha256(&serde_json::to_vec(&(a, &next, due, reason))?),
        )
        .await?;
        t.commit().await?;
        Ok(Report::Id(next))
    }
    pub async fn lifecycle(&self, work: &Work, now: i64) -> Result<Report> {
        if let Work::ReviseDeadline { key, due, reason } = work {
            return self
                .revise(
                    key,
                    None,
                    due.parse().map_err(|_| Error::Input)?,
                    reason,
                    now,
                )
                .await;
        }
        let _guard = self.delivery.lock().await;
        let mut w = self.writer.lock().await;
        let mut t = w.begin().await?;
        let kind = match work {
            Work::ResolveDeadline {
                key,
                status,
                note,
                evidence,
            } if matches!(status.as_str(), "fulfilled" | "cancelled")
                && note_ok(note)
                && evidence.len() <= 2048 =>
            {
                let n=sqlx::query("UPDATE deadlines SET active=0,status=?,resolved_at=?,resolution_note=?,resolution_evidence=? WHERE id=? AND revision=? AND active=1 AND kind='hard'").bind(status).bind(now).bind(note).bind(evidence).bind(&key.id).bind(key.revision).execute(&mut *t).await?;
                if n.rows_affected() != 1 {
                    return Err(Error::Conflict);
                }
                event(
                    &mut t,
                    key,
                    if status == "fulfilled" {
                        "已履行"
                    } else {
                        "已取消"
                    },
                    note,
                    evidence,
                    now,
                )
                .await?;
                "deadline.resolve"
            }
            Work::SnoozeDeadline { key, until, reason } if note_ok(reason) => {
                let at = until.parse::<i64>().map_err(|_| Error::Input)?;
                if at <= now {
                    return Err(Error::Input);
                }
                let n=sqlx::query("UPDATE deadlines SET acknowledged_at=coalesce(acknowledged_at,?),snooze_until=?,snooze_reason=? WHERE id=? AND revision=? AND active=1 AND kind='hard'").bind(now).bind(at).bind(reason).bind(&key.id).bind(key.revision).execute(&mut *t).await?;
                if n.rows_affected() != 1 {
                    return Err(Error::Conflict);
                }
                event(&mut t, key, "静默", reason, until, now).await?;
                "deadline.snooze"
            }
            Work::CaseDisposition {
                matter_id,
                version,
                state,
                reason,
            } if note_ok(reason) => {
                let from: String = sqlx::query_scalar(
                    "SELECT state FROM legal_matters WHERE id=? AND owner='self' AND version=?",
                )
                .bind(matter_id)
                .bind(version)
                .fetch_optional(&mut *t)
                .await?
                .ok_or(Error::Conflict)?;
                if !matches!(
                    (from.as_str(), state.as_str()),
                    ("open", "closed" | "voided")
                        | ("closed", "archived")
                        | ("closed" | "archived" | "voided", "open")
                ) {
                    return Err(Error::Conflict);
                }
                if state != "open" {
                    let blocked:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM deadlines WHERE matter_id=?1 AND active=1 AND kind='hard') OR EXISTS(SELECT 1 FROM work_items WHERE matter_id=?1 AND followup=1 AND state NOT IN ('done','cancelled')) OR EXISTS(SELECT 1 FROM communications c JOIN review_packages p ON p.id=c.package_id JOIN evidence_manifests e ON e.digest=p.manifest_hash WHERE e.matter_id=?1 AND c.state IN ('queued','sending','unknown'))").bind(matter_id).fetch_one(&mut *t).await?;
                    if blocked {
                        return Err(Error::Conflict);
                    }
                }
                sqlx::query(
                    "UPDATE legal_matters SET state=?,updated_at=?,version=version+1 WHERE id=?",
                )
                .bind(state)
                .bind(now)
                .bind(matter_id)
                .execute(&mut *t)
                .await?;
                sqlx::query("INSERT INTO case_lifecycle_events(matter_id,version,kind,note,at_ms) VALUES(?,?,?,?,?)").bind(matter_id).bind(version+1).bind(state).bind(reason).bind(now).execute(&mut *t).await?;
                "case.disposition"
            }
            _ => return Err(Error::Input),
        };
        ledger::append(&mut t, now, kind, sha256(&serde_json::to_vec(work)?)).await?;
        t.commit().await?;
        Ok(Report::Done)
    }
    pub async fn timeline(&self, id: &str, after: u32) -> Result<Report> {
        let rows=sqlx::query("SELECT d.id,d.revision,d.title,d.due_at,d.status,coalesce(e.kind,'历史登记') kind,coalesce(e.note,'') note,coalesce(e.evidence,'') evidence,coalesce(e.at_ms,0) at_ms,d.active AND (e.seq IS NULL OR e.seq=(SELECT max(seq) FROM deadline_events WHERE deadline_id=d.id)) live,coalesce(e.seq,0) seq FROM deadlines d LEFT JOIN deadline_events e ON e.deadline_id=d.id WHERE matter_id=?1 AND d.kind='hard'
 UNION ALL SELECT '',version,'事项',0,'',kind,note,'',at_ms,0,seq FROM case_lifecycle_events WHERE matter_id=?1 ORDER BY live DESC,at_ms DESC,seq DESC,id LIMIT 50 OFFSET ?2").bind(id).bind(after).fetch_all(&self.readers).await?;
        let mut out = vec![];
        for r in rows {
            out.push(Milestone {
                key: Ack {
                    id: r.try_get("id")?,
                    revision: r.try_get("revision")?,
                },
                title: r.try_get("title")?,
                due: r.try_get::<i64, _>("due_at")?.to_string(),
                status: r.try_get("status")?,
                kind: r.try_get("kind")?,
                note: r.try_get("note")?,
                evidence: r.try_get("evidence")?,
                at: r.try_get::<i64, _>("at_ms")?.to_string(),
                active: r.try_get("live")?,
            });
        }
        Ok(Report::Timeline(out))
    }
}
