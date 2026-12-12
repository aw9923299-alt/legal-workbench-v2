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
    input: RunInput,
    question: Question,
    hits: Vec<Hit>,
    replay: bool,
}
impl Prepared {
    pub fn confirm(mut self) -> Result<Self> {
        if self.gate.is_none() {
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
        if hits.is_empty() {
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
            matter_version: 1,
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
            input,
            question: q,
            hits,
            replay,
        })
    }
    pub async fn preview_codex_manifest(
        &self,
        selection: Selection,
        pins: (VersionPin, VersionPin),
        live: bool,
        now: i64,
    ) -> Result<(Prepared, Preview)> {
        let mut p = self
            .prepare_opinion(selection.question.clone(), pins, !live, now)
            .await?;
        let mut tx = self.readers.begin().await?;
        let snapshot = super::access::collect(&mut tx, &selection).await?;
        let gate = sha256(&serde_json::to_vec(&snapshot.context)?);
        if !snapshot.context.is_empty() {
            let mut data: serde_json::Value = serde_json::from_slice(p.input.context.expose())?;
            data["authorized_materials"] = json!(snapshot.context);
            let bytes = serde_json::to_vec(&data)?;
            let mut e = p.input.manifest.evidence().clone();
            if let Some((id, generation, fence)) = snapshot.binding {
                e.identity_id = text(&hex::encode(id))?;
                e.auth_generation = generation;
                e.revocation_fence = fence;
            }
            e.messages = snapshot.revisions;
            e.attachment_hashes = snapshot.hashes;
            e.content_hash = sha256(&bytes);
            p.input.manifest = EvidenceManifest::freeze(e, ()).map_err(|_| Error::Invalid)?;
            p.input.context = Redacted::new(bytes);
        }
        p.gate = Some((selection, gate));
        recheck(&mut tx, &p, now).await?;
        let bytes = p.input.context.expose().len() as u32;
        if bytes > 512 * 1024 {
            return Err(Error::Input);
        }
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
        let run = hex::encode(&nonce[..16]);
        let token = nonce[16..].try_into().unwrap();
        let hash = p.input.manifest.digest();
        let frozen = String::from_utf8(p.input.manifest.canonical().map_err(|_| Error::Invalid)?)
            .map_err(|_| Error::Invalid)?;
        let matter = hex::encode(sha256(p.question.matter.as_bytes()));
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        recheck(&mut tx, p, now).await?;
        let identity = match p.input.manifest.evidence().identity_id.as_str() {
            "local/self" => [0; 16],
            id => super::auth::decode(id)?,
        };
        sqlx::query("INSERT INTO identities(identity_id,tenant_key,open_id,auth_generation,revocation_fence,state,identity_kind) VALUES(zeroblob(16),'local','self',1,0,'revoked','local_placeholder') ON CONFLICT(identity_id) DO NOTHING").execute(&mut *tx).await?;
        sqlx::query("INSERT INTO legal_matters(id,owner,state,version,title) VALUES(?,'self','open',1,?) ON CONFLICT DO NOTHING").bind(&matter).bind(&p.question.matter).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO evidence_manifests VALUES(?,?,?,?,?) ON CONFLICT DO NOTHING")
            .bind(hash.as_slice())
            .bind(identity.as_slice())
            .bind(&matter)
            .bind(frozen)
            .bind(now)
            .execute(&mut *tx)
            .await?;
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
            .validate(p.question.stage, &p.hits)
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
        sqlx::query("INSERT INTO review_packages(id,artifact_id,manifest_hash,version,purpose,target_hash) VALUES(?,?,?,1,'internal',NULL)")
            .bind(&package)
            .bind(&artifact)
            .bind(l.manifest.as_slice())
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO local_opinions VALUES(?,?,?,?,?,?,0,?)")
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
        Ok(Detail {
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

async fn recheck(c: &mut SqliteConnection, p: &Prepared, now: i64) -> Result<()> {
    if let Some((selection, expected)) = &p.gate {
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
