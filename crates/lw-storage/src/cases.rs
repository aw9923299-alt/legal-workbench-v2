use super::{Error, Result, Store, Vault, ledger, work::require};
use lw_kernel::{BlobStore, CaseFile, CaseInfo, PdfOcrBackend, Report, Segment, sha256};
use sqlx::{Connection, Row, SqliteConnection as Db};
use std::{path::Path, sync::Arc};

pub(super) async fn random(c: &mut Db) -> Result<String> {
    Ok(sqlx::query_scalar("SELECT lower(hex(randomblob(16)))")
        .fetch_one(c)
        .await?)
}
// Compatibility lookup is deliberately separate from allocation.
pub(super) async fn lookup(c: &mut Db, title: &str, id: Option<&str>) -> Result<Option<String>> {
    if let Some(id) = id {
        require(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM legal_matters WHERE owner='self' AND state='open' AND id=? AND title=?)").bind(id).bind(title).fetch_one(c).await?)?;
        return Ok(Some(id.to_string()));
    }
    let mut rows=sqlx::query_as::<_,(String,String)>("SELECT id,coalesce(counterparty,requester,'') FROM legal_matters WHERE owner='self' AND title=? ORDER BY rowid DESC LIMIT 101").bind(title).fetch_all(&mut *c).await?;
    if rows.len() > 1 {
        return Err(Error::Ambiguous(rows));
    }
    let Some((id, _)) = rows.pop() else {
        return Ok(None);
    };
    require(
        sqlx::query_scalar("SELECT state='open' FROM legal_matters WHERE id=?")
            .bind(&id)
            .fetch_one(c)
            .await?,
    )?;
    Ok(Some(id))
}
pub(super) async fn create(c: &mut Db, title: &str, channel: &str, now: i64) -> Result<String> {
    if title.trim().is_empty() || title.len() > 256 {
        return Err(Error::Input);
    }
    let id = random(c).await?;
    sqlx::query("INSERT INTO legal_matters(id,title,owner,state,version,source_channel,intake_at,updated_at) VALUES(?,?,'self','open',1,?,?,?)")
 .bind(&id).bind(title).bind(channel).bind(now).bind(now).execute(c).await?;
    Ok(id)
}
pub(super) async fn resolve(
    c: &mut Db,
    title: &str,
    id: Option<&str>,
    channel: &str,
    now: i64,
) -> Result<String> {
    if let Some(id) = lookup(c, title, id).await? {
        return Ok(id);
    }
    create(c, title, channel, now).await
}
pub(super) fn info(r: &sqlx::sqlite::SqliteRow) -> Result<CaseInfo> {
    let get = |name: &str| {
        r.try_get::<Option<String>, _>(name)
            .map(Option::unwrap_or_default)
    };
    Ok(CaseInfo {
        title: get("title")?,
        source_channel: get("source_channel")?,
        requester: get("requester")?,
        counterparty: get("counterparty")?,
        category: get("category")?,
        risk_level: get("risk_level")?,
        summary: get("summary")?,
    })
}
pub(super) async fn files(c: &mut Db, id: &str) -> Result<Vec<CaseFile>> {
    sqlx::query("SELECT * FROM case_files WHERE matter_id=? ORDER BY created_at DESC,rowid DESC")
        .bind(id)
        .fetch_all(c)
        .await?
        .iter()
        .map(|r| {
            Ok(CaseFile {
                file_id: r.try_get("file_id")?,
                series_id: r.try_get("series_id")?,
                version_no: r.try_get("version_no")?,
                filename: r.try_get("filename")?,
                blob_hash: hex::encode(r.try_get::<Vec<u8>, _>("blob_hash")?),
                parser_kind: r.try_get("parser_kind")?,
                page_count: r.try_get("page_count")?,
                segment_count: r.try_get("segment_count")?,
                analysis_authorized: r.try_get("analysis_authorized")?,
                auth_version: r.try_get("auth_version")?,
                created_at: r.try_get::<i64, _>("created_at")?.to_string(),
            })
        })
        .collect()
}
impl Store {
    pub async fn save_case(
        &self,
        edit: Option<(&str, u32)>,
        p: &CaseInfo,
        now: i64,
    ) -> Result<Report> {
        self.save_with_files(edit, p, now, vec![]).await
    }
    async fn save_with_files(
        &self,
        edit: Option<(&str, u32)>,
        p: &CaseInfo,
        now: i64,
        files: Vec<IncomingFile>,
    ) -> Result<Report> {
        if p.title.trim().is_empty()
            || p.title.len() > 256
            || p.summary.len() > 8192
            || [&p.requester, &p.counterparty, &p.category, &p.risk_level]
                .iter()
                .any(|s| s.len() > 256)
            || !matches!(
                p.source_channel.as_str(),
                "verbal" | "local" | "wechat" | "email" | "feishu"
            )
        {
            return Err(Error::Input);
        }
        let mut w = self.writer.lock().await;
        let mut t = w.begin().await?;
        let (id, version) = if let Some((id, rev)) = edit {
            (id.to_owned(), rev)
        } else {
            (create(&mut t, &p.title, &p.source_channel, now).await?, 1)
        };
        let n=sqlx::query("UPDATE legal_matters SET title=?,source_channel=?,requester=?,counterparty=?,category=?,risk_level=?,summary=?,updated_at=?,version=version+? WHERE id=? AND owner='self' AND version=? AND state='open'").bind(&p.title).bind(&p.source_channel).bind(&p.requester).bind(&p.counterparty).bind(&p.category).bind(&p.risk_level).bind(&p.summary).bind(now).bind(edit.is_some()).bind(&id).bind(version).execute(&mut *t).await?;
        require(n.rows_affected() == 1)?;
        ledger::append(
            &mut t,
            now,
            if edit.is_some() {
                "case.edit"
            } else {
                "case.create"
            },
            sha256(&serde_json::to_vec(&(&id, p, version))?),
        )
        .await?;
        for (index, f) in files.into_iter().enumerate() {
            let file = random(&mut t).await?;
            sqlx::query("INSERT OR IGNORE INTO blobs(sha256,byte_size,created_at) VALUES(?,?,?)")
                .bind(f.hash.as_slice())
                .bind(f.len)
                .bind(now)
                .execute(&mut *t)
                .await?;
            sqlx::query("INSERT INTO case_files(file_id,matter_id,series_id,version_no,filename,blob_hash,parser_kind,page_count,segment_count,created_at,source_kind) VALUES(?1,?2,?1,1,?3,?4,?5,?6,?7,?8,?9)")
 .bind(&file).bind(&id).bind(f.name).bind(f.hash.as_slice()).bind(f.kind).bind(f.pages).bind(f.segments.len() as i64).bind(now).bind(if p.source_channel=="wechat"{"wechat_paste"}else if index==0{"email_body"}else{"email"}).execute(&mut *t).await?;
            for (i, s) in f.segments.into_iter().enumerate() {
                sqlx::query("INSERT INTO case_segments VALUES(?,?,?,?)")
                    .bind(&file)
                    .bind(i as i64 + 1)
                    .bind(s.text_content)
                    .bind(s.locator_json)
                    .execute(&mut *t)
                    .await?;
            }
            ledger::append(
                &mut t,
                now,
                "case.intake",
                sha256(&serde_json::to_vec(&(&id, &file, f.hash))?),
            )
            .await?;
        }
        t.commit().await?;
        Ok(Report::Id(id))
    }
    pub async fn case_segments(&self, id: &str, file: &str, after: u32) -> Result<Report> {
        let rows=sqlx::query("SELECT ordinal,body,locator FROM case_segments JOIN case_files USING(file_id) WHERE matter_id=? AND file_id=? AND ordinal>? ORDER BY ordinal LIMIT 10").bind(id).bind(file).bind(after).fetch_all(&self.readers).await?;
        Ok(Report::Segments(
            rows.iter()
                .map(|r| {
                    Ok(Segment {
                        ordinal: r.try_get("ordinal")?,
                        body: r.try_get("body")?,
                        locator: r.try_get("locator")?,
                    })
                })
                .collect::<Result<_>>()?,
        ))
    }
    pub async fn attach_file(
        &self,
        v: &Vault,
        id: &str,
        series: Option<&str>,
        path: String,
        backend: Arc<dyn PdfOcrBackend>,
        now: i64,
    ) -> Result<Report> {
        let vault = v.clone();
        let (name, hash, len, kind, pages, segments) =
            tokio::task::spawn_blocking(move || -> Result<_> {
                let src = Path::new(&path);
                let name = src
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or(Error::Input)?
                    .to_string();
                let kind = src
                    .extension()
                    .and_then(|e| e.to_str())
                    .ok_or(Error::Input)?
                    .to_ascii_lowercase();
                if !lw_parser::visual(&name) && !matches!(kind.as_str(), "txt" | "md" | "docx") {
                    return Err(Error::Input);
                }
                let hash = vault.import_selected(src).map_err(|e| {
                    if e.kind() == std::io::ErrorKind::FileTooLarge {
                        Error::Parse(lw_parser::ParseError::FileLimit)
                    } else {
                        Error::Input
                    }
                })?;
                let raw = vault.get(hash).map_err(|_| Error::Invalid)?;
                let b = raw.expose();
                let (pages, segments) = extract(&name, b, backend.as_ref())?;
                Ok((name, hash, b.len() as i64, kind, pages, segments))
            })
            .await
            .map_err(|_| Error::Invalid)??;
        let mut w = self.writer.lock().await;
        let mut t = w.begin().await?;
        require(sqlx::query("UPDATE legal_matters SET updated_at=?,version=version+1 WHERE id=? AND owner='self' AND state='open'").bind(now).bind(id).execute(&mut *t).await?.rows_affected()==1)?;
        let file = random(&mut t).await?;
        let (series, n) = if let Some(s) = series {
            let last: Option<i64> = sqlx::query_scalar(
                "SELECT max(version_no) FROM case_files WHERE matter_id=? AND series_id=?",
            )
            .bind(id)
            .bind(s)
            .fetch_one(&mut *t)
            .await?;
            (s, last.ok_or(Error::Conflict)? + 1)
        } else {
            (file.as_str(), 1)
        };
        sqlx::query("INSERT OR IGNORE INTO blobs(sha256,byte_size,created_at) VALUES(?,?,?)")
            .bind(hash.as_slice())
            .bind(len)
            .bind(now)
            .execute(&mut *t)
            .await?;
        sqlx::query("INSERT INTO case_files(file_id,matter_id,series_id,version_no,filename,blob_hash,parser_kind,page_count,segment_count,created_at) VALUES(?,?,?,?,?,?,?,?,?,?)")
 .bind(&file).bind(id).bind(series).bind(n).bind(name).bind(hash.as_slice()).bind(kind).bind(pages).bind(segments.len() as i64).bind(now).execute(&mut *t).await?;
        for (i, s) in segments.into_iter().enumerate() {
            sqlx::query("INSERT INTO case_segments VALUES(?,?,?,?)")
                .bind(&file)
                .bind(i as i64 + 1)
                .bind(s.text_content)
                .bind(s.locator_json)
                .execute(&mut *t)
                .await?;
        }
        ledger::append(
            &mut t,
            now,
            "case.attach",
            sha256(&serde_json::to_vec(&(id, &file, series, n, hash))?),
        )
        .await?;
        t.commit().await?;
        Ok(Report::Id(file))
    }
}

