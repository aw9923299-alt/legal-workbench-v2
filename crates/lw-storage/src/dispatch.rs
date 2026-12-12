use super::{Error, Result, Store, Vault, access, knowledge, ledger, work::*};
use lw_kernel::*;
use serde_json::Value;
use sqlx::{Connection, Row, SqliteConnection as Db};

pub(super) async fn cards(c: &mut Db, id: Option<&str>) -> Result<Vec<Card>> {
    let rows=sqlx::query("SELECT p.*,e.matter_id,m.title,r.decision,c.state,c.id comm,c.delivery_mode FROM review_packages p JOIN evidence_manifests e ON e.digest=p.manifest_hash JOIN legal_matters m ON m.id=e.matter_id LEFT JOIN review_records r ON r.package_id=p.id LEFT JOIN communications c ON c.review_id=r.id WHERE m.owner='self' AND (?1 IS NULL OR p.id=?1) ORDER BY c.state='unknown' DESC,p.rowid DESC LIMIT 12").bind(id).fetch_all(c).await?;
    let mut v = vec![];
    for r in rows {
        let target = r
            .try_get::<Option<&str>, _>("target_json")?
            .and_then(|s| serde_json::from_str(s).ok());
        v.push(Card {
            id: r.try_get("id")?,
            matter: r.try_get("matter_id")?,
            title: r.try_get("title")?,
            internal: r.try_get::<&str, _>("purpose")? == "internal",
            artifact: r.try_get("artifact_id")?,
            decision: r
                .try_get::<Option<String>, _>("decision")?
                .unwrap_or_default(),
            state: r.try_get::<Option<String>, _>("state")?.unwrap_or_default(),
            comm: r.try_get("comm")?,
            mode: r.try_get("delivery_mode")?,
            target,
            derived: r.try_get("derived_from_package_id")?,
            version: r.try_get("version")?,
        })
    }
    Ok(v)
}
pub(super) async fn card(c: &mut Db, id: &str) -> Result<Card> {
    cards(c, Some(id)).await?.pop().ok_or(Error::Input)
}
fn text(s: &str) -> Result<NonEmptyText> {
    NonEmptyText::new(s).map_err(|_| Error::Input)
}
fn body(v: &Vault, b: &[u8]) -> Result<String> {
    let blob = v
        .get(b.try_into().map_err(|_| Error::Invalid)?)
        .map_err(|_| Error::Invalid)?;
    String::from_utf8(blob.expose().clone()).map_err(|_| Error::Invalid)
}
async fn blob(c: &mut Db, v: &Vault, s: &str, now: i64) -> Result<Hash> {
    let h = v.put(s.as_bytes()).map_err(|_| Error::Invalid)?;
    sqlx::query("INSERT OR IGNORE INTO blobs(sha256,byte_size,created_at) VALUES(?,?,?)")
        .bind(h.as_slice())
        .bind(s.len() as i64)
        .bind(now)
        .execute(c)
        .await?;
    Ok(h)
}
async fn origin(c: &mut Db, id: &str, now: i64) -> Result<(Evidence, Hash, NonEmptyText)> {
    let row=sqlx::query("SELECT e.matter_id,e.frozen_json,e.digest,o.context_json,l.opinion_json,l.run_id FROM review_packages p JOIN local_opinions l ON l.package_id=p.id JOIN evidence_manifests e ON e.digest=p.manifest_hash JOIN opinion_contexts o ON o.manifest_hash=e.digest WHERE p.id=? AND p.purpose='internal'").bind(id).fetch_one(&mut *c).await?;
    let raw: &str = row.try_get("frozen_json")?;
    require(sha256(raw.as_bytes()) == row.try_get::<&[u8], _>("digest")?)?;
    let (_, ev, _): (String, Evidence, ()) = serde_json::from_str(raw)?;
    let ctx: &str = row.try_get("context_json")?;
    require(sha256(ctx.as_bytes()) == ev.content_hash)?;
    let data: Value = serde_json::from_str(ctx)?;
    for src in data["sources"].as_array().ok_or(Error::Invalid)? {
        let v = knowledge::load(c, src["version"].as_str().ok_or(Error::Invalid)?, now).await?;
        if !v.current || v.meta.restricted || src["metadata_revision"] != v.meta.expected_revision {
            return Err(Error::Ungrounded);
        }
    }
    let frozen: Option<(String, u32)> =
        sqlx::query_as("SELECT selection_json,matter_version FROM run_coverage WHERE run_id=?")
            .bind(row.try_get::<&str, _>("run_id")?)
            .fetch_optional(&mut *c)
            .await?;
    if let Some((selection, version)) = frozen {
        let selection: Selection = serde_json::from_str(&selection)?;
        let current: u32 =
            sqlx::query_scalar("SELECT version FROM legal_matters WHERE id=? AND state='open'")
                .bind(row.try_get::<&str, _>("matter_id")?)
                .fetch_one(&mut *c)
                .await?;
        require(version == current)?;
        let snapshot = access::collect(c, &selection).await?;
        require(
            !snapshot.overflow
                && snapshot.context.as_slice()
                    == data["authorized_materials"]
                        .as_array()
                        .map(Vec::as_slice)
                        .unwrap_or_default(),
        )?;
        for s in &selection.messages {
            unchanged(c, s).await?
        }
    } else if let Some(materials) = data["authorized_materials"].as_array() {
        let mut selection = Selection {
            supersedes_package_id: None,
            ranges: None,
            case_files: None,
            replace_ticket: None,
            matter_id: row.try_get("matter_id")?,
            question: serde_json::from_value(data["request"].clone())?,
            messages: vec![],
            references: vec![],
        };
        for m in materials {
            if let Some(s) = m.get("message") {
                selection.messages.push(serde_json::from_value(s.clone())?)
            }
            if let Some(r) = m["reference_only"].as_str() {
                selection.references.push(r.to_owned())
            }
        }
        let current = access::collect(c, &selection).await?;
        require(&current.context == materials)?;
        for source in &selection.messages {
            unchanged(c, source).await?;
        }
    }
    let opinion = text(row.try_get("opinion_json")?)?;
    // Bind the complete structured claims (including missing materials), not just the prompt.
    let citations:Vec<(String,String,String)>=sqlx::query_as("SELECT x.chunk_id,x.version_id,hex(x.text_sha256) FROM opinion_citations x JOIN local_opinions l ON l.artifact_id=x.artifact_id WHERE l.package_id=? ORDER BY x.chunk_id").bind(id).fetch_all(&mut *c).await?;
    let edited: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT final_hash FROM review_records WHERE package_id=? AND decision='edited'",
    )
    .bind(id)
    .fetch_optional(&mut *c)
    .await?;
    let pin = if let Some(h) = edited {
        sha256(&serde_json::to_vec(&(raw, &opinion, citations, h))?)
    } else {
        sha256(&serde_json::to_vec(&(raw, &opinion, citations))?)
    };
    Ok((ev, pin, opinion))
}
async fn build(
    c: &mut Db,
    d: &Draft,
    version: u32,
    at: i64,
    now: i64,
) -> Result<(Recipient, ExternalDraft, Vec<u8>)> {
    let (title, v): (String, u32) = sqlx::query_as(
        "SELECT title,version FROM legal_matters WHERE id=? AND owner='self' AND state='open'",
    )
    .bind(&d.matter)
    .fetch_optional(&mut *c)
    .await?
    .ok_or(Error::Conflict)?;
    let (recipient, src) = if let Some(local) = &d.local {
        require(
            matches!(
                local.channel.as_str(),
                "wechat" | "email" | "offline_handoff"
            ) && !local.name.trim().is_empty()
                && local.name.len() <= 256
                && local.description.len() <= 1024
                && d.target.scope == "local"
                && d.target.message == local.channel
                && d.target.revision == 1,
        )?;
        let target = Recipient {
            name: local.name.clone(),
            kind: local.channel.clone(),
            target_type: "manual".into(),
            tail: local.channel.clone(),
            source: d.target.clone(),
            conversation: local.description.clone(),
        };
        (
            target,
            access::Source {
                identity: vec![0; 16],
                body: String::new(),
                generation: 1,
                fence: 0,
                scope_fence: 0,
                materials: vec![],
            },
        )
    } else {
        let l = letter(c, &d.target, Some(&d.matter), now).await?;
        require(!l.target.name.trim().is_empty() && !l.target.conversation.trim().is_empty())?;
        unchanged(c, &d.target).await?;
        (
            l.target,
            access::resolve(c, &d.target, Some(&d.matter)).await?,
        )
    };
    if let Some(copy) = &d.copy {
        require(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM redline_exports WHERE matter_id=? AND id=? AND doc_hash=saved_hash AND lower(hex(doc_hash))=? AND applied>0)").bind(&d.matter).bind(&copy.export_id).bind(&copy.hash).fetch_one(&mut *c).await?)?;
    }
    let (mut pins, parent_hash, source_body) = if let Some(parent) = &d.parent {
        let p = card(c, parent).await?;
        require(
            p.internal
                && p.matter == d.matter
                && !matches!(p.decision.as_str(), "rejected" | "needs_information"),
        )?;
        let (ev, hash, opinion) = origin(c, parent, now).await?;
        (Some(ev), Some(hash), Some(opinion))
    } else {
        (None, None, None)
    };
    let content_hash = sha256(&serde_json::to_vec(&(
        d,
        &recipient,
        src.scope_fence,
        parent_hash,
    ))?);
    let pin = VersionPin {
        version: text("external.v1")?,
        hash: sha256(b"external.v1"),
    };
    let mut ev = Evidence {
        matter: text(&title)?,
        matter_version: v.into(),
        artifact_version: version.into(),
        identity_id: text(&hex::encode(&src.identity))?,
        auth_generation: src.generation as u64,
        revocation_fence: src.fence as u64,
        messages: vec![],
        attachment_hashes: vec![],
        knowledge: vec![],
        effective_at: at,
        prompt: pin.clone(),
        schema: pin,
        content_hash,
    };
    if let Some(parent) = pins.take() {
        ev.attachment_hashes = parent.attachment_hashes;
        ev.knowledge = parent.knowledge;
        ev.messages = parent.messages;
        ev.prompt = parent.prompt;
        ev.schema = parent.schema;
    }
    if let Some(copy) = &d.copy {
        ev.attachment_hashes.push(
            hex::decode(&copy.hash)
                .map_err(|_| Error::Invalid)?
                .try_into()
                .map_err(|_| Error::Invalid)?,
        );
    }
    let target = if d.local.is_some() {
        DispatchTarget::Manual(text(&serde_json::to_string(&recipient)?)?)
    } else {
        ev.messages.push(MessageRevision {
            id: text(&d.target.message)?,
            revision: d.target.revision.into(),
            hash: sha256(src.body.as_bytes()),
        });
        DispatchTarget::ReplyToMessage(text(&d.target.message)?)
    };
    let raw = text(&d.body)?;
    let draft = if let Some(source_body) = source_body {
        let opinion = InternalOpinion {
            body: source_body,
            manifest: EvidenceManifest::freeze(ev, ()).map_err(|_| Error::Input)?,
        };
        ExternalDraft::derive_from_internal_opinion(&opinion, target, raw)
            .map_err(|_| Error::Invalid)?
    } else {
        ExternalDraft::new(
            EvidenceManifest::freeze(ev, target).map_err(|_| Error::Invalid)?,
            raw,
        )
    };
    Ok((recipient, draft, src.identity))
}
async fn linked(c: &mut Db, id: &str) -> Result<Option<DeliveryCopy>> {
    Ok(sqlx::query("SELECT redline_export_id,lower(hex(copy_hash)) h FROM delivery_links WHERE review_package_id=? AND redline_export_id IS NOT NULL").bind(id).fetch_optional(c).await?.map(|r|DeliveryCopy{export_id:r.get::<i64,_>(0).to_string(),hash:r.get("h")}))
}
async fn current(
    c: &mut Db,
    p: &Card,
    original: &str,
    now: i64,
    check_spot: bool,
) -> Result<ExternalDraft> {
    let target = p.target.as_ref().ok_or(Error::Input)?;
    require(!p.internal)?;
    if check_spot && target.target_type == "reply" {
        checked(c, &target.source, now).await?
    }
    let r=sqlx::query("SELECT p.*,e.created_at,e.frozen_json FROM review_packages p JOIN evidence_manifests e ON e.digest=p.manifest_hash WHERE p.id=?").bind(&p.id).fetch_one(&mut *c).await?;
    let d = Draft {
        local: (target.target_type == "manual").then(|| ManualTarget {
            channel: target.kind.clone(),
            name: target.name.clone(),
            description: target.conversation.clone(),
        }),
        copy: linked(c, &p.id).await?,
        target: target.source.clone(),
        matter: p.matter.clone(),
        parent: p.derived.clone(),
        previous: r.try_get("supersedes_package_id")?,
        body: original.to_owned(),
    };
    let (actual, draft, _) = build(c, &d, p.version, r.try_get("created_at")?, now).await?;
    let digest = draft.manifest().digest();
    require(
        &actual == target
            && digest == r.try_get::<&[u8], _>("manifest_hash")?
            && sha256(r.try_get::<&str, _>("frozen_json")?.as_bytes()) == digest
            && sha256(&serde_json::to_vec(target)?) == r.try_get::<&[u8], _>("target_hash")?,
    )?;
    Ok(draft)
}
fn approve(
    draft: ExternalDraft,
    decision: &str,
    final_body: &str,
    reason: &str,
) -> Result<ApprovedExternalDispatch> {
    let verdict = match decision {
        "as_is" => ReviewDecision::ApproveAsIs {
            expected_sha256: draft.preview_digest(),
        },
        "edited" => ReviewDecision::ApproveEdited {
            final_body: text(final_body)?,
            diff_summary: text(reason)?,
        },
        _ => return Err(Error::Input),
    };
    let m = draft.manifest();
    let live = EvidenceManifest::freeze(m.evidence().clone(), m.target().clone())
        .map_err(|_| Error::Invalid)?;
    draft
        .approve(verdict, &live, |_| true)
        .map_err(|_| Error::Conflict)
}
pub struct Dispatch {
    pub id: String,
    pub approved: ApprovedExternalDispatch,
}
impl Store {
    pub async fn draft(&self, v: &Vault, d: &Draft, now: i64) -> Result<String> {
        let mut w = self.writer.lock().await;
        let mut t = w.begin().await?;
        let id = uid(&mut t).await?;
        let mut version = 1;
        if let Some(prev) = &d.previous {
            let old = card(&mut t, prev).await?;
            require(
                !old.internal
                    && old.matter == d.matter
                    && old.derived == d.parent
                    && (matches!(old.decision.as_str(), "needs_information" | "rejected")
                        || old.state == "not_sent"),
            )?;
            version = old.version + 1;
        }
        let (target, draft, account) = build(&mut t, d, version, now, now).await?;
        if d.local.is_some() {
            sqlx::query("INSERT OR IGNORE INTO identities(identity_id,tenant_key,open_id,auth_generation,revocation_fence,state,identity_kind) VALUES(zeroblob(16),'local','self',1,0,'revoked','local_placeholder')").execute(&mut *t).await?;
        }
        let json = serde_json::to_string(&target)?;
        let h = blob(&mut t, v, &d.body, now).await?;
        let hash = draft.manifest().digest();
        let raw = String::from_utf8(draft.manifest().canonical().map_err(|_| Error::Invalid)?)
            .map_err(|_| Error::Invalid)?;
        sqlx::query("INSERT INTO evidence_manifests VALUES(?,?,?,?,?)")
            .bind(hash.as_slice())
            .bind(account)
            .bind(&d.matter)
            .bind(raw)
            .bind(now)
            .execute(&mut *t)
            .await?;
        sqlx::query(
            "INSERT INTO draft_artifacts(id,origin,revision,body_hash) VALUES(?,'human',?,?)",
        )
        .bind(&id)
        .bind(version)
        .bind(h.as_slice())
        .execute(&mut *t)
        .await?;
        sqlx::query("INSERT INTO review_packages(id,artifact_id,manifest_hash,version,purpose,target_hash,target_json,derived_from_package_id,supersedes_package_id) VALUES(?1,?1,?2,?3,'external',lw_sha256(?4),?4,?5,?6)").bind(&id).bind(hash.as_slice()).bind(version).bind(json).bind(&d.parent).bind(&d.previous).execute(&mut *t).await?;
        let local = d.local.as_ref();
        sqlx::query("INSERT INTO delivery_links VALUES(?,?,?,?,?,?,?)")
            .bind(&id)
            .bind(&d.matter)
            .bind(d.copy.as_ref().map(|r| &r.export_id))
            .bind(
                d.copy
                    .as_ref()
                    .map(|r| hex::decode(&r.hash))
                    .transpose()
                    .map_err(|_| Error::Invalid)?,
            )
            .bind(local.map(|l| &l.channel))
            .bind(local.map(|l| &l.name))
            .bind(local.map(|l| &l.description))
            .execute(&mut *t)
            .await?;
        ledger::append(&mut t, now, "draft.external", hash).await?;
        t.commit().await?;
        Ok(id)
    }
    pub async fn packet(&self, v: &Vault, id: &str, now: i64) -> Result<Packet> {
        let mut t = self.readers.begin().await?;
        let p = card(&mut t, id).await?;
        let r=sqlx::query("SELECT EXISTS(SELECT 1 FROM review_packages x WHERE x.supersedes_package_id=p.id) successor,c.auth_method,c.dispatched_at,c.archived_at IS NOT NULL archived,d.body_hash,r.final_hash,r.actor,r.decided_at,coalesce(r.diff_summary,r.reason,'') reason,coalesce(c.reconciliation_note,c.receipt,'') note FROM review_packages p JOIN draft_artifacts d ON d.id=p.artifact_id LEFT JOIN review_records r ON r.package_id=p.id LEFT JOIN communications c ON c.review_id=r.id WHERE p.id=?").bind(id).fetch_one(&mut *t).await?;
        let hash: &[u8] = r.try_get("body_hash")?;
        let original = body(v, hash)?;
        let final_text = body(
            v,
            r.try_get::<Option<&[u8]>, _>("final_hash")?.unwrap_or(hash),
        )?;
        let valid = if p.internal {
            origin(&mut t, id, now).await.is_ok()
        } else {
            current(&mut t, &p, &original, now, false).await.is_ok()
        };
        let copy = linked(&mut t, id).await?;
        let old = if let Some(target) = &p.target
            && target.target_type == "reply"
        {
            letter(&mut t, &target.source, None, now)
                .await
                .is_ok_and(|l| l.old)
        } else {
            false
        };
        let source = if p.internal {
            Some(p.artifact.clone())
        } else if let Some(parent) = &p.derived {
            Some(card(&mut t, parent).await?.artifact)
        } else {
            None
        };
        t.commit().await?;
        let source = if let Some(a) = source {
            Some(self.get_opinion_detail(&a, now).await?)
        } else {
            None
        };
        Ok(Packet {
            successor: r.try_get("successor")?,
            copy,
            archive: r.try_get("archived")?,
            auth_method: r.try_get("auth_method")?,
            dispatched_at: r
                .try_get::<Option<i64>, _>("dispatched_at")?
                .map(|n| n.to_string()),
            card: p,
            original,
            body: final_text,
            digest: hex::encode(hash),
            reason: r.try_get("reason")?,
            actor: r.try_get::<Option<String>, _>("actor")?.unwrap_or_default(),
            at: r
                .try_get::<Option<i64>, _>("decided_at")?
                .map(|x| x.to_string())
                .unwrap_or_default(),
            source,
            valid,
            old,
            note: r.try_get("note")?,
        })
    }
    pub async fn review(&self, v: &Vault, d: &Verdict, now: i64) -> Result<()> {
        let mut w = self.writer.lock().await;
        let mut t = w.begin().await?;
        let p = card(&mut t, &d.id).await?;
        require(p.decision.is_empty())?;
        let h: Vec<u8> = sqlx::query_scalar("SELECT body_hash FROM draft_artifacts WHERE id=?")
            .bind(&p.artifact)
            .fetch_one(&mut *t)
            .await?;
        require(hex::encode(&h) == d.expected)?;
        let original = body(v, &h)?;
        let id = uid(&mut t).await?;
        let (final_hash, approval, summary, reason) = match d.decision.as_str() {
            "as_is" | "edited" => {
                let edited = d.decision == "edited";
                let final_text = if edited {
                    text(&d.reason)?;
                    text(&d.body)?;
                    require(d.body != original)?;
                    &d.body
                } else {
                    require(d.body.is_empty() || d.body == original)?;
                    &original
                };
                let hash = blob(&mut t, v, final_text, now).await?;
                let approval = if p.internal {
                    origin(&mut t, &d.id, now).await?;
                    sha256(&serde_json::to_vec(&(&d.id, hash))?)
                } else {
                    approve(
                        current(&mut t, &p, &original, now, true).await?,
                        &d.decision,
                        final_text,
                        &d.reason,
                    )?
                    .digest()
                };
                (
                    Some(hash.to_vec()),
                    Some(approval.to_vec()),
                    edited.then_some(&d.reason),
                    None,
                )
            }
            "needs_information" | "rejected" => {
                text(&d.reason)?;
                if d.decision == "needs_information" {
                    sqlx::query("INSERT INTO work_items(id,matter_id,state,owner,version,label,followup) VALUES(?,?,'open','self',1,?,1)").bind(&id).bind(&p.matter).bind(format!("补材料 · {}",d.reason)).execute(&mut *t).await?;
                }
                (None, None, None, Some(&d.reason))
            }
            _ => return Err(Error::Input),
        };
        sqlx::query("INSERT INTO review_records(id,package_id,purpose,actor,decided_at,decision,final_hash,diff_summary,approval_hash,reason) VALUES(?,?,?,'self',?,?,?,?,?,?)").bind(id).bind(&d.id).bind(if p.internal{"internal"}else{"external"}).bind(now).bind(&d.decision).bind(final_hash).bind(summary).bind(approval).bind(reason).execute(&mut *t).await?;
        ledger::append(
            &mut t,
            now,
            &format!("review.{}", d.decision),
            sha256(&serde_json::to_vec(d)?),
        )
        .await?;
        t.commit().await?;
        Ok(())
    }
    pub async fn audit_cancel(&self, id: &str, cancel: bool, now: i64) -> Result<()> {
        let mut w = self.writer.lock().await;
        let mut t = w.begin().await?;
        ledger::append(
            &mut t,
            now,
            if cancel {
                "auth.cancelled"
            } else {
                "auth.failed"
            },
            sha256(id.as_bytes()),
        )
        .await?;
        t.commit().await?;
        Ok(())
    }
    pub async fn enqueue_delivery(
        &self,
        v: &Vault,
        id: &str,
        api: bool,
        receipt: LocalAuthReceipt,
        now: i64,
    ) -> Result<Dispatch> {
        let mut w = self.writer.lock().await;
        let mut t = w.begin().await?;
        let p = card(&mut t, id).await?;
        require(!p.internal && p.comm.is_none())?;
        if api {
            require(
                p.target.as_ref().is_some_and(|r| r.target_type == "reply")
                    && linked(&mut t, id).await?.is_none(),
            )?;
        }
        if let Some(copy) = linked(&mut t, id).await? {
            let h: Hash = hex::decode(copy.hash)
                .map_err(|_| Error::Invalid)?
                .try_into()
                .map_err(|_| Error::Invalid)?;
            if sha256(v.get(h).map_err(|_| Error::Invalid)?.expose()) != h {
                return Err(Error::Invalid);
            }
        }
        let r=sqlx::query("SELECT d.body_hash,r.final_hash,r.diff_summary,r.approval_hash FROM draft_artifacts d JOIN review_records r ON r.package_id=? WHERE d.id=?").bind(id).bind(&p.artifact).fetch_optional(&mut *t).await?.ok_or(Error::Conflict)?;
        let original = body(v, r.try_get("body_hash")?)?;
        let final_text = body(v, r.try_get("final_hash")?)?;
        let dispatch = approve(
            current(&mut t, &p, &original, now, true).await?,
            &p.decision,
            &final_text,
            r.try_get::<Option<&str>, _>("diff_summary")?.unwrap_or(""),
        )?;
        require(
            dispatch.digest() == r.try_get::<&[u8], _>("approval_hash")?
                && dispatch.body().as_str() == final_text,
        )?;
        let method = receipt
            .check(Self::challenge(id, api), now)
            .map_err(|_| Error::Denied)?;
        let comm = uid(&mut t).await?;
        sqlx::query("INSERT INTO communications(id,review_id,package_id,purpose,approval_hash,final_hash,target_hash,state,delivery_mode,auth_method,dispatched_at) SELECT ?,r.id,p.id,p.purpose,r.approval_hash,r.final_hash,p.target_hash,?,?,?,? FROM review_packages p JOIN review_records r ON r.package_id=p.id WHERE p.id=?").bind(&comm).bind(if api{"sending"}else{"queued"}).bind(if api{"feishu_api"}else{"manual_handoff"}).bind(method).bind(now).bind(id).execute(&mut *t).await?;
        sqlx::query("INSERT INTO handoff_events(comm_id,kind,at_ms) VALUES(?,?,?)")
            .bind(&comm)
            .bind(if api { "sending" } else { "queued" })
            .bind(now)
            .execute(&mut *t)
            .await?;
        ledger::append(&mut t, now, "delivery.authorized", dispatch.digest()).await?;
        t.commit().await?;
        Ok(Dispatch {
            id: comm,
            approved: dispatch,
        })
    }
    pub fn challenge(id: &str, api: bool) -> Hash {
        sha256(format!("delivery.{api}.{id}").as_bytes())
    }
    pub async fn comm(&self, id: &str) -> Result<(String, i64)> {
        sqlx::query_as("SELECT package_id,dispatched_at FROM communications WHERE id=?")
            .bind(id)
            .fetch_optional(&self.readers)
            .await?
            .ok_or(Error::Input)
    }
    pub async fn recover_sending(&self, now: i64) -> Result<()> {
        let mut w = self.writer.lock().await;
        let mut t = w.begin().await?;
        for id in sqlx::query_scalar::<_, String>(
            "UPDATE communications SET state='unknown' WHERE state='sending' RETURNING id",
        )
        .fetch_all(&mut *t)
        .await?
        {
            ledger::append(&mut t, now, "delivery.unknown", sha256(id.as_bytes())).await?
        }
        t.commit().await?;
        Ok(())
    }
    pub async fn record_api_outcome(
        &self,
        id: &str,
        receipt: Option<&str>,
        now: i64,
    ) -> Result<()> {
        if self.api_result(id, receipt, now).await.is_err() {
            self.api_result(id, None, now).await?;
        }
        Ok(())
    }
    async fn api_result(&self, id: &str, receipt: Option<&str>, now: i64) -> Result<()> {
        let mut w = self.writer.lock().await;
        let mut t = w.begin().await?;
        let state = if receipt.is_some_and(|s| !s.trim().is_empty()) {
            "accepted"
        } else {
            "unknown"
        };
        require(sqlx::query("UPDATE communications SET state=?,receipt=?,reconciled_at=? WHERE id=? AND state='sending' AND delivery_mode='feishu_api'").bind(state).bind(receipt).bind(now).bind(id).execute(&mut *t).await?.rows_affected()==1)?;
        sqlx::query("INSERT INTO handoff_events(comm_id,kind,note,at_ms) SELECT id,state,receipt,? FROM communications WHERE id=?").bind(now).bind(id).execute(&mut *t).await?;
        ledger::append(
            &mut t,
            now,
            &format!("delivery.{state}"),
            sha256(&serde_json::to_vec(&(id, receipt))?),
        )
        .await?;
        t.commit().await?;
        Ok(())
    }
    pub async fn cancel_handoff(
        &self,
        id: &str,
        reason: &str,
        uncertain: bool,
        now: i64,
    ) -> Result<()> {
        text(reason)?;
        if reason.len() > 2048 {
            return Err(Error::Input);
        }
        let mut w = self.writer.lock().await;
        let mut t = w.begin().await?;
        let state = if uncertain { "unknown" } else { "not_sent" };
        require(sqlx::query("UPDATE communications SET state=?,reconciliation_note=?,reconciled_at=? WHERE id=? AND state='queued' AND delivery_mode='manual_handoff'").bind(state).bind(reason).bind(now).bind(id).execute(&mut *t).await?.rows_affected()==1)?;
        sqlx::query("INSERT INTO handoff_events(comm_id,kind,note,at_ms) VALUES(?,?,?,?)")
            .bind(id)
            .bind(state)
            .bind(reason)
            .bind(now)
            .execute(&mut *t)
            .await?;
        ledger::append(
            &mut t,
            now,
            "delivery.exception",
            sha256(&serde_json::to_vec(&(id, state, reason))?),
        )
        .await?;
        t.commit().await?;
        Ok(())
    }
    pub async fn confirm_manual_handoff(
        &self,
        id: &str,
        at: i64,
        note: &str,
        now: i64,
    ) -> Result<()> {
        require(at > 0 && at <= now)?;
        self.settle(id, true, Some(at), note, now).await
    }
    pub async fn reconcile_unknown_communication(
        &self,
        id: &str,
        accepted: bool,
        note: &str,
        now: i64,
    ) -> Result<()> {
        self.settle(id, accepted, None, note, now).await
    }
    async fn settle(
        &self,
        id: &str,
        accepted: bool,
        at: Option<i64>,
        note: &str,
        now: i64,
    ) -> Result<()> {
        text(note)?;
        let mut w = self.writer.lock().await;
        let mut t = w.begin().await?;
        let state = if accepted { "accepted" } else { "not_sent" };
        require(sqlx::query("UPDATE communications SET state=?1,receipt=?2,reconciliation_note=?2,dispatched_at=coalesce(?3,dispatched_at),reconciled_at=?4 WHERE id=?5 AND ((?3 IS NULL AND state='unknown') OR (?3 IS NOT NULL AND state='queued' AND delivery_mode='manual_handoff' AND dispatched_at<=?3 AND NOT EXISTS(SELECT 1 FROM handoff_events WHERE comm_id=?5 AND kind='source_changed')))").bind(state).bind(note).bind(at).bind(now).bind(id).execute(&mut *t).await?.rows_affected()==1)?;
        sqlx::query("INSERT INTO handoff_events(comm_id,kind,note,at_ms) SELECT id,state,receipt,? FROM communications WHERE id=?").bind(now).bind(id).execute(&mut *t).await?;
        ledger::append(
            &mut t,
            now,
            &format!("delivery.{state}"),
            sha256(&serde_json::to_vec(&(id, note, at))?),
        )
        .await?;
        t.commit().await?;
        Ok(())
    }
    pub async fn publish_deliveries(&self, v: &Vault) -> Result<()> {
        let rows=sqlx::query("SELECT c.*,r.actor,r.decided_at,p.target_json,coalesce((SELECT lower(hex(copy_hash)) FROM delivery_links WHERE review_package_id=p.id),'') copy_hash,coalesce((SELECT group_concat(x.version_id||' / '||x.chunk_id||' / '||hex(x.text_sha256),char(10) ORDER BY x.chunk_id) FROM opinion_citations x JOIN review_packages b ON b.artifact_id=x.artifact_id WHERE b.id=p.derived_from_package_id),'无') refs FROM communications c JOIN review_records r ON r.id=c.review_id JOIN review_packages p ON p.id=c.package_id WHERE c.state='accepted' AND c.archived_at IS NULL AND c.reconciled_at IS NOT NULL").fetch_all(&self.readers).await?;
        for r in rows {
            let md = delivery_markdown(v, &r)?;
            let s = |k: &str| r.get::<String, _>(k);
            let h = v.put(md.as_bytes()).map_err(|_| Error::Invalid)?;
            v.archive_markdown(h)?;
            sqlx::query("UPDATE communications SET archived_at=reconciled_at WHERE id=? AND archived_at IS NULL").bind(s("id")).execute(&mut *self.writer.lock().await).await?;
        }
        Ok(())
    }
}

