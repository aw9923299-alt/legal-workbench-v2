use super::{Error, Result, Store, Vault, knowledge, ledger, vault};
use lw_kernel::{BatchItem, BlobStore, Hash, PdfOcrBackend, RedlinePlan, RedlineResult, sha256};
use sqlx::{Connection, Row};
use std::{
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::Read,
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawFd, FromRawFd},
    },
    sync::Arc,
};
fn link(v: &Vault, h: Hash, suffix: &str) -> Result<String> {
    let digest = hex::encode(h);
    let name = format!("{digest}.{suffix}");
    let src = v.root.join("cas").join(digest);
    let dst = v.root.join("archive").join(&name);
    vault::verify(&src, h)?;
    if let Err(e) = fs::hard_link(src, &dst)
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(e.into());
    }
    vault::verify(&dst, h)?;
    File::open(v.root.join("archive"))?.sync_all()?;
    Ok(name)
}
#[derive(PartialEq)]
struct Original {
    source_filename: String,
    blob_hash: String,
    available: bool,
    matter: Option<String>,
    revision: u32,
}
async fn original_doc(c: &mut sqlx::SqliteConnection, id: &str, now: i64) -> Result<Original> {
    if let Some((name,hash,matter,revision))=sqlx::query_as::<_,(String,Vec<u8>,String,u32)>("SELECT filename,blob_hash,matter_id,version_no FROM case_files f JOIN legal_matters m ON f.matter_id=m.id WHERE file_id=? AND owner='self' AND state='open'").bind(id).fetch_optional(&mut *c).await?{
 return Ok(Original{source_filename:name,blob_hash:hex::encode(hash),available:true,matter:Some(matter),revision})
 }
    let k = knowledge::load(c, id, now).await?;
    Ok(Original {
        source_filename: k.source_filename,
        blob_hash: k.blob_hash,
        available: k.available,
        matter: None,
        revision: k.meta.expected_revision,
    })
}
impl Store {
    pub async fn find_docx_paragraphs(
        &self,
        v: &Vault,
        q: lw_kernel::ParagraphQuery,
        now: i64,
    ) -> Result<Vec<lw_kernel::ParagraphHit>> {
        let original =
            original_doc(&mut *self.readers.acquire().await?, &q.version_id, now).await?;
        if !original.available
            || !original
                .source_filename
                .to_ascii_lowercase()
                .ends_with(".docx")
            || q.expected.trim().is_empty()
            || q.expected.len() > 8192
        {
            return Err(Error::Input);
        }
        let h = hex::decode(&original.blob_hash)
            .map_err(|_| Error::Invalid)?
            .try_into()
            .map_err(|_| Error::Invalid)?;
        let b = v.get(h).map_err(|_| Error::Invalid)?;
        tokio::task::spawn_blocking(move || {
            let ast = lw_parser::parse("contract.docx", b.expose())?;
            let mut out = vec![];
            for p in ast.paragraphs {
                let l = p.locator;
                let text = &ast.active_text[l.byte_start as usize..l.byte_end as usize];
                if let Some(pos) = text.find(&q.expected) {
                    let from = text[..pos]
                        .char_indices()
                        .rev()
                        .nth(30)
                        .map_or(0, |(i, _)| i);
                    if l.clause_path.len() > 4096 || out.len() >= 100 {
                        return Err(Error::Input);
                    }
                    out.push(lw_kernel::ParagraphHit {
                        paragraph_index: l.paragraph_index,
                        clause_path: l.clause_path,
                        excerpt: text[from..].chars().take(150).collect(),
                    })
                }
            }
            Ok(out)
        })
        .await
        .map_err(|_| Error::Invalid)?
    }

