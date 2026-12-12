pub(crate) const CARDS_CTE: &str = "WITH cards AS (SELECT p.id,p.rowid k,CASE WHEN c.state='unknown' THEN '3' WHEN c.state='accepted' THEN '4' WHEN c.state='not_sent' OR r.decision IN ('needs_information','rejected') THEN '2' WHEN p.purpose='internal' AND r.id IS NULL THEN '0' WHEN p.purpose='external' THEN '1' ELSE '5' END bucket FROM review_packages p JOIN evidence_manifests e ON e.digest=p.manifest_hash JOIN legal_matters m ON m.id=e.matter_id LEFT JOIN review_records r ON r.package_id=p.id LEFT JOIN communications c ON c.review_id=r.id WHERE m.owner='self' AND (?1='' OR e.matter_id=?1) AND (?2='' OR p.rowid<CAST(?2 AS INTEGER)))";
use super::{Error, Result, Store, Vault, cases, dispatch, knowledge, ledger, work};
use lw_kernel::*;
use sqlx::{Connection, Row, SqliteConnection as Db};
fn case(r: &sqlx::sqlite::SqliteRow) -> Result<Case> {
    Ok(Case {
        info: cases::info(r)?,
        intake_at: r
            .try_get::<Option<i64>, _>("intake_at")?
            .map(|n| n.to_string()),
        updated_at: r
            .try_get::<Option<i64>, _>("updated_at")?
            .map(|n| n.to_string()),
        id: r.try_get("id")?,
        title: r.try_get("title")?,
        state: r.try_get("state")?,
        version: r.try_get("version")?,
        progress: r
            .try_get::<Option<String>, _>("progress")?
            .unwrap_or_default(),
        next: r.try_get::<Option<String>, _>("nxt")?.unwrap_or_default(),
        due: r.try_get::<Option<i64>, _>("due")?.map(|x| x.to_string()),
    })
}

