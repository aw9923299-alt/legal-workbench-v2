use super::*;
use lw_kernel::*;
use std::sync::Arc;
struct NoOcr;
impl PdfOcrBackend for NoOcr {
    fn extract(&self, _: &[u8], _: bool) -> std::result::Result<Vec<VisualPage>, VisualError> {
        Err(VisualError::Invalid)
    }
    fn render(&self, _: &[u8], _: bool, _: u32) -> std::result::Result<String, VisualError> {
        Err(VisualError::Invalid)
    }
}
fn sample() -> CaseInfo {
    CaseInfo {
        title: "推广合同审核".into(),
        requester: "市场".into(),
        counterparty: "甲".into(),
        category: "合同".into(),
        summary: "".into(),
        risk_level: "中".into(),
        source_channel: "wechat".into(),
    }
}
fn id(r: Report) -> String {
    let Report::Id(id) = r else { panic!() };
    id
}
#[tokio::test]
async fn local_cases_are_distinct_and_private() -> Result<()> {
    let t = tempfile::tempdir()?;
    let path = t.path().join("db");
    let v = Vault::open(&t.path().join("vault"))?;
    let db = Store::open(&path, 1).await?;
    let mut p = sample();
    let a = id(db.save_case(None, &p, 2).await?);
    p.counterparty = "乙".into();
    let b = id(db.save_case(None, &p, 3).await?);
    assert_ne!(a, b);
    assert!(matches!(db.add_deadline(&p.title,99,4).await,Err(Error::Ambiguous(q)) if q.len()==2));
    db.case_deadline(&p.title, Some(&b), 99, 5).await?;
    let file = t.path().join("合同.docx");
    std::fs::write(&file, b"invalid")?;
    let attach = |series: Option<String>| {
        let file = file.display().to_string();
        let db = &db;
        let b = &b;
        let v = &v;
        async move {
            db.attach_file(v, b, series.as_deref(), file, Arc::new(NoOcr), 6)
                .await
        }
    };
    assert!(attach(None).await.is_err());
    std::fs::write(&file, lw_parser::redline::sample().0)?;
    let first = id(attach(None).await?);
    attach(Some(first.clone())).await?;
    p.title = "新标题".into();
    assert!(db.save_case(Some((&b, 1)), &p, 8).await.is_err());
    db.save_case(Some((&b, 3)), &p, 9).await?;
    drop(db);
    let db = Store::open(&path, 10).await?;
    assert!(db.dossier(&a, 10).await?.files.is_empty());
    let f = db.dossier(&b, 10).await?.files;
    assert_eq!((f.len(), f[0].version_no, &f[1].file_id), (2, 2, &first));
    assert!(
        f.iter()
            .all(|f| !f.analysis_authorized && f.segment_count > 0)
    );
    assert!(
        db.list_knowledge_versions(&Page::default(), 10)
            .await?
            .items
            .is_empty()
    );
    assert!(
        db.desk(false)
            .await?
            .cases
            .iter()
            .any(|c| c.id == b && c.title == p.title && c.due.as_deref() == Some("99"))
    );
    assert!(db.verify_ledger().await?.first_invalid.is_none());
    Ok(())
}

#[tokio::test]
async fn actual_m4_through_m5_preserves_id_legacy_ack_and_ledger() -> Result<()> {
    let t = tempfile::tempdir()?;
    let path = t.path().join("engine.sqlite");
    let db = Store::open_through(&path, 100, 5).await?;
    let old = hex::encode(sha256("旧案".as_bytes()));
    {
        let mut w = db.writer.lock().await;
        let mut tx = w.begin().await?;
        sqlx::query("INSERT INTO legal_matters(id,owner,state,version,title) VALUES(?,'self','open',7,'旧案')").bind(&old).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO deadlines(id,matter_id,source_key,revision,due_at,kind,active,acked_at) VALUES('old',?,'s',1,5,'hard',1,42)").bind(&old).execute(&mut *tx).await?;
        ledger::append(&mut tx, 101, "deadline.acked", sha256(b"old")).await?;
        tx.commit().await?;
    }
    let vault = Vault::open(&t.path().join("vault"))?;
    super::dispatch::verify_delivery_archives(&mut *db.readers.acquire().await?, &vault).await?;
    drop(db);
    for version in 6..=10 {
        let db = Store::open_through(&path, 102, version).await?;
        assert_eq!(
            sqlx::query_scalar::<_, u32>("PRAGMA user_version")
                .fetch_one(&db.readers)
                .await?,
            version
        );
        assert!(
            sqlx::query("PRAGMA foreign_key_check")
                .fetch_all(&db.readers)
                .await?
                .is_empty()
        );
        let ledger = db.verify_audit_ledger().await?;
        assert_eq!(
            (ledger.checked, ledger.first_invalid),
            (i64::from(version) + 1, None)
        );
        let (m, at): (String, i64) = sqlx::query_as("SELECT matter_id,acked_at FROM deadlines")
            .fetch_one(&db.readers)
            .await?;
        assert_eq!((m, at), (old.clone(), 42));
        if version >= 8 {
            let Report::Timeline(events) = db.timeline(&old, 0).await? else {
                panic!()
            };
            assert!(events[0].active && events[0].note == "待核实是否已履行");
            assert_eq!(db.desk(false).await?.cases[0].due.as_deref(), Some("5"));
        }
    }
    Ok(())
}