    pub async fn export_docx_redline(
        &self,
        v: &Vault,
        plan: RedlinePlan,
        now: i64,
    ) -> Result<RedlineResult> {
        let _lock = self.preservation.lock().await;
        v.inspect()?;
        let original =
            original_doc(&mut *self.readers.acquire().await?, &plan.version_id, now).await?;
        if !original.available
            || !original
                .source_filename
                .to_ascii_lowercase()
                .ends_with(".docx")
        {
            return Err(Error::Input);
        }
        let source: Hash = hex::decode(&original.blob_hash)
            .map_err(|_| Error::Invalid)?
            .try_into()
            .map_err(|_| Error::Invalid)?;
        let bytes = v.get(source).map_err(|_| Error::Invalid)?;
        if original.matter.is_some() && original.matter != plan.matter_id {
            return Err(Error::Conflict);
        }
        let count = plan.edits.len() as u32;
        let out = tokio::task::spawn_blocking(move || {
            let ast = lw_parser::parse("contract.docx", bytes.expose())?;
            for (i, e) in plan.edits.iter().enumerate() {
                let mut hits = ast.paragraphs.iter().filter(|p| {
                    ast.active_text[p.locator.byte_start as usize..p.locator.byte_end as usize]
                        .contains(&e.expected)
                });
                if hits.nth(1).is_some()
                    && (!plan
                        .confirmed
                        .as_ref()
                        .is_some_and(|a| a.contains(&(i as u32)))
                        || !ast.paragraphs.iter().any(|p| {
                            p.locator.paragraph_index == e.paragraph_index
                                && ast.active_text
                                    [p.locator.byte_start as usize..p.locator.byte_end as usize]
                                    .contains(&e.expected)
                        }))
                {
                    return Err(lw_parser::ParseError::Invalid);
                }
            }
            lw_parser::redline::export_docx_redline(bytes.expose(), &plan.edits)
        })
        .await
        .map_err(|_| Error::Invalid)??;
        let doc = v.put(&out.docx).map_err(|_| Error::Invalid)?;
        let table = v.put(out.markdown.as_bytes()).map_err(|_| Error::Invalid)?;
        let applied = count - out.skipped_edits.len() as u32;
        let date = time::OffsetDateTime::from_unix_timestamp(now.div_euclid(1000) + 28800)
            .map_err(|_| Error::Input)?
            .date();
        let stem = original
            .source_filename
            .rsplit_once('.')
            .ok_or(Error::Input)?
            .0;
        let display_name = format!("{stem}-法务修订-{date}.docx");
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        if original_doc(&mut tx, &plan.version_id, now).await? != original {
            return Err(Error::Conflict);
        }
        for (hash, len) in [(doc, out.docx.len()), (table, out.markdown.len())] {
            sqlx::query("INSERT OR IGNORE INTO blobs(sha256,byte_size,created_at) VALUES(?,?,?)")
                .bind(hash.as_slice())
                .bind(len as i64)
                .bind(now)
                .execute(&mut *tx)
                .await?;
        }
        if let Some(m) = &plan.matter_id {
            super::work::require(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM legal_matters WHERE id=? AND owner='self' AND state='open')").bind(m).fetch_one(&mut *tx).await?)?;
        }
        let export_id=sqlx::query("INSERT INTO redline_exports(version_id,case_file_id,matter_id,doc_hash,table_hash,display_name,applied,skipped,created_at) VALUES(?,?,?,?,?,?,?,?,?)").bind(original.matter.is_none().then_some(&plan.version_id)).bind(original.matter.is_some().then_some(&plan.version_id)).bind(&plan.matter_id).bind(doc.as_slice()).bind(table.as_slice()).bind(&display_name).bind(applied).bind(count-applied).bind(now).execute(&mut *tx).await?.last_insert_rowid().to_string();
        ledger::append(
            &mut tx,
            now,
            "redline.exported",
            sha256(&serde_json::to_vec(&(source, doc, table))?),
        )
        .await?;
        tx.commit().await?;
        drop(w);
        // Durable intent in SQLite. Each projection can be replayed on startup.
        let markdown = link(v, table, "md")?;
        let docx = link(v, doc, "docx")?;
        Ok(RedlineResult {
            export_id,
            display_name,
            docx,
            markdown,
            preview: out.markdown.chars().take(32000).collect(),
            applied,
            skipped_edits: out.skipped_edits,
        })
    }
    pub async fn recover_redlines(&self, v: &Vault) -> Result<()> {
        v.inspect()?;
        for (d, t) in sqlx::query_as::<_, (Vec<u8>, Vec<u8>)>(
            "SELECT DISTINCT doc_hash,table_hash FROM redline_exports",
        )
        .fetch_all(&self.readers)
        .await?
        {
            for (h, s) in [(t, "md"), (d, "docx")] {
                link(v, h.try_into().map_err(|_| Error::Invalid)?, s)?;
            }
        }
        Ok(())
    }
    pub fn preview_dir(&self, v: &Vault, sub: &str) -> Result<lw_kernel::Report> {
        v.inspect()?;
        let mut path = v.root.join("workspace/dropzone");
        if !sub.is_empty() {
            if !safe(sub) {
                return Err(Error::Input);
            }
            path.push(sub);
        }
        let m = path.symlink_metadata()?;
        if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } {
            return Err(Error::Denied);
        }
        let mut out = vec![];
        for f in fs::read_dir(path)?.take(1001) {
            let f = f?;
            if sub.is_empty() && !f.file_type()?.is_dir() {
                continue;
            }
            out.push(f.file_name().into_string().map_err(|_| Error::Input)?);
        }
        if out.len() > 1000 {
            return Err(Error::Input);
        }
        out.sort();
        Ok(lw_kernel::Report::Directory(out))
    }
    pub async fn import_dir(
        &self,
        v: &Vault,
        sub: &str,
        now: i64,
        backend: Option<Arc<dyn PdfOcrBackend>>,
    ) -> Result<Vec<BatchItem>> {
        v.inspect()?;
        if !safe(sub) {
            return Err(Error::Input);
        }
        let path = v.root.join("workspace/dropzone").join(sub);
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&path)?;
        if dir.metadata()?.uid() != unsafe { libc::geteuid() } {
            return Err(Error::Denied);
        }
        let mut names = fs::read_dir(path)?
            .take(1001)
            .map(|e| e?.file_name().into_string().map_err(|_| Error::Input))
            .collect::<Result<Vec<_>>>()?;
        if names.len() > 1000 {
            return Err(Error::Input);
        }
        names.sort();
        let mut results = vec![];
        for filename in names {
            let outcome = async {
                let h = import_child(&dir, v, &filename)?;
                self.ingest_inner(v, &filename, now, backend.clone(), None, Some(h))
                    .await
            }
            .await;
            let (version_id, error) = match outcome {
                Ok(c) => (Some(c.version.meta.version_id), None),
                Err(e) => (None, Some(e.to_string())),
            };
            results.push(BatchItem {
                filename,
                version_id,
                error,
            });
        }
        Ok(results)
    }
}
fn safe(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 240
        && !s.starts_with('.')
        && !s.contains(['/', '\\', ':'])
        && !s.chars().any(char::is_control)
}
fn import_child(dir: &File, v: &Vault, name: &str) -> Result<Hash> {
    if !safe(name)
        || !matches!(
            name.to_ascii_lowercase().rsplit('.').next(),
            Some("txt" | "md" | "pdf" | "docx" | "png" | "jpg" | "jpeg")
        )
    {
        return Err(Error::Input);
    }
    let n = CString::new(name).map_err(|_| Error::Input)?;
    // Resolve exactly one basename against the pinned directory, even after a rename.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            n.as_ptr(),
            libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
        )
    };
    if fd < 0 {
        return Err(Error::Denied);
    }
    let f = unsafe { File::from_raw_fd(fd) };
    let m = f.metadata()?;
    if !m.is_file() || m.nlink() != 1 || m.uid() != unsafe { libc::geteuid() } {
        return Err(Error::Denied);
    }
    let limit = if lw_parser::visual(name) {
        lw_parser::MAX_VISUAL
    } else {
        lw_parser::MAX_FILE
    };
    let mut b = vec![];
    f.take(limit as u64 + 1).read_to_end(&mut b)?;
    if b.len() > limit {
        return Err(Error::Input);
    }
    v.put(&b).map_err(|_| Error::Invalid)
}