pub(super) fn all() -> CaseFilter {
    CaseFilter {
        query: String::new(),
        category: String::new(),
        risk: String::new(),
        state: String::new(),
        start: String::new(),
        end: String::new(),
    }
}
pub(super) fn day(d: &str) -> Result<Option<i64>> {
    knowledge::instant((!d.is_empty()).then_some(d))
}
pub(super) async fn batch(
    c: &mut Db,
    q: &CaseFilter,
    cursor: &str,
    id: Option<&str>,
    n: usize,
) -> Result<(Vec<Case>, String)> {
    let start = day(&q.start)?;
    let end = day(&q.end)?.map(|d| d + 86400000);
    if matches!((start,end),(Some(a),Some(b)) if a>=b) {
        return Err(Error::Input);
    }
    let rows=sqlx::query("WITH found AS (
 SELECT m.*,printf('%020d',coalesce(updated_at,0))||':'||id pos,
 json_extract(confirmed_fields,'$.progress') progress,json_extract(confirmed_fields,'$.next') nxt,
 (SELECT min(due_at) FROM deadlines WHERE active=1 AND kind='hard' AND matter_id=m.id) due
 FROM legal_matters m WHERE owner='self' AND (?1='' OR instr(lower(title),lower(?1)) OR instr(lower(counterparty),lower(?1)) OR instr(lower(requester),lower(?1)) OR EXISTS(SELECT 1 FROM case_files WHERE matter_id=m.id AND instr(lower(filename),lower(?1))))
 AND (?2='' OR category=?2) AND (?3='' OR risk_level=?3) AND (?4='' OR state=?4) AND (?5 IS NULL OR intake_at>=?5) AND (?6 IS NULL OR intake_at<?6) AND (?7 IS NULL OR id=?7))
 SELECT * FROM found WHERE (?8='' OR pos<?8) ORDER BY pos DESC LIMIT ?9")
 .bind(q.query.trim()).bind(q.category.trim()).bind(&q.risk).bind(&q.state).bind(start).bind(end).bind(id).bind(cursor).bind(n as i64+1).fetch_all(c).await?;
    let mut items = vec![];
    let mut size = 0;
    for r in &rows {
        if items.len() == n {
            break;
        }
        let mut m = case(r)?;
        if id.is_none() {
            m.progress = m.progress.chars().take(360).collect();
            m.next = m.next.chars().take(360).collect();
            m.info.summary.clear();
        }
        size += serde_json::to_vec(&m)?.len();
        if size > 1200000 {
            if items.is_empty() {
                return Err(Error::Input);
            }
            break;
        }
        items.push(m)
    }
    let next = if items.len() < rows.len() {
        rows[items.len() - 1].try_get("pos")?
    } else {
        String::new()
    };
    Ok((items, next))
}
impl Store {
    pub async fn list_cases(&self, q: &CaseFilter, cursor: &str) -> Result<Report> {
        let (items, next) = batch(&mut *self.readers.acquire().await?, q, cursor, None, 20).await?;
        Ok(Report::Cases { items, next })
    }
    pub async fn case_letters(&self, id: &str, cursor: &str, now: i64) -> Result<Report> {
        let mut t = self.readers.begin().await?;
        let mut items = vec![];
        let mut size = 0;
        let mut next = cursor.to_string();
        loop {
            let rows=sqlx::query("SELECT mc.rowid pos,scope_id,message_id,revision FROM message_content mc WHERE EXISTS(SELECT 1 FROM evidence_links l WHERE l.identity_id=mc.identity_id AND l.revision=mc.revision AND l.message_id=mc.message_id AND l.matter_id=?1) AND (?2='' OR mc.rowid<CAST(?2 AS INTEGER)) ORDER BY mc.rowid DESC LIMIT 21").bind(id).bind(&next).fetch_all(&mut *t).await?;
            for r in &rows {
                if items.len() == 20 {
                    return Ok(Report::Letters { items, next });
                }
                let s = SourceRef {
                    scope: r.try_get("scope_id")?,
                    message: r.try_get("message_id")?,
                    revision: r.try_get("revision")?,
                };
                match work::letter(&mut t, &s, Some(id), now).await {
                    Ok(l) => {
                        size += serde_json::to_vec(&l)?.len();
                        if size > 1500000 {
                            if items.is_empty() {
                                return Err(Error::Input);
                            }
                            return Ok(Report::Letters { items, next });
                        }
                        items.push(l)
                    }
                    Err(Error::Denied) => (),
                    Err(e) => return Err(e),
                }
                next = r.get::<i64, _>("pos").to_string();
            }
            if rows.len() < 21 {
                return Ok(Report::Letters {
                    items,
                    next: String::new(),
                });
            }
        }
    }
    pub async fn list_reviews(&self, matter: &str, bucket: &str, cursor: &str) -> Result<Report> {
        let mut t = self.readers.begin().await?;
        let rows: Vec<(String, i64)> = sqlx::query_as(&format!(
            "{CARDS_CTE} SELECT id,k FROM cards WHERE ?3='' OR bucket=?3 ORDER BY k DESC LIMIT 21"
        ))
        .bind(matter)
        .bind(cursor)
        .bind(bucket)
        .fetch_all(&mut *t)
        .await?;
        let mut items = vec![];
        for (id, _) in rows.iter().take(20) {
            items.push(dispatch::card(&mut t, id).await?)
        }
        let next = if rows.len() > 20 {
            rows[19].1.to_string()
        } else {
            String::new()
        };
        Ok(Report::Reviews { items, next })
    }
}
pub(super) fn cell(s: &str, csv: bool) -> String {
    let s = s.replace(['\n', '\r'], " ");
    if csv {
        let guard = if s.trim_start().starts_with(['=', '+', '-', '@']) {
            "'"
        } else {
            ""
        };
        format!("\"{guard}{}\"", s.replace('"', "\"\""))
    } else {
        s.replace('\\', "\\\\")
            .replace('|', "\\|")
            .replace('<', "\\<")
            .replace('>', "\\>")
    }
}
fn when(v: Option<i64>) -> String {
    v.and_then(|v| time::OffsetDateTime::from_unix_timestamp(v.div_euclid(1000) + 28800).ok())
        .map(|t| {
            format!(
                "{} {:02}:{:02}:{:02}",
                t.date(),
                t.hour(),
                t.minute(),
                t.second()
            )
        })
        .unwrap_or_default()
}
impl Store {
    pub async fn export_register(
        &self,
        v: &Vault,
        q: &CaseFilter,
        format: &str,
        redact: bool,
        now: i64,
    ) -> Result<Report> {
        if !matches!(format, "csv" | "md") {
            return Err(Error::Input);
        }
        let csv = format == "csv";
        let header = [
            "事项编号",
            "标题",
            "受理时间（上海）",
            "渠道",
            "业务方",
            "相对方",
            "类别",
            "风险",
            "状态",
            "合同系列",
            "原稿版本",
            "审查轮次",
            "首次有据外发（上海）",
            "响应核对",
        ];
        let mut out = if csv {
            format!("\u{feff}{}\r\n", header.join(","))
        } else {
            format!(
                "# 法务受理台账\n\n按事项编号计件，上海时间。合同系列按合同类事项中案卷系列去重，轮次按成功的非回放合同审查运行计，未知留空。\n\n|{}|\n|{}\n",
                header.join("|"),
                "---|".repeat(header.len())
            )
        };
        let mut r = Register {
            handle: String::new(),
            hash: String::new(),
            total: 0,
            series: 0,
            rounds: 0,
            responded: 0,
            unanswered: 0,
            unknown: 0,
        };
        let mut t = self.readers.begin().await?;
        let mut cursor = String::new();
        loop {
            let (rows, next) = batch(&mut t, q, &cursor, None, 50).await?;
            for m in rows {
                let Metrics {
                    series,
                    versions,
                    rounds,
                    first,
                    pending,
                    ..
                } = metrics(&mut t, &m.id).await?;
                let state = if first.is_some() {
                    r.responded += 1;
                    "有据"
                } else if pending > 0 || m.intake_at.is_none() {
                    r.unknown += 1;
                    "待核实"
                } else {
                    r.unanswered += 1;
                    "未响应"
                };
                r.total += 1;
                let legacy = m.intake_at.is_none();
                let contract = m.info.category.contains("合同") || m.info.category.contains("协议");
                if contract {
                    r.series += series
                }
                r.rounds += rounds;
                let field = |s: String| if redact { String::new() } else { s };
                let row = [
                    if redact {
                        hex::encode(sha256(m.id.as_bytes()))[..16].to_string()
                    } else {
                        m.id
                    },
                    field(m.title),
                    when(m.intake_at.and_then(|s| s.parse().ok())),
                    m.info.source_channel,
                    field(m.info.requester),
                    field(m.info.counterparty),
                    m.info.category,
                    m.info.risk_level,
                    m.state,
                    if contract {
                        series.to_string()
                    } else {
                        String::new()
                    },
                    if legacy && versions == 0 {
                        String::new()
                    } else {
                        versions.to_string()
                    },
                    if legacy && rounds == 0 {
                        String::new()
                    } else {
                        rounds.to_string()
                    },
                    when(first),
                    state.into(),
                ];
                let values = row.iter().map(|s| cell(s, csv)).collect::<Vec<_>>();
                if csv {
                    out.push_str(&values.join(","));
                    out.push_str("\r\n")
                } else {
                    out.push('|');
                    out.push_str(&values.join("|"));
                    out.push_str("|\n")
                }
            }
            if next.is_empty() {
                break;
            }
            cursor = next;
        }
        t.commit().await?;
        if !csv {
            out.push_str(&format!("\n共 {} 件，合同 {} 系列，成功审查 {} 轮。有据响应 {} 件，未响应 {} 件，待核实 {} 件。\n",r.total,r.series,r.rounds,r.responded,r.unanswered,r.unknown))
        }
        (r.handle, r.hash) = self.publish_register(v, &out, format, now).await?;
        Ok(Report::Register(r))
    }
    pub(super) async fn publish_register(
        &self,
        v: &Vault,
        out: &str,
        format: &str,
        now: i64,
    ) -> Result<(String, String)> {
        let hash = v.put(out.as_bytes()).map_err(|_| Error::Invalid)?;
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        sqlx::query("INSERT OR IGNORE INTO blobs(sha256,byte_size,created_at) VALUES(?,?,?)")
            .bind(hash.as_slice())
            .bind(out.len() as i64)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        ledger::append(&mut tx, now, &format!("register.{format}"), hash).await?;
        tx.commit().await?;
        let hex = hex::encode(hash);
        Ok((format!("register.{format}.{hex}"), hex))
    }
}

