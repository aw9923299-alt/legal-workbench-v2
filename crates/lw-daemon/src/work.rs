use super::*;
use lw_kernel::{AuthError, Report, SourceRef, Work, sha256};
impl Engine {
    async fn check_one(&self, s: &SourceRef, explicit: bool) -> Result<Report, Fault> {
        let now = self.clock.unix_ms();
        let (l, account) = self.db.source(s, now).await.map_err(map_storage)?;
        if !l.old {
            return Ok(Report::Done);
        }
        let remote = if self.services.feishu.is_some() {
            let (_, api) = self.client(&account).await?;
            let message = s.message.clone();
            Some(
                tokio::task::spawn_blocking(move || api.spot(&message))
                    .await
                    .map_err(|_| Fault::Runtime)?
                    .map_err(|_| Fault::SpotRequired)?,
            )
        } else if explicit {
            None
        } else {
            self.db.checked(s, now).await.map_err(map_storage)?;
            return Ok(Report::Done);
        };
        self.db
            .spot(s, remote.as_ref(), self.clock.unix_ms())
            .await
            .map_err(map_storage)
    }
    pub(super) async fn check_sources(&self, sources: &[SourceRef]) -> Result<(), Fault> {
        for s in sources {
            if !matches!(self.check_one(s, false).await?, Report::Done) {
                return Err(Fault::Conflict);
            }
            self.db
                .checked(s, self.clock.unix_ms())
                .await
                .map_err(map_storage)?;
        }
        Ok(())
    }
    pub(super) async fn work(&self, arg: Work) -> Result<Report, Fault> {
        let db = &self.db;
        let v = &self.vault;
        let now = self.clock.unix_ms();
        let enabled = self
            .services
            .feishu
            .as_ref()
            .is_some_and(|p| p.send_enabled);
        let native = Arc::new(lw_macos::Native);
        match arg {
            Work::GlobalSearch {
                query,
                domain,
                offset,
            } => db.global_search(&query, &domain, offset, now).await,
            Work::SearchOriginal {
                domain,
                id,
                ordinal,
            } => db.search_original(&domain, &id, ordinal).await,
            Work::ExportSummaryReport { start, end, redact } => {
                db.summary_report(v, &start, &end, redact, now).await
            }
            Work::PreviewIntake { channel, content } => {
                return self.preview_intake(&channel, content).await;
            }
            Work::ConfirmIntake { ticket, info } => return self.accept_intake(ticket, info).await,
            Work::OpinionJobs => db.analysis_jobs().await,
            Work::RetryParams(id) => db.retry_params(&id).await,
            Work::CancelJob(id) => {
                db.cancel_analysis(&id, now).await.map_err(map_storage)?;
                if let Some(sender) = self.services.cancels.lock().await.get(&id) {
                    let _ = sender.send(true);
                }
                Ok(Report::Done)
            }
            Work::RedlineDraft { key, save, clear } => {
                db.redline_draft(&key, save, clear, now).await
            }
            Work::RedlineParagraphs { key, after } => {
                db.redline_paragraphs(v, &key, after, now).await
            }
            Work::ImportClauseEdits {
                key,
                artifact_id,
                selected,
            } => db.import_edits(v, &key, &artifact_id, &selected, now).await,
            Work::DiffCaseFileVersions(q) => db.diff_versions(v, q, now).await,
            Work::AuthorizeCaseFile {
                matter_id,
                file_id,
                version,
                allow,
            } => db
                .authorize_case_file(&matter_id, &file_id, version, allow, now)
                .await
                .map(|_| Report::Done),
            Work::InspectManifestSource { ticket, key, after } => {
                let tickets = self.services.tickets.lock().await;
                let (until, p) = tickets.get(&ticket).ok_or(Fault::TicketExpired)?;
                if *until <= now {
                    return Err(Fault::TicketExpired);
                }
                db.validate_prepared(p, now).await.map_err(map_storage)?;
                p.inspect(db, &key, after).await
            }
            Work::CreateLocalCase(p) => db.save_case(None, &p, now).await,
            Work::EditCase {
                matter_id,
                version,
                info,
            } => db.save_case(Some((&matter_id, version)), &info, now).await,
            Work::AttachCaseFile {
                matter_id,
                series_id,
                path,
            } => {
                let _permit = self
                    .services
                    .visual
                    .acquire()
                    .await
                    .map_err(|_| Fault::Runtime)?;
                db.attach_file(v, &matter_id, series_id.as_deref(), path, native, now)
                    .await
            }
            Work::CaseSegments {
                matter_id,
                file_id,
                after,
            } => db.case_segments(&matter_id, &file_id, after).await,
            Work::AddDeadline {
                matter_id,
                title,
                due,
            } => db
                .case_deadline(
                    &title,
                    matter_id.as_deref(),
                    due.parse().map_err(|_| Fault::Input)?,
                    now,
                )
                .await
                .map(Report::Id),
            Work::RegisterDeadline {
                matter_id,
                title,
                due,
            } => db
                .register_deadline(
                    &matter_id,
                    &title,
                    due.parse().map_err(|_| Fault::Input)?,
                    now,
                )
                .await
                .map(Report::Id),
            Work::ListDeadlines { matter_id, after } => db.timeline(&matter_id, after).await,
            Work::ReviseDeadline { .. }
            | Work::ResolveDeadline { .. }
            | Work::SnoozeDeadline { .. }
            | Work::CaseDisposition { .. } => db.lifecycle(&arg, now).await,
            Work::ListCaseExports(id) => db.case_exports(&id).await,
            Work::SaveDeliveryCopy { export_id, path } => db
                .save_delivery_copy(v, &export_id, &path, now)
                .await
                .map(Report::Id),
            Work::CancelUnsentHandoff {
                comm_id,
                reason,
                uncertain,
            } => db
                .cancel_handoff(&comm_id, &reason, uncertain, now)
                .await
                .map(|_| Report::Done),
            Work::ListCases { filter, cursor } => db.list_cases(&filter, &cursor).await,
            Work::ListCaseLetters { matter_id, cursor } => {
                db.case_letters(&matter_id, &cursor, now).await
            }
            Work::ListReviews {
                matter_id,
                bucket,
                cursor,
            } => db.list_reviews(&matter_id, &bucket, &cursor).await,
            Work::PreviewImportDir(sub) => db.preview_dir(v, &sub),
            Work::ExportRegister {
                filter,
                format,
                redact,
            } => db.export_register(v, &filter, &format, redact, now).await,
            Work::ListProposals { matter_id, cursor } => db.proposals(&matter_id, &cursor).await,
            Work::Desk => db.desk(enabled).await.map(Report::Desk),
            Work::Case(id) => db.dossier(&id, now).await.map(Box::new).map(Report::Case),
            Work::Inbox { filter, cursor } => db.inbox(&filter, &cursor, now).await,
            Work::Action { .. } | Work::Triage { .. } | Work::Proposal { .. } => {
                db.change(&arg, now).await
            }
            Work::Letter(s) => db
                .source(&s, now)
                .await
                .map(|(l, _)| Report::Letter(Box::new(l))),
            Work::Check(s) => return self.check_one(&s, true).await,
            Work::Bind {
                source,
                attachment,
                filename,
            } => {
                let _permit = self
                    .services
                    .visual
                    .acquire()
                    .await
                    .map_err(|_| Fault::Runtime)?;
                db.ingest(
                    v,
                    &filename,
                    now,
                    Some(native),
                    Some((&source, &attachment)),
                )
                .await
                .map(|_| Report::Done)
            }
            Work::Page(id) => {
                let _permit = self
                    .services
                    .visual
                    .acquire()
                    .await
                    .map_err(|_| Fault::Runtime)?;
                db.page_image(v, &id, native).await.map(Report::Page)
            }
            Work::Impacts(id) => db
                .find_impacted_opinions_by_knowledge_version(&id)
                .await
                .map(Report::Impacts),
            Work::Packet(id) => db
                .packet(v, &id, now)
                .await
                .map(|p| Report::Packet(Box::new(p))),
            Work::Draft(d) => db.draft(v, &d, now).await.map(Report::Id),
            Work::Review(d) => {
                if matches!(d.decision.as_str(), "as_is" | "edited")
                    && let Some(target) = db
                        .packet(v, &d.id, now)
                        .await
                        .map_err(map_storage)?
                        .card
                        .target
                    && target.target_type == "reply"
                {
                    let report = self.check_one(&target.source, false).await?;
                    if !matches!(report, Report::Done) {
                        return Ok(report);
                    }
                }
                db.review(v, &d, self.clock.unix_ms())
                    .await
                    .map(|_| Report::Done)
            }
            Work::Deliver { id, api } => {
                let p = db.packet(v, &id, now).await.map_err(map_storage)?;
                if p.card.internal
                    || !p.valid
                    || p.card.comm.is_some()
                    || !matches!(p.card.decision.as_str(), "as_is" | "edited")
                {
                    return Err(Fault::Conflict);
                }
                let target = p.card.target.ok_or(Fault::Input)?;
                let client = if api {
                    if !enabled || target.target_type != "reply" || p.copy.is_some() {
                        return Err(Fault::Input);
                    }
                    let (_, account) = db.source(&target.source, now).await.map_err(map_storage)?;
                    let (_, client) = self.client(&account).await?;
                    if !client.may_send() {
                        return Err(Fault::Denied);
                    }
                    Some(client)
                } else {
                    None
                };
                let auth = self.services.auth.clone();
                let clock = self.clock;
                let prompt = format!(
                    "确认{}法务对外回复（{} · {}）",
                    if api { "发送" } else { "交付" },
                    target.name,
                    target.tail
                );
                let challenge = Store::challenge(&id, api);
                let result = tokio::task::spawn_blocking(move || {
                    auth.authenticate(&prompt, challenge, clock)
                })
                .await
                .map_err(|_| Fault::Runtime)?;
                let receipt = match result {
                    Ok(r) => r,
                    Err(e) => {
                        let cancel = e == AuthError::AuthCancelled;
                        db.audit_cancel(&id, cancel, clock.unix_ms())
                            .await
                            .map_err(map_storage)?;
                        return Err(if cancel {
                            Fault::AuthCancelled
                        } else {
                            Fault::AuthFailed
                        });
                    }
                };
                if target.target_type == "reply" {
                    let report = self.check_one(&target.source, false).await?;
                    if !matches!(report, Report::Done) {
                        return Ok(report);
                    }
                }
                let delivery = db
                    .enqueue_delivery(v, &id, api, receipt, clock.unix_ms())
                    .await
                    .map_err(map_storage)?;
                let comm = delivery.id;
                if let Some(client) = client {
                    let result =
                        tokio::task::spawn_blocking(move || client.send(&delivery.approved))
                            .await
                            .ok()
                            .and_then(Result::ok);
                    db.record_api_outcome(&comm, result.as_deref(), clock.unix_ms())
                        .await
                        .map_err(map_storage)?;
                    let _ = db.publish_deliveries(v).await;
                }
                Ok(Report::Id(comm))
            }
            Work::Matches(comm) => {
                let (id, at) = db.comm(&comm).await.map_err(map_storage)?;
                let p = db.packet(v, &id, now).await.map_err(map_storage)?;
                if p.card.state != "unknown" {
                    return Err(Fault::Conflict);
                }
                let target = p.card.target.ok_or(Fault::Input)?;
                let (_, account) = db.source(&target.source, now).await.map_err(map_storage)?;
                let (_, client) = self.client(&account).await?;
                let hits = tokio::task::spawn_blocking(move || {
                    client.matches(&target.conversation, at, sha256(p.body.as_bytes()))
                })
                .await
                .map_err(|_| Fault::Runtime)?
                .map_err(|_| Fault::Runtime)?;
                Ok(Report::Matches(hits))
            }
            Work::ConfirmManualHandoff {
                comm_id,
                sent_at,
                note,
            } => {
                db.confirm_manual_handoff(
                    &comm_id,
                    sent_at.parse().map_err(|_| Fault::Input)?,
                    &note,
                    now,
                )
                .await
                .map_err(map_storage)?;
                let _ = db.publish_deliveries(v).await;
                Ok(Report::Done)
            }
            Work::ReconcileUnknownCommunication {
                comm_id,
                accepted,
                note,
            } => {
                db.reconcile_unknown_communication(&comm_id, accepted, &note, now)
                    .await
                    .map_err(map_storage)?;
                let _ = db.publish_deliveries(v).await;
                Ok(Report::Done)
            }
        }
        .map_err(map_storage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lw_kernel::*;
    struct Refuse(bool);
    impl BiometricAuth for Refuse {
        fn verify(&self, _: &str) -> Result<Method, AuthError> {
            Err(if self.0 {
                AuthError::AuthCancelled
            } else {
                AuthError::AuthFailed
            })
        }
    }
    #[tokio::test]
    async fn cancel_and_failure_are_audited_without_delivery() {
        let dir = tempfile::tempdir().unwrap();
        let rng = lw_macos::SystemRng;
        let mut d = Daemon::bind(
            &dir.path().join("state"),
            &lw_macos::SystemClock,
            lw_macos::InMemoryKeyProvider::new(&rng).unwrap(),
            rng,
        )
        .await
        .unwrap();
        let engine = &mut d.engine;
        engine
            .local(Request::DiscoverScopes(String::new()))
            .await
            .unwrap();
        let s = engine
            .db
            .scopes(&Page::default())
            .await
            .unwrap()
            .items
            .remove(0);
        engine
            .local(Request::SetScope(Approval {
                id: s.id.clone(),
                state: ScopeState::Allowed,
                days: 7,
                version: s.version,
            }))
            .await
            .unwrap();
        engine
            .local(Request::SyncScope(s.id.clone()))
            .await
            .unwrap();
        let source = SourceRef {
            scope: s.id,
            message: "m1".into(),
            revision: 1,
        };
        let Report::Id(matter) = engine
            .work(Work::Triage {
                matter_id: None,
                source: source.clone(),
                choice: "create".into(),
                title: "合成".into(),
                changes: Changes {
                    category: None,
                    risk_level: None,
                    requester: None,
                    counterparty: None,
                    new_deadlines: None,
                    new_actions: None,
                    progress: String::new(),
                    next: String::new(),
                },
            })
            .await
            .unwrap()
        else {
            panic!()
        };
        let Report::Id(id) = engine
            .work(Work::Draft(Draft {
                local: None,
                copy: None,
                matter,
                target: source,
                body: "待交付".into(),
                parent: None,
                previous: None,
            }))
            .await
            .unwrap()
        else {
            panic!()
        };
        engine
            .work(Work::Review(Verdict {
                id: id.clone(),
                decision: "as_is".into(),
                body: String::new(),
                expected: hex::encode(sha256("待交付".as_bytes())),
                reason: String::new(),
            }))
            .await
            .unwrap();
        assert_eq!(
            engine
                .work(Work::Deliver {
                    id: id.clone(),
                    api: true
                })
                .await,
            Err(Fault::Input)
        );
        for cancel in [true, false] {
            Arc::get_mut(engine).unwrap().services.auth = Arc::new(Refuse(cancel));
            let before = engine.db.verify_audit_ledger().await.unwrap().checked;
            assert_eq!(
                engine
                    .work(Work::Deliver {
                        id: id.clone(),
                        api: false
                    })
                    .await,
                Err(if cancel {
                    Fault::AuthCancelled
                } else {
                    Fault::AuthFailed
                })
            );
            let Report::Packet(p) = engine.work(Work::Packet(id.clone())).await.unwrap() else {
                panic!()
            };
            assert!(p.card.comm.is_none() && p.card.decision == "as_is");
            let ledger = engine.db.verify_audit_ledger().await.unwrap();
            assert_eq!(ledger.checked, before + 1);
            assert!(ledger.first_invalid.is_none());
        }
    }
}
