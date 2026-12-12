use super::{
    Error, Lease, Result, Store, Vault,
    knowledge::{instant, load},
    ledger,
};
use lw_kernel::{
    AuthorityPool, BlobStore, Citation, Clock, Detail, Evidence, EvidenceManifest, Excerpt, Hash,
    Hit, KnowledgeVersion, NonEmptyText, Opinion, Question, Redacted, RunInput, Search, VersionPin,
    sha256,
};
use serde_json::json;
use sqlx::{Connection, Row, SqliteConnection};

use lw_kernel::{Preview, Selection, SourceAccessPolicy};
pub struct Prepared {
    gate: Option<(Selection, Hash)>,
    coverage: Vec<lw_kernel::Coverage>,
    facts: std::collections::BTreeSet<String>,
    blocked: bool,
    input: RunInput,
    question: Question,
    hits: Vec<Hit>,
    replay: bool,
}
impl Prepared {
    pub fn confirm(mut self) -> Result<Self> {
        if self.blocked || self.gate.is_none() {
            return Err(Error::Denied);
        }
        let sealed = EvidenceManifest::freeze(self.input.manifest.evidence().clone(), ())
            .map_err(|_| Error::Invalid)?;
        if sealed.digest() != self.input.manifest.digest()
            || sealed.evidence().content_hash != sha256(self.input.context.expose())
        {
            return Err(Error::Denied);
        }
        self.input.manifest = sealed;
        Ok(self)
    }
    pub fn input(&self) -> &RunInput {
        &self.input
    }
    pub async fn inspect(&self, db: &Store, key: &str, after: u32) -> Result<lw_kernel::Report> {
        if let Some((sel, _)) = &self.gate {
            if sel.case_files.iter().flatten().any(|f| f.file_id == key) {
                return db
                    .case_segments(sel.matter_id.as_deref().ok_or(Error::Input)?, key, after)
                    .await;
            }
            if !self
                .coverage
                .iter()
                .any(|x| x.key == key && x.message.is_some())
            {
                let mut t = db.readers.begin().await?;
                for s in &sel.messages {
                    let resolved =
                        super::access::resolve(&mut t, s, sel.matter_id.as_deref()).await?;
                    for (f, raw, _) in resolved.materials {
                        if hex::encode(sha256(&serde_json::to_vec(&(s, &f.id, f.document))?)) == key
                            && f.authorized
                            && f.available
                        {
                            let raw = raw.ok_or(Error::Denied)?;
                            if !SourceAccessPolicy::safe_text(&raw) {
                                return Err(Error::Denied);
                            }
                            return Ok(lw_kernel::Report::Segments(
                                super::access::split_document(&raw)
                                    .into_iter()
                                    .enumerate()
                                    .skip(after as usize)
                                    .take(10)
                                    .map(|(i, body)| lw_kernel::Segment {
                                        ordinal: i as u32 + 1,
                                        body,
                                        locator: f.name.clone(),
                                    })
                                    .collect(),
                            ));
                        }
                    }
                }
                return Err(Error::Denied);
            }
        }
        self.inspect_message(key, after)
    }
    fn inspect_message(&self, key: &str, after: u32) -> Result<lw_kernel::Report> {
        let data: serde_json::Value = serde_json::from_slice(self.input.context.expose())?;
        let row = data["authorized_materials"]
            .as_array()
            .and_then(|a| a.iter().find(|v| v["key"] == key))
            .ok_or(Error::Input)?;
        let mut parts = vec![];
        if let Some(body) = row["body"].as_str() {
            parts.push(lw_kernel::Segment {
                body: body.into(),
                locator: key.into(),
                ordinal: 1,
            });
        }
        for seg in row["segments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|s| s["ordinal"].as_u64().unwrap_or(0) > u64::from(after))
            .take(10)
        {
            parts.push(lw_kernel::Segment {
                ordinal: serde_json::from_value(seg["ordinal"].clone())?,
                body: serde_json::from_value(seg["body"].clone())?,
                locator: seg["fact_id"].as_str().unwrap_or_default().into(),
            });
        }
        Ok(lw_kernel::Report::Segments(parts))
    }
    pub fn messages(&self) -> &[lw_kernel::SourceRef] {
        self.gate
            .as_ref()
            .map(|g| g.0.messages.as_slice())
            .unwrap_or_default()
    }
    pub fn sources(&self) -> &[Hit] {
        &self.hits
    }
}
fn text(s: &str) -> Result<NonEmptyText> {
    NonEmptyText::new(s).map_err(|_| Error::Input)
}
fn digest(bytes: &[u8]) -> Result<Hash> {
    bytes.try_into().map_err(|_| Error::Invalid)
}
fn escape(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            if c.is_ascii_punctuation() {
                Some('\\')
            } else {
                None
            }
            .into_iter()
            .chain([if c.is_control() { ' ' } else { c }])
        })
        .collect()
}
fn markdown(p: &Prepared, o: &Opinion, run: &str) -> String {
    let mut s = format!(
        "# 内部法务意见\n\n{} · 待人工审核 · {}\n\n## {}\n\n{}\n",
        if p.replay {
            "合成回放"
        } else {
            "本地分析"
        },
        run,
        escape(&p.question.matter),
        escape(&p.question.question)
    );
    for (name, items) in o.groups() {
        let label = match name {
            "facts" => "事实",
            "issues" => "问题",
            "formal_legal_basis" => "正式依据",
            "analysis" => "分析",
            "risks" => "风险",
            "recommended_actions" => "处理建议",
            "contract_summary" => "合同摘要",
            "timeline" => "争议时间线",
            "rights_objects" => "权利客体",
            "employment_relationship" => "劳动关系",
            "questions" => "咨询问题",
            other => other,
        };
        s.push_str(&format!("\n## {label}\n\n"));
        for item in items {
            s.push_str(&format!(
                "- {} [{}]\n",
                escape(&item.text),
                item.source_refs.join(", ")
            ))
        }
    }
    if !o.clause_edit_proposals.is_empty()
        || !o.authorization_chain.is_empty()
        || !o.labor_checks.is_empty()
        || !o.timeline.is_empty()
        || !o.claim_map.is_empty()
    {
        let structured = serde_json::to_value(o).expect("serializable opinion");
        s.push_str("\n## 专业核对记录\n");
        for k in [
            "clause_edit_proposals",
            "authorization_chain",
            "labor_checks",
            "timeline",
            "claim_map",
        ] {
            if let Some(rows) = structured[k].as_array() {
                for row in rows {
                    s.push_str(&format!("- {}\n", escape(&row.to_string())));
                }
            }
        }
    }
    s.push_str("\n## 缺失材料\n\n");
    for item in &o.missing_information {
        s.push_str(&format!("- {}\n", escape(item)))
    }
    s.push_str(&format!("\n置信度 {}%\n", o.confidence_percent));
    s.push_str("\n## 冻结依据\n\n");
    for h in &p.hits {
        s.push_str(&format!(
            "- {} · {} · {} · {}..{} · SHA256 {}\n",
            h.chunk_id,
            escape(&h.version.title),
            escape(&h.clause_path),
            h.byte_start,
            h.byte_end,
            h.text_sha256
        ))
    }
    s
}
impl Store {
    pub async fn prepare_opinion(
        &self,
        q: Question,
        pins: (VersionPin, VersionPin),
        replay: bool,
        now: i64,
    ) -> Result<Prepared> {
        let mut tx = self.readers.begin().await?;
        let id = super::cases::lookup(&mut tx, &q.matter, None).await?;
        let version = case_version(&mut tx, id.as_deref()).await?;
        drop(tx);
        self.prepare_base(q, pins, replay, now, false, version)
            .await
    }
    async fn prepare_base(
        &self,
        q: Question,
        pins: (VersionPin, VersionPin),
        replay: bool,
        now: i64,
        local_only: bool,
        matter_version: u64,
    ) -> Result<Prepared> {
        if q.matter.trim().is_empty()
            || q.matter.len() > 256
            || q.question.trim().is_empty()
            || q.question.len() > 1024
        {
            return Err(Error::Input);
        }
        let query = q
            .question
            .trim_matches(|c: char| c.is_whitespace() || "？?。".contains(c))
            .to_owned();
        let mut hits = self
            .search_terms(
                &Search {
                    query,
                    historical_as_of: None,
                    token_budget: 4096,
                },
                now,
                true,
            )
            .await?
            .verified_current;
        if hits.is_empty() && !local_only {
            return Err(Error::NoEvidence);
        }
        hits.truncate(8);
        hits.sort_by(|a, b| a.chunk_id.cmp(&b.chunk_id));
        let mut knowledge = vec![];
        let mut sources = vec![];
        for h in &hits {
            let m = &h.version.meta;
            let hash = sha256(h.text_content.as_bytes());
            knowledge.push(KnowledgeVersion {
                version: text(&m.version_id)?,
                hash,
                pool: m.pool,
                formal_role: m.role == lw_kernel::Role::Formal,
                category: m.category,
                valid_from: instant(m.valid_from.as_deref())?,
                valid_until: instant(m.valid_until.as_deref())?,
                jurisdiction: text("CN")?,
                subject: text("self")?,
            });
            sources.push(json!({"chunk_id":h.chunk_id,"title":h.version.title,"text":h.text_content,"sha256":h.text_sha256,
   "clause_path":h.clause_path,"offsets":[h.byte_start,h.byte_end],"version":m.version_id,"metadata_revision":m.expected_revision,
   "category":m.category,"valid_from":m.valid_from,"valid_until":m.valid_until}));
        }
        let context = serde_json::to_vec(&json!({"request":q,"sources":sources}))?;
        // Cassettes use a fixed scenario instant. Live eligibility is always checked at read AND commit.
        let effective_at = if replay { 1797000000000 } else { now };
        let evidence = Evidence {
            matter: text(&q.matter)?,
            matter_version,
            artifact_version: 1,
            identity_id: text("local/self")?,
            auth_generation: 1,
            revocation_fence: 0,
            messages: vec![],
            attachment_hashes: vec![],
            knowledge,
            effective_at,
            prompt: pins.0,
            schema: pins.1,
            content_hash: sha256(&context),
        };
        let input = RunInput {
            manifest: EvidenceManifest::freeze(evidence, ()).map_err(|_| Error::Invalid)?,
            stage: q.stage,
            context: Redacted::new(context),
        };
        Ok(Prepared {
            gate: None,
            coverage: vec![],
            facts: Default::default(),
            blocked: false,
            input,
            question: q,
            hits,
            replay,
        })
    }
    pub async fn preview_codex_manifest(
        &self,
        mut selection: Selection,
        pins: (VersionPin, VersionPin),
        live: bool,
        now: i64,
    ) -> Result<(Prepared, Preview)> {
        let mut tx = self.readers.begin().await?;
        selection.replace_ticket = None;
        selection.matter_id = super::cases::lookup(
            &mut tx,
            &selection.question.matter,
            selection.matter_id.as_deref(),
        )
        .await?;
        let version = case_version(&mut tx, selection.matter_id.as_deref()).await?;
        let mut p = self
            .prepare_base(
                selection.question.clone(),
                pins,
                !live,
                now,
                !selection.messages.is_empty()
                    || selection.case_files.as_ref().is_some_and(|v| !v.is_empty()),
                version,
            )
            .await?;
        let snapshot = super::access::collect(&mut tx, &selection).await?;
        p.facts = snapshot.facts;
        p.coverage = snapshot.coverage.clone();
        let gate = sha256(&serde_json::to_vec(&snapshot.context)?);
        let duplicate: bool =
            sqlx::query_scalar("SELECT count(*)>1 FROM legal_matters WHERE title=?")
                .bind(&selection.question.matter)
                .fetch_one(&mut *tx)
                .await?;
        if !snapshot.context.is_empty() || version != 1 || live || duplicate {
            let mut data: serde_json::Value = serde_json::from_slice(p.input.context.expose())?;
            if !snapshot.context.is_empty() {
                data["authorized_materials"] = json!(snapshot.context);
                // Omitted filenames and their exclusion reasons stay in local audit data.
                data["coverage"] = json!(
                    snapshot
                        .coverage
                        .iter()
                        .filter(|r| r.included > 0)
                        .collect::<Vec<_>>()
                );
                data["fact_policy"] = json!(
                    "案件事实只引用实际入选的 fact_id，正式依据只引用现行 sources 中的 chunk_id。覆盖不全的文件仅作片段审查。"
                );
            }
            if live || duplicate || !snapshot.context.is_empty() {
                data["matter_id"] = json!(selection.matter_id)
            }
            let bytes = serde_json::to_vec(&data)?;
            let mut e = p.input.manifest.evidence().clone();
            if let Some((id, generation, fence)) = snapshot.binding {
                e.identity_id = text(&hex::encode(id))?;
                e.auth_generation = generation;
                e.revocation_fence = fence;
            }
            e.matter_version = version;
            e.messages = snapshot.revisions;
            e.attachment_hashes = snapshot.hashes;
            e.content_hash = sha256(&bytes);
            p.input.manifest = EvidenceManifest::freeze(e, ()).map_err(|_| Error::Invalid)?;
            p.input.context = Redacted::new(bytes);
        }
        p.gate = Some((selection, gate));
        recheck(&mut tx, &p, now).await?;
        let bytes = p.input.context.expose().len() as u32;
        let blocked = if snapshot.overflow || bytes > 512 * 1024 {
            Some("材料超出预算，禁止按全文提交。请指定段落范围或分批核对。".into())
        } else if p.hits.is_empty() {
            Some("没有命中现行正式依据。仅供本地核对，可将人工意见记入事项摘要。".into())
        } else {
            None
        };
        p.blocked = blocked.is_some();
        let mut versions = p
            .hits
            .iter()
            .map(|h| {
                format!(
                    "{} · v{} · {}",
                    h.version.title, h.version.revision, h.version.meta.version_id
                )
            })
            .collect::<Vec<_>>();
        versions.sort();
        versions.dedup();
        let preview = Preview {
            coverage: snapshot.coverage,
            blocked,
            ticket: String::new(),
            message_count: p.input.manifest.evidence().messages.len() as u32,
            files: snapshot.names,
            versions,
            excluded: snapshot.excluded,
            bytes,
            tokens: bytes.div_ceil(4),
            live,
        };
        Ok((p, preview))
    }
    pub async fn validate_prepared(&self, p: &Prepared, now: i64) -> Result<()> {
        let mut tx = self.readers.begin().await?;
        recheck(&mut tx, p, now).await
    }
    pub async fn begin_opinion(&self, p: &Prepared, nonce: [u8; 32], now: i64) -> Result<Lease> {
        self.begin_tracked(p, nonce, now, None).await
    }
    pub async fn begin_tracked(
        &self,
        p: &Prepared,
        nonce: [u8; 32],
        now: i64,
        job: Option<&str>,
    ) -> Result<Lease> {
        if p.blocked {
            return Err(Error::Input);
        }
        let run = hex::encode(&nonce[..16]);
        let token = nonce[16..].try_into().unwrap();
        let hash = p.input.manifest.digest();
        let frozen = String::from_utf8(p.input.manifest.canonical().map_err(|_| Error::Invalid)?)
            .map_err(|_| Error::Invalid)?;
        let explicit = p.gate.as_ref().and_then(|g| g.0.matter_id.as_deref());
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        if explicit.is_none()
            && p.gate.is_some()
            && super::cases::lookup(&mut tx, &p.question.matter, None)
                .await?
                .is_some()
        {
            return Err(Error::Conflict);
        }
        recheck(&mut tx, p, now).await?;
        let matter =
            super::cases::resolve(&mut tx, &p.question.matter, explicit, "local", now).await?;
        let identity = match p.input.manifest.evidence().identity_id.as_str() {
            "local/self" => [0; 16],
            id => super::auth::decode(id)?,
        };
        sqlx::query("INSERT INTO identities(identity_id,tenant_key,open_id,auth_generation,revocation_fence,state,identity_kind) VALUES(zeroblob(16),'local','self',1,0,'revoked','local_placeholder') ON CONFLICT(identity_id) DO NOTHING").execute(&mut *tx).await?;
        sqlx::query("INSERT INTO evidence_manifests VALUES(?,?,?,?,?) ON CONFLICT DO NOTHING")
            .bind(hash.as_slice())
            .bind(identity.as_slice())
            .bind(&matter)
            .bind(frozen)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        let bound: String =
            sqlx::query_scalar("SELECT matter_id FROM evidence_manifests WHERE digest=?")
                .bind(hash.as_slice())
                .fetch_one(&mut *tx)
                .await?;
        if matter != bound {
            return Err(Error::Conflict);
        }
        let context = std::str::from_utf8(p.input.context.expose()).map_err(|_| Error::Invalid)?;
        sqlx::query("INSERT INTO opinion_contexts VALUES(?,?) ON CONFLICT DO NOTHING")
            .bind(hash.as_slice())
            .bind(context)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO agent_runs(id,manifest_hash,state,idempotency_key) VALUES(?,?,'queued',?)",
        )
        .bind(&run)
        .bind(hash.as_slice())
        .bind(&run)
        .execute(&mut *tx)
        .await?;
        if let Some((mut selection, _)) = p.gate.clone() {
            selection.matter_id = Some(matter.clone());
            sqlx::query("INSERT INTO run_coverage VALUES(?,?,?,?,?,?,?)")
                .bind(&run)
                .bind(&matter)
                .bind(p.input.manifest.evidence().matter_version as i64)
                .bind(serde_json::to_string(&selection)?)
                .bind(serde_json::to_string(&p.coverage)?)
                .bind(serde_json::to_string(&p.facts)?)
                .bind(serde_json::to_string(&selection.ranges)?)
                .execute(&mut *tx)
                .await?;
        }
        if let Some(id) = job {
            sqlx::query("INSERT INTO opinion_jobs(job_id,run_id,stage,stage_label,started_at,preview_params_json,supersedes_package_id) SELECT ?,run_id,'preparing','准备材料',?,selection_json,json_extract(selection_json,'$.supersedes_package_id') FROM run_coverage WHERE run_id=?").bind(id).bind(now).bind(&run).execute(&mut *tx).await.map_err(|_|Error::Conflict)?;
        }
        ledger::append(&mut tx, now, "opinion.queued", hash).await?;
        tx.commit().await?;
        drop(w);
        self.claim(&run, hash, token, now, now + 5000).await
    }
    pub async fn finish_opinion(
        &self,
        p: &Prepared,
        l: &Lease,
        o: &Opinion,
        vault: &Vault,
        clock: &dyn Clock,
    ) -> Result<Detail> {
        if l.manifest != p.input.manifest.digest() {
            return Err(Error::Conflict);
        }
        let used = o
            .validate_sources(p.question.stage, &p.hits, &p.facts)
            .map_err(|_| Error::Ungrounded)?;
        let rendered = serde_json::to_string(o)?;
        if rendered.len() > 256 * 1024 {
            return Err(Error::Input);
        }
        let body = markdown(p, o, &l.run);
        let artifact = format!("op-{}", l.run);
        let package = format!("review-{}", l.run);
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let now = clock.unix_ms();
        recheck(&mut tx, p, now).await?;
        // A title-only intake gets its stable ID at queue time, after preview.
        if p.gate.is_some() {
            let bound: String =
                sqlx::query_scalar("SELECT matter_id FROM run_coverage WHERE run_id=?")
                    .bind(&l.run)
                    .fetch_one(&mut *tx)
                    .await?;
            if case_version(&mut tx, Some(&bound)).await?
                != p.input.manifest.evidence().matter_version
            {
                return Err(Error::Conflict);
            }
        }
        let (canonical,context):(String,String)=sqlx::query_as("SELECT m.frozen_json,c.context_json FROM evidence_manifests m JOIN opinion_contexts c ON c.manifest_hash=m.digest WHERE m.digest=?")
          .bind(l.manifest.as_slice()).fetch_one(&mut *tx).await?;
        if sha256(canonical.as_bytes()) != l.manifest
            || sha256(context.as_bytes()) != p.input.manifest.evidence().content_hash
        {
            return Err(Error::Ungrounded);
        }
        for h in &p.hits {
            let v = load(&mut tx, &h.version.meta.version_id, now).await?;
            if !v.current || v != h.version {
                return Err(Error::Ungrounded);
            }
            let row =
                sqlx::query("SELECT * FROM knowledge_chunks WHERE chunk_id=? AND version_id=?")
                    .bind(&h.chunk_id)
                    .bind(&v.meta.version_id)
                    .fetch_one(&mut *tx)
                    .await?;
            let raw: &str = row.try_get("text_content")?;
            if raw != h.text_content
                || sha256(raw.as_bytes()) != row.try_get::<&[u8], _>("text_sha256")?
                || row.try_get::<u32, _>("byte_start")? != h.byte_start
                || row.try_get::<u32, _>("byte_end")? != h.byte_end
            {
                return Err(Error::Ungrounded);
            }
        }
        // Check ownership before even staging a body, and check again at commit.
        l.require_live(&mut tx, clock.unix_ms()).await?;
        let hash = vault.put(body.as_bytes()).map_err(|_| Error::Invalid)?;
        sqlx::query("INSERT OR IGNORE INTO blobs(sha256,byte_size,created_at) VALUES(?,?,?)")
            .bind(hash.as_slice())
            .bind(body.len() as i64)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO draft_artifacts(id,run_id,revision,body_hash) VALUES(?,?,1,?)")
            .bind(&artifact)
            .bind(&l.run)
            .bind(hash.as_slice())
            .execute(&mut *tx)
            .await?;
        let parent = p
            .gate
            .as_ref()
            .and_then(|g| g.0.supersedes_package_id.as_deref());
        let revision: i64 = if let Some(id) = parent {
            sqlx::query_scalar(
                "SELECT version+1 FROM review_packages WHERE id=? AND purpose='internal'",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await?
        } else {
            1
        };
        sqlx::query("INSERT INTO review_packages(id,artifact_id,manifest_hash,version,purpose,target_hash,supersedes_package_id) VALUES(?,?,?,?,'internal',NULL,?)")
            .bind(&package)
            .bind(&artifact)
            .bind(l.manifest.as_slice()).bind(revision).bind(parent)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO local_opinions VALUES(?,?,?,?,?,?,0,?,2)")
            .bind(&artifact)
            .bind(&l.run)
            .bind(&package)
            .bind(serde_json::to_string(&p.question)?)
            .bind(rendered)
            .bind(p.replay)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        for h in &p.hits {
            if !used.contains(&h.chunk_id) {
                continue;
            }
            sqlx::query("INSERT INTO opinion_citations SELECT ?,?,version_id,chunk_id,byte_start,byte_end,text_sha256,'verified_current',? FROM knowledge_chunks WHERE chunk_id=?")
     .bind(&artifact).bind(&l.run).bind(serde_json::to_string(&h.highlights)?).bind(&h.chunk_id).execute(&mut *tx).await?;
        }
        let commit_time = clock.unix_ms();
        if p.input
            .manifest
            .evidence()
            .knowledge
            .iter()
            .any(|k| !k.may_ground_current(commit_time, "self", "CN", true))
        {
            return Err(Error::Ungrounded);
        }
        l.commit(&mut tx, commit_time).await?;
        sqlx::query("UPDATE opinion_jobs SET stage='succeeded',stage_label='已生成意见',finished_at=? WHERE run_id=? AND finished_at IS NULL").bind(commit_time).bind(&l.run).execute(&mut *tx).await?;
        ledger::append(&mut tx, now, "opinion.internal", hash).await?;
        tx.commit().await?;
        drop(w);
        // The archive is an idempotent projection. A crash here leaves a recoverable row.
        let _ = self.publish(vault, &artifact, hash).await;
        self.get_opinion_detail(&artifact, clock.unix_ms()).await
    }
    async fn publish(&self, vault: &Vault, id: &str, hash: Hash) -> Result<()> {
        vault.archive_markdown(hash)?;
        let mut w = self.writer.lock().await;
        sqlx::query("UPDATE local_opinions SET archived=1 WHERE artifact_id=?")
            .bind(id)
            .execute(&mut *w)
            .await?;
        Ok(())
    }
    pub async fn recover_archives(&self, vault: &Vault) -> Result<()> {
        self.publish_deliveries(vault).await?;
        let rows:Vec<(String,Vec<u8>)>=sqlx::query_as("SELECT o.artifact_id,d.body_hash FROM local_opinions o JOIN draft_artifacts d ON d.id=o.artifact_id WHERE archived=0").fetch_all(&self.readers).await?;
        for (id, bytes) in rows {
            self.publish(vault, &id, digest(&bytes)?).await?
        }
        Ok(())
    }
    pub async fn get_citation_excerpt(&self, id: &str, chunk: &str, now: i64) -> Result<Excerpt> {
        let mut tx = self.readers.begin().await?;
        let mut result = excerpt(&mut tx, id, chunk, now).await?;
        // Citation hashes pin a chunk. For a long paragraph, join its original
        // consecutive chunks and translate highlight ranges to paragraph bytes.
        let parts = sqlx::query(
            "SELECT byte_start,byte_end,text_content,text_sha256 FROM knowledge_chunks
        WHERE version_id=? AND paragraph_index=? ORDER BY chunk_index",
        )
        .bind(&result.citation.version_id)
        .bind(result.paragraph_index)
        .fetch_all(&mut *tx)
        .await?;
        let mut paragraph = String::new();
        let base: u32 = parts.first().ok_or(Error::Invalid)?.try_get("byte_start")?;
        for part in parts {
            let raw: &str = part.try_get("text_content")?;
            if part.try_get::<u32, _>("byte_start")? != base + paragraph.len() as u32
                || sha256(raw.as_bytes()) != part.try_get::<&[u8], _>("text_sha256")?
            {
                return Err(Error::Invalid);
            }
            paragraph.push_str(raw);
        }
        let offset = result.byte_start.checked_sub(base).ok_or(Error::Invalid)?;
        for range in &mut result.highlights {
            if result
                .text
                .get(range.byte_start as usize..range.byte_end as usize)
                .is_none()
            {
                return Err(Error::Invalid);
            }
            range.byte_start += offset;
            range.byte_end += offset;
        }
        result.paragraph_start = base;
        result.paragraph_end = base + paragraph.len() as u32;
        result.text = paragraph;
        Ok(result)
    }
    pub async fn get_opinion_detail(&self, id: &str, now: i64) -> Result<Detail> {
        let mut tx = self.readers.begin().await?;
        let row=sqlx::query("SELECT o.*,d.body_hash FROM local_opinions o JOIN draft_artifacts d ON d.id=o.artifact_id WHERE o.artifact_id=?").bind(id).fetch_optional(&mut *tx).await?.ok_or(Error::Input)?;
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT chunk_id FROM opinion_citations WHERE artifact_id=? ORDER BY chunk_id",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        let mut citations = vec![];
        for k in ids {
            citations.push(excerpt(&mut tx, id, &k, now).await?.citation)
        }
        let saved: Option<String> =
            sqlx::query_scalar("SELECT coverage_json FROM run_coverage WHERE run_id=?")
                .bind(row.try_get::<&str, _>("run_id")?)
                .fetch_optional(&mut *tx)
                .await?;
        Ok(Detail {
            coverage: saved.map(|x| serde_json::from_str(&x)).transpose()?,
            artifact_id: id.into(),
            package_id: row.try_get("package_id")?,
            run_id: row.try_get("run_id")?,
            question: serde_json::from_str(row.try_get("question_json")?)?,
            opinion: serde_json::from_str(row.try_get("opinion_json")?)?,
            citations,
            archive_hash: hex::encode(row.try_get::<&[u8], _>("body_hash")?),
            archived: row.try_get("archived")?,
            replayed: row.try_get("replayed")?,
        })
    }
}
async fn excerpt(c: &mut SqliteConnection, id: &str, chunk: &str, now: i64) -> Result<Excerpt> {
    let r=sqlx::query("SELECT x.*,k.text_content,k.clause_path,k.paragraph_index FROM opinion_citations x JOIN knowledge_chunks k USING(version_id,chunk_id,byte_start,byte_end,text_sha256)
  WHERE x.artifact_id=? AND x.chunk_id=?").bind(id).bind(chunk).fetch_optional(&mut *c).await?.ok_or(Error::Denied)?;
    let v = load(c, r.try_get("version_id")?, now).await?;
    if !v.available {
        return Err(Error::Denied);
    }
    let raw: &str = r.try_get("text_content")?;
    let hash = sha256(raw.as_bytes());
    if hash != r.try_get::<&[u8], _>("text_sha256")? {
        return Err(Error::Invalid);
    }
    let citation = Citation {
        chunk_id: chunk.into(),
        version_id: v.meta.version_id,
        title: v.title,
        clause_path: r.try_get("clause_path")?,
        text_sha256: hex::encode(hash),
        cited_pool: AuthorityPool::parse(r.try_get("cited_pool")?).ok_or(Error::Invalid)?,
        current_pool: v.meta.pool,
        current: v.current,
    };
    Ok(Excerpt {
        citation,
        text: raw.into(),
        byte_start: r.try_get("byte_start")?,
        byte_end: r.try_get("byte_end")?,
        paragraph_start: r.try_get("byte_start")?,
        paragraph_end: r.try_get("byte_end")?,
        paragraph_index: r.try_get("paragraph_index")?,
        highlights: serde_json::from_str(r.try_get("highlights_json")?)?,
        valid_from: v.meta.valid_from,
        valid_until: v.meta.valid_until,
    })
}

async fn case_version(c: &mut SqliteConnection, id: Option<&str>) -> Result<u64> {
    if let Some(id) = id {
        let version: i64 = sqlx::query_scalar(
            "SELECT version FROM legal_matters WHERE id=? AND state='open' AND owner='self'",
        )
        .bind(id)
        .fetch_optional(c)
        .await?
        .ok_or(Error::Conflict)?;
        return Ok(version as u64);
    }
    Ok(1)
}
async fn recheck(c: &mut SqliteConnection, p: &Prepared, now: i64) -> Result<()> {
    if let Some((selection, expected)) = &p.gate {
        if let Some(id) = &selection.supersedes_package_id {
            let permitted:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM review_packages p JOIN evidence_manifests e ON e.digest=p.manifest_hash JOIN review_records r ON p.id=r.package_id WHERE p.id=? AND e.matter_id=? AND p.purpose='internal' AND r.decision IN ('rejected','needs_information') AND NOT EXISTS(SELECT 1 FROM review_packages s WHERE s.supersedes_package_id=p.id))").bind(id).bind(&selection.matter_id).fetch_one(&mut *c).await?;
            if !permitted {
                return Err(Error::Conflict);
            }
        }
        if case_version(c, selection.matter_id.as_deref()).await?
            != p.input.manifest.evidence().matter_version
        {
            return Err(Error::Conflict);
        }
        for s in &selection.messages {
            super::work::unchanged(c, s).await?
        }
        let snapshot = super::access::collect(c, selection).await?;
        if sha256(&serde_json::to_vec(&snapshot.context)?) != *expected {
            return Err(Error::Denied);
        }
    }
    let raw = std::str::from_utf8(p.input.context.expose()).map_err(|_| Error::Invalid)?;
    if !SourceAccessPolicy::safe_text(raw) {
        return Err(Error::Denied);
    }
    for h in &p.hits {
        let v = load(c, &h.version.meta.version_id, now).await?;
        let blocked: bool =
            sqlx::query_scalar("SELECT restricted FROM knowledge_versions WHERE id=?")
                .bind(&v.meta.version_id)
                .fetch_one(&mut *c)
                .await?;
        if blocked || !v.current || v != h.version {
            return Err(Error::Ungrounded);
        }
    }
    Ok(())
}
