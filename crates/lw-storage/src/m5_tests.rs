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
