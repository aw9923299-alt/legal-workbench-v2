use super::*;
use lw_kernel::{AuthorityPool::*, Category::*, Role::*, Search, sha256};
use std::fs;
const NOW: i64 = 1797000000000;
#[tokio::test]
async fn upgrade_keeps_m0_events_and_constraints() -> Result<()> {
    let d = tempfile::tempdir()?;
    let path = d.path().join("m0");
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    let mut c =
        SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(&path)).await?;
    sqlx::raw_sql(include_str!("../migrations/0001_init.sql"))
        .execute(&mut c)
        .await?;
    for t in 1..=2 {
        ledger::append(&mut c, t, "m0", [t as u8; 32]).await?;
    }
    let schema = "SELECT name,sql FROM sqlite_master WHERE type IN ('index','trigger') AND sql IS NOT NULL ORDER BY name";
    let originals: Vec<(String, String)> = sqlx::query_as(schema).fetch_all(&mut c).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i32>("pragma user_version")
            .fetch_one(&mut c)
            .await?,
        1
    );
    c.close().await?;
    let db = Store::open(&path, NOW).await?;
    assert_eq!(
        db.verify_audit_ledger().await?,
        Ledger {
            checked: i64::from(SCHEMA) + 1,
            first_invalid: None
        }
    );
    assert!(
        sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&db.readers)
            .await?
            .is_empty()
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("PRAGMA user_version")
            .fetch_one(&db.readers)
            .await?,
        i64::from(SCHEMA)
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT action FROM audit_events ORDER BY seq")
            .fetch_all(&db.readers)
            .await?,
        [
            "m0",
            "m0",
            "schema.m1",
            "schema.m2",
            "schema.m3",
            "schema.m4"
        ]
        .into_iter()
        .map(str::to_string)
        .chain((1..=M5.len()).map(|i| format!("schema.m5.{i}")))
        .collect::<Vec<_>>()
    );
    let existing: Vec<(String, String)> = sqlx::query_as(schema).fetch_all(&db.readers).await?;
    assert!(originals.iter().all(|o| if o.0 == "check_final" {
        existing
            .iter()
            .any(|e| e.0 == o.0 && e.1.contains("decision mismatch"))
    } else {
        existing.contains(o)
    }));
    let mut w = db.writer.lock().await;
    assert!(
        sqlx::query("DELETE FROM audit_events")
            .execute(&mut *w)
            .await
            .is_err()
    );
    let add = "INSERT INTO identities(identity_id,tenant_key,open_id,auth_generation,revocation_fence,state) VALUES(randomblob(16),'local','same',1,0,'revoked')";
    sqlx::query(add).execute(&mut *w).await?;
    assert!(sqlx::query(add).execute(&mut *w).await.is_err());
    drop(w);
    assert_eq!(
        Store::open(&path, NOW)
            .await?
            .verify_ledger()
            .await?
            .checked,
        i64::from(SCHEMA) + 1
    );
    Ok(())
}
#[test]
fn byte_offsets_and_dictionary_are_pinned() {
    let s = "👩‍⚖️第8.2条，8.2 第584条 / 2024 年ABC责任上限合作协议罕字";
    let tokens = zh::tokenize(s, false);
    for t in &tokens {
        assert_eq!(t.term, s[t.start..t.end].to_ascii_lowercase())
    }
    for term in [
        "第8.2条",
        "8.2",
        "第584条",
        "2024",
        "abc",
        "责任上限",
        "合作协议",
        "罕字",
    ] {
        assert!(tokens.iter().any(|t| t.term == term))
    }
    assert_eq!(
        zh::dictionary_digest(),
        "d5399040f432c8a21cf8a178a2e8e7e7dec1849b6350f3fc5c50ac19659e6ff3"
    );
}
fn q(query: &str) -> Search {
    Search {
        query: query.into(),
        historical_as_of: None,
        token_budget: 4096,
    }
}
#[tokio::test]
async fn eight_documents_three_readers_filters_and_rebuild() -> Result<()> {
    let d = tempfile::tempdir()?;
    let vault = Vault::open(&d.path().join("vault"))?;
    let db = Store::open(&d.path().join("db"), NOW).await?;
    let dropzone = d.path().join("vault/workspace/dropzone");
    let mut paths = vec![];
    for dir in fs::read_dir("../../fixtures/synthetic_corpus_v1")? {
        for file in fs::read_dir(dir?.path())? {
            paths.push(file?.path())
        }
    }
    paths.sort_by_key(|p| p.file_name().unwrap().to_owned());
    let mut vs = vec![];
    for p in paths {
        let name = p.file_name().unwrap().to_str().unwrap();
        fs::copy(&p, dropzone.join(name))?;
        let v = db.import_dropzone_file(&vault, name, NOW).await?.version;
        assert_eq!(v.meta.pool, PendingLead);
        assert!(!v.current);
        assert_eq!(db.import_dropzone_file(&vault, name, NOW).await?.version, v);
        vs.push(v.meta)
    }
    assert_eq!(vs.len(), 8);
    for (i, c) in [(1, ContractTemplate), (6, InternalPrecedent)] {
        let mut m = vs[i].clone();
        assert_eq!(m.category, c);
        m.pool = VerifiedCurrent;
        m.role = Formal;
        m.verified_by = Some("test".into());
        m.valid_from = Some("2024-01-01".into());
        assert!(!c.allows(Formal, VerifiedCurrent));
        assert!(db.update_knowledge_metadata(&m, NOW).await.is_err());
        for assign in [
            "role='formal'",
            "role='formal',category='statute',pool='verified_current',valid_from=1,verified_by='test'",
        ] {
            assert!(
                sqlx::query(&format!(
                    "UPDATE knowledge_versions SET {assign} WHERE id=?"
                ))
                .bind(&m.version_id)
                .execute(&mut *db.writer.lock().await)
                .await
                .is_err()
            );
        }
    }
    let mut old = vs[7].clone();
    old.pool = HistoricalOnly;
    old.valid_from = Some("2024-01-01".into());
    old.valid_until = Some("2025-01-01".into());
    let mut past = q("复核琥珀二零二四");
    assert_eq!(
        db.search_knowledge(&past, NOW).await?.pending_leads.len(),
        1
    );
    db.update_knowledge_metadata(&old, NOW).await?;
    let none = db.search_knowledge(&past, NOW).await?;
    assert!(
        none.verified_current.is_empty()
            && none.pending_leads.is_empty()
            && none.historical_matches.is_empty()
    );
    past.historical_as_of = Some("2024-06-01".into());
    let history = db.search_knowledge(&past, NOW).await?;
    assert_eq!(history.historical_matches.len(), 1);
    assert_eq!(
        history.historical_matches[0].version.meta.valid_until,
        old.valid_until
    );
    assert!(!history.historical_matches[0].version.current);
    let mut m = vs[0].clone();
    m.category = CompanyPolicy;
    m.role = Formal;
    m.pool = VerifiedCurrent;
    m.valid_from = Some("2024-01-01".into());
    assert!(db.update_knowledge_metadata(&m, NOW).await.is_err());
    m.verified_by = Some("test".into());
    db.update_knowledge_metadata(&m, NOW).await?;
    assert!(db.update_knowledge_metadata(&m, NOW).await.is_err());
    let query = q("责任上限");
    let first = db.search_knowledge(&query, NOW).await?;
    assert!(!first.verified_current.is_empty());
    for h in &first.verified_current {
        assert_eq!(h.version.meta.version_id, m.version_id);
        assert_eq!(
            h.text_sha256,
            hex::encode(sha256(h.text_content.as_bytes()))
        );
        for span in &h.highlights {
            assert_eq!(
                &h.text_content[span.byte_start as usize..span.byte_end as usize],
                "责任上限"
            )
        }
    }
    assert!(
        db.search_knowledge(&q("第8.2条"), NOW)
            .await?
            .verified_current
            .is_empty()
    );
    let contract = db.search_knowledge(&q("合作协议"), NOW).await?;
    assert!(contract.verified_current.is_empty());
    assert!(
        contract
            .pending_leads
            .iter()
            .any(|h| h.version.meta.version_id == vs[1].version_id)
    );
    let mut held = vec![];
    for _ in 0..3 {
        let mut r = db.readers.acquire().await?;
        assert!(sqlx::query_scalar::<_,u32>("SELECT count(*) FROM knowledge_chunks_fts WHERE knowledge_chunks_fts MATCH '责任上限'").fetch_one(&mut *r).await?>0);
        assert!(
            sqlx::query("DELETE FROM knowledge_chunks_fts")
                .execute(&mut *r)
                .await
                .is_err()
        );
        held.push(r)
    }
    drop(held);
    sqlx::query("DELETE FROM knowledge_chunks_fts")
        .execute(&mut *db.writer.lock().await)
        .await?;
    assert!(
        db.search_knowledge(&query, NOW)
            .await?
            .verified_current
            .is_empty()
    );
    assert!(db.rebuild_fts_index(NOW).await? > 8);
    assert_eq!(first, db.search_knowledge(&query, NOW).await?);
    assert!(
        db.search_knowledge(
            &Search {
                token_budget: 0,
                ..query
            },
            NOW
        )
        .await?
        .excluded
            > 0
    );
    let name = "01-合作与采购合同审查规范.md";
    let mut copy = fs::read_to_string(dropzone.join(name))?;
    copy.push_str("\n第8.2条 合作协议责任上限");
    fs::write(dropzone.join(name), copy)?;
    let imported = db.import_dropzone_file(&vault, name, NOW).await?.version;
    assert_eq!(imported.revision, 2);
    assert_eq!(imported.meta.pool, PendingLead);
    assert!(
        db.search_knowledge(&q("责任上限"), NOW)
            .await?
            .verified_current
            .is_empty()
    );
    m.version_id = imported.meta.version_id;
    m.expected_revision = imported.meta.expected_revision;
    db.update_knowledge_metadata(&m, NOW).await?;
    for term in ["第8.2条", "合作协议", "责任上限"] {
        let hits = db.search_knowledge(&q(term), NOW).await?;
        let h = hits
            .verified_current
            .iter()
            .find(|h| h.version.source_filename == name)
            .unwrap();
        let span = &h.highlights[0];
        assert_eq!(
            &h.text_content[span.byte_start as usize..span.byte_end as usize],
            term
        );
    }
    assert!(db.verify_ledger().await?.first_invalid.is_none());
    Ok(())
}
#[tokio::test]
async fn word_redlines_reach_only_the_active_fts_projection() -> Result<()> {
    use std::io::Write;
    let d = tempfile::tempdir()?;
    let vault = Vault::open(&d.path().join("vault"))?;
    let db = Store::open(&d.path().join("db"), NOW).await?;
    let file = d.path().join("vault/workspace/dropzone/合同.docx");
    let mut w = zip::ZipWriter::new(fs::File::create(file)?);
    w.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    w.write_all(r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
 <w:p><w:r><w:t>第八条</w:t></w:r></w:p>
 <w:p><w:r><w:t>第8.2条 合作协议</w:t></w:r>
 <w:del><w:r><w:delText>责任上限</w:delText></w:r></w:del>
 <w:ins><w:r><w:t>无上限条款</w:t></w:r></w:ins></w:p></w:body></w:document>"#.as_bytes())?;
    w.finish().unwrap();
    db.import_dropzone_file(&vault, "合同.docx", NOW).await?;
    assert!(
        db.search_knowledge(&q("责任上限"), NOW)
            .await?
            .pending_leads
            .is_empty()
    );
    for term in ["第8.2条", "合作协议", "无上限条款"] {
        let m = db.search_knowledge(&q(term), NOW).await?;
        let h = &m.pending_leads[0];
        let span = &h.highlights[0];
        assert_eq!(
            &h.text_content[span.byte_start as usize..span.byte_end as usize],
            term
        );
        assert_eq!(h.clause_path, "第八条 / 第8.2条");
    }
    Ok(())
}

#[tokio::test]
async fn atomic_ingest_dedup_scope_expiry_and_budget_audit() -> Result<()> {
    let d = tempfile::tempdir()?;
    let vault = Vault::open(&d.path().join("vault"))?;
    let db = Store::open(&d.path().join("db"), NOW).await?;
    let inbox = d.path().join("vault/workspace/dropzone");
    let raw = "独立段落\n授权链应逐项核对";
    fs::write(inbox.join("a.md"), raw)?;
    sqlx::query("CREATE TRIGGER simulate_failure BEFORE INSERT ON knowledge_chunks WHEN NEW.chunk_index=1 BEGIN SELECT RAISE(ABORT,'fault'); END").execute(&mut *db.writer.lock().await).await?;
    assert!(db.import_dropzone_file(&vault, "a.md", NOW).await.is_err());
    for table in [
        "knowledge_versions",
        "knowledge_chunks",
        "knowledge_chunks_fts",
        "blobs",
    ] {
        assert_eq!(
            sqlx::query_scalar::<_, u32>(&format!("SELECT count(*) FROM {table}"))
                .fetch_one(&db.readers)
                .await?,
            0
        )
    }
    assert_eq!(db.verify_ledger().await?.checked, i64::from(SCHEMA));
    sqlx::query("DROP TRIGGER simulate_failure")
        .execute(&mut *db.writer.lock().await)
        .await?;
    for (name, category) in [
        ("a.md", BusinessRule),
        ("b.md", Statute),
        ("c.md", CompanyPolicy),
        ("d.md", Statute),
        ("e.md", Statute),
        ("f.md", Statute),
    ] {
        fs::write(inbox.join(name), raw)?;
        let mut m = db
            .import_dropzone_file(&vault, name, NOW)
            .await?
            .version
            .meta;
        m.pool = VerifiedCurrent;
        m.category = category;
        m.role = Formal;
        m.valid_from = Some("2024-01-01".into());
        m.valid_until = Some("2027-01-01".into());
        m.verified_by = Some("合成".into());
        db.update_knowledge_metadata(&m, NOW).await?;
    }
    let mut w = db.writer.lock().await;
    for (name, assignment) in [
        ("c.md", "access_scope='excluded'"),
        ("d.md", "subject='excluded'"),
        ("e.md", "jurisdiction='excluded'"),
        ("f.md", "available=0,pool='historical_only'"),
    ] {
        sqlx::query(&format!(
            "UPDATE knowledge_versions SET {assignment} WHERE source_filename=?"
        ))
        .bind(name)
        .execute(&mut *w)
        .await?;
    }
    drop(w);
    let found = db.search_knowledge(&q("授权链"), NOW).await?;
    assert_eq!(found.verified_current.len(), 1);
    let hit = &found.verified_current[0];
    assert_eq!(hit.version.meta.category, Statute);
    assert_eq!(hit.sources.len(), 2);
    let expired = knowledge::instant(Some("2027-01-01"))?.unwrap();
    assert!(
        db.search_knowledge(&q("授权链"), expired)
            .await?
            .verified_current
            .is_empty()
    );
    let historical = db
        .search_knowledge(
            &Search {
                historical_as_of: Some("2024-01-01".into()),
                ..q("授权链")
            },
            expired,
        )
        .await?;
    assert_eq!(historical.historical_matches.len(), 1);
    assert!(!historical.historical_matches[0].version.current);
    db.search_knowledge(
        &Search {
            token_budget: 1,
            ..q("授权链")
        },
        NOW,
    )
    .await?;
    let (n,kept,over,dup):(u32,u32,u32,u32)=sqlx::query_as("SELECT hit_count,selected_count,json_extract(exclusions_json,'$.token_budget'),json_extract(exclusions_json,'$.duplicate') FROM knowledge_retrieval_audits ORDER BY id DESC LIMIT 1").fetch_one(&db.readers).await?;
    assert_eq!((n, kept, over, dup), (2, 0, 1, 1));
    Ok(())
}

#[tokio::test]
async fn m0_m1_m2_preserves_real_rows_and_isolates_local_identity() -> Result<()> {
    let d = tempfile::tempdir()?;
    let path = d.path().join("engine");
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&path)?;
    let mut c =
        SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(&path)).await?;
    zh::register(&mut c).await?;
    for (idx, sql) in [
        include_str!("../migrations/0001_init.sql"),
        include_str!("../migrations/0002_m1_knowledge_and_runtime.sql"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut t = c.begin().await?;
        sqlx::raw_sql(sql).execute(&mut *t).await?;
        ledger::append(&mut t, NOW, "previous", sha256(sql.as_bytes())).await?;
        t.commit().await?;
        assert_eq!(
            sqlx::query_scalar::<_, i64>("PRAGMA user_version")
                .fetch_one(&mut c)
                .await?,
            idx as i64 + 1
        );
    }
    sqlx::raw_sql("INSERT INTO identities VALUES(zeroblob(16),'local','self',1,0,'revoked'),(randomblob(16),'t','alice',1,0,'active');
 INSERT INTO blobs VALUES(zeroblob(32),0,0,0);
 INSERT INTO knowledge_versions(id,series,revision,blob_hash,subject,jurisdiction,role,access_scope,available,title)
 VALUES('v','series',1,zeroblob(32),'self','CN','reference','local',1,'历史制度');").execute(&mut c).await?;
    ledger::append(&mut c, NOW, "knowledge.import", [7; 32]).await?;
    let sql = include_str!("../migrations/0003_m2_sync_deadlines_and_sim.sql");
    let mut tx = c.begin().await?;
    sqlx::raw_sql(sql).execute(&mut *tx).await?;
    ledger::append(&mut tx, NOW, "schema.m2", sha256(sql.as_bytes())).await?;
    tx.commit().await?;
    sqlx::raw_sql("INSERT INTO evidence_manifests VALUES(zeroblob(32),zeroblob(16),NULL,'{}',1);
 INSERT INTO agent_runs VALUES('r',NULL,zeroblob(32),0,'succeeded','k');
 INSERT INTO draft_artifacts VALUES('a','r',1,zeroblob(32));
 INSERT INTO review_packages VALUES('p','a',zeroblob(32),1,'external',zeroblob(32));
 INSERT INTO review_records VALUES('d','p','external','me',1,'as_is',zeroblob(32),NULL,zeroblob(32));
 INSERT INTO communications VALUES('c','d','p','external',zeroblob(32),zeroblob(32),zeroblob(32),NULL,'unknown');").execute(&mut c).await?;

    c.close().await?;
    let db = Store::open(&path, NOW).await?;
    assert_eq!(
        db.verify_audit_ledger().await?,
        Ledger {
            checked: i64::from(SCHEMA) + 1,
            first_invalid: None
        }
    );
    assert_eq!(
        db.list_knowledge_versions(&Default::default(), NOW)
            .await?
            .items[0]
            .title,
        "历史制度"
    );
    assert!(
        sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&db.readers)
            .await?
            .is_empty()
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT state FROM communications WHERE id='c'")
            .fetch_one(&db.readers)
            .await?,
        "unknown"
    );
    assert!(
        sqlx::query("UPDATE communications SET state='queued'")
            .execute(&mut *db.writer.lock().await)
            .await
            .is_err()
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("PRAGMA user_version")
            .fetch_one(&db.readers)
            .await?,
        i64::from(SCHEMA)
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("PRAGMA foreign_keys")
            .fetch_one(&mut *db.writer.lock().await)
            .await?,
        1
    );
    assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM sqlite_schema WHERE type='trigger' AND name IN ('check_final','no_blind_retry','immutable_review','keep_review','frozen_package','pin_run')").fetch_one(&db.readers).await?,6);
    let kinds: Vec<String> =
        sqlx::query_scalar("SELECT identity_kind FROM identities ORDER BY open_id")
            .fetch_all(&db.readers)
            .await?;
    assert_eq!(kinds, ["feishu_personal", "local_placeholder"]);
    assert_eq!(db.accounts().await?.len(), 1);
    let placeholder = "00".repeat(16);
    assert!(db.active(&placeholder).await.is_err());
    let local = lw_crypto::Binding {
        identity_id: [0; 16],
        auth_generation: 1,
        revocation_fence: 0,
    };
    assert!(db.claim_refresh(local, [8; 16], NOW).await.is_err());
    assert!(db.discover(local, &[], NOW).await.is_err());
    assert!(
        sqlx::query("UPDATE identities SET state='active' WHERE identity_id=zeroblob(16)")
            .execute(&mut *db.writer.lock().await)
            .await
            .is_err()
    );
    Ok(())
}