fn delivery_markdown(v: &Vault, r: &sqlx::sqlite::SqliteRow) -> Result<String> {
    let s = |k: &str| r.get::<String, _>(k);
    let md = format!(
        "# 对外回复 · {}\n\n收件目标 {}\n\n批准人 {} · 批准时间 {}\n\n{}\n\n## 引用依据\n{}\n\n交付 {} · {}\n\n回执 {}\n",
        s("id"),
        s("target_json"),
        s("actor"),
        r.get::<i64, _>("decided_at"),
        body(v, r.try_get("final_hash")?)?,
        s("refs"),
        s("delivery_mode"),
        r.try_get::<Option<i64>, _>("dispatched_at")?
            .map(|at| at.to_string())
            .unwrap_or_else(|| "旧记录未提供发送时间".to_owned()),
        s("receipt")
    );

    let copy = s("copy_hash");
    if copy.is_empty() {
        Ok(md)
    } else {
        Ok(format!("{md}\n交付副本 SHA-256 · {copy}\n"))
    }
}
pub(super) async fn verify_delivery_archives(c: &mut Db, v: &Vault) -> Result<()> {
    let attachment = if sqlx::query_scalar::<_, u32>("PRAGMA user_version")
        .fetch_one(&mut *c)
        .await?
        >= 9
    {
        "coalesce((SELECT lower(hex(copy_hash)) FROM delivery_links WHERE review_package_id=p.id),'')"
    } else {
        "''"
    };
    let query = format!(
        "SELECT c.*,r.actor,r.decided_at,p.target_json,{attachment} copy_hash,coalesce((SELECT group_concat(x.version_id||' / '||x.chunk_id||' / '||hex(x.text_sha256),char(10) ORDER BY x.chunk_id) FROM opinion_citations x JOIN review_packages b ON b.artifact_id=x.artifact_id WHERE b.id=p.derived_from_package_id),'无') refs FROM communications c JOIN review_records r ON r.id=c.review_id JOIN review_packages p ON p.id=c.package_id WHERE c.state='accepted' AND c.archived_at IS NOT NULL AND c.reconciled_at IS NOT NULL"
    );
    let rows = sqlx::query(&query).fetch_all(c).await?;

    for r in rows {
        let h = sha256(delivery_markdown(v, &r)?.as_bytes());
        super::vault::verify(&v.archive_path(h), h)?;
    }
    Ok(())
}
