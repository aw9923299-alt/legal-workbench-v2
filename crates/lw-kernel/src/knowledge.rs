use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use specta::Type;

macro_rules! labels {
 ($name:ident { $($variant:ident => $value:literal),+ $(,)? })=>{
  #[derive(Debug,Clone,Copy,PartialEq,Eq,Serialize,Deserialize,Type,JsonSchema)]
  #[serde(rename_all="snake_case")]
  pub enum $name {$($variant),+}
  impl $name{
    pub const fn key(self)->&'static str{match self {$(Self::$variant=>$value),+}}
    pub fn parse(s:&str)->Option<Self>{match s {$($value=>Some(Self::$variant),)+_=>None}}
  }
 };
}
labels!(AuthorityPool{VerifiedCurrent=>"verified_current",PendingLead=>"pending_lead",HistoricalOnly=>"historical_only"});
labels!(Category{Statute=>"statute",CompanyPolicy=>"company_policy",BusinessRule=>"business_rule",ContractTemplate=>"contract_template",InternalPrecedent=>"internal_precedent",Unknown=>"unknown"});
labels!(Role{Formal=>"formal",Reference=>"reference"});
labels!(Stage{ContractReview=>"contract_review",DisputeComplaint=>"dispute_complaint",IpCopyright=>"ip_copyright",LaborEmployment=>"labor_employment",LegalConsultation=>"legal_consultation",LegalButler=>"legal_butler"});
impl Category {
    pub const fn weight(self) -> u32 {
        match self {
            Self::Statute => 100,
            Self::CompanyPolicy => 80,
            Self::BusinessRule => 60,
            Self::ContractTemplate => 30,
            Self::InternalPrecedent => 20,
            Self::Unknown => 0,
        }
    }
    pub fn permits_formal(self) -> bool {
        matches!(
            self,
            Self::Statute | Self::CompanyPolicy | Self::BusinessRule
        )
    }
    pub fn allows(self, role: Role, pool: AuthorityPool) -> bool {
        (role == Role::Reference || self.permits_formal())
            && (pool != AuthorityPool::VerifiedCurrent || role == Role::Formal)
    }
}
macro_rules! data {
 ($name:ident {$($field:ident:$ty:ty),+ $(,)?})=>{
 #[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize,Type)]
 #[serde(deny_unknown_fields)]
 pub struct $name {$(pub $field:$ty),+}
 };
}
data!(Metadata{version_id:String,restricted:bool,supersedes_version_id:Option<String>,expected_revision:u32,category:Category,role:Role,pool:AuthorityPool,valid_from:Option<String>,valid_until:Option<String>,verified_by:Option<String>});
data!(Version {
    low_confidence: bool,
    meta: Metadata,
    title: String,
    source_filename: String,
    series: String,
    revision: u32,
    weight: u32,
    available: bool,
    current: bool,
    superseded: bool,
    blob_hash: String
});
data!(Impact {
    artifact_id: String,
    run_id: String,
    package_id: String
});
data!(Change{version:Version,impacted:Vec<Impact>});
data!(Search{query:String,historical_as_of:Option<String>,token_budget:u32});
data!(Span {
    byte_start: u32,
    byte_end: u32
});
data!(Hit{version:Version,chunk_id:String,clause_path:String,paragraph_index:u32,byte_start:u32,byte_end:u32,text_content:String,text_sha256:String,highlights:Vec<Span>,sources:Vec<String>,token_estimate:u32});
data!(Matches{verified_current:Vec<Hit>,pending_leads:Vec<Hit>,historical_matches:Vec<Hit>,historical_as_of:Option<String>,excluded:u32});
data!(Question {
    matter: String,
    question: String,
    stage: Stage
});
data!(Citation {
    chunk_id: String,
    version_id: String,
    title: String,
    clause_path: String,
    text_sha256: String,
    cited_pool: AuthorityPool,
    current_pool: AuthorityPool,
    current: bool
});
data!(Excerpt{citation:Citation,text:String,byte_start:u32,byte_end:u32,paragraph_start:u32,paragraph_end:u32,paragraph_index:u32,highlights:Vec<Span>,valid_from:Option<String>,valid_until:Option<String>});
data!(Detail{coverage:Option<Vec<crate::Coverage>>,artifact_id:String,package_id:String,run_id:String,question:Question,opinion:Opinion,citations:Vec<Citation>,archive_hash:String,archived:bool,replayed:bool});
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    pub text: String,
    pub source_refs: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Opinion {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clause_edit_proposals: Vec<ClauseEditProposal>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authorization_chain: Vec<AuthorizationLink>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labor_checks: Vec<LaborCheck>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timeline: Vec<DisputeEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub claim_map: Vec<ClaimEvidence>,

    pub facts: Vec<Claim>,
    pub issues: Vec<Claim>,
    pub formal_legal_basis: Vec<Claim>,
    pub analysis: Vec<Claim>,
    pub risks: Vec<Claim>,
    pub recommended_actions: Vec<Claim>,
    pub missing_information: Vec<String>,
    pub confidence_percent: u8,
    pub specialist: Vec<Section>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Section {
    pub field: String,
    pub items: Vec<Claim>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClauseEditProposal {
    pub clause_path: String,
    pub quote_excerpt: String,
    pub suggested_text: String,
    pub risk_level: String,
    pub rationale: String,
    pub negotiation_floor: String,
    pub operation: crate::EditKind,
    pub source_refs: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuthorizationLink {
    pub subject: String,
    pub licensor: String,
    pub licensee: String,
    pub scope: String,
    pub evidence: String,
    pub gap: String,
    pub source_refs: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LaborCheck {
    pub substantive: String,
    pub procedural: String,
    pub milestone: String,
    pub gap: String,
    pub source_refs: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DisputeEvent {
    pub date: String,
    pub event: String,
    pub source_refs: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClaimEvidence {
    pub claim: String,
    pub evidence: String,
    pub purpose: String,
    pub gap: String,
    pub source_refs: Vec<String>,
}
impl Opinion {
    pub fn groups(&self) -> impl Iterator<Item = (&str, &[Claim])> {
        [
            ("facts", self.facts.as_slice()),
            ("issues", &self.issues),
            ("formal_legal_basis", &self.formal_legal_basis),
            ("analysis", &self.analysis),
            ("risks", &self.risks),
            ("recommended_actions", &self.recommended_actions),
        ]
        .into_iter()
        .chain(
            self.specialist
                .iter()
                .map(|g| (g.field.as_str(), g.items.as_slice())),
        )
    }
}
impl Stage {
    pub fn fields(self) -> &'static [&'static str] {
        match self {
            Self::ContractReview => &[
                "contract_summary",
                "parties",
                "commercial_terms",
                "clause_risks",
                "missing_terms",
                "proposed_changes",
                "fallback_positions",
                "negotiation_points",
            ],
            Self::DisputeComplaint => &[
                "timeline",
                "claims",
                "counterparty_positions",
                "evidence",
                "evidence_gaps",
                "legal_arguments",
                "defenses",
                "risk_matrix",
                "strategy",
                "next_actions",
            ],
            Self::IpCopyright => &[
                "rights_objects",
                "rights_basis",
                "authorization_chain",
                "infringement_elements",
                "defenses",
                "evidence",
                "evidence_gaps",
            ],
            Self::LaborEmployment => &[
                "employment_relationship",
                "discipline",
                "termination",
                "resignation",
                "compensation",
                "substantive_assessment",
                "procedural_assessment",
                "evidence",
            ],
            Self::LegalConsultation => &["questions", "legal_relationships"],
            Self::LegalButler => &[
                "executive_summary",
                "agent_positions",
                "conflicts",
                "resolution_needed",
                "assumptions",
                "draft_response",
            ],
        }
    }
}
impl Opinion {
    /// M1 internal opinions intentionally admit current, formally verified evidence only.
    pub fn validate(
        &self,
        stage: Stage,
        authorized: &[Hit],
    ) -> Result<std::collections::BTreeSet<String>, crate::PortError> {
        self.validate_sources(stage, authorized, &Default::default())
    }
    pub fn validate_sources(
        &self,
        stage: Stage,
        authorized: &[Hit],
        facts: &std::collections::BTreeSet<String>,
    ) -> Result<std::collections::BTreeSet<String>, crate::PortError> {
        use crate::PortError::Rejected;
        let mut used = std::collections::BTreeSet::new();
        if self.confidence_percent > 100
            || self.formal_legal_basis.is_empty()
            || self.analysis.is_empty()
            || self.issues.is_empty()
            || self.specialist.is_empty()
            || self
                .specialist
                .iter()
                .any(|s| !stage.fields().contains(&s.field.as_str()) || s.items.is_empty())
            || self.missing_information.iter().any(|s| s.trim().is_empty())
        {
            return Err(Rejected);
        }
        for (group, claims) in self.groups() {
            for claim in claims {
                if claim.text.trim().is_empty() || claim.source_refs.is_empty() {
                    return Err(Rejected);
                }
                for id in &claim.source_refs {
                    if group != "formal_legal_basis" && facts.contains(id) {
                        continue;
                    }
                    if group == "facts" && !facts.is_empty() {
                        return Err(Rejected);
                    }
                    let hit = authorized
                        .iter()
                        .find(|h| h.chunk_id == *id)
                        .ok_or(Rejected)?;
                    let v = &hit.version;
                    if !v.current
                        || !v.available
                        || v.superseded
                        || v.meta.pool != AuthorityPool::VerifiedCurrent
                        || v.meta.role != Role::Formal
                        || !v.meta.category.permits_formal()
                    {
                        return Err(Rejected);
                    }
                    used.insert(id.clone());
                }
            }
        }
        let mut refs: Vec<&String> = vec![];
        for row in &self.clause_edit_proposals {
            if stage != Stage::ContractReview
                || row.source_refs.is_empty()
                || [
                    &row.clause_path,
                    &row.quote_excerpt,
                    &row.risk_level,
                    &row.rationale,
                    &row.negotiation_floor,
                ]
                .iter()
                .any(|s| s.trim().is_empty() || s.len() > 8192)
                || !matches!(row.risk_level.as_str(), "低" | "中" | "高" | "重大")
                || (matches!(
                    row.operation,
                    crate::EditKind::ReplaceText | crate::EditKind::InsertAfter
                ) && row.suggested_text.trim().is_empty())
            {
                return Err(Rejected);
            }
            refs.extend(&row.source_refs);
        }
        for row in &self.authorization_chain {
            if stage != Stage::IpCopyright
                || row.source_refs.is_empty()
                || [
                    &row.subject,
                    &row.licensor,
                    &row.licensee,
                    &row.scope,
                    &row.evidence,
                    &row.gap,
                ]
                .iter()
                .any(|s| s.trim().is_empty() || s.len() > 8192)
            {
                return Err(Rejected);
            }
            refs.extend(&row.source_refs);
        }
        for row in &self.labor_checks {
            if stage != Stage::LaborEmployment
                || row.source_refs.is_empty()
                || [&row.substantive, &row.procedural, &row.milestone, &row.gap]
                    .iter()
                    .any(|s| s.trim().is_empty() || s.len() > 8192)
            {
                return Err(Rejected);
            }
            refs.extend(&row.source_refs);
        }
        for row in &self.timeline {
            if stage != Stage::DisputeComplaint
                || row.source_refs.is_empty()
                || [&row.date, &row.event]
                    .iter()
                    .any(|s| s.trim().is_empty() || s.len() > 8192)
            {
                return Err(Rejected);
            }
            refs.extend(&row.source_refs);
        }
        for row in &self.claim_map {
            if stage != Stage::DisputeComplaint
                || row.source_refs.is_empty()
                || [&row.claim, &row.evidence, &row.purpose, &row.gap]
                    .iter()
                    .any(|s| s.trim().is_empty() || s.len() > 8192)
            {
                return Err(Rejected);
            }
            refs.extend(&row.source_refs);
        }

        for id in refs {
            if facts.contains(id) {
                continue;
            }
            if !authorized.iter().any(|h| {
                h.chunk_id == *id
                    && h.version.current
                    && h.version.available
                    && !h.version.superseded
                    && h.version.meta.pool == AuthorityPool::VerifiedCurrent
                    && h.version.meta.role == Role::Formal
                    && h.version.meta.category.permits_formal()
            }) {
                return Err(Rejected);
            }
            used.insert(id.clone());
        }
        Ok(used)
    }
}
pub struct RunInput {
    pub manifest: crate::EvidenceManifest<()>,
    pub stage: Stage,
    pub context: crate::Redacted<Vec<u8>>,
}

data!(Page{cursor:Option<String>,limit:u32});
impl Default for Page {
    fn default() -> Self {
        Self {
            cursor: None,
            limit: 50,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct PageResult<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct KnowledgeQuery {
    pub cursor: Option<String>,
    pub limit: u32,
    pub group: Option<String>,
    pub pool: Option<AuthorityPool>,
}
impl From<Page> for KnowledgeQuery {
    fn from(p: Page) -> Self {
        Self {
            limit: p.limit,
            cursor: p.cursor,
            group: None,
            pool: None,
        }
    }
}
impl Default for KnowledgeQuery {
    fn default() -> Self {
        Page::default().into()
    }
}
data!(KnowledgeList{items:Vec<Version>,next_cursor:Option<String>,counts:Vec<(String,u32)>});
impl Page {
    pub fn size(&self) -> Result<i64, crate::PortError> {
        if self.limit == 0
            || self.limit > 100
            || self.cursor.as_ref().is_some_and(|s| s.len() > 1024)
        {
            return Err(crate::PortError::Rejected);
        }
        Ok(self.limit as i64 + 1)
    }
    pub fn finish<T>(&self, mut rows: Vec<T>, cursor: impl FnOnce(&T) -> String) -> PageResult<T> {
        let next_cursor = if rows.len() > self.limit as usize {
            rows.truncate(self.limit as usize);
            rows.last().map(cursor)
        } else {
            None
        };
        PageResult {
            items: rows,
            next_cursor,
        }
    }
}
