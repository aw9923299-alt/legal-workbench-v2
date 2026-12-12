use lw_kernel::*;
fn t(s: &str) -> NonEmptyText {
    NonEmptyText::new(s).unwrap()
}
fn knowledge() -> KnowledgeVersion {
    KnowledgeVersion {
        version: t("v1"),
        hash: [3; 32],
        pool: AuthorityPool::VerifiedCurrent,
        valid_from: Some(5),
        valid_until: Some(20),
        formal_role: true,
        category: Category::CompanyPolicy,
        jurisdiction: t("CN"),
        subject: t("tenant"),
    }
}
fn evidence() -> Evidence {
    Evidence {
        matter: t("m"),
        matter_version: 1,
        artifact_version: 1,
        identity_id: t("i"),
        auth_generation: 1,
        revocation_fence: 0,
        messages: vec![MessageRevision {
            id: t("message"),
            revision: 2,
            hash: [1; 32],
        }],
        attachment_hashes: vec![[2; 32]],
        knowledge: vec![knowledge()],
        effective_at: 10,
        prompt: VersionPin {
            version: t("1"),
            hash: [4; 32],
        },
        schema: VersionPin {
            version: t("1"),
            hash: [5; 32],
        },
        content_hash: [6; 32],
    }
}
fn freeze(e: Evidence) -> EvidenceManifest<DispatchTarget> {
    EvidenceManifest::freeze(e, DispatchTarget::OpenId(t("a"))).unwrap()
}
fn draft() -> ExternalDraft {
    ExternalDraft::new(freeze(evidence()), t("original"))
}
#[test]
fn blank_edits_noops_and_stale_previews_are_rejected() {
    for s in ["", "  ", "\t\n", "　"] {
        assert!(NonEmptyText::new(s).is_err())
    }
    let current = freeze(evidence());
    assert!(
        draft()
            .approve(
                ReviewDecision::ApproveEdited {
                    final_body: t("original"),
                    diff_summary: t("change")
                },
                &current,
                |_| true
            )
            .is_err()
    );
    assert!(
        draft()
            .approve(
                ReviewDecision::ApproveAsIs {
                    expected_sha256: [0; 32]
                },
                &current,
                |_| true
            )
            .is_err()
    );
    let expected_sha256 = draft().preview_digest();
    let original = draft()
        .approve(
            ReviewDecision::ApproveAsIs { expected_sha256 },
            &current,
            |_| true,
        )
        .unwrap();
    assert_eq!(original.body().as_str(), "original");
    assert_eq!(original.digest(), expected_sha256);
    let edited = draft()
        .approve(
            ReviewDecision::ApproveEdited {
                final_body: t(" final "),
                diff_summary: t("reason"),
            },
            &current,
            |_| true,
        )
        .unwrap();
    assert_eq!(edited.body().as_str(), " final ");
    assert_eq!(edited.diff_summary().unwrap().as_str(), "reason");
    assert_ne!(edited.digest(), expected_sha256);
}
#[test]
fn revisions_target_acl_and_fence_each_invalidate_approval() {
    let decision = || ReviewDecision::ApproveAsIs {
        expected_sha256: draft().preview_digest(),
    };
    let target =
        EvidenceManifest::freeze(evidence(), DispatchTarget::ReplyToMessage(t("a"))).unwrap();
    assert!(draft().approve(decision(), &target, |_| true).is_err());
    for index in 0..10 {
        let mut e = evidence();
        match index {
            0 => e.messages[0].revision += 1,
            1 => e.attachment_hashes[0][0] += 1,
            2 => e.knowledge[0].valid_until = Some(12),
            3 => e.prompt.hash[0] += 1,
            4 => e.schema.version = t("2"),
            5 => e.auth_generation += 1,
            6 => e.revocation_fence += 1,
            7 => e.content_hash[0] += 1,
            8 => e.knowledge[0].pool = AuthorityPool::PendingLead,
            _ => e.matter_version += 1,
        }
        assert!(draft().approve(decision(), &freeze(e), |_| true).is_err());
    }
    for denied in 0..4 {
        assert!(
            draft()
                .approve(decision(), &freeze(evidence()), |src| denied
                    != match src {
                        Source::Matter(_) => 0,
                        Source::Message(_) => 1,
                        Source::Attachment(_) => 2,
                        Source::Knowledge(_) => 3,
                    })
                .is_err()
        );
    }
}
#[test]
fn current_formal_basis_is_scoped_and_time_bounded() {
    let mut k = knowledge();
    assert!(k.may_ground_current(5, "tenant", "CN", true));
    for date in [4, 20, 100] {
        assert!(!k.may_ground_current(date, "tenant", "CN", true))
    }
    assert!(!k.may_ground_current(6, "other", "CN", true));
    assert!(!k.may_ground_current(6, "tenant", "other", true));
    assert!(!k.may_ground_current(6, "tenant", "CN", false));
    k.formal_role = false;
    assert!(!k.may_ground_current(6, "tenant", "CN", true));
    k.formal_role = true;
    for p in [AuthorityPool::PendingLead, AuthorityPool::HistoricalOnly] {
        k.pool = p;
        assert!(!k.may_ground_current(6, "tenant", "CN", true))
    }
}
#[test]
fn redaction_and_uncertain_delivery_are_fail_closed() {
    let r = Redacted::new("secret");
    assert_eq!(format!("{r:?} {r}"), "[REDACTED] [REDACTED]");
    assert!(!Delivery::Unknown.may_requeue_after_review());
    assert!(!Delivery::Accepted.may_requeue_after_review());
    assert!(Delivery::DefinitelyNotSent.may_requeue_after_review());
}
