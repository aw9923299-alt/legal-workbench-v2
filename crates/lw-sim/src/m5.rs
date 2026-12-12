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
    // 20. MIME, noncontiguous ranges and private defaults.
    let part = "--x\r\nContent-Disposition: attachment; filename=a.txt\r\nContent-Transfer-Encoding: base64\r\n\r\nYWJj\r\n";
    let mail = |n| {
        format!(
            "Subject: local\r\nContent-Type: multipart/mixed; boundary=x\r\n\r\n--x\r\nContent-Type: text/html\r\n\r\n<img src='https://invalid.example/'>\r\n{}--x--\r\n",
            part.repeat(n)
        )
    };
    use lw_parser::intake::{MAX_MAIL, eml};
    assert!(eml(&vec![0u8; MAX_MAIL + 1]).is_err() && eml(mail(11).as_bytes()).is_err());
    let msg = eml(mail(1).as_bytes())?;
    assert!(!msg.info.summary.contains("https") && msg.files.len() == 2);
    let details = msg.info.clone();
    let accepted = id(db
        .accept_intake(v, msg, &details, Arc::new(Pages), now)
        .await?);
    let files = db.dossier(&accepted, now).await?.files;
    assert!(files.len() == 2 && files.iter().all(|f| !f.analysis_authorized));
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
            supersedes_package_id: None,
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
            let mut omit = sel.clone();
            omit.ranges.as_mut().unwrap()[0].omit = true;
            let (excluded, local) = preview(omit).await?;
            assert_eq!(local.coverage[0].included, 0);
            assert!(
                !std::str::from_utf8(excluded.input().context.expose())
                    .unwrap()
                    .contains("合成20页.pdf")
            );
            sel.ranges.as_mut().unwrap().push(SourceRange {
                key: f.clone(),
                start: 18,
                end: 20,
                omit: false,
            });
            let mut bad = sel.clone();
            bad.ranges.as_mut().unwrap()[1].start = 3;
            assert!(preview(bad).await.is_err());
            let (p, r) = preview(sel).await?;
            assert_eq!(r.coverage[0].included, 5);
            assert_eq!(r.coverage[0].ranges, Some(vec![(2, 3), (18, 20)]));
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

