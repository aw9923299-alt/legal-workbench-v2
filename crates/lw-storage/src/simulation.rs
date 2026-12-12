//! Bulk fixtures and independent SQL oracle. Not linked into the production daemon.
use super::{Result, Store};
use sqlx::Connection;
impl Store {
    pub async fn sim_batch(&self, offset: i64, n: i64, due: i64) -> Result<()> {
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        sqlx::query("WITH RECURSIVE a(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM a WHERE i<500) INSERT OR IGNORE INTO legal_matters(id,owner,state,version) SELECT 'sim-'||i,'sim','open',1 FROM a").execute(&mut *tx).await?;
        sqlx::query("WITH RECURSIVE a(i) AS (VALUES(?) UNION ALL SELECT i+1 FROM a WHERE i+1<?) INSERT INTO deadlines(id,matter_id,source_key,revision,due_at,kind,active) SELECT 'd'||i,'sim-'||(i%501),'s'||i,1,?+CASE i WHEN 0 THEN 0 ELSE 2592000000+i END,'hard',1 FROM a").bind(offset).bind(offset+n).bind(due).execute(&mut *tx).await?;
        if offset == 0 {
            sqlx::query("INSERT INTO deadlines(id,matter_id,source_key,revision,due_at,kind,active) VALUES('soft','sim-0','s0',1,?,'soft',1)").bind(due-20000).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }
    pub async fn sim_check(&self, due: i64) -> Result<Vec<String>> {
        let mut tx = self.readers.begin().await?;
        for sql in [
            "SELECT NOT EXISTS(SELECT run_id FROM agent_attempts WHERE state='running' GROUP BY run_id HAVING count(*)>1)",
            "SELECT NOT EXISTS(SELECT 1 FROM draft_artifacts) AND NOT EXISTS(SELECT 1 FROM agent_attempts WHERE state='succeeded')",
            "SELECT NOT EXISTS(SELECT 1 FROM token_envelopes JOIN identities USING(identity_id) WHERE identities.state='revoked')",
            "SELECT NOT EXISTS(SELECT 1 FROM messages WHERE message_id IN ('early','stale'))",
            "SELECT NOT EXISTS(SELECT 1 FROM opinion_contexts WHERE context_json LIKE '%attachment-test-only%' OR context_json LIKE '%RECALLED%')",
            "SELECT (SELECT COUNT(*) FROM content_blobs)=2 AND EXISTS(SELECT 1 FROM cloud_documents d JOIN cloud_document_revisions r USING(identity_id,message_id,revision,document_id) JOIN content_blobs b ON b.sha256=r.content_hash WHERE r.source_revision=d.current_revision AND d.current_revision=3 AND b.body='A')",
            "SELECT (SELECT count(*) FROM legal_matters WHERE owner='sim')=501 AND (SELECT max(revision) FROM deadlines WHERE kind='soft')=3",
            "SELECT count(*)=1 FROM deadline_notifications WHERE delivered_at IS NOT NULL AND missed_during_sleep=1 AND suppressed=0",
            "SELECT EXISTS(SELECT 1 FROM evidence_links JOIN message_attachments USING(identity_id,message_id,revision) WHERE message_id='m1' AND blob_hash IS NOT NULL) AND NOT EXISTS(SELECT 1 FROM messages WHERE message_id='cache')",
        ] {
            assert!(
                sqlx::query_scalar::<_, bool>(sql)
                    .fetch_one(&mut *tx)
                    .await?,
                "{sql}"
            );
        }
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT due_at FROM deadlines WHERE id='d0' AND active=1")
                .fetch_one(&mut *tx)
                .await?,
            due
        );
        Ok(sqlx::query_scalar(
            "SELECT id FROM deadlines WHERE active=1 AND kind='hard' ORDER BY due_at,id",
        )
        .fetch_all(&mut *tx)
        .await?)
    }
    pub async fn sim_restrict(&self, id: &str, flag: bool) -> Result<()> {
        sqlx::query("UPDATE knowledge_versions SET restricted=? WHERE id=?")
            .bind(flag)
            .bind(id)
            .execute(&mut *self.writer.lock().await)
            .await?;
        Ok(())
    }
}
impl Store {
    pub async fn sim_fail_accept(&self) -> Result<()> {
        sqlx::query("CREATE TEMP TRIGGER fail_bookkeeping BEFORE UPDATE ON communications WHEN NEW.receipt='remote-only' BEGIN SELECT RAISE(ABORT,'simulated write failure'); END").execute(&mut *self.writer.lock().await).await?;
        Ok(())
    }
    pub async fn sim_delivery_check(&self) -> Result<()> {
        for q in [
            "SELECT NOT EXISTS(SELECT 1 FROM communications WHERE purpose!='external') AND NOT EXISTS(SELECT 1 FROM review_records r JOIN review_packages p ON p.id=r.package_id JOIN draft_artifacts a ON a.id=p.artifact_id WHERE r.decision='edited' AND a.body_hash=r.final_hash)",
            "SELECT count(*)=2 AND count(DISTINCT review_id)=2 AND sum(state IN ('queued','sending','unknown'))=0 FROM communications",
            "WITH RECURSIVE reach(a,b) AS (SELECT item,requires FROM work_item_dependencies UNION SELECT a,requires FROM reach JOIN work_item_dependencies ON item=b) SELECT NOT EXISTS(SELECT 1 FROM reach JOIN work_items x ON x.id=a JOIN work_items y ON y.id=b WHERE a=b OR (x.state='done' AND y.state!='done'))",
        ] {
            assert!(
                sqlx::query_scalar::<_, bool>(q)
                    .fetch_one(&self.readers)
                    .await?,
                "{q}"
            )
        }
        Ok(())
    }
}

