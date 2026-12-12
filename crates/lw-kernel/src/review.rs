use crate::{Hash, PortError, sha256};
use serde::Serialize;
use std::fmt;

#[derive(Clone, Eq, PartialEq, Serialize)]
pub struct NonEmptyText(String);
impl<'de> serde::Deserialize<'de> for NonEmptyText {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::new(String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}
impl NonEmptyText {
    pub fn new(text: impl Into<String>) -> Result<Self, PortError> {
        let text = text.into();
        if text.trim().is_empty() {
            return Err(PortError::Rejected);
        }
        Ok(Self(text))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl fmt::Debug for NonEmptyText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}
#[derive(Clone, Serialize, serde::Deserialize, PartialEq, Eq)]
pub enum DispatchTarget {
    ReplyToMessage(NonEmptyText),
    OpenId(NonEmptyText),
    Manual(NonEmptyText),
}
use crate::AuthorityPool;
#[derive(Clone, Serialize, serde::Deserialize)]
pub struct KnowledgeVersion {
    pub version: NonEmptyText,
    pub hash: Hash,
    pub pool: AuthorityPool,
    pub valid_from: Option<i64>,
    pub valid_until: Option<i64>,
    pub formal_role: bool,
    pub category: crate::Category,
    pub jurisdiction: NonEmptyText,
    pub subject: NonEmptyText,
}
impl KnowledgeVersion {
    /// Times are UTC milliseconds. Scope is resolved by the caller for this specific source.
    pub fn may_ground_current(
        &self,
        at: i64,
        subject: &str,
        jurisdiction: &str,
        authorized: bool,
    ) -> bool {
        authorized
            && self.formal_role
            && self.category.permits_formal()
            && self.pool == AuthorityPool::VerifiedCurrent
            && self.subject.as_str() == subject
            && self.jurisdiction.as_str() == jurisdiction
            && self.valid_from.is_some_and(|start| start <= at)
            && self.valid_until.is_none_or(|end| at < end)
    }
}
#[derive(Clone, Serialize, serde::Deserialize)]
pub struct VersionPin {
    pub version: NonEmptyText,
    pub hash: Hash,
}
#[derive(Clone, Serialize, serde::Deserialize)]
pub struct MessageRevision {
    pub id: NonEmptyText,
    pub revision: u64,
    pub hash: Hash,
}
#[derive(Clone, Serialize, serde::Deserialize)]
pub struct Evidence {
    pub matter: NonEmptyText,
    pub matter_version: u64,
    pub artifact_version: u64,
    pub identity_id: NonEmptyText,
    pub auth_generation: u64,
    pub revocation_fence: u64,
    pub messages: Vec<MessageRevision>,
    pub attachment_hashes: Vec<Hash>,
    pub knowledge: Vec<KnowledgeVersion>,
    pub effective_at: i64,
    pub prompt: VersionPin,
    pub schema: VersionPin,
    pub content_hash: Hash,
}

/// Immutable after freezing. The target type is () for internal work.
/// ```compile_fail
/// use lw_kernel::EvidenceManifest;
/// fn alter(m:&mut EvidenceManifest<()>) { m.evidence().messages.clear(); }
/// ```
pub struct EvidenceManifest<T> {
    evidence: Evidence,
    target: T,
    digest: Hash,
}
impl<T: Serialize> EvidenceManifest<T> {
    pub fn freeze(evidence: Evidence, target: T) -> Result<Self, PortError> {
        if evidence.messages.iter().any(|m| m.revision == 0)
            || evidence
                .knowledge
                .iter()
                .any(|v| matches!((v.valid_from,v.valid_until),(Some(a),Some(b)) if a>=b))
        {
            return Err(PortError::Rejected);
        }
        // v1 serialization is ordered structs and arrays, with no maps or floats.
        let bytes = serde_json::to_vec(&("lw.manifest.v1", &evidence, &target))
            .map_err(|_| PortError::Rejected)?;
        Ok(Self {
            evidence,
            target,
            digest: sha256(&bytes),
        })
    }
    pub fn canonical(&self) -> Result<Vec<u8>, PortError> {
        serde_json::to_vec(&("lw.manifest.v1", &self.evidence, &self.target))
            .map_err(|_| PortError::Rejected)
    }
    pub fn digest(&self) -> Hash {
        self.digest
    }
    pub fn evidence(&self) -> &Evidence {
        &self.evidence
    }
    pub fn target(&self) -> &T {
        &self.target
    }
    pub fn revalidate(
        &self,
        current: &Self,
        mut authorized: impl FnMut(Source<'_>) -> bool,
    ) -> Result<(), PortError> {
        let e = &self.evidence;
        if self.digest != current.digest
            || !authorized(Source::Matter(&e.matter))
            || !e.messages.iter().all(|x| authorized(Source::Message(x)))
            || !e
                .attachment_hashes
                .iter()
                .all(|x| authorized(Source::Attachment(x)))
            || !e.knowledge.iter().all(|x| authorized(Source::Knowledge(x)))
        {
            return Err(PortError::Rejected);
        }
        Ok(())
    }
}
pub enum Source<'a> {
    Matter(&'a NonEmptyText),
    Message(&'a MessageRevision),
    Attachment(&'a Hash),
    Knowledge(&'a KnowledgeVersion),
}
pub struct InternalOpinion {
    pub body: NonEmptyText,
    pub manifest: EvidenceManifest<()>,
}
pub enum ReviewDecision {
    ApproveAsIs {
        expected_sha256: Hash,
    },
    ApproveEdited {
        final_body: NonEmptyText,
        diff_summary: NonEmptyText,
    },
}
pub struct ExternalDraft {
    manifest: EvidenceManifest<DispatchTarget>,
    body: NonEmptyText,
}
pub struct ApprovedExternalDispatch {
    manifest: EvidenceManifest<DispatchTarget>,
    body: NonEmptyText,
    summary: Option<NonEmptyText>,
    digest: Hash,
}
fn approval_digest(manifest: Hash, body: &NonEmptyText) -> Hash {
    sha256(
        &[
            b"lw.approval.v1".as_slice(),
            &manifest,
            &sha256(body.as_str().as_bytes()),
        ]
        .concat(),
    )
}
impl ExternalDraft {
    pub fn derive_from_internal_opinion(
        internal: &InternalOpinion,
        target: DispatchTarget,
        body: NonEmptyText,
    ) -> Result<Self, PortError> {
        let manifest = EvidenceManifest::freeze(internal.manifest.evidence().clone(), target)?;
        Ok(Self::new(manifest, body))
    }
    pub fn manifest(&self) -> &EvidenceManifest<DispatchTarget> {
        &self.manifest
    }

    pub fn new(manifest: EvidenceManifest<DispatchTarget>, body: NonEmptyText) -> Self {
        Self { manifest, body }
    }
    pub fn preview_digest(&self) -> Hash {
        approval_digest(self.manifest.digest(), &self.body)
    }
    pub fn approve(
        self,
        decision: ReviewDecision,
        current: &EvidenceManifest<DispatchTarget>,
        authorized: impl FnMut(Source<'_>) -> bool,
    ) -> Result<ApprovedExternalDispatch, PortError> {
        self.manifest.revalidate(current, authorized)?;
        let (body, summary) = match decision {
            ReviewDecision::ApproveAsIs { expected_sha256 }
                if self.preview_digest() == expected_sha256 =>
            {
                (self.body, None)
            }
            ReviewDecision::ApproveEdited {
                final_body,
                diff_summary,
            } if final_body != self.body => (final_body, Some(diff_summary)),
            _ => return Err(PortError::Rejected),
        };
        let digest = approval_digest(self.manifest.digest(), &body);
        Ok(ApprovedExternalDispatch {
            manifest: self.manifest,
            body,
            summary,
            digest,
        })
    }
}
impl ApprovedExternalDispatch {
    pub fn body(&self) -> &NonEmptyText {
        &self.body
    }
    pub fn diff_summary(&self) -> Option<&NonEmptyText> {
        self.summary.as_ref()
    }
    pub fn digest(&self) -> Hash {
        self.digest
    }
    pub fn manifest(&self) -> &EvidenceManifest<DispatchTarget> {
        &self.manifest
    }
}
