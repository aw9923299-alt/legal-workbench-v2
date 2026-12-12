pub(crate) const INBOX_CTE: &str = "WITH inbox AS (SELECT mc.*,coalesce(t.status,CASE WHEN EXISTS(SELECT 1 FROM message_attachments a WHERE a.identity_id=mc.identity_id AND a.message_id=mc.message_id AND a.revision=mc.revision AND download_state!='ready') THEN 'attention' ELSE 'pending' END) bucket,printf('%020d',mc.source_time)||':'||mc.scope_id||':'||mc.message_id AS k FROM message_content mc JOIN sync_scopes sc USING(scope_id,identity_id) JOIN identities i USING(identity_id) JOIN messages r USING(identity_id,message_id,revision) LEFT JOIN triage t USING(identity_id,message_id,revision) WHERE i.state='active' AND sc.state='allowed' AND r.recalled_at IS NULL AND mc.revision=(SELECT max(revision) FROM messages v WHERE v.identity_id=mc.identity_id AND v.message_id=mc.message_id) AND NOT EXISTS(SELECT 1 FROM message_tombstones b WHERE b.identity_id=mc.identity_id AND b.message_id IN(mc.message_id,mc.root_id,mc.parent_id)))";
use super::{Error, Result, Store, access::resolve, dispatch, ledger};
use lw_kernel::*;
use serde_json::json;
use sqlx::{Connection, Row, SqliteConnection as Db};

