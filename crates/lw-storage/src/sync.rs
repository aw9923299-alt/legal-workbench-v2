use super::{Error, Result, Store, Vault, auth::decode, ledger};
use lw_crypto::Binding;
use lw_kernel::{
    Approval, Batch, BlobStore, Conversation, Incoming, Page, PageResult, Scope, ScopeState,
    SourceAccessPolicy, Window, sha256,
};
use sqlx::{Connection, Row, SqliteConnection};
const DAY: i64 = 86_400_000;
pub struct SyncLease {
    pub scope: String,
    pub window: Window,
    pub binding: Binding,
    fence: i64,
    token: [u8; 16],
}
pub(crate) fn check(
    active: bool,
    allowed: bool,
    fresh: bool,
    recalled: bool,
    same: bool,
    authorized: bool,
) -> Result<()> {
    SourceAccessPolicy::check(active, allowed, fresh, recalled, same, authorized)
        .map_err(|_| Error::Denied)
}
impl Store {
    pub async fn discover(
        &self,
        b: Binding,
        conversations: &[Conversation],
        now: i64,
    ) -> Result<()> {
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let valid:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM identities WHERE identity_kind='feishu_personal' AND state='active' AND identity_id=? AND auth_generation=? AND revocation_fence=?)")
 .bind(b.identity_id.as_slice()).bind(b.auth_generation).bind(b.revocation_fence).fetch_one(&mut *tx).await?;
        if !valid {
            return Err(Error::Denied);
        }
        for c in conversations {
            if c.id.is_empty() || c.id.len() > 256 || c.name.len() > 512 {
                return Err(Error::Input);
            }
            let id = hex::encode(sha256(
                &[b.identity_id.as_slice(), c.id.as_bytes()].concat(),
            ));
            sqlx::query("INSERT INTO sync_scopes(scope_id,identity_id,conversation_id,chat_kind,display_name) VALUES(?,?,?,?,?) ON CONFLICT(identity_id,conversation_id) DO UPDATE SET display_name=excluded.display_name")
  .bind(id).bind(b.identity_id.as_slice()).bind(&c.id).bind(&c.kind).bind(&c.name).execute(&mut *tx).await?;
        }
        ledger::append(&mut tx, now, "sync.discover", sha256(&b.identity_id)).await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn scopes(&self, page: &Page) -> Result<PageResult<Scope>> {
        let rows=sqlx::query("SELECT s.* FROM sync_scopes s JOIN identities i USING(identity_id) WHERE i.identity_kind='feishu_personal' AND i.state='active' AND scope_id>? ORDER BY scope_id LIMIT ?")
 .bind(page.cursor.as_deref().unwrap_or("")).bind(page.size().map_err(|_|Error::Input)?).fetch_all(&self.readers).await?;
        let mut items = vec![];
        for r in rows {
            items.push(Scope {
                id: r.try_get("scope_id")?,
                account: hex::encode(r.try_get::<&[u8], _>("identity_id")?),
                kind: r.try_get("chat_kind")?,
                name: r.try_get("display_name")?,
                state: ScopeState::parse(r.try_get("state")?).ok_or(Error::Invalid)?,
                version: r.try_get("scope_version")?,
                days: r.try_get("backfill_days")?,
                error: r.try_get("last_error")?,
            })
        }
        Ok(page.finish(items, |v| v.id.clone()))
    }
    pub async fn set_scope(&self, a: &Approval, now: i64) -> Result<()> {
        if !matches!(a.days, 7 | 30 | 90) || a.state == ScopeState::Unapproved {
            return Err(Error::Input);
        }
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let n=sqlx::query("UPDATE sync_scopes SET state=?,backfill_days=?,scope_version=scope_version+1,sync_fence=sync_fence+1,last_error=NULL WHERE scope_id=? AND scope_version=? AND identity_id IN (SELECT identity_id FROM identities WHERE identity_kind='feishu_personal' AND state='active')")
 .bind(a.state.key()).bind(a.days).bind(&a.id).bind(a.version).execute(&mut *tx).await?;
        if n.rows_affected() != 1 {
            return Err(Error::Conflict);
        }
        sqlx::query("DELETE FROM sync_checkpoints WHERE scope_id=?")
            .bind(&a.id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE jobs SET state='suppressed',lease_token=NULL WHERE kind='sync_scope' AND json_extract(payload_json,'$.scope')=?").bind(&a.id).execute(&mut *tx).await?;
        ledger::append(&mut tx, now, "sync.scope", sha256(&serde_json::to_vec(a)?)).await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn claim_sync(&self, id: &str, token: [u8; 16], now: i64) -> Result<SyncLease> {
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let row=sqlx::query("SELECT s.*,i.auth_generation,i.revocation_fence FROM sync_scopes s JOIN identities i USING(identity_id) WHERE scope_id=? AND s.state='allowed' AND i.identity_kind='feishu_personal' AND i.state='active' AND (SELECT slept_at FROM power_state) IS NULL")
 .bind(id).fetch_optional(&mut *tx).await?.ok_or(Error::Denied)?;
        let days: i64 = row.try_get("backfill_days")?;
        let binding = Binding {
            identity_id: row
                .try_get::<Vec<u8>, _>("identity_id")?
                .try_into()
                .map_err(|_| Error::Invalid)?,
            auth_generation: row.try_get("auth_generation")?,
            revocation_fence: row.try_get("revocation_fence")?,
        };
        sqlx::query("INSERT OR IGNORE INTO sync_checkpoints(scope_id) VALUES(?)")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        let (start,end,cursor)=sqlx::query_as("UPDATE sync_checkpoints SET lease_token=?,lease_expires_at=?,pages=0,window_start=coalesce(window_start,watermark-60000,?),window_end=coalesce(window_end,?)
 WHERE scope_id=? AND retry_at<=? AND (lease_token IS NULL OR lease_expires_at<=?) RETURNING window_start,window_end,cursor")
 .bind(token.as_slice()).bind(now+120_000).bind(now-days*DAY).bind(now).bind(id).bind(now).bind(now).fetch_optional(&mut *tx).await?.ok_or(Error::Conflict)?;
        tx.commit().await?;
        Ok(SyncLease {
            scope: id.into(),
            binding,
            token,
            fence: row.try_get("sync_fence")?,
            window: Window {
                conversation: row.try_get("conversation_id")?,
                start,
                end,
                cursor,
            },
        })
    }
    pub async fn pause_sync(&self, l: &SyncLease, reason: &str, now: i64) -> Result<()> {
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let n=sqlx::query("UPDATE sync_checkpoints SET lease_token=NULL,retry_at=? WHERE scope_id=? AND lease_token=?")
 .bind(now+if reason=="429"{60000}else{5000}).bind(&l.scope).bind(l.token.as_slice()).execute(&mut *tx).await?;
        if n.rows_affected() != 1 {
            return Err(Error::Conflict);
        }
        sqlx::query("UPDATE sync_scopes SET last_error=? WHERE scope_id=?")
            .bind(reason)
            .bind(&l.scope)
            .execute(&mut *tx)
            .await?;
        ledger::append(&mut tx, now, "sync.interrupted", sha256(l.scope.as_bytes())).await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn apply_page(
        &self,
        vault: &Vault,
        l: &mut SyncLease,
        page: Batch,
        now: i64,
    ) -> Result<bool> {
        if page.items.len() > 100
            || page
                .next
                .as_ref()
                .is_some_and(|s| s.is_empty() || s.len() > 2048)
        {
            return Err(Error::Input);
        }
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let row=sqlx::query("SELECT i.state='active' AND identity_kind='feishu_personal' AS active,s.state='allowed' AS allowed,
 i.revocation_fence=? AND i.auth_generation=? AND s.sync_fence=? AND p.cursor IS ? AND p.lease_expires_at>? AND (SELECT slept_at FROM power_state) IS NULL AS fresh,p.pages,p.seen
 FROM sync_scopes s JOIN identities i USING(identity_id) JOIN sync_checkpoints p USING(scope_id)
 WHERE s.scope_id=? AND s.identity_id=? AND p.lease_token=?")
 .bind(l.binding.revocation_fence).bind(l.binding.auth_generation).bind(l.fence).bind(&l.window.cursor).bind(now).bind(&l.scope).bind(l.binding.identity_id.as_slice()).bind(l.token.as_slice()).fetch_optional(&mut *tx).await?.ok_or(Error::Conflict)?;
        check(
            row.try_get("active")?,
            row.try_get("allowed")?,
            row.try_get("fresh")?,
            false,
            true,
            true,
        )?;
        let mut seen: Vec<String> = serde_json::from_str(row.try_get("seen")?)?;
        if let Some(next) = &page.next {
            let hash = hex::encode(sha256(next.as_bytes()));
            if seen.contains(&hash) || seen.len() >= 4096 {
                return Err(Error::Cursor);
            }
            seen.push(hash)
        }
        let pages: i64 = row.try_get("pages")?;
        if pages >= 10 {
            return Err(Error::Cursor);
        }
        for m in &page.items {
            ingest(&mut tx, vault, l, m, now).await?
        }
        let more = page.next.is_some();
        sqlx::query("UPDATE sync_checkpoints SET cursor=?,seen=?,pages=pages+1,lease_token=CASE WHEN ? THEN lease_token END,lease_expires_at=?,watermark=CASE WHEN ? THEN watermark ELSE window_end END,window_start=CASE WHEN ? THEN window_start END,window_end=CASE WHEN ? THEN window_end END WHERE scope_id=?")
 .bind(&page.next).bind(if more{serde_json::to_string(&seen)?}else{"[]".into()}).bind(more).bind(now+120_000).bind(more).bind(more).bind(more).bind(&l.scope).execute(&mut *tx).await?;
        sqlx::query("UPDATE sync_scopes SET last_error=NULL WHERE scope_id=?")
            .bind(&l.scope)
            .execute(&mut *tx)
            .await?;
        ledger::append(
            &mut tx,
            now,
            "sync.page",
            sha256(&serde_json::to_vec(&(
                &l.scope,
                &l.window.cursor,
                &page.next,
                page.items.len(),
            ))?),
        )
        .await?;
        tx.commit().await?;
        l.window.cursor = page.next;
        Ok(more)
    }
    pub async fn cleanup_disconnected(&self, account: &str, now: i64) -> Result<u32> {
        let id = decode(account)?;
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let ok:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM identities WHERE identity_id=? AND identity_kind='feishu_personal' AND state='revoked')").bind(id.as_slice()).fetch_one(&mut *tx).await?;
        if !ok {
            return Err(Error::Denied);
        }
        let n=sqlx::query("DELETE FROM messages AS m WHERE identity_id=? AND NOT EXISTS(SELECT 1 FROM evidence_links e WHERE e.identity_id=m.identity_id AND e.message_id=m.message_id)
 AND NOT EXISTS(SELECT 1 FROM evidence_manifests f WHERE f.identity_id=m.identity_id AND (EXISTS(SELECT 1 FROM message_candidates c WHERE c.manifest_hash=f.digest AND c.state='confirmed') OR f.matter_id IS NOT NULL OR EXISTS(SELECT 1 FROM review_packages p WHERE p.manifest_hash=f.digest))
 AND (instr(f.frozen_json,json_quote(m.message_id))>0 OR NOT json_valid(f.frozen_json)))")
 .bind(id.as_slice()).execute(&mut *tx).await?.rows_affected();
        sqlx::query("DELETE FROM content_blobs WHERE NOT EXISTS(SELECT 1 FROM cloud_document_revisions r WHERE r.content_hash=content_blobs.sha256)").execute(&mut *tx).await?;
        ledger::append(
            &mut tx,
            now,
            "sync.cache.purged",
            sha256(&serde_json::to_vec(&(account, n))?),
        )
        .await?;
        tx.commit().await?;
        Ok(n as u32)
    }
}
async fn ingest(
    c: &mut SqliteConnection,
    vault: &Vault,
    l: &SyncLease,
    m: &Incoming,
    now: i64,
) -> Result<()> {
    if m.id.is_empty()
        || m.id.len() > 256
        || m.body.len() > 16384
        || m.files.len() + m.documents.len() > 24
        || m.files
            .iter()
            .any(|f| f.key.len() > 256 || f.name.len() > 512)
        || m.documents
            .iter()
            .any(|d| d.id.len() > 256 || d.title.len() > 512)
    {
        return Err(Error::Input);
    }
    let id = l.binding.identity_id.as_slice();
    if m.recalled {
        sqlx::query("INSERT OR IGNORE INTO message_tombstones VALUES(?,?,?,?)")
            .bind(id)
            .bind(&m.id)
            .bind(m.updated)
            .bind(format!("{}:{}", m.id, m.source_revision))
            .execute(&mut *c)
            .await?;
        sqlx::query("UPDATE messages SET recalled_at=? WHERE identity_id=? AND message_id=? AND recalled_at IS NULL").bind(now).bind(id).bind(&m.id).execute(&mut *c).await?;
        return Ok(());
    }
    for key in [Some(&m.id), m.parent.as_ref(), m.root.as_ref()]
        .into_iter()
        .flatten()
    {
        let recalled: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM message_tombstones WHERE identity_id=?1 AND message_id=?2) OR EXISTS(SELECT 1 FROM messages WHERE identity_id=?1 AND message_id=?2 AND recalled_at IS NOT NULL)",
        )
        .bind(id)
        .bind(key)
        .fetch_one(&mut *c)
        .await?;
        if check(true, true, true, recalled, true, true).is_err() {
            return Ok(());
        }
    }
    let old:Option<(u32,i64,i64,String,String)>=sqlx::query_as("SELECT revision,source_time,source_revision,scope_id,body FROM message_content WHERE identity_id=? AND message_id=? ORDER BY revision DESC LIMIT 1").bind(id).bind(&m.id).fetch_optional(&mut *c).await?;
    let mut rev = 1;
    if let Some((r, t, v, scope, body)) = old {
        if scope != l.scope {
            return Err(Error::Denied);
        }
        if (m.updated, m.source_revision) < (t, v) {
            return Ok(());
        }
        if (m.updated, m.source_revision) == (t, v) {
            if body != m.body {
                return Ok(());
            }
            rev = r
        } else {
            rev = r + 1
        }
    }
    sqlx::query("INSERT OR IGNORE INTO messages(identity_id,message_id,revision,channel,conversation,source_hash) VALUES(?,?,?,'feishu',?,?)").bind(id).bind(&m.id).bind(rev).bind(&l.window.conversation).bind(sha256(m.body.as_bytes()).as_slice()).execute(&mut *c).await?;
    sqlx::query("INSERT OR IGNORE INTO message_content VALUES(?,?,?,?,?,?,?,?,?)")
        .bind(id)
        .bind(&m.id)
        .bind(rev)
        .bind(&l.scope)
        .bind(&m.body)
        .bind(m.updated)
        .bind(m.source_revision)
        .bind(&m.parent)
        .bind(&m.root)
        .execute(&mut *c)
        .await?;
    for file in &m.files {
        let mut hash = None;
        let mut excerpt = None;
        if let Some(bytes) = &file.data {
            if bytes.len()
                > if lw_parser::visual(&file.name) {
                    lw_parser::MAX_VISUAL
                } else {
                    lw_parser::MAX_FILE
                }
            {
                return Err(Error::Input);
            }
            let h = vault.put(bytes).map_err(|_| Error::Invalid)?;
            sqlx::query("INSERT OR IGNORE INTO blobs(sha256,byte_size,created_at) VALUES(?,?,?)")
                .bind(h.as_slice())
                .bind(bytes.len() as i64)
                .bind(now)
                .execute(&mut *c)
                .await?;
            hash = Some(h.to_vec());
            excerpt = lw_parser::parse(&file.name, bytes)
                .ok()
                .map(|a| a.active_text.chars().take(2048).collect::<String>());
        }
        sqlx::query("INSERT INTO message_attachments(identity_id,message_id,revision,attachment_id,file_key,filename,download_state,blob_hash,excerpt) VALUES(?,?,?,?,?,?,?,?,?) ON CONFLICT(identity_id,message_id,revision,attachment_id) DO UPDATE SET download_state=excluded.download_state,blob_hash=excluded.blob_hash,excerpt=excluded.excerpt,analysis_authorized=0,auth_version=auth_version+1 WHERE message_attachments.blob_hash IS NULL AND excluded.blob_hash IS NOT NULL")
 .bind(id).bind(&m.id).bind(rev).bind(&file.key).bind(&file.key).bind(&file.name).bind(if excerpt.is_some(){"ready"}else if hash.is_some() && lw_parser::visual(&file.name){"pending"}else{"manual_import_required"}).bind(hash).bind(excerpt).execute(&mut *c).await?;
    }
    for d in &m.documents {
        if d.body.len() > 4 * 1024 * 1024 || d.revision <= 0 {
            return Err(Error::Input);
        }
        let hash = sha256(d.body.as_bytes());
        let changed=sqlx::query("INSERT INTO cloud_documents(identity_id,message_id,revision,document_id,title,current_revision) VALUES(?,?,?,?,?,?)
 ON CONFLICT(identity_id,message_id,revision,document_id) DO UPDATE SET current_revision=excluded.current_revision,analysis_authorized=0,auth_version=auth_version+1 WHERE current_revision<excluded.current_revision")
 .bind(id).bind(&m.id).bind(rev).bind(&d.id).bind(&d.title).bind(d.revision).execute(&mut *c).await?;
        if changed.rows_affected() == 0 {
            continue;
        }
        sqlx::query("INSERT OR IGNORE INTO content_blobs VALUES(?,?)")
            .bind(hash.as_slice())
            .bind(&d.body)
            .execute(&mut *c)
            .await?;
        sqlx::query("INSERT INTO cloud_document_revisions VALUES(?,?,?,?,?,?)")
            .bind(id)
            .bind(&m.id)
            .bind(rev)
            .bind(&d.id)
            .bind(d.revision)
            .bind(hash.as_slice())
            .execute(&mut *c)
            .await?;
    }
    Ok(())
}
impl Store {
    pub async fn check_sync(&self, l: &SyncLease, now: i64) -> Result<()> {
        let fresh=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sync_scopes s JOIN identities i USING(identity_id) JOIN sync_checkpoints p USING(scope_id) WHERE scope_id=? AND identity_id=? AND i.auth_generation=? AND i.revocation_fence=? AND s.sync_fence=? AND p.cursor IS ? AND p.lease_token=? AND p.lease_expires_at>? AND s.state='allowed' AND i.state='active' AND identity_kind='feishu_personal' AND (SELECT slept_at FROM power_state) IS NULL)")
 .bind(&l.scope).bind(l.binding.identity_id.as_slice()).bind(l.binding.auth_generation).bind(l.binding.revocation_fence).bind(l.fence).bind(&l.window.cursor).bind(l.token.as_slice()).bind(now).fetch_one(&self.readers).await?;
        check(true, true, fresh, false, true, true)
    }
}