mod m4;

impl Store {
    pub async fn sim_search_fences(&self, revoke: bool, at: i64) -> Result<()> {
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        if revoke {
            sqlx::query("UPDATE identities SET state='revoked',revocation_fence=revocation_fence+1 WHERE open_id='bulk'").execute(&mut *tx).await?;
        } else {
            sqlx::query("UPDATE messages SET recalled_at=? WHERE message_id='stress001'")
                .bind(at)
                .execute(&mut *tx)
                .await?;
            sqlx::query("INSERT INTO message_tombstones SELECT identity_id,message_id,?,'sim' FROM messages WHERE message_id='stress002'").bind(at).execute(&mut *tx).await?;
            sqlx::query("UPDATE knowledge_versions SET restricted=1 WHERE id='bulk061'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("UPDATE legal_matters SET owner='other' WHERE id='bulk001'")
                .execute(&mut *tx)
                .await?;
        }
        super::ledger::append(
            &mut tx,
            at,
            "simulation.hide",
            lw_kernel::sha256(&[revoke as u8]),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn sim_m5_load(&self, v: &super::Vault, at: i64) -> Result<()> {
        use lw_kernel::{BlobStore, sha256};
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let body = "责任上限与尾款争议，请核实。".repeat(220);
        let title = "跨部门年度推广合同与服务费用结算长期合作补充条款".repeat(3);
        sqlx::query("WITH RECURSIVE x(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM x WHERE i<120)
 INSERT INTO legal_matters(id,title,owner,state,version,source_channel,intake_at,updated_at,category,risk_level,counterparty,requester,confirmed_fields)
 SELECT printf('bulk%03d',i),?1||i,'self','open',1,'email',?2,?2+i,'合同','中','压力供应商'||i,'合成业务方'||i,json_object('progress',?3,'next','核对') FROM x").bind(title).bind(at).bind("长进展及风险".repeat(1800)).execute(&mut *tx).await?;
        let b = v.put(b"synthetic-only").unwrap();
        sqlx::query("INSERT OR IGNORE INTO blobs(sha256,byte_size,created_at) VALUES(?,14,?)")
            .bind(b.as_slice())
            .bind(at)
            .execute(&mut *tx)
            .await?;
        sqlx::query("WITH RECURSIVE x(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM x WHERE i<75)
 INSERT INTO knowledge_versions(id,series,revision,blob_hash,role,subject,jurisdiction,access_scope,available,category,title,source_filename)
 SELECT printf('bulk%03d',i),'bulk'||i,1,?,'reference','self','CN','local',1,CASE i WHEN 61 THEN 'contract_template' ELSE 'unknown' END,CASE i WHEN 61 THEN '第三页采购模板' ELSE '制度'||i END,'制度'||i||'.txt' FROM x").bind(b.as_slice()).execute(&mut *tx).await?;
        let ident = [98u8; 16];
        sqlx::query("INSERT INTO identities(identity_id,tenant_key,open_id,auth_generation,revocation_fence,state) VALUES(?,'bulk','bulk',1,0,'active')").bind(ident.as_slice()).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO sync_scopes(scope_id,identity_id,conversation_id,chat_kind,display_name,state) VALUES('bulk',?,'bulk','group','合成业务群','allowed')").bind(ident.as_slice()).execute(&mut *tx).await?;
        sqlx::query("WITH RECURSIVE x(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM x WHERE i<500) INSERT INTO messages(identity_id,message_id,revision,channel,conversation,source_hash) SELECT ?,printf('stress%03d',i),1,'feishu','bulk',? FROM x").bind(ident.as_slice()).bind(sha256(body.as_bytes()).as_slice()).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO message_content SELECT identity_id,message_id,1,'bulk',?,?,1,NULL,NULL FROM messages WHERE identity_id=?").bind(body).bind(at).bind(ident.as_slice()).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO evidence_links SELECT identity_id,message_id,1,'bulk120','matter' FROM messages WHERE identity_id=?").bind(ident.as_slice()).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO deadlines(id,matter_id,source_key,revision,due_at,kind,active) VALUES('stress','bulk120','stress',1,?,'hard',1)").bind(at-1).execute(&mut *tx).await?;
        super::ledger::append(&mut tx, at, "simulation.fixture", sha256(b"120/500/75")).await?;
        tx.commit().await?;
        Ok(())
    }
}
