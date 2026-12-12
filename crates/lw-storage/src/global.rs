use super::{Error, Result, Store, Vault, register, zh};
use lw_kernel::{GlobalHit, Report, SummaryReport, sha256};
use sqlx::Row;
use std::collections::BTreeMap;

// Filter before ranking, so even totals never reveal a hidden source.
const SEARCH: &str = r#"
WITH visible AS MATERIALIZED (
 SELECT mc.*,s.display_name FROM message_content mc JOIN identities i USING(identity_id)
 JOIN sync_scopes s USING(identity_id,scope_id) JOIN messages r USING(identity_id,message_id,revision)
 WHERE i.state='active' AND i.identity_kind='feishu_personal' AND s.state='allowed'
 AND mc.revision=(SELECT max(revision) FROM messages x WHERE x.identity_id=mc.identity_id AND x.message_id=mc.message_id)
 AND NOT EXISTS(SELECT 1 FROM messages x WHERE x.identity_id=mc.identity_id AND x.message_id IN(mc.message_id,mc.root_id,mc.parent_id) AND x.recalled_at IS NOT NULL)
 AND NOT EXISTS(SELECT 1 FROM message_tombstones x WHERE x.identity_id=mc.identity_id AND x.message_id IN(mc.message_id,mc.root_id,mc.parent_id))
 AND NOT EXISTS(SELECT 1 FROM message_content x WHERE x.identity_id=mc.identity_id AND x.message_id IN(mc.message_id,mc.root_id,mc.parent_id) AND x.scope_id!=mc.scope_id)
), owned AS (
 SELECT rowid rid,* FROM legal_matters WHERE owner='self'
), packets AS (
 SELECT p.id,p.purpose,p.target_json,p.rowid rid,e.matter_id,m.title,l.opinion_json,l.question_json,
 coalesce(c.state,r.decision,'待复核') decision,r.reason FROM review_packages p
 JOIN evidence_manifests e ON p.manifest_hash=e.digest JOIN owned m ON m.id=e.matter_id
 LEFT JOIN local_opinions l ON l.package_id=p.id LEFT JOIN review_records r ON r.package_id=p.id
 LEFT JOIN communications c ON c.package_id=p.id
 WHERE (e.identity_id=zeroblob(16) OR EXISTS(SELECT 1 FROM identities i WHERE i.identity_id=e.identity_id AND i.state='active'))
 AND NOT EXISTS(SELECT 1 FROM evidence_links a WHERE a.matter_id=e.matter_id AND NOT EXISTS(
 SELECT 1 FROM visible v WHERE v.identity_id=a.identity_id AND v.message_id=a.message_id AND v.revision=a.revision))
), kb AS (
 SELECT v.id,v.title,v.rowid rid,CASE WHEN superseded_at IS NOT NULL OR pool='historical_only' THEN '历史'
 WHEN pool='verified_current' THEN CASE WHEN role='formal' AND category IN ('company_policy','business_rule','statute') AND valid_from<=?5 AND (valid_until IS NULL OR valid_until>?5) AND length(trim(verified_by))>0 THEN '现行有效' ELSE '历史' END
 WHEN category='contract_template' THEN '模板' WHEN category='internal_precedent' THEN '先例' ELSE '待核' END label
 FROM knowledge_versions v WHERE subject='self' AND jurisdiction='CN' AND access_scope='local' AND available=1 AND restricted=0
), hits(domain,id,matter,label,title,body,ordinal,sortkey) AS (
 SELECT '事项',m.id,m.id,coalesce(nullif(trim(m.category),''),'事项'),m.title,
 m.title||' '||coalesce(m.counterparty,'')||' '||coalesce(m.requester,'')||' '||coalesce(json_extract(m.confirmed_fields,'$.progress'),''),0,m.rid
 FROM matter_fts JOIN owned m ON m.rid=matter_fts.rowid WHERE matter_fts MATCH ?1
 UNION ALL
 SELECT '案卷原件',f.file_id,f.matter_id,'V'||f.version_no||' · 第'||s.ordinal||'段',m.title||' / '||f.filename,s.body,s.ordinal,s.rowid
 FROM case_file_chunks JOIN case_segments s ON s.rowid=case_file_chunks.rowid JOIN case_files f USING(file_id) JOIN owned m ON m.id=f.matter_id WHERE case_file_chunks MATCH ?1
 UNION ALL
 SELECT '飞书来信',message_id,scope_id,'飞书',display_name,body,revision,source_time FROM visible
 UNION ALL
 SELECT '知识与先例',k.id,'',k.label,k.title,c.text_content,c.chunk_index+1,k.rid
 FROM knowledge_chunks_fts JOIN knowledge_chunks c ON c.row_id=knowledge_chunks_fts.rowid JOIN kb k ON k.id=c.version_id WHERE knowledge_chunks_fts MATCH ?1
 UNION ALL
 SELECT '知识与先例',id,'',label,title,title,0,rid FROM kb WHERE instr(lower(title),?2)
 UNION ALL
 SELECT '内部意见',id,matter_id,'内部意见',title,coalesce(json_extract(question_json,'$.question'),'')||' '||coalesce((SELECT group_concat(j.atom,' ') FROM json_tree(opinion_json) j WHERE j.type='text' AND j.fullkey NOT LIKE '%source_refs%'),''),0,rid FROM packets WHERE purpose='internal'
 UNION ALL
 SELECT '复核与交付',id,matter_id,decision,title,coalesce(json_extract(question_json,'$.question'),'')||' '||coalesce(json_extract(target_json,'$.name'),'')||' '||coalesce(reason,'')||' '||decision,0,rid FROM packets
), matched AS (
 SELECT *,instr(lower(body),?2) pos FROM hits WHERE (?3='' OR domain=?3) AND
 (instr(lower(title),?2) OR instr(lower(body),?2))
), ranked AS (
 SELECT domain,id,matter,label,substr(title,1,180) title,ordinal,substr(body,max(1,pos-48),170) snippet,
 count(*) OVER(PARTITION BY domain) total,
 row_number() OVER(PARTITION BY domain ORDER BY sortkey DESC,id,ordinal,matter) rank FROM matched
)
SELECT * FROM ranked WHERE rank>?4 AND rank<=?4+6 ORDER BY domain,rank
"#;
impl Store {
    pub async fn global_search(
        &self,
        q: &str,
        domain: &str,
        offset: u32,
        now: i64,
    ) -> Result<Report> {
        let q = q.trim().to_ascii_lowercase();
        if q.len() > 128 || q.chars().any(char::is_control) || zh::tokenize(&q, true).is_empty() {
            return Err(Error::Input);
        }
        let rows = sqlx::query(SEARCH)
            .bind(format!("\"{}\"", q.replace('"', "\"\"")))
            .bind(q)
            .bind(domain)
            .bind(offset)
            .bind(now)
            .fetch_all(&self.readers)
            .await?;
        Ok(Report::GlobalResults(
            rows.iter()
                .map(|r| {
                    Ok(GlobalHit {
                        domain: r.try_get("domain")?,
                        id: r.try_get("id")?,
                        matter: r.try_get("matter")?,
                        title: r.try_get("title")?,
                        label: r.try_get("label")?,
                        snippet: r.try_get("snippet")?,
                        ordinal: r.try_get("ordinal")?,
                        total: r.try_get("total")?,
                    })
                })
                .collect::<Result<_>>()?,
        ))
    }
    pub async fn search_original(&self, domain: &str, id: &str, ordinal: u32) -> Result<Report> {
        let sql = match domain {
            "知识与先例" => {
                "SELECT coalesce(c.text_content,v.title) FROM knowledge_versions v LEFT JOIN knowledge_chunks c ON c.version_id=v.id AND c.chunk_index=max(0,?2-1) WHERE v.id=?1 AND subject='self' AND jurisdiction='CN' AND access_scope='local' AND available=1 AND restricted=0"
            }
            "案卷原件" => {
                "SELECT s.body FROM case_segments s JOIN case_files f USING(file_id) JOIN legal_matters m ON m.id=f.matter_id WHERE s.file_id=?1 AND s.ordinal=?2 AND m.owner='self'"
            }
            _ => return Err(Error::Input),
        };
        Ok(Report::Original(
            sqlx::query_scalar(sql)
                .bind(id)
                .bind(ordinal)
                .fetch_optional(&self.readers)
                .await?
                .ok_or(Error::Conflict)?,
        ))
    }
    pub async fn summary_report(
        &self,
        v: &Vault,
        start: &str,
        end: &str,
        redact: bool,
        now: i64,
    ) -> Result<Report> {
        let a = register::day(start)?.ok_or(Error::Input)?;
        let b = register::day(end)?.ok_or(Error::Input)? + 86400000;
        if a >= b {
            return Err(Error::Input);
        }
        let mut t = self.readers.begin().await?;
        let (active,missing):(u32,u32)=sqlx::query_as("SELECT count(*) FILTER (WHERE state='open'),count(*) FILTER(WHERE intake_at IS NULL) FROM legal_matters WHERE owner='self'").fetch_one(&mut *t).await?;
        let (overdue,soon):(u32,u32)=sqlx::query_as("SELECT count(*) FILTER(WHERE due_at<=?1),count(*) FILTER(WHERE due_at>?1 AND due_at<=?1+259200000) FROM deadlines d JOIN legal_matters m ON d.matter_id=m.id WHERE owner='self' AND m.state='open' AND active=1 AND kind='hard'").bind(now).fetch_one(&mut *t).await?;
        let closed:u32=sqlx::query_scalar("SELECT count(DISTINCT matter_id) FROM case_lifecycle_events l JOIN legal_matters m ON m.id=l.matter_id WHERE m.owner='self' AND kind IN ('closed','archived') AND at_ms>=? AND at_ms<?").bind(a).bind(b).fetch_one(&mut *t).await?;
        let mut q = register::all();
        q.start = start.into();
        q.end = end.into();
        let mut groups = BTreeMap::new();
        let mut cursor = String::new();
        let mut priorities = vec![];
        let (
            mut intake,
            mut series,
            mut rounds,
            mut exports,
            mut responded,
            mut unanswered,
            mut unknown,
        ) = (0, 0, 0, 0, 0, 0, 0);
        let mut delays = vec![];
        loop {
            let (rows, next) = register::batch(&mut t, &q, &cursor, None, 50).await?;
            for m in rows {
                intake += 1;
                let field = |s: &str| {
                    if s.trim().is_empty() {
                        "未登记".to_owned()
                    } else {
                        register::cell(s, false)
                    }
                };
                let mut category = m.info.category.clone();
                if redact {
                    for name in [&m.title, &m.info.counterparty, &m.info.requester] {
                        if !name.trim().is_empty() {
                            category = category.replace(name, "（已隐去）");
                        }
                    }
                }
                let cat = field(&category);
                let risk = field(&m.info.risk_level);
                *groups.entry((cat.clone(), risk.clone())).or_insert(0u32) += 1;
                let stat = register::metrics(&mut t, &m.id).await?;
                if m.info.category.contains("合同") || m.info.category.contains("协议") {
                    series += stat.series
                }
                rounds += stat.rounds;
                exports += stat.exports;
                let pending = stat.first.is_none() && stat.pending > 0;
                if let Some(at) = stat.first {
                    responded += 1;
                    if let Some(ts) = m
                        .intake_at
                        .and_then(|s| s.parse::<i64>().ok())
                        .filter(|&v| v <= at)
                    {
                        delays.push((at - ts) / 60000)
                    }
                } else if pending {
                    unknown += 1
                } else {
                    unanswered += 1
                }
                if m.state == "open"
                    && (matches!(risk.as_str(), "高" | "重大")
                        || pending
                        || m.next.trim().is_empty())
                {
                    let name = if redact {
                        format!("事项 {}", &hex::encode(sha256(m.id.as_bytes()))[..10])
                    } else {
                        format!(
                            "{} / {} / {}",
                            field(&m.title),
                            field(&m.info.counterparty),
                            field(&m.info.requester)
                        )
                    };
                    priorities.push(format!(
                        "- {name} · {cat} · {risk} · {}",
                        if pending {
                            "交付待核实"
                        } else if m.next.trim().is_empty() {
                            "下一步待定"
                        } else {
                            "风险跟进"
                        }
                    ));
                }
            }
            if next.is_empty() {
                break;
            }
            cursor = next
        }
        t.commit().await?;
        let dist = groups
            .iter()
            .map(|((c, r), n)| format!("| {c} | {r} | {n} |"))
            .collect::<Vec<_>>()
            .join("\n");
        let latency = if delays.is_empty() {
            "未登记".into()
        } else {
            format!(
                "{} 分钟（{} 件）",
                delays.iter().sum::<i64>() / delays.len() as i64,
                delays.len()
            )
        };
        let focus = if priorities.is_empty() {
            "本期新受理中暂无符合条件的在办事项。".into()
        } else {
            priorities.join("\n")
        };
        let mode = if redact { "脱敏" } else { "含原始名称" };
        let markdown = format!(
            "# 法务工作汇报 · {start} 至 {end}\n\n上海时间 · {mode}。结案及归档按期间事件去重，在办和硬期限为生成时快照。下列分类、合同、交付及重点事项按期间受理台账统计，累计至生成时。\n\n## 一、期间概览\n\n新受理 {intake} 件，期间结案或归档 {closed} 件，当前在办 {active} 件。逾期硬期限 {overdue} 条，未来 72 小时临期 {soon} 条。全库受理日期未登记 {missing} 件，未计入本期受理。\n\n## 二、业务类别与风险等级\n\n| 类别 | 风险 | 件数 |\n| --- | --- | ---: |\n{dist}\n\n## 三、合同审查\n\n合同及协议类案卷文件独立系列 {series} 个（剔除聊天和邮件正文，附件按系列计），成功审查 {rounds} 轮（不含回放），红线导出 {exports} 份。\n\n## 四、交付与响应\n\n有据首次响应 {responded} 件，平均用时 {latency}。未响应 {unanswered} 件，线下未回填或交付待核实 {unknown} 件。仅采纳已送达且含回执的最早对外时间，系统外未留痕的响应无法识别。\n\n## 五、重点风险与待决事项\n\n{focus}\n"
        );
        if markdown.len() > 280000 {
            return Err(Error::Input);
        }
        let (handle, hash) = self.publish_register(v, &markdown, "md", now).await?;
        Ok(Report::Summary(SummaryReport {
            markdown,
            handle,
            hash,
            intake,
            closed,
            active,
            overdue,
            soon,
            series,
            rounds,
            exports,
            responded,
            unanswered,
            unknown,
        }))
    }
}
