use super::*;
use crate::ledger;
use sqlx::Row;
impl Store {
    pub async fn sim_m4_deadline(&self, now: i64) -> Result<()> {
        sqlx::query("INSERT INTO deadlines(id,matter_id,source_key,revision,due_at,kind,active) SELECT 'm4',id,'m4',1,?,'hard',1 FROM legal_matters ORDER BY id LIMIT 1").bind(now+60000).execute(&mut *self.writer.lock().await).await?;
        Ok(())
    }
    pub async fn sim_compare(&self, other: &Store, head: i64) -> Result<()> {
        for table in [
            "legal_matters",
            "work_items",
            "deadlines",
            "local_opinions",
            "draft_artifacts",
            "review_packages",
            "review_records",
            "communications",
            "blobs",
            "knowledge_versions",
            "redline_exports",
            "audit_events",
        ] {
            let cols = sqlx::query_scalar::<_, String>(
                "SELECT name FROM pragma_table_info(?) ORDER BY cid",
            )
            .bind(table)
            .fetch_all(&self.readers)
            .await?;
            let projection = cols
                .into_iter()
                .map(|s| format!("quote(\"{s}\")"))
                .collect::<Vec<_>>()
                .join("||'|'||");
            let filter = if table == "audit_events" {
                format!(" WHERE seq<={head}")
            } else {
                String::new()
            };
            let q = format!("SELECT {projection} FROM {table}{filter} ORDER BY 1");
            let rows = sqlx::query_scalar::<_, String>(&q)
                .fetch_all(&self.readers)
                .await?;
            assert!(!rows.is_empty(), "{table}");
            assert_eq!(
                rows,
                sqlx::query_scalar::<_, String>(&q)
                    .fetch_all(&other.readers)
                    .await?,
                "{table}"
            );
        }
        let token = "SELECT count(*) FROM token_envelopes";
        assert_eq!(
            sqlx::query_scalar::<_, i64>(token)
                .fetch_one(&self.readers)
                .await?,
            1
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>(token)
                .fetch_one(&other.readers)
                .await?,
            0
        );
        let q =
            "SELECT state,revocation_fence FROM identities WHERE identity_kind='feishu_personal'";
        let (state, f): (String, i64) = sqlx::query_as(q).fetch_one(&self.readers).await?;
        assert_eq!(state, "active");
        assert_eq!(
            sqlx::query_as::<_, (String, i64)>(q)
                .fetch_one(&other.readers)
                .await?,
            ("revoked".into(), f + 1)
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT action FROM audit_events ORDER BY seq DESC LIMIT 1"
            )
            .fetch_one(&other.readers)
            .await?,
            "backup.restored_tokens_cleared"
        );
        Ok(())
    }
    pub async fn sim_snapshot(&self, path: &std::path::Path) -> Result<()> {
        sqlx::query("VACUUM INTO ?")
            .bind(path.to_str().unwrap())
            .execute(&mut *self.writer.lock().await)
            .await?;
        std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        Ok(())
    }
    pub async fn sim_append(&self, n: i64) -> Result<()> {
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        for i in 0..n {
            ledger::append(&mut tx, i, "private.fixture", [i as u8; 32]).await?;
        }
        tx.commit().await?;
        Ok(())
    }
    pub async fn sim_rehash(&self) -> Result<()> {
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        sqlx::query("DROP TRIGGER audit_no_update")
            .execute(&mut *tx)
            .await?;
        let mut prev = [0; 32];
        for r in sqlx::query("SELECT * FROM audit_events ORDER BY seq")
            .fetch_all(&mut *tx)
            .await?
        {
            let seq: i64 = r.get("seq");
            let at = r.get::<i64, _>("at_ms") + i64::from(seq == 1);
            let hash = ledger::event_hash(&prev, seq, at, r.get("action"), r.get("object_hash"));
            sqlx::query("UPDATE audit_events SET at_ms=?,prev_hash=?,event_hash=? WHERE seq=?")
                .bind(at)
                .bind(prev.as_slice())
                .bind(hash.as_slice())
                .bind(seq)
                .execute(&mut *tx)
                .await?;
            prev = hash;
        }
        tx.commit().await?;
        Ok(())
    }
}