#[tokio::test]
async fn register_uses_shanghai_boundary_and_masks_personal_columns() -> Result<()> {
    let t = tempfile::tempdir()?;
    let db = Store::open(&t.path().join("engine.sqlite"), 1).await?;
    let v = Vault::open(&t.path().join("vault"))?;
    let mut a = sample();
    a.requester = "=SUM(A1)".into();
    a.counterparty = "仅此供应商".into();
    // Shanghai midnight 1970-01-02 is UTC 1970-01-01 16:00.
    let start = 57_600_000;
    let mut inside = String::new();
    for at in [start - 1, start, start + 86_400_000] {
        let k = id(db.save_case(None, &a, at).await?);
        if at == start {
            inside = k
        }
    }
    let mut q = super::register::all();
    q.start = "1970-01-02".into();
    q.end = q.start.clone();
    q.risk = "中".into();
    q.category = "合同".into();
    q.state = "open".into();
    for term in ["仅此", "=SUM", "推广"] {
        q.query = term.into();
        let Report::Cases { items, next } = db.list_cases(&q, "").await? else {
            panic!()
        };
        assert!(next.is_empty() && items.len() == 1 && items[0].id == inside);
    }
    for redact in [true, false] {
        let Report::Register(r) = db.export_register(&v, &q, "csv", redact, start).await? else {
            panic!()
        };
        assert_eq!((r.total, r.unanswered), (1, 1));
        let f = t.path().join(format!("导出-{redact}.csv"));
        db.save_delivery_copy(&v, &r.handle, f.to_str().unwrap(), start)
            .await?;
        let text = std::fs::read_to_string(f)?;
        assert_eq!(text.contains(&inside), !redact);
        assert_eq!(text.contains("仅此供应商"), !redact);
        assert_eq!(text.contains("'=SUM(A1)"), !redact);
        assert!(text.contains("1970-01-02 00:00:00"));
    }
    q.risk = "高".into();
    assert!(matches!(db.list_cases(&q,"").await?,Report::Cases{items,..} if items.is_empty()));
    Ok(())
}

#[tokio::test]
async fn m5b_upgrade_with_historical_case_and_fts() -> Result<()> {
    let t = tempfile::tempdir()?;
    let path = t.path().join("engine.sqlite");
    let v = Vault::open(&t.path().join("vault"))?;
    let db = Store::open_through(&path, 1, 10).await?;
    let mut info = sample();
    info.risk_level = "高".into();
    let case = id(db.save_case(None, &info, 2).await?);
    let file = t.path().join("旧版合同.docx");
    std::fs::write(&file, lw_parser::redline::sample().0)?;
    let original = id(db
        .attach_file(
            &v,
            &case,
            None,
            file.display().to_string(),
            Arc::new(NoOcr),
            3,
        )
        .await?);
    let base = db.verify_audit_ledger().await?.checked;
    drop(db);
    for version in 10..=13 {
        let db = Store::open_through(&path, 4, version).await?;
        let ver: u32 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&db.readers)
            .await?;
        assert_eq!(ver, version);
        assert!(
            sqlx::query("PRAGMA foreign_key_check")
                .fetch_all(&db.readers)
                .await?
                .is_empty()
        );
        let ledger = db.verify_audit_ledger().await?;
        assert_eq!(
            (ledger.checked, ledger.first_invalid),
            (base + i64::from(version) - 10, None)
        );
        println!(
            "M5B v{version} foreign_key_check=0 ledger={} invalid=none",
            ledger.checked
        );
        if version < 13 {
            continue;
        }
        assert_eq!(db.dossier(&case, 5).await?.files[0].file_id, original);
        for rebuild in [false, true] {
            if rebuild {
                db.rebuild_fts_index(6).await?;
            }
            for (query, domain, key) in [
                ("推广合同", "事项", &case),
                ("责任上限", "案卷原件", &original),
            ] {
                let Report::GlobalResults(hits) = db.global_search(query, "", 0, 7).await? else {
                    panic!()
                };
                assert!(hits.iter().any(|h| h.domain == domain && h.id == *key));
            }
        }
        for redact in [true, false] {
            let Report::Summary(report) = db
                .summary_report(&v, "1970-01-01", "1970-01-02", redact, 8)
                .await?
            else {
                panic!()
            };
            assert_eq!(
                (
                    report.intake,
                    report.active,
                    report.series,
                    report.unanswered
                ),
                (1, 1, 1, 1)
            );
            for name in [&info.title, &info.requester, &info.counterparty] {
                assert_eq!(report.markdown.contains(name), !redact)
            }
        }
    }
    Ok(())
}