struct IncomingFile {
    name: String,
    hash: [u8; 32],
    len: i64,
    kind: String,
    pages: Option<u32>,
    segments: Vec<lw_parser::ParsedChunk>,
}
fn extract(
    name: &str,
    b: &[u8],
    backend: &dyn PdfOcrBackend,
) -> Result<(Option<u32>, Vec<lw_parser::ParsedChunk>)> {
    let kind = name.rsplit('.').next().unwrap_or("").to_lowercase();
    let (pages, segments) = if lw_parser::visual(name) {
        let p = backend.extract(b, kind == "pdf").map_err(|e| {
            Error::Parse(match e {
                lw_kernel::VisualError::Encrypted => lw_parser::ParseError::Encrypted,
                lw_kernel::VisualError::Limit => lw_parser::ParseError::FileLimit,
                _ => lw_parser::ParseError::Invalid,
            })
        })?;
        (Some(p.len() as u32), lw_parser::visual_chunks(&p)?)
    } else {
        (None, lw_parser::parse(name, b)?.chunks())
    };
    if segments.is_empty() {
        return Err(Error::Parse(lw_parser::ParseError::Invalid));
    }

    Ok((pages, segments))
}
impl Store {
    pub async fn accept_intake(
        &self,
        v: &Vault,
        raw: lw_parser::intake::Intake,
        p: &CaseInfo,
        backend: Arc<dyn PdfOcrBackend>,
        now: i64,
    ) -> Result<Report> {
        require(raw.info.source_channel == p.source_channel)?;
        let vault = v.clone();
        let files = tokio::task::spawn_blocking(move || {
            raw.files
                .into_iter()
                .map(|(name, bytes)| {
                    let (pages, segments) = extract(&name, &bytes, backend.as_ref())?;
                    let hash = vault.put(&bytes).map_err(|_| Error::Invalid)?;
                    let kind = name.rsplit('.').next().unwrap_or("").to_lowercase();
                    Ok(IncomingFile {
                        name,
                        hash,
                        len: bytes.len() as i64,
                        kind,
                        pages,
                        segments,
                    })
                })
                .collect::<Result<Vec<_>>>()
        })
        .await
        .map_err(|_| Error::Invalid)??;
        self.save_with_files(None, p, now, files).await
    }
}