// Shared by the paginated register export and management summaries.
// A receipt without a dispatch time cannot establish a first response.
pub(super) struct Metrics {
    pub series: u32,
    pub versions: u32,
    pub rounds: u32,
    pub exports: u32,
    pub first: Option<i64>,
    pub pending: u32,
}
pub(super) async fn metrics(c: &mut Db, id: &str) -> Result<Metrics> {
    let row=sqlx::query("SELECT
 (SELECT count(DISTINCT series_id) FROM case_files WHERE matter_id=?1 AND source_kind NOT IN ('wechat_paste','email_body')) series,
 (SELECT count(*) FROM case_files WHERE matter_id=?1) versions,
 (SELECT count(*) FROM local_opinions o JOIN agent_runs r ON r.id=o.run_id JOIN evidence_manifests e ON e.digest=r.manifest_hash WHERE e.matter_id=?1 AND r.state='succeeded' AND o.replayed=0 AND json_extract(o.question_json,'$.stage')='contract_review') rounds,
 (SELECT count(*) FROM redline_exports WHERE matter_id=?1) exports,
 min(CASE WHEN c.state='accepted' AND length(trim(c.receipt))>0 THEN c.dispatched_at END) first,
 count(CASE WHEN c.state IN ('unknown','sending','queued','accepted') THEN 1 END) pending
 FROM communications c JOIN review_packages p ON c.package_id=p.id JOIN evidence_manifests e ON e.digest=p.manifest_hash WHERE e.matter_id=?1").bind(id).fetch_one(c).await?;
    Ok(Metrics {
        series: row.try_get("series")?,
        versions: row.try_get("versions")?,
        rounds: row.try_get("rounds")?,
        exports: row.try_get("exports")?,
        first: row.try_get("first")?,
        pending: row.try_get("pending")?,
    })
}
