use super::*;
struct Pages;
impl PdfOcrBackend for Pages {
    fn extract(&self, b: &[u8], _: bool) -> std::result::Result<Vec<VisualPage>, VisualError> {
        Ok((1..=20)
            .map(|i| VisualPage {
                width: 600.,
                height: 900.,
                extraction_kind: "pdf_text".into(),
                confidence: 1.,
                low_confidence: false,
                lines: (0..if b[0] == 1 { 1 } else { 45 })
                    .map(|n| VisualLine {
                        text: format!(
                            "第{i}页第{n}条{}{}",
                            "履约约定".repeat(60),
                            if i == 18 && n == 0 {
                                "唯一无限追偿条款"
                            } else {
                                ""
                            }
                        ),
                        bboxes: vec![BoxRect {
                            x: 0.,
                            y: 0.,
                            w: 1.,
                            h: 1.,
                        }],
                    })
                    .collect(),
            })
            .collect())
    }
    fn render(&self, _: &[u8], _: bool, _: u32) -> std::result::Result<String, VisualError> {
        Err(VisualError::Invalid)
    }
}
fn id(r: Report) -> String {
    let Report::Id(i) = r else { panic!() };
    i
}
pub async fn files(db: &Store, v: &Vault, dir: &std::path::Path, c: &Virtual) -> Result<()> {
    let now = c.unix_ms();
    let mut info = CaseInfo {
        title: "两家同名".into(),
        source_channel: "local".into(),
        requester: "市场".into(),
        counterparty: "A".into(),
        category: "合同".into(),
        risk_level: "中".into(),
        summary: "".into(),
    };
    let a = id(db.save_case(None, &info, now).await?);
    info.counterparty = "B".into();
    let b = id(db.save_case(None, &info, now).await?);
    assert_ne!(a, b);
    let before = db.list_knowledge_versions(&first(), now).await?.items;
    let path = dir.join("合成20页.pdf");
    let mut series = None;
    for n in 1..=2 {
        std::fs::write(&path, [n])?;
        let f = id(db
            .attach_file(
                v,
                &a,
                series.as_deref(),
                path.display().to_string(),
                Arc::new(Pages),
                now,
            )
            .await?);
        series = Some(f.clone());
        let mut sel = Selection {
            matter_id: Some(a.clone()),
            case_files: Some(vec![FilePick {
                file_id: f.clone(),
                version: n.into(),
                auth_version: 2,
            }]),
            messages: vec![],
            references: vec![],
            ranges: None,
            replace_ticket: None,
            question: Question {
                matter: info.title.clone(),
                question: "责任上限".into(),
                stage: Stage::ContractReview,
            },
        };
        let preview = |s| {
            db.preview_codex_manifest(s, lw_runtime::live_pins(Stage::ContractReview), true, now)
        };
        assert!(preview(sel.clone()).await.is_err());
        db.authorize_case_file(&a, &f, 1, true, now).await?;
        let (p, report) = preview(sel.clone()).await?;
        assert_eq!(
            p.input().manifest.evidence().matter_version,
            1 + u64::from(n)
        );
        if n == 1 {
            assert!(report.blocked.is_none());
            let frozen = p.confirm()?;
            assert!(
                std::str::from_utf8(frozen.input().context.expose())
                    .unwrap()
                    .contains("唯一无限追偿条款")
            );
            assert_eq!(report.coverage[0].included, report.coverage[0].total);
            db.authorize_case_file(&a, &f, 2, false, now).await?;
            assert!(db.begin_opinion(&frozen, c.token(), now).await.is_err());
        } else {
            assert!(report.blocked.is_some() && p.confirm().is_err());
            sel.ranges = Some(vec![SourceRange {
                key: f.clone(),
                start: 2,
                end: 3,
                omit: false,
            }]);
            let (p, r) = preview(sel).await?;
            assert_eq!(r.coverage[0].included, 2);
            let frozen = p.confirm()?;
            info.title = "已改名".into();
            db.save_case(Some((&a, 3)), &info, now).await?;
            assert!(db.begin_opinion(&frozen, c.token(), now).await.is_err());
        }
    }
    assert_eq!(db.dossier(&a, now).await?.files.len(), 2);
    assert!(db.dossier(&b, now).await?.files.is_empty());
    assert_eq!(
        before,
        db.list_knowledge_versions(&first(), now).await?.items
    );

    let first_id = db.register_deadline(&b, "履行", now - 1, now).await?;
    let key = Ack {
        id: first_id,
        revision: 1,
    };
    db.ack(&key, now).await?;
    assert!(
        db.deadlines(&first(), &Calendar::default(), now)
            .await?
            .items[0]
            .overdue
    );
    assert!(
        db.desk(false)
            .await?
            .cases
            .iter()
            .any(|m| m.id == b && m.due.is_some())
    );
    let op = |state: &str, version| Work::CaseDisposition {
        matter_id: b.clone(),
        version,
        state: state.into(),
        reason: "合成核对".into(),
    };
    assert!(db.lifecycle(&op("closed", 1), now).await.is_err());
    let revise = Work::ReviseDeadline {
        key,
        due: (now - 2).to_string(),
        reason: "提前纠错".into(),
    };
    let new_id = id(db.lifecycle(&revise, now).await?);
    assert!(db.lifecycle(&revise, now).await.is_err());
    let Report::Timeline(rows) = db.timeline(&b, 0).await? else {
        panic!()
    };
    assert!(rows[0].active && rows[0].key.revision == 2 && rows[0].key.id == new_id);
    db.lifecycle(
        &Work::ResolveDeadline {
            key: rows[0].key.clone(),
            status: "fulfilled".into(),
            note: "已履行".into(),
            evidence: "回执".into(),
        },
        now,
    )
    .await?;
    db.lifecycle(&op("closed", 1), now).await?;
    let rec = RecordingNotifier::default();
    db.scan_deadlines(&Calendar::default(), &rec, now).await?;
    db.lifecycle(&op("archived", 2), now).await?;
    db.lifecycle(&op("open", 3), now).await?;
    db.scan_deadlines(&Calendar::default(), &rec, now).await?;
    assert!(rec.0.lock().unwrap().is_empty());
    Ok(())
}