use super::cases;
pub(super) fn require(cond: bool) -> Result<()> {
    cond.then_some(()).ok_or(Error::Conflict)
}
pub(super) async fn uid(c: &mut Db) -> Result<String> {
    Ok(
        sqlx::query_scalar("SELECT printf('w%016x',coalesce(max(seq),0)+1) FROM audit_events")
            .fetch_one(c)
            .await?,
    )
}
pub(super) async fn letter(
    c: &mut Db,
    s: &SourceRef,
    matter: Option<&str>,
    now: i64,
) -> Result<Letter> {
    let m = resolve(c, s, matter).await?;
    let r=sqlx::query("SELECT sc.*,mc.source_time,t.status,ca.matter_id FROM message_content mc JOIN sync_scopes sc USING(scope_id,identity_id) LEFT JOIN triage t USING(identity_id,message_id,revision) LEFT JOIN message_candidates ca ON ca.id=t.candidate_id WHERE scope_id=? AND message_id=? AND revision=?").bind(&s.scope).bind(&s.message).bind(s.revision).fetch_one(c).await?;
    let at: i64 = r.try_get("source_time")?;
    let conversation: String = r.try_get("conversation_id")?;
    let target = Recipient {
        source: s.clone(),
        kind: r.try_get("chat_kind")?,
        name: r.try_get("display_name")?,
        target_type: "reply".into(),
        tail: conversation
            .chars()
            .rev()
            .take(8)
            .collect::<String>()
            .chars()
            .rev()
            .collect(),
        conversation,
    };
    let message = Message {
        body: m.body,
        source: s.clone(),
        materials: m.materials.into_iter().map(|x| x.0).collect(),
    };
    let status = r
        .try_get::<Option<String>, _>("status")?
        .unwrap_or_else(|| {
            if message.materials.iter().any(|a| !a.available) {
                "attention"
            } else {
                "pending"
            }
            .into()
        });
    Ok(Letter {
        message,
        target,
        status,
        at: at.to_string(),
        old: at < now - r.try_get::<i64, _>("backfill_days")? * 86400000,
        matter: r.try_get("matter_id")?,
    })
}
pub(super) async fn unchanged(c: &mut Db, s: &SourceRef) -> Result<()> {
    let changed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM message_spot_checks t JOIN sync_scopes sc USING(identity_id) WHERE sc.scope_id=? AND message_id=? AND revision=? AND outcome IN ('changed','recalled'))").bind(&s.scope).bind(&s.message).bind(s.revision).fetch_one(&mut *c).await?;
    require(!changed)
}
pub(super) async fn checked(c: &mut Db, s: &SourceRef, now: i64) -> Result<()> {
    unchanged(c, s).await?;
    let l = letter(c, s, None, now).await?;
    if !l.old {
        return Ok(());
    }
    let ok:bool=sqlx::query_scalar("SELECT coalesce((SELECT outcome IN('matched','manual') AND checked_at BETWEEN ?1-300000 AND ?1 AND sc.scope_version=t.scope_version FROM message_spot_checks t JOIN sync_scopes sc USING(identity_id) WHERE sc.scope_id=?2 AND message_id=?3 AND revision=?4 ORDER BY t.id DESC LIMIT 1),0)").bind(now).bind(&s.scope).bind(&s.message).bind(s.revision).fetch_one(c).await?;
    if ok { Ok(()) } else { Err(Error::SpotRequired) }
}
impl Store {
    pub async fn checked(&self, s: &SourceRef, now: i64) -> Result<()> {
        let mut r = self.readers.acquire().await?;
        checked(&mut r, s, now).await
    }
    pub async fn source(&self, s: &SourceRef, now: i64) -> Result<(Letter, String)> {
        let mut r = self.readers.acquire().await?;
        let l = letter(&mut r, s, None, now).await?;
        let account: String =
            sqlx::query_scalar("SELECT lower(hex(identity_id)) FROM sync_scopes WHERE scope_id=?")
                .bind(&s.scope)
                .fetch_one(&mut *r)
                .await?;
        Ok((l, account))
    }
    pub async fn spot(&self, s: &SourceRef, remote: Option<&Incoming>, now: i64) -> Result<Report> {
        let mut w = self.writer.lock().await;
        let mut t = w.begin().await?;
        let m = resolve(&mut t, s, None).await?;
        let mut after = String::new();
        let outcome = if let Some(item) = remote {
            require(item.id == s.message)?;
            if item.recalled {
                after = "原消息已撤回".into();
                "recalled"
            } else if item.body != m.body {
                after = item.body.clone();
                "changed"
            } else {
                "matched"
            }
        } else {
            "manual"
        };
        sqlx::query("INSERT INTO message_spot_checks(identity_id,message_id,revision,checked_at,outcome,scope_version) SELECT identity_id,?,?,?,?,scope_version FROM sync_scopes WHERE scope_id=?").bind(&s.message).bind(s.revision).bind(now).bind(outcome).bind(&s.scope).execute(&mut *t).await?;
        if outcome == "recalled" {
            sqlx::query("INSERT OR IGNORE INTO message_tombstones VALUES(?,?,?,'spot')")
                .bind(&m.identity)
                .bind(&s.message)
                .bind(now)
                .execute(&mut *t)
                .await?;
        }
        if outcome == "changed" {
            sqlx::query("UPDATE messages SET access_version=access_version+1 WHERE identity_id=? AND message_id=? AND revision=?").bind(&m.identity).bind(&s.message).bind(s.revision).execute(&mut *t).await?;
        }
        ledger::append(
            &mut t,
            now,
            &format!("message.spot.{outcome}"),
            sha256(&serde_json::to_vec(&(s, &after))?),
        )
        .await?;
        t.commit().await?;
        Ok(if matches!(outcome, "changed" | "recalled") {
            Report::Difference {
                before: m.body,
                after,
            }
        } else {
            Report::Done
        })
    }
    pub async fn desk(&self, api: bool) -> Result<Desk> {
        let mut t = self.readers.begin().await?;
        let (cases, _) =
            super::register::batch(&mut t, &super::register::all(), "", None, 8).await?;
        let (proposals, _) = proposal_page(&mut t, "", "").await?;
        Ok(Desk {
            cases,
            reviews: dispatch::cards(&mut t, None).await?,
            proposals,
            api,
            inbox_counts: sqlx::query_as(&format!(
                "{INBOX_CTE} SELECT bucket,count(*) FROM inbox GROUP BY bucket"
            ))
            .fetch_all(&mut *t)
            .await?,
            review_counts: sqlx::query_as(&format!(
                "{} SELECT bucket,count(*) FROM cards GROUP BY bucket",
                super::register::CARDS_CTE
            ))
            .bind("")
            .bind("")
            .fetch_all(&mut *t)
            .await?,
        })
    }
    pub async fn inbox(&self, filter: &str, cursor: &str, now: i64) -> Result<Report> {
        let mut t = self.readers.begin().await?;
        let rows=sqlx::query(&format!("{INBOX_CTE} SELECT * FROM inbox WHERE (?1='' OR bucket=?1) AND (?2='' OR k<?2) ORDER BY k DESC LIMIT 21")).bind(filter).bind(cursor).fetch_all(&mut *t).await?;
        let mut next = if rows.len() > 20 {
            rows[19].try_get("k")?
        } else {
            String::new()
        };
        let mut items = vec![];
        let mut bytes = 0;
        for (i, r) in rows.iter().take(20).enumerate() {
            let s = SourceRef {
                scope: r.try_get("scope_id")?,
                message: r.try_get("message_id")?,
                revision: r.try_get("revision")?,
            };
            let l = letter(&mut t, &s, None, now).await?;
            bytes += serde_json::to_vec(&l)?.len();
            if bytes > 1500000 {
                if i == 0 {
                    return Err(Error::Input);
                }
                next = rows[i - 1].try_get("k")?;
                break;
            }
            items.push(l)
        }
        Ok(Report::Inbox { items, next })
    }
    pub async fn dossier(&self, id: &str, now: i64) -> Result<Dossier> {
        let mut t = self.readers.begin().await?;
        let mut actions = vec![];
        let item = super::register::batch(&mut t, &super::register::all(), "", Some(id), 1)
            .await?
            .0
            .pop();
        for r in sqlx::query("SELECT *,(SELECT json_group_array(requires) FROM work_item_dependencies WHERE item=w.id) deps FROM work_items w WHERE matter_id=? ORDER BY priority,id").bind(id).fetch_all(&mut *t).await?{
 actions.push(ActionItem{planned_at:r.try_get::<Option<i64>,_>("planned_at")?.map(|x|x.to_string()),id:r.try_get("id")?,label:r.try_get("label")?,state:r.try_get("state")?,priority:r.try_get("priority")?,requires:serde_json::from_str(r.try_get("deps")?)?})}
        let _ = now;
        Ok(Dossier {
            item,
            files: cases::files(&mut t, id).await?,
            actions,
            letters: vec![],
        })
    }
    pub async fn change(&self, work: &Work, now: i64) -> Result<Report> {
        let mut w = self.writer.lock().await;
        let mut t = w.begin().await?;
        let uid = uid(&mut t).await?;
        let result = match work {
            Work::Triage {
                matter_id,
                source: s,
                choice,
                title,
                changes,
            } => {
                let m = resolve(&mut t, s, None).await?;
                let linked = matches!(choice.as_str(), "create" | "link" | "propose");
                let matter = if choice == "create" {
                    Some(cases::create(&mut t, title, "feishu", now).await?)
                } else if linked {
                    Some(
                        cases::lookup(&mut t, title, matter_id.as_deref())
                            .await?
                            .ok_or(Error::Conflict)?,
                    )
                } else {
                    None
                };
                if let Some(id) = &matter {
                    sqlx::query("INSERT OR IGNORE INTO evidence_links VALUES(?,?,?,?,'confirmed')")
                        .bind(&m.identity)
                        .bind(&s.message)
                        .bind(s.revision)
                        .bind(id)
                        .execute(&mut *t)
                        .await?;
                } else {
                    require(matches!(choice.as_str(), "read" | "ignore"))?
                }
                let frozen = serde_json::to_string(&(s, sha256(m.body.as_bytes()), &matter, &uid))?;
                let digest = sha256(frozen.as_bytes());
                sqlx::query("INSERT INTO evidence_manifests VALUES(?,?,?,?,?)")
                    .bind(digest.as_slice())
                    .bind(&m.identity)
                    .bind(&matter)
                    .bind(frozen)
                    .bind(now)
                    .execute(&mut *t)
                    .await?;
                sqlx::query("INSERT INTO message_candidates VALUES(?,?,?,?,1)")
                    .bind(&uid)
                    .bind(digest.as_slice())
                    .bind(&matter)
                    .bind(if choice == "ignore" {
                        "ignored"
                    } else {
                        "confirmed"
                    })
                    .execute(&mut *t)
                    .await?;
                sqlx::query("INSERT INTO triage VALUES(?,?,?,?,?)")
                    .bind(&m.identity)
                    .bind(&s.message)
                    .bind(s.revision)
                    .bind(&uid)
                    .bind(match choice.as_str() {
                        "propose" => "supplement",
                        "ignore" => "ignored",
                        _ => "processed",
                    })
                    .execute(&mut *t)
                    .await
                    .map_err(|_| Error::Conflict)?;
                if choice == "propose" {
                    require(has_patch(changes))?;
                    sqlx::query("INSERT INTO matter_update_proposals(id,candidate_id,matter_id,base_version,changes) SELECT ?1,?1,id,version,?2 FROM legal_matters WHERE id=?3").bind(&uid).bind(serde_json::to_string(changes)?).bind(&matter).execute(&mut *t).await?;
                }
                Report::Id(if choice == "propose" {
                    uid
                } else {
                    matter.unwrap_or(uid)
                })
            }
            Work::Proposal {
                id,
                version,
                choice,
                changes,
            } => {
                let (matter,base,current,candidate):(String,u32,u32,String)=sqlx::query_as("SELECT matter_id,base_version,m.version,candidate_id FROM matter_update_proposals p JOIN legal_matters m ON m.id=p.matter_id WHERE p.id=? AND p.state='pending' AND p.version=? AND m.state='open' AND m.owner='self'").bind(id).bind(version).fetch_optional(&mut *t).await?.ok_or(Error::Conflict)?;
                let state = match choice.as_str() {
                    "close" => "closed",
                    "reject" => "rejected",
                    "rebuild" => {
                        sqlx::query("INSERT INTO matter_update_proposals(id,candidate_id,matter_id,base_version,changes) VALUES(?,?,?,?,?)").bind(&uid).bind(&candidate).bind(&matter).bind(current).bind(serde_json::to_string(changes)?).execute(&mut *t).await?;
                        "superseded"
                    }
                    "approve" => {
                        require(base == current)?;
                        let mut patch = json!({});
                        let mut n = 0;
                        for (k, v) in [("progress", &changes.progress), ("next", &changes.next)] {
                            if !v.trim().is_empty() {
                                patch[k] = json!(v);
                                n += 1
                            }
                        }
                        require(has_patch(changes))?;
                        for s in [
                            &changes.category,
                            &changes.requester,
                            &changes.risk_level,
                            &changes.counterparty,
                        ]
                        .into_iter()
                        .flatten()
                        {
                            require(!s.trim().is_empty() && s.len() <= 256)?
                        }
                        if let Some(level) = &changes.risk_level {
                            require(matches!(level.as_str(), "高" | "中" | "低" | "重大"))?
                        }
                        sqlx::query("UPDATE legal_matters SET category=coalesce(?,category),requester=coalesce(?,requester),counterparty=coalesce(?,counterparty),risk_level=coalesce(?,risk_level) WHERE id=? AND version=? AND owner='self'").bind(&changes.category).bind(&changes.requester).bind(&changes.counterparty).bind(&changes.risk_level).bind(&matter).bind(base).execute(&mut *t).await?;
                        for a in changes.new_actions.iter().flatten() {
                            require(!a.trim().is_empty() && a.len() <= 512)?;
                            let id = cases::random(&mut t).await?;
                            sqlx::query("INSERT INTO work_items(id,matter_id,state,owner,version,label) VALUES(?,?,'open','self',1,?)").bind(id).bind(&matter).bind(a).execute(&mut *t).await?;
                        }
                        for d in changes.new_deadlines.iter().flatten() {
                            let due = d.due.parse::<i64>().map_err(|_| Error::Input)?;
                            require(!d.title.trim().is_empty() && d.title.len() <= 256 && due > 0)?;
                            let id = cases::random(&mut t).await?;
                            sqlx::query("INSERT INTO deadlines(id,matter_id,source_key,revision,due_at,kind,active,title) VALUES(?1,?2,?1,1,?3,'hard',1,?4)").bind(&id).bind(&matter).bind(due).bind(&d.title).execute(&mut *t).await?;
                        }
                        sqlx::query("UPDATE matter_update_proposals SET changes=? WHERE id=?")
                            .bind(serde_json::to_string(changes)?)
                            .bind(id)
                            .execute(&mut *t)
                            .await?;

                        sqlx::query("UPDATE legal_matters SET version=version+1,confirmed_fields=json_patch(confirmed_fields,?),updated_at=? WHERE id=? AND version=?").bind(patch.to_string()).bind(now).bind(&matter).bind(base).execute(&mut *t).await?;
                        if n == 2 {
                            "approved"
                        } else {
                            "partially_approved"
                        }
                    }
                    _ => return Err(Error::Input),
                };
                sqlx::query(
                    "UPDATE matter_update_proposals SET state=?,version=version+1 WHERE id=?",
                )
                .bind(state)
                .bind(id)
                .execute(&mut *t)
                .await?;
                if state != "superseded" {
                    sqlx::query("UPDATE triage SET status='processed' WHERE candidate_id=?")
                        .bind(candidate)
                        .execute(&mut *t)
                        .await?;
                }
                Report::Id(uid)
            }
            Work::Action {
                matter,
                item,
                op,
                value,
            } => {
                require(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM legal_matters WHERE id=? AND state='open' AND owner='self')").bind(matter).fetch_one(&mut *t).await?)?;
                if op != "add" {
                    require(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM work_items WHERE id=? AND matter_id=? AND state NOT IN ('done','cancelled'))").bind(item).bind(matter).fetch_one(&mut *t).await?)?
                }
                match op.as_str() {
                    "add" if value.len() <= 2048 && !value.trim().is_empty() => {
                        sqlx::query("INSERT INTO work_items(id,matter_id,state,owner,version,label) VALUES(?,?,'open','self',1,?)").bind(&uid).bind(matter).bind(value).execute(&mut *t).await?;
                    }
                    "edit" if !value.trim().is_empty() && value.len() <= 2048 => {
                        sqlx::query("UPDATE work_items SET label=?,version=version+1 WHERE id=?")
                            .bind(value)
                            .bind(item)
                            .execute(&mut *t)
                            .await?;
                    }
                    "plan" => {
                        let plan = if value.is_empty() {
                            None
                        } else {
                            Some(value.parse::<i64>().map_err(|_| Error::Input)?)
                        };
                        sqlx::query(
                            "UPDATE work_items SET planned_at=?,version=version+1 WHERE id=?",
                        )
                        .bind(plan)
                        .bind(item)
                        .execute(&mut *t)
                        .await?;
                    }
                    "remove" => {
                        require(
                            sqlx::query(
                                "DELETE FROM work_item_dependencies WHERE item=? AND requires=?",
                            )
                            .bind(item)
                            .bind(value)
                            .execute(&mut *t)
                            .await?
                            .rows_affected()
                                == 1,
                        )?;
                    }
                    "cancel" if !value.trim().is_empty() => {
                        require(sqlx::query("UPDATE work_items SET state='cancelled',version=version+1 WHERE id=? AND NOT EXISTS(SELECT 1 FROM work_item_dependencies WHERE requires=?)").bind(item).bind(item).execute(&mut *t).await.map_err(|_|Error::Conflict)?.rows_affected()==1)?;
                    }
                    "depend" => {
                        require(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM work_items WHERE id=? AND state IN ('open','blocked'))").bind(value).fetch_one(&mut *t).await?)?;
                        sqlx::query("INSERT INTO work_item_dependencies VALUES(?,?,?)")
                            .bind(item)
                            .bind(value)
                            .bind(matter)
                            .execute(&mut *t)
                            .await
                            .map_err(|_| Error::Conflict)?;
                    }
                    "priority" => {
                        let v = value.parse::<u32>().map_err(|_| Error::Input)?;
                        require((1..=3).contains(&v))?;
                        sqlx::query(
                            "UPDATE work_items SET priority=?,version=version+1 WHERE id=?",
                        )
                        .bind(v)
                        .bind(item)
                        .execute(&mut *t)
                        .await?;
                        sqlx::query("INSERT INTO work_item_priority_confirmations(item,priority,actor,at_ms) VALUES(?,?,'self',?)").bind(item).bind(v).bind(now).execute(&mut *t).await?;
                    }
                    "resume" | "done" => {
                        let n=sqlx::query("UPDATE work_items SET state=?,version=version+1 WHERE id=? AND state=?").bind(if op=="resume"{"open"}else{"done"}).bind(item).bind(if op=="resume"{"blocked"}else{"open"}).execute(&mut *t).await.map_err(|_|Error::Conflict)?;
                        require(n.rows_affected() == 1)?;
                    }
                    _ => return Err(Error::Input),
                }
                Report::Id(uid)
            }
            _ => return Err(Error::Input),
        };
        if let Work::Action {
            matter,
            item,
            op,
            value,
        } = work
        {
            let ref_id = match &result {
                Report::Id(i) if item.is_empty() => i,
                _ => item,
            };
            sqlx::query("INSERT INTO case_lifecycle_events(matter_id,version,kind,note,at_ms) SELECT matter_id,version,?,label||' '||?,? FROM work_items WHERE id=?").bind(format!("行动 {op}")).bind(value).bind(now).bind(ref_id).execute(&mut *t).await?;
            sqlx::query("UPDATE legal_matters SET updated_at=? WHERE id=?")
                .bind(now)
                .bind(matter)
                .execute(&mut *t)
                .await?;
        }
        ledger::append(
            &mut t,
            now,
            match work {
                Work::Action { .. } => "action.change",
                Work::Proposal { .. } => "proposal.change",
                _ => "message.triage",
            },
            sha256(&serde_json::to_vec(work)?),
        )
        .await?;
        t.commit().await?;
        Ok(result)
    }
}

