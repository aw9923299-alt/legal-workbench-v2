use super::{Error, Result, Store, ledger, sync::check};
use lw_kernel::{
    Authorization, Hash, Material, Message, MessageRevision, NonEmptyText, Page, PageResult,
    Selection, SourceAccessPolicy as Policy, SourceRef, sha256,
};
use serde_json::{Value, json};
use sqlx::{Connection, Row, SqliteConnection};

pub(crate) struct Source {
    pub identity: Vec<u8>,
    pub body: String,
    pub generation: i64,
    pub fence: i64,
    pub scope_fence: i64,
    pub materials: Vec<(Material, Option<String>, Option<Vec<u8>>)>,
}
pub(crate) async fn resolve(
    c: &mut SqliteConnection,
    s: &SourceRef,
    matter: Option<&str>,
) -> Result<Source> {
    let row=sqlx::query("SELECT i.identity_id,i.auth_generation,i.revocation_fence,i.state='active' AND i.identity_kind='feishu_personal' AS active,
 sc.sync_fence,sc.state='allowed' AS allowed,m.body,m.parent_id,m.root_id,m.revision,r.recalled_at
 FROM message_content m JOIN identities i USING(identity_id) JOIN sync_scopes sc USING(scope_id,identity_id)
 JOIN messages r USING(identity_id,message_id,revision) WHERE scope_id=? AND message_id=? ORDER BY m.revision DESC LIMIT 1")
 .bind(&s.scope).bind(&s.message).fetch_optional(&mut *c).await?.ok_or(Error::Denied)?;
    let id: Vec<u8> = row.try_get("identity_id")?;
    let mut recalled = row.try_get::<Option<i64>, _>("recalled_at")?.is_some();
    for key in [
        Some(s.message.clone()),
        row.try_get("parent_id")?,
        row.try_get("root_id")?,
    ]
    .into_iter()
    .flatten()
    {
        let blocked:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM message_tombstones WHERE identity_id=?1 AND message_id=?2)
 OR EXISTS(SELECT 1 FROM messages WHERE identity_id=?1 AND message_id=?2 AND recalled_at IS NOT NULL)
 OR EXISTS(SELECT 1 FROM message_content WHERE identity_id=?1 AND message_id=?2 AND scope_id!=?3)").bind(&id).bind(key).bind(&s.scope).fetch_one(&mut *c).await?;
        recalled |= blocked;
    }
    let linked = if let Some(m) = matter {
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM evidence_links WHERE identity_id=? AND message_id=? AND revision=? AND matter_id=?)").bind(&id).bind(&s.message).bind(s.revision).bind(m).fetch_one(&mut *c).await?
    } else {
        true
    };
    check(
        row.try_get("active")?,
        row.try_get("allowed")?,
        s.revision == row.try_get::<u32, _>("revision")?,
        recalled,
        linked,
        true,
    )?;
    let entries=sqlx::query("SELECT attachment_id AS key,filename AS name,0 AS doc,analysis_authorized,auth_version,excerpt,blob_hash FROM message_attachments WHERE identity_id=?1 AND message_id=?2 AND revision=?3
 UNION ALL SELECT d.document_id,title,1,analysis_authorized,auth_version,substr(b.body,1,2048),r.content_hash FROM cloud_documents d JOIN cloud_document_revisions r USING(identity_id,message_id,revision,document_id) JOIN content_blobs b ON b.sha256=r.content_hash WHERE identity_id=?1 AND message_id=?2 AND revision=?3 AND r.source_revision=d.current_revision ORDER BY doc,key")
 .bind(&id).bind(&s.message).bind(s.revision).fetch_all(&mut *c).await?;
    let mut materials = vec![];
    for r in entries {
        materials.push((
            Material {
                id: r.try_get("key")?,
                name: r.try_get("name")?,
                document: r.try_get("doc")?,
                available: r.try_get::<Option<&str>, _>("excerpt")?.is_some()
                    && r.try_get::<Option<&[u8]>, _>("blob_hash")?.is_some(),
                authorized: r.try_get("analysis_authorized")?,
                version: r.try_get("auth_version")?,
            },
            r.try_get("excerpt")?,
            r.try_get("blob_hash")?,
        ))
    }
    Ok(Source {
        identity: id,
        body: row.try_get("body")?,
        generation: row.try_get("auth_generation")?,
        fence: row.try_get("revocation_fence")?,
        scope_fence: row.try_get("sync_fence")?,
        materials,
    })
}
impl Store {
    pub async fn messages(&self, scope: &str, page: &Page) -> Result<PageResult<Message>> {
        let mut tx = self.readers.begin().await?;
        let allowed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sync_scopes s JOIN identities i USING(identity_id) WHERE s.scope_id=? AND s.state='allowed' AND i.state='active' AND identity_kind='feishu_personal')").bind(scope).fetch_one(&mut *tx).await?;
        if !allowed {
            return Err(Error::Denied);
        }
        let rows:Vec<(String,u32)>=sqlx::query_as("SELECT m.message_id,m.revision FROM message_content m JOIN messages r USING(identity_id,message_id,revision)
 WHERE m.scope_id=? AND m.message_id>? AND m.revision=(SELECT max(v.revision) FROM message_content v WHERE v.identity_id=m.identity_id AND v.message_id=m.message_id)
 AND r.recalled_at IS NULL AND NOT EXISTS(SELECT 1 FROM message_tombstones t WHERE t.identity_id=m.identity_id AND t.message_id IN(m.message_id,m.parent_id,m.root_id))
 ORDER BY m.message_id LIMIT ?").bind(scope).bind(page.cursor.as_deref().unwrap_or("")).bind(page.size().map_err(|_|Error::Input)?).fetch_all(&mut *tx).await?;
        let mut items = vec![];
        for (message, revision) in rows {
            let source = SourceRef {
                scope: scope.into(),
                message,
                revision,
            };
            let m = resolve(&mut tx, &source, None).await?;
            items.push(Message {
                source,
                body: m.body,
                materials: m.materials.into_iter().map(|t| t.0).collect(),
            });
        }
        Ok(page.finish(items, |v| v.source.message.clone()))
    }
    pub async fn link_matter(&self, s: &SourceRef, matter: &str, now: i64) -> Result<()> {
        self.link_case(s, matter, None, now).await
    }
    pub async fn link_case(
        &self,
        s: &SourceRef,
        matter: &str,
        explicit: Option<&str>,
        now: i64,
    ) -> Result<()> {
        if matter.trim().is_empty() || matter.len() > 256 {
            return Err(Error::Input);
        }
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let item = resolve(&mut tx, s, None).await?;
        let id = super::cases::resolve(&mut tx, matter, explicit, "feishu", now).await?;
        sqlx::query("INSERT OR IGNORE INTO evidence_links VALUES(?,?,?,?,'matter')")
            .bind(item.identity)
            .bind(&s.message)
            .bind(s.revision)
            .bind(&id)
            .execute(&mut *tx)
            .await?;
        ledger::append(
            &mut tx,
            now,
            "evidence.link",
            sha256(&serde_json::to_vec(&(s, id))?),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn authorize(&self, a: &Authorization, now: i64) -> Result<()> {
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let item = resolve(&mut tx, &a.source, None).await?;
        let m = &a.material;
        if !item.materials.iter().any(|(file, excerpt, hash)| {
            file == m && (!a.allow || excerpt.is_some() && hash.is_some())
        }) {
            return Err(Error::Denied);
        }
        let (table, key) = if m.document {
            ("cloud_documents", "document_id")
        } else {
            ("message_attachments", "attachment_id")
        };
        let n=sqlx::query(&format!("UPDATE {table} SET analysis_authorized=?,auth_version=auth_version+1 WHERE identity_id=? AND message_id=? AND revision=? AND {key}=? AND auth_version=?"))
 .bind(a.allow).bind(item.identity).bind(&a.source.message).bind(a.source.revision).bind(&m.id).bind(m.version).execute(&mut *tx).await?;
        if n.rows_affected() != 1 {
            return Err(Error::Conflict);
        }
        ledger::append(
            &mut tx,
            now,
            "evidence.permission",
            sha256(&serde_json::to_vec(a)?),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
#[derive(Default)]
pub(crate) struct Snapshot {
    pub context: Vec<Value>,
    pub excluded: Vec<String>,
    pub names: Vec<String>,
    pub revisions: Vec<MessageRevision>,
    pub hashes: Vec<Hash>,
    pub binding: Option<(Vec<u8>, u64, u64)>,
}
pub(crate) async fn collect(c: &mut SqliteConnection, selection: &Selection) -> Result<Snapshot> {
    let mut result = Snapshot::default();
    let matter = super::cases::lookup(
        c,
        &selection.question.matter,
        selection.matter_id.as_deref(),
    )
    .await?
    .unwrap_or_default();
    if selection.messages.len() > 24 || selection.references.len() > 8 {
        return Err(Error::Input);
    }
    for s in &selection.messages {
        let m = resolve(c, s, Some(&matter)).await?;
        let b = (m.identity, m.generation as u64, m.fence as u64);
        if result.binding.as_ref().is_some_and(|old| old != &b) || !Policy::safe_text(&m.body) {
            return Err(Error::Denied);
        }
        result.binding = Some(b);
        result.revisions.push(MessageRevision {
            id: NonEmptyText::new(&s.message).map_err(|_| Error::Input)?,
            revision: s.revision.into(),
            hash: sha256(m.body.as_bytes()),
        });
        result.context.push(json!({"message":s,"body":m.body,"scope_fence":m.scope_fence,"generation":m.generation,"fence":m.fence}));
        for (file, excerpt, hash) in m.materials {
            if !Policy::safe_text(&file.name) {
                result.excluded.push("敏感文件名已拦截".into());
                continue;
            }
            if !file.available {
                result
                    .excluded
                    .push(format!("{} · 未下载或无法提取", file.name));
                continue;
            }
            if check(true, true, true, false, true, file.authorized).is_err() {
                result.excluded.push(format!("{} · 未逐件授权", file.name));
                continue;
            }
            let raw = excerpt.ok_or(Error::Denied)?;
            if !Policy::safe_text(&raw) {
                result.excluded.push(format!("{} · 疑似凭证", file.name));
                continue;
            }
            let h: Hash = hash
                .ok_or(Error::Denied)?
                .try_into()
                .map_err(|_| Error::Invalid)?;
            result.hashes.push(h);
            result.names.push(file.name.clone());
            result.context.push(json!({"source":s,"material":file.id,"name":file.name,"doc":file.document,"auth_version":file.version,"digest":hex::encode(h),"excerpt":raw}))
        }
    }
    for k in &selection.references {
        let r=sqlx::query("SELECT v.restricted,v.role,v.metadata_revision,v.title,c.text_content FROM knowledge_versions v JOIN knowledge_chunks c ON c.version_id=v.id WHERE chunk_id=? AND subject='self' AND jurisdiction='CN' AND access_scope='local' AND available=1 AND pool!='historical_only'").bind(k).fetch_optional(&mut *c).await?.ok_or(Error::Denied)?;
        if r.try_get::<bool, _>("restricted")? || r.try_get::<&str, _>("role")? != "reference" {
            return Err(Error::Denied);
        }
        let text: &str = r.try_get("text_content")?;
        if !Policy::safe_text(text) {
            return Err(Error::Denied);
        }
        result.context.push(json!({"reference_only":k,"revision":r.try_get::<u32,_>("metadata_revision")?,"excerpt":text}));
        result.names.push(format!("参考 · {k}"));
    }
    Ok(result)
}