pub async fn handoff(db: &Store, v: &Vault, dir: &std::path::Path, c: &Virtual) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let at = c.unix_ms();
    let matter = id(db
        .save_case(
            None,
            &CaseInfo {
                title: "手动交付".into(),
                source_channel: "wechat".into(),
                counterparty: "甲".into(),
                category: "合同".into(),
                requester: "".into(),
                risk_level: "".into(),
                summary: "".into(),
            },
            at,
        )
        .await?);
    let (raw, mut edits) = lw_parser::redline::sample();
    let src = dir.join("案卷.docx");
    std::fs::write(&src, raw)?;
    let file = id(db
        .attach_file(
            v,
            &matter,
            None,
            src.display().to_string(),
            Arc::new(Pages),
            at,
        )
        .await?);
    // 19. An excerpt is a suggestion, never an implicit first paragraph.
    let key = DraftKey {
        matter_id: matter.clone(),
        source_kind: "case_file".into(),
        source_id: file.clone(),
    };
    let a = lw_parser::parse("a.docx", &std::fs::read(&src)?)?;
    let b = lw_parser::parse(
        "b.txt",
        "合成合同\n第八条 责任上限为已付价款。\n第九条 新增权利".as_bytes(),
    )?;
    let diff = lw_parser::diff_legal_documents(&a, &b);
    for k in ["Added", "Deleted", "Modified"] {
        assert!(diff.iter().any(|r| r.kind == k))
    }
    assert!(
        diff.iter()
            .any(|r| r.path == "删除修订" && r.kind == "Deleted")
    );
    assert!(diff.iter().any(|r| r.path == "批注" && r.kind == "Deleted"));
    let mut proposal = ClauseEditProposal {
        clause_path: "第八条".into(),
        quote_excerpt: "。".into(),
        operation: EditKind::ReplaceText,
        suggested_text: "合成".into(),
        risk_level: "高".into(),
        rationale: "需确认".into(),
        source_refs: vec!["sample".into()],
        negotiation_floor: "合成".into(),
    };
    let rows = lw_parser::paragraphs(&a);
    for quote in ["。", "完全不存在"] {
        proposal.quote_excerpt = quote.into();
        assert_eq!(
            lw_parser::proposed_edit(&rows, &proposal).paragraph_index,
            -1
        )
    }
    assert!(db.import_edits(v, &key, "absent", &[], at).await.is_err());
    assert_eq!(
        db.redline_draft(&key, None, false, at).await?,
        Report::RedlineDraft(None)
    );
    proposal.quote_excerpt = "全部价款".into();
    let e = lw_parser::proposed_edit(&rows, &proposal);
    assert_eq!(e.paragraph_index, 1);
    let draft = RedlineDraft {
        author: "合成".into(),
        updated_at: String::new(),
        edits: vec![e],
    };
    let saved = db
        .redline_draft(&key, Some(draft.clone()), false, at)
        .await?;
    assert_eq!(db.redline_draft(&key, None, false, at).await?, saved);
    assert!(
        db.redline_draft(&key, Some(draft), false, at)
            .await
            .is_err()
    );
    let mut ambiguous = edits[0].clone();
    ambiguous.expected = "。".into();
    let mut plan = RedlinePlan {
        version_id: file,
        matter_id: Some(matter.clone()),
        confirmed: None,
        edits: vec![ambiguous],
    };
    assert!(db.export_docx_redline(v, plan.clone(), at).await.is_err());
    edits[0].comment = "甲 & 乙 <甲> | 丙\n补充".into();
    plan.edits = edits;
    let r = db.export_docx_redline(v, plan, at).await?;
    assert!(
        !r.preview.contains("&amp;")
            && r.preview.contains("甲 & 乙")
            && r.preview.contains("\\|")
            && r.preview.contains("<br>")
    );
    let dest = dir.join(&r.display_name);
    let path = dest.to_str().unwrap();
    let hash = db.save_delivery_copy(v, &r.export_id, path, at).await?;
    assert!(
        db.save_delivery_copy(v, &r.export_id, path, at)
            .await
            .is_err()
    );
    assert_ne!(
        dest.metadata()?.ino(),
        dir.join("vault/archive").join(&r.docx).metadata()?.ino()
    );
    assert_eq!(hex::encode(sha256(&std::fs::read(dest)?)), hash);
    for n in 0..3 {
        let d = Draft {
            matter: matter.clone(),
            parent: None,
            previous: None,
            target: SourceRef {
                scope: "local".into(),
                message: "wechat".into(),
                revision: 1,
            },
            local: Some(ManualTarget {
                channel: "wechat".into(),
                name: "业务".into(),
                description: "仅测试".into(),
            }),
            copy: Some(DeliveryCopy {
                hash: hash.clone(),
                export_id: r.export_id.clone(),
            }),
            body: format!("回执测试 {n}"),
        };
        let pkg = db.draft(v, &d, at).await?;
        db.review(
            v,
            &Verdict {
                id: pkg.clone(),
                decision: "as_is".into(),
                body: String::new(),
                expected: hex::encode(sha256(d.body.as_bytes())),
                reason: String::new(),
            },
            at,
        )
        .await?;
        let auth = |api| {
            FakeAuthProvider
                .authenticate("测试", Store::challenge(&pkg, api), c)
                .unwrap()
        };
        assert!(
            db.enqueue_delivery(v, &pkg, true, auth(true), at)
                .await
                .is_err()
        );
        let comm = db
            .enqueue_delivery(v, &pkg, false, auth(false), at)
            .await?
            .id;
        if n == 2 {
            db.confirm_manual_handoff(&comm, at, "已发", at).await?
        } else {
            db.cancel_handoff(&comm, "核验", n == 1, at).await?
        }
        assert!(db.cancel_handoff(&comm, "再次", false, at).await.is_err());
        let p = db.packet(v, &pkg, at).await?;
        assert_eq!(p.card.state, ["not_sent", "unknown", "accepted"][n]);
        assert_eq!(p.copy, d.copy);
        if n == 1 {
            db.reconcile_unknown_communication(&comm, false, "核实未发", at)
                .await?
        }
    }
    db.publish_deliveries(v).await?;
    for (start, end) in [
        ("2026-12-07", "2026-12-13"),
        ("2026-11-30", "2026-12-13"),
        ("2026-12-01", "2026-12-31"),
    ] {
        let filter = CaseFilter {
            start: start.into(),
            end: end.into(),
            query: String::new(),
            state: String::new(),
            category: String::new(),
            risk: String::new(),
        };
        let Report::Register(register) = db.export_register(v, &filter, "md", true, at).await?
        else {
            panic!()
        };
        let Report::Summary(r) = db.summary_report(v, start, end, true, at).await? else {
            panic!()
        };
        assert_eq!(
            (
                r.intake,
                r.series,
                r.rounds,
                r.responded,
                r.unanswered,
                r.unknown
            ),
            (
                register.total,
                register.series,
                register.rounds,
                register.responded,
                register.unanswered,
                register.unknown
            )
        );
        assert!(r.responded >= 1 && r.exports >= 1 && r.series >= 1);
        assert!(
            !["合成相对方", "合成业务方", "合成演示", "手动交付"]
                .iter()
                .any(|v| r.markdown.contains(v))
        );
    }
    Ok(())
}