async fn proposal_page(t: &mut Db, id: &str, after: &str) -> Result<(Vec<Proposal>, String)> {
    let mut proposals = vec![];
    for r in sqlx::query(
            "SELECT * FROM matter_update_proposals WHERE state='pending' AND (?1='' OR matter_id=?1) AND (?2='' OR id<?2) ORDER BY id DESC LIMIT 13",
        )
        .bind(id).bind(after).fetch_all(&mut *t)
        .await?
        {
            proposals.push(Proposal {
                id: r.try_get("id")?,
                matter: r.try_get("matter_id")?,
                changes: serde_json::from_str(r.try_get("changes")?)?,
                base: r.try_get("base_version")?,
                version: r.try_get("version")?,
            })
        }

    let next = if proposals.len() > 12 {
        proposals.pop();
        proposals[11].id.clone()
    } else {
        String::new()
    };
    Ok((proposals, next))
}
impl Store {
    pub async fn proposals(&self, id: &str, after: &str) -> Result<Report> {
        let (items, next) = proposal_page(&mut *self.readers.acquire().await?, id, after).await?;
        Ok(Report::Proposals { items, next })
    }
}

fn has_patch(c: &Changes) -> bool {
    !c.progress.trim().is_empty()
        || !c.next.trim().is_empty()
        || c.category.is_some()
        || c.requester.is_some()
        || c.risk_level.is_some()
        || c.counterparty.is_some()
        || c.new_actions.as_ref().is_some_and(|v| !v.is_empty())
        || c.new_deadlines.as_ref().is_some_and(|v| !v.is_empty())
}
