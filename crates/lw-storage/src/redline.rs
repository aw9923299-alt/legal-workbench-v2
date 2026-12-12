use super::{Error, Result, Store, Vault, knowledge, ledger, vault};
use lw_kernel::{BatchItem, BlobStore, Hash, PdfOcrBackend, RedlinePlan, RedlineResult, sha256};
use sqlx::Connection;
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
impl Store {
    pub async fn find_docx_paragraphs(
        &self,
        v: &Vault,
        q: lw_kernel::ParagraphQuery,
        now: i64,
    ) -> Result<Vec<lw_kernel::ParagraphHit>> {
        let original =
            knowledge::load(&mut *self.readers.acquire().await?, &q.version_id, now).await?;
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
            knowledge::load(&mut *self.readers.acquire().await?, &plan.version_id, now).await?;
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
        let count = plan.edits.len() as u32;
        let out = tokio::task::spawn_blocking(move || {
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
        if knowledge::load(&mut tx, &plan.version_id, now).await? != original {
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
        sqlx::query("INSERT INTO redline_exports(version_id,doc_hash,table_hash,display_name,applied,skipped,created_at) VALUES(?,?,?,?,?,?,?)").bind(&plan.version_id).bind(doc.as_slice()).bind(table.as_slice()).bind(&display_name).bind(applied).bind(count-applied).bind(now).execute(&mut *tx).await?;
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
