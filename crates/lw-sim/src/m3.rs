use super::*;

fn id(report: Report) -> String {
    let Report::Id(s) = report else {
        panic!("expected id")
    };
    s
}
pub async fn simulate(seed: u64) -> Result<()> {
    let c = Virtual(
        Arc::new(AtomicI64::new(1797000000000)),
        Arc::new(AtomicU64::new(seed)),
    );
    let now = || c.unix_ms();
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("data");
    let db = Store::open(&path, now()).await?;
    let vault = Vault::open(&dir.path().join("vault"))?;
    let cipher = TokenCipher::new(InMemoryKeyProvider::new(&c).unwrap(), c.clone());
    let token = Redacted::new(c.token::<32>().to_vec().into());
    let b = db
        .grant(c.token(), "tenant", "open", &token, &cipher, now())
        .await?;
    let remote = Arc::new(Fake::default());
    db.discover(b, &remote.discover().unwrap(), now()).await?;
    let scope = db.scopes(&first()).await?.items.remove(0).id;
    db.set_scope(
        &Approval {
            id: scope.clone(),
            version: 1,
            days: 7,
            state: ScopeState::Allowed,
        },
        now(),
    )
    .await?;
    let mut items = vec![sample()];
    for message in ["change1", "change2", "change3"] {
        items.push(Incoming {
            id: message.into(),
            files: vec![RemoteFile {
                key: "f".into(),
                name: "无法下载.txt".into(),
                data: None,
            }],
            documents: vec![],
            ..sample()
        })
    }
    remote
        .0
        .lock()
        .unwrap()
        .push_back(Ok(Batch { items, next: None }));
    let lease = db.claim_sync(&scope, c.token(), now()).await?;
    sync(&db, &vault, lease, remote, &c).await?;
    let source = |message: &str| SourceRef {
        scope: scope.clone(),
        message: message.into(),
        revision: 1,
    };
    let s = source("m1");
    let title = "合成演示";
    let triage = |source, choice: &str| Work::Triage {
        matter_id: None,
        source,
        choice: choice.into(),
        title: title.into(),
        changes: Changes {
            category: None,
            risk_level: None,
            requester: None,
            counterparty: None,
            new_deadlines: None,
            new_actions: None,
            progress: "已收".into(),
            next: "核对".into(),
        },
    };
    let matter = id(db.change(&triage(s.clone(), "create"), now()).await?);
    let bind = source("change1");
    let name = "补充.txt";
    let drop = dir.path().join("vault/workspace/dropzone");
    std::fs::write(drop.join(name), "合成测试")?;
    db.ingest(&vault, name, now(), None, Some((&bind, "f")))
        .await?;
    let material = db.source(&bind, now()).await?.0.message.materials.remove(0);
    assert!(material.available && !material.authorized);
    db.authorize(
        &Authorization {
            source: bind,
            material,
            allow: true,
        },
        now(),
    )
    .await?;
    let name = "01-合作与采购合同审查规范.md";
    std::fs::write(
        drop.join(name),
        include_bytes!(
            "../../../fixtures/synthetic_corpus_v1/公司制度/01-合作与采购合同审查规范.md"
        ),
    )?;
    let mut meta = db
        .import_dropzone_file(&vault, name, now())
        .await?
        .version
        .meta;
    meta.category = Category::CompanyPolicy;
    meta.role = Role::Formal;
    meta.pool = AuthorityPool::VerifiedCurrent;
    meta.valid_from = Some("2024-01-01".into());
    meta.verified_by = Some("人工核验".into());
    let mut meta = db
        .update_knowledge_metadata(&meta, now())
        .await?
        .version
        .meta;
    let stage = Stage::ContractReview;
    let p = db
        .prepare_opinion(
            Question {
                matter: title.into(),
                question: "责任上限".into(),
                stage,
            },
            pins(stage),
            true,
            now(),
        )
        .await?;
    let output = CassetteRunner::bundled()
        .unwrap()
        .execute(&p.input().manifest, &p.input().context)
        .unwrap();
    let lease = db.begin_opinion(&p, c.token(), now()).await?;
    let internal = db
        .finish_opinion(
            &p,
            &lease,
            &serde_json::from_slice(output.expose())?,
            &vault,
            &c,
        )
        .await?;
    // 21. Seal a live lease before signalling the process group.
    let mut sel = Selection {
        supersedes_package_id: None,
        ranges: None,
        case_files: None,
        replace_ticket: None,
        matter_id: Some(matter.clone()),
        question: internal.question.clone(),
        messages: vec![],
        references: vec![],
    };
    let prepare = |s| db.preview_codex_manifest(s, pins(stage), false, now());
    let x = prepare(sel.clone()).await?.0.confirm()?;
    db.enqueue(JobKind::CodexOpinion, "cancel-live", "", now())
        .await?;
    let _job = db
        .claim_job("codex_exec", Some("cancel-live"), c.token(), now())
        .await?
        .unwrap();
    let l = db
        .begin_tracked(&x, c.token(), now(), Some("cancel-live"))
        .await?;
    db.analysis_stage(l.run_id(), "running", "", now()).await?;
    let (tx, rx) = tokio::sync::watch::channel(false);
    let (start, ready) = tokio::sync::oneshot::channel();
    let cancel = async {
        ready.await.unwrap();
        db.cancel_analysis("cancel-live", now()).await.unwrap();
        tx.send(true).unwrap();
    };
    let (_, probe) = tokio::join!(
        cancel,
        lw_runtime::offline_group_probe(x.input(), rx, start)
    );
    assert!(
        probe
            && db
                .finish_opinion(&x, &l, &internal.opinion, &vault, &c)
                .await
                .is_err()
    );
    assert!(
        db.get_opinion_detail(&format!("op-{}", l.run_id()), now())
            .await
            .is_err()
    );
    let l = db.begin_opinion(&x, c.token(), now()).await?;
    let first = db
        .finish_opinion(&x, &l, &internal.opinion, &vault, &c)
        .await?;
    let packet = db.packet(&vault, &first.package_id, now()).await?;
    db.review(
        &vault,
        &Verdict {
            id: first.package_id.clone(),
            decision: "needs_information".into(),
            expected: packet.digest,
            body: String::new(),
            reason: "补证".into(),
        },
        now(),
    )
    .await?;
    sel.supersedes_package_id = Some(first.package_id.clone());
    let next = prepare(sel.clone()).await?.0.confirm()?;
    let l = db.begin_opinion(&next, c.token(), now()).await?;
    let second = db
        .finish_opinion(&next, &l, &internal.opinion, &vault, &c)
        .await?;
    assert_eq!(
        db.packet(&vault, &second.package_id, now())
            .await?
            .card
            .version,
        2
    );
    assert!(db.packet(&vault, &first.package_id, now()).await?.successor);
    assert!(prepare(sel).await.is_err());
    let auth = |id: &str, api| {
        FakeAuthProvider
            .authenticate("合成", Store::challenge(id, api), &c)
            .unwrap()
    };
    let parent = &internal.package_id;
    assert!(
        db.enqueue_delivery(&vault, parent, false, auth(parent, false), now())
            .await
            .is_err()
    );
    let draft = |body: &str, derived: bool| Draft {
        local: None,
        copy: None,
        matter: matter.clone(),
        target: s.clone(),
        body: body.into(),
        parent: derived.then(|| parent.clone()),
        previous: None,
    };
    let verdict = |id: &str, body: &str| Verdict {
        id: id.into(),
        decision: "as_is".into(),
        expected: hex::encode(sha256(body.as_bytes())),
        body: String::new(),
        reason: String::new(),
    };
    let need = db.draft(&vault, &draft("请补充", false), now()).await?;
    db.review(
        &vault,
        &Verdict {
            decision: "needs_information".into(),
            reason: "附件".into(),
            ..verdict(&need, "请补充")
        },
        now(),
    )
    .await?;
    assert_eq!(db.dossier(&matter, now()).await?.actions.len(), 2);
    let manual = db.draft(&vault, &draft("拟回复", true), now()).await?;
    for body in ["", "  \n"] {
        assert!(
            db.review(
                &vault,
                &Verdict {
                    decision: "edited".into(),
                    body: body.into(),
                    reason: "调整".into(),
                    ..verdict(&manual, "拟回复")
                },
                now()
            )
            .await
            .is_err()
        )
    }
    assert!(
        db.review(&vault, &verdict(&manual, "拟回复"), now())
            .await
            .is_err()
    );
    db.spot(&s, None, now()).await?;
    db.review(
        &vault,
        &Verdict {
            decision: "edited".into(),
            body: "定稿".into(),
            reason: "措辞".into(),
            ..verdict(&manual, "拟回复")
        },
        now(),
    )
    .await?;
    assert_eq!(db.packet(&vault, &manual, now()).await?.body, "定稿");
    let enqueue = || db.enqueue_delivery(&vault, &manual, false, auth(&manual, false), now());
    let (a, b) = tokio::join!(enqueue(), enqueue());
    assert_ne!(a.is_ok(), b.is_ok());
    let m = a.or(b)?;
    db.confirm_manual_handoff(&m.id, now(), "已手动送达", now())
        .await?;
    let restarted = Store::open(&path, now()).await?;
    restarted.recover_archives(&vault).await?;
    restarted.recover_archives(&vault).await?;
    let files = std::fs::read_dir(dir.path().join("vault/archive"))?
        .collect::<std::io::Result<Vec<_>>>()?;
    assert_eq!(files.len(), 4); // three opinions plus one receipt
    use std::os::unix::fs::PermissionsExt;
    for file in files {
        assert_eq!(file.metadata()?.permissions().mode() & 0o777, 0o444)
    }
    assert_eq!(std::fs::read_dir(&drop)?.count(), 2);
    let api = db.draft(&vault, &draft("外发测试", false), now()).await?;
    db.review(&vault, &verdict(&api, "外发测试"), now()).await?;
    let a = db
        .enqueue_delivery(&vault, &api, true, auth(&api, true), now())
        .await?;
    if seed.is_multiple_of(5) {
        db.sim_fail_accept().await?;
        db.record_api_outcome(&a.id, Some("remote-only"), now())
            .await?;
    } else if seed.is_multiple_of(2) {
        db.record_api_outcome(&a.id, None, now()).await?
    } else {
        db.recover_sending(now()).await?
    }
    assert_eq!(db.packet(&vault, &api, now()).await?.card.state, "unknown");
    c.advance(1);
    let duplicate = db.draft(&vault, &draft("外发测试", false), now()).await?;
    db.review(&vault, &verdict(&duplicate, "外发测试"), now())
        .await?;
    assert!(
        db.enqueue_delivery(&vault, &duplicate, true, auth(&duplicate, true), now())
            .await
            .is_err()
    );
    assert!(
        db.enqueue_delivery(&vault, &api, true, auth(&api, true), now())
            .await
            .is_err()
    );
    assert!(
        db.reconcile_unknown_communication(&a.id, false, " ", now())
            .await
            .is_err()
    );
    let supplement = db.dossier(&matter, now()).await?.actions[0].id.clone();
    let close = Work::CaseDisposition {
        matter_id: matter.clone(),
        version: 1,
        state: "closed".into(),
        reason: "核实".into(),
    };
    assert!(db.lifecycle(&close, now()).await.is_err());
    db.change(
        &Work::Action {
            matter: matter.clone(),
            item: supplement,
            op: "done".into(),
            value: String::new(),
        },
        now(),
    )
    .await?;
    assert!(db.lifecycle(&close, now()).await.is_err());
    let accepted = seed.is_multiple_of(3);
    db.reconcile_unknown_communication(&a.id, accepted, "人工核查", now())
        .await?;
    if !accepted {
        let new = db
            .draft(
                &vault,
                &Draft {
                    local: None,
                    copy: None,
                    previous: Some(api),
                    ..draft("重审", false)
                },
                now(),
            )
            .await?;
        assert_eq!(db.packet(&vault, &new, now()).await?.card.version, 2);
    }
    super::m5::files(&db, &vault, dir.path(), &c).await?;
    let earlier = db.draft(&vault, &draft("来源待变", true), now()).await?;
    db.review(&vault, &verdict(&earlier, "来源待变"), now())
        .await?;
    let packet = db.packet(&vault, parent, now()).await?;
    db.review(
        &vault,
        &Verdict {
            id: parent.clone(),
            decision: "edited".into(),
            expected: packet.digest,
            body: "人工确认后的唯一建议".into(),
            reason: "纠正建议".into(),
        },
        now(),
    )
    .await?;
    assert!(!db.packet(&vault, &earlier, now()).await?.valid);
    assert!(
        db.enqueue_delivery(&vault, &earlier, false, auth(&earlier, false), now())
            .await
            .is_err()
    );
    assert_eq!(
        db.packet(&vault, parent, now()).await?.body,
        "人工确认后的唯一建议"
    );
    let stale = db.draft(&vault, &draft("待发", true), now()).await?;
    db.review(&vault, &verdict(&stale, "待发"), now()).await?;
    if seed.is_multiple_of(2) {
        meta.pool = AuthorityPool::HistoricalOnly;
        db.update_knowledge_metadata(&meta, now()).await?;
    } else {
        let changed = Incoming {
            recalled: seed.is_multiple_of(3),
            body: "正文已改".into(),
            ..sample()
        };
        assert!(matches!(
            db.spot(&s, Some(&changed), now()).await?,
            Report::Difference { .. }
        ));
    }
    assert!(
        db.enqueue_delivery(&vault, &stale, false, auth(&stale, false), now())
            .await
            .is_err()
    );
    for msg in ["change1", "change2", "change3"] {
        db.change(&triage(source(msg), "propose"), now()).await?;
    }
    let proposals = db.desk(false).await?.proposals;
    let proposal = |i: usize, op: &str| Work::Proposal {
        id: proposals[i].id.clone(),
        version: 1,
        choice: op.into(),
        changes: proposals[i].changes.clone(),
    };
    let mut enriched = proposal(0, "approve");
    if let Work::Proposal { changes, .. } = &mut enriched {
        changes.category = Some("合同".into());
        changes.risk_level = Some("高".into());
        changes.counterparty = Some("合成相对方".into());
        changes.requester = Some("合成业务方".into());
        changes.new_actions = Some(vec!["核原文".into(), "核付款".into()]);
        changes.new_deadlines = Some(vec![DeadlinePatch {
            title: "提案硬期".into(),
            due: (now() + 100000).to_string(),
        }]);
    }
    db.change(&enriched, now()).await?;
    let d = db.dossier(&matter, now()).await?;
    assert_eq!(d.item.unwrap().info.category, "合同");
    assert!(d.actions.iter().any(|a| a.label == "核原文"));
    assert!(
        matches!(db.timeline(&matter,0).await?,Report::Timeline(rows) if rows.iter().any(|r|r.title=="提案硬期"))
    );
    assert!(matches!(
        db.change(&proposal(1, "approve"), now()).await,
        Err(Error::Conflict)
    ));
    db.change(&proposal(1, "rebuild"), now()).await?;
    db.change(&proposal(2, "close"), now()).await?;
    let action = |item: &str, op: &str, value: &str| Work::Action {
        matter: matter.clone(),
        item: item.into(),
        op: op.into(),
        value: value.into(),
    };
    let a = id(db.change(&action("", "add", "甲"), now()).await?);
    let b = id(db.change(&action("", "add", "乙"), now()).await?);
    db.change(&action(&a, "depend", &b), now()).await?;
    assert!(db.change(&action(&b, "depend", &a), now()).await.is_err());
    assert!(db.change(&action(&a, "done", ""), now()).await.is_err());
    db.change(&action(&b, "done", ""), now()).await?;
    assert!(db.change(&action(&a, "done", ""), now()).await.is_err());
    db.change(&action(&a, "resume", ""), now()).await?;
    db.change(&action(&a, "done", ""), now()).await?;
    db.sim_delivery_check().await?;
    super::m4::simulate(&db, &vault, dir.path(), &c, seed).await?;
    super::m5::handoff(&db, &vault, dir.path(), &c).await?;
    assert!(db.verify_ledger().await?.first_invalid.is_none());
    Ok(())
}
