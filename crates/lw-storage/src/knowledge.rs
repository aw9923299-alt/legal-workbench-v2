use super::{Error, Result, Store, Vault, ledger, zh};
use lw_kernel::{
    AuthorityPool as Pool, BlobStore, Category, Change, Impact, Metadata, Role, Version, sha256,
};
use sqlx::{Connection, Row, SqliteConnection, sqlite::SqliteRow};
use time::{Date, Month, OffsetDateTime};

const ZONE: i64 = 8 * 3600 * 1000;
pub(crate) fn instant(s: Option<&str>) -> Result<Option<i64>> {
    s.map(|s| {
        let parts = s
            .split('-')
            .map(str::parse::<u16>)
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| Error::Input)?;
        let [y, m, d] = parts[..] else {
            return Err(Error::Input);
        };
        if s.len() != 10 || !(1900..=9999).contains(&y) || m > 12 || d > 31 {
            return Err(Error::Input);
        }
        let date = Date::from_calendar_date(
            y.into(),
            Month::try_from(m as u8).map_err(|_| Error::Input)?,
            d as u8,
        )
        .map_err(|_| Error::Input)?;
        if date.to_string() != s {
            return Err(Error::Input);
        }
        Ok(date.midnight().assume_utc().unix_timestamp() * 1000 - ZONE)
    })
    .transpose()
}
fn date(v: Option<i64>) -> Result<Option<String>> {
    v.map(|v| {
        OffsetDateTime::from_unix_timestamp(
            (v.checked_add(ZONE).ok_or(Error::Invalid)?).div_euclid(1000),
        )
        .map(|x| x.date().to_string())
        .map_err(|_| Error::Invalid)
    })
    .transpose()
}
fn key_is_confidential(name: &str, title: &str) -> bool {
    ["保密", "专案", "机密"]
        .iter()
        .any(|k| name.contains(k) || title.contains(k))
}
pub(crate) fn version(row: &SqliteRow, now: i64) -> Result<Version> {
    let pool = Pool::parse(row.try_get("pool")?).ok_or(Error::Invalid)?;
    let role = Role::parse(row.try_get("role")?).ok_or(Error::Invalid)?;
    let category = Category::parse(row.try_get("category")?).ok_or(Error::Invalid)?;
    let from: Option<i64> = row.try_get("valid_from")?;
    let until: Option<i64> = row.try_get("valid_until")?;
    let available = row.try_get::<bool, _>("available")?;
    let superseded = row.try_get::<Option<i64>, _>("superseded_at")?.is_some();
    let verified_by: Option<String> = row.try_get("verified_by")?;
    let current = available
        && !superseded
        && category.allows(role, pool)
        && pool == Pool::VerifiedCurrent
        && from.is_some_and(|v| v <= now)
        && until.is_none_or(|v| now < v)
        && verified_by.as_ref().is_some_and(|s| !s.trim().is_empty());
    Ok(Version {
        low_confidence: row.try_get("low_confidence")?,
        meta: Metadata {
            restricted: row.try_get("restricted")?,
            supersedes_version_id: row.try_get("supersedes_version_id")?,
            version_id: row.try_get("id")?,
            expected_revision: row.try_get("metadata_revision")?,
            category,
            role,
            pool,
            valid_from: date(from)?,
            valid_until: date(until)?,
            verified_by,
        },
        title: row.try_get("title")?,
        source_filename: row.try_get("source_filename")?,
        series: row.try_get("series")?,
        revision: row.try_get("revision")?,
        weight: row.try_get("authority_weight")?,
        available,
        current,
        superseded,
        blob_hash: hex::encode(row.try_get::<&[u8], _>("blob_hash")?),
    })
}
pub(crate) async fn load(c: &mut SqliteConnection, id: &str, now: i64) -> Result<Version> {
    let row=sqlx::query("SELECT * FROM knowledge_versions WHERE id=? AND access_scope='local' AND subject='self' AND jurisdiction='CN'")
  .bind(id).fetch_optional(c).await?.ok_or(Error::Denied)?;
    version(&row, now)
}
async fn impacted(c: &mut SqliteConnection, id: &str) -> Result<Vec<Impact>> {
    let rows=sqlx::query_as::<_,(String,String,String)>("SELECT DISTINCT o.artifact_id,o.run_id,o.package_id
 FROM opinion_citations x JOIN local_opinions o USING(artifact_id,run_id) JOIN knowledge_versions v ON v.id=x.version_id
 WHERE x.version_id=? AND v.access_scope='local' AND v.subject='self' AND v.jurisdiction='CN' ORDER BY o.artifact_id")
   .bind(id).fetch_all(c).await?;
    Ok(rows
        .into_iter()
        .map(|(artifact_id, run_id, package_id)| Impact {
            artifact_id,
            run_id,
            package_id,
        })
        .collect())
}
impl Store {
    pub async fn find_impacted_opinions_by_knowledge_version(
        &self,
        id: &str,
    ) -> Result<Vec<Impact>> {
        let mut r = self.readers.acquire().await?;
        impacted(&mut r, id).await
    }
    pub async fn list_knowledge_versions(
        &self,
        page: &lw_kernel::Page,
        now: i64,
    ) -> Result<lw_kernel::PageResult<Version>> {
        let list = self.knowledge_page(&page.clone().into(), now).await?;
        Ok(lw_kernel::PageResult {
            items: list.items,
            next_cursor: list.next_cursor,
        })
    }
    pub async fn knowledge_page(
        &self,
        q: &lw_kernel::KnowledgeQuery,
        now: i64,
    ) -> Result<lw_kernel::KnowledgeList> {
        let page = lw_kernel::Page {
            limit: q.limit,
            cursor: q.cursor.clone(),
        };
        let n = page.size().map_err(|_| Error::Input)?;
        let group = q.group.as_deref().unwrap_or("");
        let pool = q
            .pool
            .as_ref()
            .map(serde_json::to_value)
            .transpose()?
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        let sql="WITH versions AS (SELECT *, CASE
      WHEN superseded_at IS NOT NULL OR pool='historical_only' THEN '历史废止'
      WHEN pool='verified_current' THEN CASE WHEN available=1 AND role='formal' AND category IN ('company_policy','business_rule','statute') AND valid_from<=?1 AND (valid_until IS NULL OR valid_until>?1) AND length(trim(verified_by))>0 THEN '现行有效' ELSE '历史废止' END
      WHEN category='contract_template' THEN '模板' WHEN category='internal_precedent' THEN '内部先例' ELSE '待核资料' END bucket
      FROM knowledge_versions WHERE access_scope='local' AND subject='self' AND jurisdiction='CN' AND (?2='' OR pool=?2))";
        let mut t = self.readers.begin().await?;
        let counts = sqlx::query_as(&format!(
            "{sql} SELECT bucket,count(*) FROM versions GROUP BY bucket"
        ))
        .bind(now)
        .bind(&pool)
        .fetch_all(&mut *t)
        .await?;
        let rows = sqlx::query(&format!(
            "{sql} SELECT * FROM versions WHERE (?3='' OR bucket=?3) AND id>?4 ORDER BY id LIMIT ?5"
        ))
        .bind(now)
        .bind(pool)
        .bind(group)
        .bind(page.cursor.as_deref().unwrap_or(""))
        .bind(n)
        .fetch_all(&mut *t)
        .await?;
        let items = rows
            .iter()
            .map(|r| version(r, now))
            .collect::<Result<Vec<_>>>()?;
        let r = page.finish(items, |v| v.meta.version_id.clone());
        Ok(lw_kernel::KnowledgeList {
            items: r.items,
            next_cursor: r.next_cursor,
            counts,
        })
    }
    pub async fn import_dropzone_file(
        &self,
        vault: &Vault,
        name: &str,
        now: i64,
    ) -> Result<Change> {
        self.ingest(vault, name, now, None, None).await
    }
    pub async fn ingest(
        &self,
        vault: &Vault,
        name: &str,
        now: i64,
        backend: Option<std::sync::Arc<dyn lw_kernel::PdfOcrBackend>>,
        binding: Option<(&lw_kernel::SourceRef, &str)>,
    ) -> Result<Change> {
        self.ingest_inner(vault, name, now, backend, binding, None)
            .await
    }
    /// Process downloaded originals outside the sync transaction. Recheck
    /// scope, revision, slot and digest in the committing transaction.
    pub async fn index_personal_visuals(
        &self,
        vault: &Vault,
        scope: &str,
        now: i64,
        backend: std::sync::Arc<dyn lw_kernel::PdfOcrBackend>,
    ) -> Result<()> {
        let rows=sqlx::query("SELECT a.* FROM message_attachments a JOIN message_content m USING(identity_id,message_id,revision)
        WHERE m.scope_id=? AND a.download_state='pending' AND a.import_source='feishu_personal' AND a.blob_hash IS NOT NULL AND m.revision=(SELECT max(revision) FROM messages WHERE identity_id=m.identity_id AND message_id=m.message_id) AND NOT EXISTS (SELECT 1 FROM message_tombstones t WHERE t.identity_id=m.identity_id AND t.message_id IN(m.message_id,m.parent_id,m.root_id)) ORDER BY m.source_time LIMIT 20")
        .bind(scope).fetch_all(&self.readers).await?;
        for row in rows {
            let source = lw_kernel::SourceRef {
                scope: scope.to_owned(),
                message: row.try_get("message_id")?,
                revision: row.try_get("revision")?,
            };
            let attachment: &str = row.try_get("attachment_id")?;
            let hash: lw_kernel::Hash = row
                .try_get::<&[u8], _>("blob_hash")?
                .try_into()
                .map_err(|_| Error::Invalid)?;
            self.source(&source, now).await?;
            match self
                .ingest_inner(
                    vault,
                    row.try_get("filename")?,
                    now,
                    Some(backend.clone()),
                    Some((&source, attachment)),
                    Some(hash),
                )
                .await
            {
                Ok(_) | Err(Error::Conflict) => (),
                Err(Error::Parse(_) | Error::Invalid | Error::Input) => {
                    let mut w = self.writer.lock().await;
                    let mut tx = w.begin().await?;
                    let changed=sqlx::query("UPDATE message_attachments SET download_state='manual_import_required' WHERE identity_id=? AND message_id=? AND revision=? AND attachment_id=? AND download_state='pending' AND blob_hash=?")
                    .bind(row.try_get::<&[u8],_>("identity_id")?).bind(&source.message).bind(source.revision).bind(attachment).bind(hash.as_slice()).execute(&mut *tx).await?;
                    if changed.rows_affected() == 1 {
                        ledger::append(&mut tx, now, "attachment.manual_required", hash).await?;
                    }
                    tx.commit().await?;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    pub(crate) async fn ingest_inner(
        &self,
        vault: &Vault,
        name: &str,
        now: i64,
        backend: Option<std::sync::Arc<dyn lw_kernel::PdfOcrBackend>>,
        binding: Option<(&lw_kernel::SourceRef, &str)>,
        downloaded: Option<lw_kernel::Hash>,
    ) -> Result<Change> {
        let vault = vault.clone();
        let key = name.to_owned();
        let (hash, len, chunks, title, category, pages) =
            tokio::task::spawn_blocking(move || -> Result<_> {
                let hash = if let Some(h) = downloaded {
                    h
                } else {
                    vault.import_drop(&key).map_err(|e| match e.kind() {
                        std::io::ErrorKind::FileTooLarge => {
                            Error::Parse(lw_parser::ParseError::FileLimit)
                        }
                        std::io::ErrorKind::PermissionDenied => Error::Denied,
                        _ => Error::Io(e),
                    })?
                };
                let bytes = vault.get(hash).map_err(|_| Error::Invalid)?;
                if lw_parser::visual(&key) {
                    let pages = backend
                        .ok_or(Error::Input)?
                        .extract(bytes.expose(), key.to_ascii_lowercase().ends_with(".pdf"))
                        .map_err(|e| {
                            Error::Parse(match e {
                                lw_kernel::VisualError::Limit => lw_parser::ParseError::FileLimit,
                                lw_kernel::VisualError::Encrypted => {
                                    lw_parser::ParseError::Encrypted
                                }
                                _ => lw_parser::ParseError::Invalid,
                            })
                        })?;
                    let chunks = lw_parser::visual_chunks(&pages)?;
                    let category = if key.contains("模板") {
                        Category::ContractTemplate
                    } else if key.contains("内部历史") {
                        Category::InternalPrecedent
                    } else {
                        Category::Unknown
                    };
                    return Ok((
                        hash,
                        bytes.expose().len() as i64,
                        chunks,
                        key,
                        category,
                        pages,
                    ));
                }
                let ast = lw_parser::parse(&key, bytes.expose())?;
                let title = ast
                    .active_text
                    .lines()
                    .find(|s| !s.trim().is_empty())
                    .unwrap_or(&key)
                    .trim_start_matches('#')
                    .trim()
                    .chars()
                    .take(96)
                    .collect::<String>();
                let category = if key.contains("模板")
                    || title.contains("模板")
                    || ast.active_text.contains("CONTRACT_TEMPLATE")
                {
                    Category::ContractTemplate
                } else if key.contains("内部历史")
                    || title.contains("内部先例")
                    || title.contains("内部历史")
                {
                    Category::InternalPrecedent
                } else {
                    Category::Unknown
                };
                Ok((
                    hash,
                    bytes.expose().len() as i64,
                    ast.chunks(),
                    title,
                    category,
                    vec![],
                ))
            })
            .await
            .map_err(|_| Error::Invalid)??;
        let series = if let Some((s, a)) = binding {
            format!(
                "file-{}",
                hex::encode(sha256(&serde_json::to_vec(&(s, a))?))
            )
        } else {
            hex::encode(sha256(name.as_bytes()))
        };
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let prior=sqlx::query_as::<_,(String,i64,Vec<u8>)>("SELECT id,revision,blob_hash FROM knowledge_versions WHERE series=? ORDER BY revision DESC LIMIT 1")
      .bind(&series).fetch_optional(&mut *tx).await?;
        let mut affected = vec![];
        let mut rev = 1;
        if let Some((old, r, h)) = &prior {
            let previous = load(&mut tx, old, now).await?;
            if *h == hash {
                return Ok(Change {
                    version: previous,
                    impacted: affected,
                });
            }
            rev = r.checked_add(1).ok_or(Error::Invalid)?;
            affected = impacted(&mut tx, old).await?;
            sqlx::query("UPDATE knowledge_versions SET pool='historical_only',superseded_at=?, metadata_revision=metadata_revision+1 WHERE id=?")
      .bind(now).bind(old).execute(&mut *tx).await?;
        }
        let id = hex::encode(sha256(
            format!("{series}/{rev}/{}", hex::encode(hash)).as_bytes(),
        ));
        sqlx::query("INSERT OR IGNORE INTO blobs(sha256,byte_size,created_at) VALUES(?,?,?)")
            .bind(hash.as_slice())
            .bind(len)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO knowledge_versions(id,series,revision,blob_hash,subject,jurisdiction,role,access_scope,available,category,title,source_filename,supersedes_version_id,restricted)
    VALUES(?,?,?,?,'self','CN','reference','local',1,?,?,?,?,?)")
   .bind(&id).bind(&series).bind(rev).bind(hash.as_slice()).bind(category.key()).bind(&title).bind(name).bind(prior.as_ref().map(|v|&v.0)).bind(category==Category::InternalPrecedent || key_is_confidential(name,&title)).execute(&mut *tx).await?;
        if pages.iter().any(|p| p.low_confidence) {
            sqlx::query("UPDATE knowledge_versions SET low_confidence=1 WHERE id=?")
                .bind(&id)
                .execute(&mut *tx)
                .await?;
        }
        for (i, p) in pages.iter().enumerate() {
            sqlx::query("INSERT OR IGNORE INTO document_pages VALUES(?,?,?,?,?,?,?)")
                .bind(hash.as_slice())
                .bind(i as i64)
                .bind(p.width)
                .bind(p.height)
                .bind(&p.extraction_kind)
                .bind(p.confidence)
                .bind(p.low_confidence)
                .execute(&mut *tx)
                .await?;
        }
        for (i, c) in chunks.iter().enumerate() {
            sqlx::query("INSERT INTO knowledge_chunks(chunk_id,version_id,chunk_index,clause_path,paragraph_index,byte_start,byte_end,text_content,text_sha256,token_estimate,locator_json)
      VALUES(?,?,?,?,?,?,?,?,?,?,?)")
      .bind(format!("{id}.{i}")).bind(&id).bind(i as i64).bind(&c.clause_path).bind(c.paragraph_index)
      .bind(c.byte_start).bind(c.byte_end).bind(&c.text_content).bind(c.text_sha256.as_slice()).bind(c.token_estimate).bind(&c.locator_json).execute(&mut *tx).await?;
            if !pages.is_empty() {
                sqlx::query("INSERT INTO document_bboxes SELECT chunk_id,?,json_extract(locator_json,'$.page_index'),json_extract(locator_json,'$.bboxes') FROM knowledge_chunks WHERE chunk_id=?").bind(hash.as_slice()).bind(format!("{id}.{i}")).execute(&mut *tx).await?;
            }
        }
        ledger::append(&mut tx, now, "knowledge.import", sha256(id.as_bytes())).await?;
        let mut v = load(&mut tx, &id, now).await?;
        if let Some((source, a)) = binding {
            let m = super::access::resolve(&mut tx, source, None).await?;
            let text = chunks
                .iter()
                .map(|c| c.text_content.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if text.trim().is_empty() {
                return Err(Error::Input);
            }
            let n=sqlx::query("UPDATE message_attachments SET manual_bound_at=?,import_source=?,download_state='ready',blob_hash=?,excerpt=?,analysis_authorized=0,auth_version=auth_version+1 WHERE identity_id=? AND message_id=? AND revision=? AND attachment_id=? AND download_state IN ('manual_import_required','pending') AND (? IS NULL OR (blob_hash=? AND import_source='feishu_personal'))")
            .bind(downloaded.is_none().then_some(now)).bind(if downloaded.is_some(){"feishu_personal"}else{"manual_local_bind"})
            .bind(hash.as_slice()).bind(text).bind(m.identity).bind(&source.message).bind(source.revision).bind(a)
            .bind(downloaded.as_ref().map(|v|v.as_slice())).bind(hash.as_slice()).execute(&mut *tx).await?;
            if n.rows_affected() != 1 {
                return Err(Error::Conflict);
            }
            sqlx::query("UPDATE knowledge_versions SET access_scope='attachment',available=0,restricted=1 WHERE id=?").bind(&id).execute(&mut *tx).await?;
            v.available = false;
            v.meta.restricted = true;
            ledger::append(
                &mut tx,
                now,
                if downloaded.is_some() {
                    "attachment.extracted"
                } else {
                    "attachment.bound"
                },
                sha256(&serde_json::to_vec(&(source, a, hash))?),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(Change {
            version: v,
            impacted: affected,
        })
    }
    pub async fn update_knowledge_metadata(&self, m: &Metadata, now: i64) -> Result<Change> {
        let from = instant(m.valid_from.as_deref())?;
        let until = instant(m.valid_until.as_deref())?;
        if !m.category.allows(m.role, m.pool)
            || from.zip(until).is_some_and(|(a, b)| a >= b)
            || m.verified_by.as_ref().is_some_and(|x| x.len() > 160)
            || (m.pool == Pool::VerifiedCurrent
                && (from.is_none_or(|f| f > now)
                    || until.is_some_and(|t| t <= now)
                    || m.verified_by.as_ref().is_none_or(|s| s.trim().is_empty())))
        {
            return Err(Error::Input);
        }
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let old = load(&mut tx, &m.version_id, now).await?;
        if (matches!(
            old.meta.category,
            Category::ContractTemplate | Category::InternalPrecedent
        ) && m.category != old.meta.category)
            || (old.superseded && m.pool != Pool::HistoricalOnly)
        {
            return Err(Error::Input);
        }
        let mut impacts = impacted(&mut tx, &m.version_id).await?;
        if let Some(ref id) = m.supersedes_version_id
            && Some(id) != old.meta.supersedes_version_id.as_ref()
        {
            if old.meta.supersedes_version_id.is_some()
                || m.pool != Pool::VerifiedCurrent
                || *id == m.version_id
            {
                return Err(Error::Input);
            }
            let previous = load(&mut tx, id, now).await?;
            if !previous.current {
                return Err(Error::Conflict);
            }
            sqlx::query("UPDATE knowledge_versions SET pool='historical_only',superseded_at=?,metadata_revision=metadata_revision+1 WHERE id=?")
            .bind(now).bind(id).execute(&mut *tx).await?;
            impacts.extend(impacted(&mut tx, id).await?);
            impacts.sort_by(|a, b| a.artifact_id.cmp(&b.artifact_id));
            impacts.dedup();
        }
        let result=sqlx::query("UPDATE knowledge_versions SET restricted=?, supersedes_version_id=coalesce(?,supersedes_version_id), category=?,role=?,pool=?,valid_from=?,valid_until=?,verified_by=?,metadata_revision=metadata_revision+1
    WHERE id=? AND metadata_revision=? AND available=1")
    .bind(m.restricted).bind(&m.supersedes_version_id).bind(m.category.key()).bind(m.role.key()).bind(m.pool.key()).bind(from).bind(until).bind(&m.verified_by)
    .bind(&m.version_id).bind(m.expected_revision).execute(&mut *tx).await?;
        if result.rows_affected() != 1 {
            return Err(Error::Conflict);
        }
        ledger::append(
            &mut tx,
            now,
            "knowledge.metadata",
            sha256(&serde_json::to_vec(m)?),
        )
        .await?;
        let changed = Change {
            version: load(&mut tx, &m.version_id, now).await?,
            impacted: impacts,
        };
        tx.commit().await?;
        Ok(changed)
    }
    pub async fn rebuild_fts_index(&self, now: i64) -> Result<u32> {
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        for statement in [
            "DELETE FROM case_file_chunks",
            "INSERT INTO case_file_chunks(rowid,body) SELECT rowid,body FROM case_segments",
            "INSERT INTO case_file_chunks(case_file_chunks) VALUES('integrity-check')",
            "DELETE FROM matter_fts",
            "INSERT INTO matter_fts(rowid,title,counterparty,requester,progress) SELECT rowid,title,counterparty,requester,json_extract(confirmed_fields,'$.progress') FROM legal_matters",
            "INSERT INTO matter_fts(matter_fts) VALUES('integrity-check')",
            "DELETE FROM knowledge_chunks_fts",
            "INSERT INTO knowledge_chunks_fts(rowid,text_content) SELECT row_id,text_content FROM knowledge_chunks ORDER BY row_id",
            "INSERT INTO knowledge_chunks_fts(knowledge_chunks_fts) VALUES('integrity-check')",
        ] {
            sqlx::query(statement).execute(&mut *tx).await?;
        }
        let (n,f):(u32,u32)=sqlx::query_as("SELECT (SELECT count(*) FROM knowledge_chunks),(SELECT count(*) FROM knowledge_chunks_fts)").fetch_one(&mut *tx).await?;
        if n != f {
            return Err(Error::Invalid);
        }
        ledger::append(
            &mut tx,
            now,
            "fts.rebuild",
            sha256(zh::DICTIONARY.as_bytes()),
        )
        .await?;
        tx.commit().await?;
        Ok(n)
    }
}

impl Store {
    pub async fn page_image(
        &self,
        vault: &Vault,
        chunk: &str,
        backend: std::sync::Arc<dyn lw_kernel::PdfOcrBackend>,
    ) -> Result<Option<lw_kernel::PageImage>> {
        let Some(r)=sqlx::query("SELECT d.*,p.low_confidence,p.extraction_kind,v.source_filename FROM document_bboxes d JOIN document_pages p USING(blob_hash,page_index) JOIN knowledge_chunks k USING(chunk_id) JOIN knowledge_versions v ON v.id=k.version_id AND v.blob_hash=d.blob_hash WHERE d.chunk_id=? AND v.access_scope='local' AND v.subject='self' AND v.available=1 AND v.jurisdiction='CN'").bind(chunk).fetch_optional(&self.readers).await? else{return Ok(None)};
        let hash = r
            .try_get::<&[u8], _>("blob_hash")?
            .try_into()
            .map_err(|_| Error::Invalid)?;
        let index: u32 = r.try_get("page_index")?;
        let pdf = r
            .try_get::<String, _>("source_filename")?
            .to_ascii_lowercase()
            .ends_with(".pdf");
        let vault = vault.clone();
        let png = tokio::task::spawn_blocking(move || {
            backend
                .render(
                    vault.get(hash).map_err(|_| Error::Invalid)?.expose(),
                    pdf,
                    index,
                )
                .map_err(|_| Error::Input)
        })
        .await
        .map_err(|_| Error::Invalid)??;
        Ok(Some(lw_kernel::PageImage {
            page_index: index,
            png,
            bboxes: serde_json::from_str(r.try_get("bboxes_json")?)?,
            low_confidence: r.try_get("low_confidence")?,
            extraction_kind: r.try_get("extraction_kind")?,
        }))
    }
}