pub(super) fn independent_copy(v: &Vault, raw: &str, h: Hash, ext: &str) -> Result<()> {
    use std::io::Write;
    let p = std::path::Path::new(raw);
    let name = p.file_name().and_then(|s| s.to_str()).ok_or(Error::Input)?;
    if !p.is_absolute() || !safe(name) || !name.to_ascii_lowercase().ends_with(ext) {
        return Err(Error::Input);
    }
    let dir = p.parent().ok_or(Error::Input)?.canonicalize()?;
    if dir.starts_with(v.root.canonicalize()?) {
        return Err(Error::Denied);
    }
    let dest = dir.join(name);
    let data = v.get(h).map_err(|_| Error::Invalid)?;
    if sha256(data.expose()) != h {
        return Err(Error::Invalid);
    }
    let mut out = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&dest)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                Error::Conflict
            } else {
                e.into()
            }
        })?;
    out.write_all(data.expose())?;
    out.sync_all()?;
    if vault::hash_file(&dest)? != h || out.metadata()?.nlink() != 1 {
        return Err(Error::Invalid);
    }
    Ok(())
}
impl Store {
    pub async fn case_exports(&self, id: &str) -> Result<lw_kernel::Report> {
        let mut items = vec![];
        for r in sqlx::query(
            "SELECT * FROM redline_exports WHERE matter_id=? ORDER BY id DESC LIMIT 500",
        )
        .bind(id)
        .fetch_all(&self.readers)
        .await?
        {
            items.push(lw_kernel::CaseExport {
                export_id: r.get::<i64, _>("id").to_string(),
                name: r.try_get("display_name")?,
                hash: hex::encode(r.get::<Vec<u8>, _>("doc_hash")),
                case_file_id: r.try_get("case_file_id")?,
                saved: r.get::<Option<Vec<u8>>, _>("saved_hash").is_some(),
                skipped: r.try_get("skipped")?,
                applied: r.try_get("applied")?,
            });
        }
        Ok(lw_kernel::Report::Exports(items))
    }
    pub async fn save_delivery_copy(
        &self,
        v: &Vault,
        id: &str,
        path: &str,
        now: i64,
    ) -> Result<String> {
        if let Some(raw) = id.strip_prefix("register.") {
            let (format, digest) = raw.split_once('.').ok_or(Error::Input)?;
            if !matches!(format, "csv" | "md") {
                return Err(Error::Input);
            }
            let h: Hash = hex::decode(digest)
                .map_err(|_| Error::Input)?
                .try_into()
                .map_err(|_| Error::Input)?;
            super::work::require(
                sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM audit_events WHERE action=? AND object_hash=?)",
                )
                .bind(format!("register.{format}"))
                .bind(h.as_slice())
                .fetch_one(&self.readers)
                .await?,
            )?;
            independent_copy(v, path, h, &format!(".{format}"))?;
            return Ok(digest.to_string());
        }
        let h: Vec<u8> = sqlx::query_scalar("SELECT doc_hash FROM redline_exports WHERE id=?")
            .bind(id)
            .fetch_one(&self.readers)
            .await?;
        let hash: Hash = h.try_into().map_err(|_| Error::Invalid)?;
        independent_copy(v, path, hash, ".docx")?;
        let mut w = self.writer.lock().await;
        let mut t = w.begin().await?;
        sqlx::query("UPDATE redline_exports SET saved_hash=? WHERE id=? AND doc_hash=?")
            .bind(hash.as_slice())
            .bind(id)
            .bind(hash.as_slice())
            .execute(&mut *t)
            .await?;
        ledger::append(
            &mut t,
            now,
            "redline.saved",
            sha256(&serde_json::to_vec(&(id, hash))?),
        )
        .await?;
        t.commit().await?;
        Ok(hex::encode(hash))
    }
}
use lw_kernel::{DiffPage, DiffRequest, DraftKey, Opinion, RedlineDraft, Report};
async fn check_key(c: &mut sqlx::SqliteConnection, key: &DraftKey, now: i64) -> Result<Original> {
    let source = original_doc(c, &key.source_id, now).await?;
    let owner: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM legal_matters WHERE id=? AND owner='self' AND state='open')",
    )
    .bind(&key.matter_id)
    .fetch_one(c)
    .await?;
    if !owner
        || !source.available
        || !source.source_filename.to_lowercase().ends_with(".docx")
        || match source.matter.as_ref() {
            Some(m) => key.source_kind != "case_file" || m != &key.matter_id,
            None => key.source_kind != "knowledge",
        }
    {
        return Err(Error::Conflict);
    }
    Ok(source)
}
async fn ast(v: &Vault, o: Original) -> Result<lw_parser::LegalDocumentAst> {
    let h = hex::decode(o.blob_hash)
        .map_err(|_| Error::Invalid)?
        .try_into()
        .map_err(|_| Error::Invalid)?;
    let bytes = v.get(h).map_err(|_| Error::Invalid)?;
    Ok(
        tokio::task::spawn_blocking(move || lw_parser::parse("source.docx", bytes.expose()))
            .await
            .map_err(|_| Error::Invalid)??,
    )
}
impl Store {
    pub async fn redline_draft(
        &self,
        key: &DraftKey,
        save: Option<RedlineDraft>,
        clear: bool,
        now: i64,
    ) -> Result<Report> {
        let mut w = self.writer.lock().await;
        let mut t = w.begin_with("BEGIN IMMEDIATE").await?;
        check_key(&mut t, key, now).await?;
        let prior:Option<(String,String,i64)>=sqlx::query_as("SELECT author,edits_json,updated_at FROM redline_drafts WHERE matter_id=? AND source_kind=? AND source_id=?").bind(&key.matter_id).bind(&key.source_kind).bind(&key.source_id).fetch_optional(&mut *t).await?;
        let mut current = match prior {
            Some((author, s, at)) => Some(RedlineDraft {
                author,
                edits: serde_json::from_str(&s)?,
                updated_at: at.to_string(),
            }),
            None => None,
        };
        if let Some(mut d) = save {
            if current.as_ref().map_or("", |v| &v.updated_at) != d.updated_at {
                return Err(Error::Conflict);
            }
            if d.edits.len() > 100 || d.author.len() > 256 || serde_json::to_vec(&d)?.len() > 60000
            {
                return Err(Error::Input);
            }
            let stamp = now.max(d.updated_at.parse::<i64>().unwrap_or(0) + 1);
            if clear {
                sqlx::query("DELETE FROM redline_drafts WHERE matter_id=? AND source_kind=? AND source_id=?").bind(&key.matter_id).bind(&key.source_kind).bind(&key.source_id).execute(&mut *t).await?;
                current = None;
            } else {
                sqlx::query("INSERT INTO redline_drafts VALUES(?,?,?,?,?,?) ON CONFLICT DO UPDATE SET edits_json=excluded.edits_json,author=excluded.author,updated_at=excluded.updated_at").bind(&key.matter_id).bind(&key.source_kind).bind(&key.source_id).bind(serde_json::to_string(&d.edits)?).bind(&d.author).bind(stamp).execute(&mut *t).await?;
                d.updated_at = stamp.to_string();
                current = Some(d);
            }
            ledger::append(
                &mut t,
                now,
                "redline.draft",
                sha256(&serde_json::to_vec(&(key, &current))?),
            )
            .await?;
        }
        t.commit().await?;
        Ok(Report::RedlineDraft(current))
    }
    pub async fn redline_paragraphs(
        &self,
        v: &Vault,
        key: &DraftKey,
        after: u32,
        now: i64,
    ) -> Result<Report> {
        let o = check_key(&mut *self.readers.acquire().await?, key, now).await?;
        let a = ast(v, o).await?;
        let mut rows = vec![];
        let mut bytes = 0;
        for p in lw_parser::paragraphs(&a)
            .into_iter()
            .skip(after as usize)
            .take(24)
        {
            bytes += serde_json::to_vec(&p)?.len() + 1;
            if bytes > 1400000 {
                if rows.is_empty() {
                    return Err(Error::Input);
                }
                break;
            }
            rows.push(p)
        }
        Ok(Report::Paragraphs {
            rows,
            total: a.paragraphs.len() as u32,
        })
    }
    pub async fn import_edits(
        &self,
        v: &Vault,
        key: &DraftKey,
        id: &str,
        indices: &[u32],
        now: i64,
    ) -> Result<Report> {
        if indices.is_empty() || indices.len() > 100 {
            return Err(Error::Input);
        }
        let o = check_key(&mut *self.readers.acquire().await?, key, now).await?;
        let raw:String=sqlx::query_scalar("SELECT o.opinion_json FROM local_opinions o JOIN review_packages p ON p.id=o.package_id JOIN evidence_manifests e ON e.digest=p.manifest_hash WHERE o.artifact_id=? AND e.matter_id=? AND json_extract(o.question_json,'$.stage')='contract_review'").bind(id).bind(&key.matter_id).fetch_optional(&self.readers).await?.ok_or(Error::Conflict)?;
        let opinion: Opinion = serde_json::from_str(&raw)?;
        let rows = lw_parser::paragraphs(&ast(v, o).await?);
        let Report::RedlineDraft(old) = self.redline_draft(key, None, false, now).await? else {
            return Err(Error::Invalid);
        };
        let mut draft = old.unwrap_or(RedlineDraft {
            author: String::new(),
            edits: vec![],
            updated_at: String::new(),
        });
        for (n, &idx) in indices.iter().enumerate() {
            if indices[..n].contains(&idx) {
                return Err(Error::Input);
            }
            let p = opinion
                .clause_edit_proposals
                .get(idx as usize)
                .ok_or(Error::Input)?;
            draft.edits.push(lw_parser::proposed_edit(&rows, p));
        }
        self.redline_draft(key, Some(draft), false, now).await
    }
    pub async fn diff_versions(&self, v: &Vault, q: DiffRequest, now: i64) -> Result<Report> {
        let pair:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM case_files a JOIN case_files b USING(matter_id,series_id) JOIN legal_matters m ON a.matter_id=m.id WHERE a.matter_id=? AND a.file_id=? AND b.file_id=? AND a.version_no<b.version_no AND m.owner='self')").bind(&q.matter_id).bind(&q.old_id).bind(&q.new_id).fetch_one(&self.readers).await?;
        if !pair {
            return Err(Error::Conflict);
        }
        let mut c = self.readers.acquire().await?;
        let a = original_doc(&mut c, &q.old_id, now).await?;
        let b = original_doc(&mut c, &q.new_id, now).await?;
        drop(c);
        let (a, b) = tokio::try_join!(ast(v, a), ast(v, b))?;
        let lines = tokio::task::spawn_blocking(move || lw_parser::diff_legal_documents(&a, &b))
            .await
            .map_err(|_| Error::Invalid)?;
        let mut counts = std::collections::BTreeMap::new();
        let mut rows = vec![];
        let mut next = None;
        let mut bytes = 0;
        for (i, l) in lines.into_iter().enumerate() {
            *counts.entry(l.kind.clone()).or_default() += 1;
            if next.is_some() || i < q.after as usize || q.changes_only && l.kind == "Unchanged" {
                continue;
            }
            bytes += serde_json::to_vec(&l)?.len() + 1;
            if rows.len() >= 30 || bytes > 1400000 {
                if rows.is_empty() {
                    return Err(Error::Input);
                }
                next = Some(i as u32);
                continue;
            }
            rows.push(l)
        }
        Ok(Report::Diff(DiffPage {
            counts: counts.into_iter().collect(),
            rows,
            next,
        }))
    }
}