pub async fn pages(seed: u64) -> Result<()> {
    use std::collections::BTreeSet;
    let dir = tempfile::tempdir()?;
    let now = 1797000000000 + seed as i64 % 10000;
    let db = Store::open(&dir.path().join("engine"), now).await?;
    let v = Vault::open(&dir.path().join("vault"))?;
    db.sim_m5_load(&v, now).await?;
    let q = CaseFilter {
        query: "压力供应商".into(),
        category: "".into(),
        risk: "".into(),
        state: "".into(),
        start: "".into(),
        end: "".into(),
    };
    let mut peak = 0;
    let mut frame = |bytes: Vec<u8>| {
        peak = peak.max(bytes.len() + 128);
        assert!(peak < 2 * 1024 * 1024)
    };
    frame(serde_json::to_vec(&db.desk(false).await?)?);
    frame(serde_json::to_vec(&db.dossier("bulk120", now).await?)?);
    let mut cursor = String::new();
    let mut ids = vec![];
    loop {
        let r = db.list_cases(&q, &cursor).await?;
        frame(serde_json::to_vec(&r)?);
        let Report::Cases { items, next } = r else {
            panic!()
        };
        ids.extend(items.into_iter().map(|a| a.id));
        if next.is_empty() {
            break;
        }
        cursor = next;
    }
    assert_eq!(
        (ids.len(), ids.iter().collect::<BTreeSet<_>>().len()),
        (120, 120)
    );
    cursor.clear();
    let mut letters = BTreeSet::new();
    loop {
        let r = db.case_letters("bulk120", &cursor, now).await?;
        frame(serde_json::to_vec(&r)?);
        let Report::Letters { items, next } = r else {
            panic!()
        };
        for l in items {
            assert!(letters.insert(l.message.source.message))
        }
        if next.is_empty() {
            break;
        }
        cursor = next;
    }
    assert_eq!(letters.len(), 500);
    let mut k = KnowledgeQuery {
        limit: 25,
        ..Default::default()
    };
    let mut versions = BTreeSet::new();
    loop {
        let p = db.knowledge_page(&k, now).await?;
        frame(serde_json::to_vec(&p)?);
        for item in p.items {
            assert!(versions.insert(item.meta.version_id))
        }
        k.cursor = p.next_cursor;
        if k.cursor.is_none() {
            break;
        }
    }
    assert_eq!(versions.len(), 75);
    k.group = Some("模板".into());
    let templates = db.knowledge_page(&k, now).await?;
    assert_eq!(templates.items[0].title, "第三页采购模板");
    assert_eq!(templates.counts.iter().map(|(_, n)| n).sum::<u32>(), 75);
    for format in ["csv", "md"] {
        let Report::Register(r) = db.export_register(&v, &q, format, false, now).await? else {
            panic!()
        };
        assert_eq!((r.total, r.unanswered), (120, 120));
        let dest = dir.path().join(format!("台账.{format}"));
        db.save_delivery_copy(&v, &r.handle, dest.to_str().unwrap(), now)
            .await?;
        let raw = std::fs::read_to_string(dest)?;
        let extracted: Vec<_> = raw
            .lines()
            .filter_map(|l| {
                if format == "csv" {
                    l.strip_prefix('"')?.split('"').next()
                } else {
                    l.strip_prefix('|')?.split('|').next()
                }
            })
            .filter(|s| s.starts_with("bulk"))
            .collect();
        assert_eq!(extracted, ids);
    }
    assert!(db.verify_ledger().await?.first_invalid.is_none());
    // 22. Same intake cohort for three reporting periods. Conceal inaccessible rows before ranking.
    for (start, end) in [
        ("2026-12-07", "2026-12-13"),
        ("2026-11-30", "2026-12-13"),
        ("2026-12-01", "2026-12-31"),
    ] {
        let Report::Summary(r) = db.summary_report(&v, start, end, true, now).await? else {
            panic!()
        };
        assert_eq!(
            (r.intake, r.active, r.unanswered),
            (ids.len() as u32, 120, 120)
        );
        assert_eq!(
            (
                r.closed,
                r.overdue,
                r.soon,
                r.series,
                r.rounds,
                r.exports,
                r.responded,
                r.unknown
            ),
            (0, 1, 0, 0, 0, 0, 0, 0)
        );
        assert!(
            r.markdown.contains("| 合同 | 中 | 120 |")
                && !["压力供应商", "合成业务方", "跨部门年度"]
                    .iter()
                    .any(|s| r.markdown.contains(s))
        );
    }
    for (phase, total) in [(0, 500), (1, 498), (2, 0)] {
        if phase > 0 {
            db.sim_search_fences(phase == 2, now).await?;
        }
        let r = db.global_search("尾款争议", "飞书来信", 0, now).await?;
        frame(serde_json::to_vec(&r)?);
        let Report::GlobalResults(h) = r else {
            panic!()
        };
        assert_eq!(h.first().map_or(0, |x| x.total), total);
        assert!(
            h.len() <= 6
                && (phase == 0
                    || h.iter()
                        .all(|v| !matches!(v.id.as_str(), "stress001" | "stress002")))
        );
        if phase == 1 {
            for (q, count) in [("第三页采购模板", 0), ("压力供应商", 119)] {
                let Report::GlobalResults(h) = db.global_search(q, "", 0, now).await? else {
                    panic!()
                };
                assert_eq!(h.first().map_or(0, |x| x.total), count);
                assert!(h.iter().all(|x| x.id != "bulk001"));
            }
            assert!(
                db.search_original("知识与先例", "bulk061", 0)
                    .await
                    .is_err()
            );
        }
    }
    assert!(db.verify_ledger().await?.first_invalid.is_none());
    if seed == 0 {
        println!("M5 stress unique=120/500/75 peak_with_envelope_allowance={peak} register=csv+md")
    }
    Ok(())
}
