use crate::*;
use serde::{Deserialize, Serialize};
use specta::Type;
macro_rules! value{
 ($n:ident{$($f:ident:$t:ty),+})=>{
 #[derive(Clone,Debug,PartialEq,Serialize,Deserialize,Type)]
 #[serde(deny_unknown_fields)]
 pub struct $n{$(pub $f:$t),+}
 }
}
value!(Milestone {
    key: Ack,
    title: String,
    due: String,
    status: String,
    kind: String,
    note: String,
    evidence: String,
    at: String,
    active: bool
});
value!(BoxRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64
});
value!(VisualLine{text:String,bboxes:Vec<BoxRect>});
value!(VisualPage{width:f64,height:f64,extraction_kind:String,confidence:f64,low_confidence:bool,lines:Vec<VisualLine>});
value!(PageImage{page_index:u32,extraction_kind:String,low_confidence:bool,bboxes:Vec<BoxRect>,png:String});
#[derive(Debug, PartialEq, Eq)]
pub enum VisualError {
    Encrypted,
    Invalid,
    Limit,
}
pub trait PdfOcrBackend: Send + Sync {
    fn extract(&self, data: &[u8], pdf: bool) -> Result<Vec<VisualPage>, VisualError>;
    fn render(&self, data: &[u8], pdf: bool, index: u32) -> Result<String, VisualError>;
}
#[derive(Debug, PartialEq, Eq)]
pub enum AuthError {
    AuthCancelled,
    AuthFailed,
}
pub enum Method {
    TouchId,
    DevicePassword,
    DeviceOwner,
    TestMock,
}
pub struct LocalAuthReceipt {
    binding: Hash,
    at: i64,
    method: Method,
}
impl LocalAuthReceipt {
    pub fn check(self, binding: Hash, now: i64) -> Result<&'static str, AuthError> {
        if binding != self.binding || !(0..=60000).contains(&now.saturating_sub(self.at)) {
            return Err(AuthError::AuthFailed);
        }
        Ok(match self.method {
            Method::TouchId => "touch_id",
            Method::DevicePassword => "device_password",
            Method::DeviceOwner => "device_owner",
            Method::TestMock => "test_mock",
        })
    }
}
pub trait BiometricAuth: Send + Sync {
    fn verify(&self, prompt: &str) -> Result<Method, AuthError>;
    fn authenticate(
        &self,
        prompt: &str,
        binding: Hash,
        clock: &dyn Clock,
    ) -> Result<LocalAuthReceipt, AuthError> {
        let method = self.verify(prompt)?;
        Ok(LocalAuthReceipt {
            method,
            binding,
            at: clock.unix_ms(),
        })
    }
}
pub struct FakeAuthProvider;
impl BiometricAuth for FakeAuthProvider {
    fn verify(&self, _: &str) -> Result<Method, AuthError> {
        Ok(Method::TestMock)
    }
}

value!(Recipient {
    name: String,
    kind: String,
    target_type: String,
    tail: String,
    source: SourceRef,
    conversation: String
});
value!(Letter{message:Message,target:Recipient,status:String,old:bool,at:String,matter:Option<String>});
value!(CaseInfo {
    title: String,
    source_channel: String,
    requester: String,
    counterparty: String,
    category: String,
    risk_level: String,
    summary: String
});
value!(CaseFile{file_id:String,series_id:String,version_no:u32,filename:String,blob_hash:String,parser_kind:String,page_count:Option<u32>,segment_count:u32,analysis_authorized:bool,auth_version:u32,created_at:String});
value!(Segment {
    ordinal: u32,
    body: String,
    locator: String
});
value!(Case{id:String,info:CaseInfo,intake_at:Option<String>,updated_at:Option<String>,title:String,version:u32,state:String,progress:String,next:String,due:Option<String>});
value!(ActionItem{id:String,planned_at:Option<String>,label:String,state:String,priority:u32,requires:Vec<String>});
value!(DeadlinePatch {
    title: String,
    due: String
});
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct Changes {
    pub progress: String,
    pub next: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_level: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requester: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counterparty: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_actions: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_deadlines: Option<Vec<DeadlinePatch>>,
}
value!(Proposal {
    id: String,
    matter: String,
    changes: Changes,
    base: u32,
    version: u32
});
value!(Card{id:String,matter:String,title:String,internal:bool,artifact:String,decision:String,state:String,comm:Option<String>,mode:Option<String>,derived:Option<String>,target:Option<Recipient>,version:u32});
value!(CaseFilter {
    query: String,
    category: String,
    risk: String,
    state: String,
    start: String,
    end: String
});
value!(Register {
    handle: String,
    hash: String,
    total: u32,
    series: u32,
    rounds: u32,
    responded: u32,
    unanswered: u32,
    unknown: u32
});
value!(Desk{cases:Vec<Case>,reviews:Vec<Card>,proposals:Vec<Proposal>,api:bool,inbox_counts:Vec<(String,u32)>,review_counts:Vec<(String,u32)>});
value!(Dossier{item:Option<Case>,files:Vec<CaseFile>,actions:Vec<ActionItem>,letters:Vec<Letter>});
value!(Packet{successor:bool,dispatched_at:Option<String>,auth_method:Option<String>,archive:bool,copy:Option<DeliveryCopy>,card:Card,original:String,body:String,digest:String,reason:String,actor:String,at:String,source:Option<Detail>,valid:bool,old:bool,note:String});
value!(ManualTarget {
    channel: String,
    name: String,
    description: String
});
value!(DeliveryCopy {
    export_id: String,
    hash: String
});
value!(CaseExport{export_id:String,name:String,hash:String,saved:bool,skipped:u32,applied:u32,case_file_id:Option<String>});
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub matter: String,
    pub target: SourceRef,
    pub body: String,
    pub parent: Option<String>,
    pub previous: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<ManualTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy: Option<DeliveryCopy>,
}
value!(Verdict {
    id: String,
    decision: String,
    expected: String,
    body: String,
    reason: String
});
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Work {
    GlobalSearch {
        query: String,
        domain: String,
        offset: u32,
    },
    SearchOriginal {
        domain: String,
        id: String,
        ordinal: u32,
    },
    ExportSummaryReport {
        start: String,
        end: String,
        redact: bool,
    },
    PreviewIntake {
        channel: String,
        content: String,
    },
    ConfirmIntake {
        ticket: String,
        info: CaseInfo,
    },
    OpinionJobs,
    CancelJob(String),
    RetryParams(String),
    RedlineDraft {
        key: DraftKey,
        save: Option<RedlineDraft>,
        clear: bool,
    },
    RedlineParagraphs {
        key: DraftKey,
        after: u32,
    },
    ImportClauseEdits {
        key: DraftKey,
        artifact_id: String,
        selected: Vec<u32>,
    },
    DiffCaseFileVersions(DiffRequest),
    ListProposals {
        matter_id: String,
        cursor: String,
    },
    ListCases {
        filter: CaseFilter,
        cursor: String,
    },
    ListCaseLetters {
        matter_id: String,
        cursor: String,
    },
    ListReviews {
        matter_id: String,
        bucket: String,
        cursor: String,
    },
    ExportRegister {
        filter: CaseFilter,
        format: String,
        redact: bool,
    },
    PreviewImportDir(String),
    ListCaseExports(String),
    SaveDeliveryCopy {
        export_id: String,
        path: String,
    },
    CancelUnsentHandoff {
        comm_id: String,
        reason: String,
        uncertain: bool,
    },
    RegisterDeadline {
        matter_id: String,
        title: String,
        due: String,
    },
    ReviseDeadline {
        key: Ack,
        due: String,
        reason: String,
    },
    ResolveDeadline {
        key: Ack,
        status: String,
        note: String,
        evidence: String,
    },
    SnoozeDeadline {
        key: Ack,
        until: String,
        reason: String,
    },
    ListDeadlines {
        matter_id: String,
        after: u32,
    },
    CaseDisposition {
        matter_id: String,
        version: u32,
        state: String,
        reason: String,
    },
    Desk,
    AuthorizeCaseFile {
        matter_id: String,
        file_id: String,
        version: u32,
        allow: bool,
    },
    InspectManifestSource {
        ticket: String,
        key: String,
        after: u32,
    },
    CreateLocalCase(CaseInfo),
    EditCase {
        matter_id: String,
        version: u32,
        info: CaseInfo,
    },
    AttachCaseFile {
        matter_id: String,
        series_id: Option<String>,
        path: String,
    },
    CaseSegments {
        matter_id: String,
        file_id: String,
        after: u32,
    },
    AddDeadline {
        matter_id: Option<String>,
        title: String,
        due: String,
    },
    Case(String),
    Inbox {
        filter: String,
        cursor: String,
    },
    Triage {
        matter_id: Option<String>,
        source: SourceRef,
        choice: String,
        title: String,
        changes: Changes,
    },
    Proposal {
        id: String,
        version: u32,
        choice: String,
        changes: Changes,
    },
    Action {
        matter: String,
        item: String,
        op: String,
        value: String,
    },
    Draft(Draft),
    Review(Verdict),
    Packet(String),
    Check(SourceRef),
    Letter(SourceRef),
    Bind {
        source: SourceRef,
        attachment: String,
        filename: String,
    },
    Deliver {
        id: String,
        api: bool,
    },
    ConfirmManualHandoff {
        comm_id: String,
        sent_at: String,
        note: String,
    },
    ReconcileUnknownCommunication {
        comm_id: String,
        accepted: bool,
        note: String,
    },
    Matches(String),
    Page(String),
    Impacts(String),
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Report {
    GlobalResults(Vec<GlobalHit>),
    Summary(SummaryReport),
    Original(String),
    Intake(IntakePreview),
    OpinionJobs(Vec<AnalysisJob>),
    RetryParams(Selection),
    RedlineDraft(Option<RedlineDraft>),
    Paragraphs {
        rows: Vec<SourceParagraph>,
        total: u32,
    },
    Diff(DiffPage),
    Proposals {
        items: Vec<Proposal>,
        next: String,
    },
    Cases {
        items: Vec<Case>,
        next: String,
    },
    Reviews {
        items: Vec<Card>,
        next: String,
    },
    Letters {
        items: Vec<Letter>,
        next: String,
    },
    Register(Register),
    Directory(Vec<String>),
    Exports(Vec<CaseExport>),
    Timeline(Vec<Milestone>),
    Desk(Desk),
    Segments(Vec<Segment>),
    Case(Box<Dossier>),
    Letter(Box<Letter>),
    Inbox {
        items: Vec<Letter>,
        next: String,
    },
    Id(String),
    Packet(Box<Packet>),
    Page(Option<PageImage>),
    Impacts(Vec<Impact>),
    Matches(Vec<String>),
    Difference {
        before: String,
        after: String,
    },
    Done,
}

value!(DraftKey {
    matter_id: String,
    source_kind: String,
    source_id: String
});
value!(PendingEdit {
    paragraph_index: i32,
    clause_path: String,
    kind: EditKind,
    expected: String,
    replacement: String,
    comment: String,
    author: String,
    utc: String
});
value!(RedlineDraft{author:String,edits:Vec<PendingEdit>,updated_at:String});
value!(SourceParagraph {
    index: u32,
    path: String,
    text: String
});
value!(DiffRequest {
    matter_id: String,
    old_id: String,
    new_id: String,
    changes_only: bool,
    after: u32
});
value!(DiffLine{kind:String,path:String,old:Option<u32>,new:Option<u32>,before:String,after:String,prefix:String,suffix:String});
value!(DiffPage{rows:Vec<DiffLine>,counts:Vec<(String,u32)>,next:Option<u32>});
value!(IntakePreview{ticket:String,info:CaseInfo,date:String,attachments:Vec<String>,notes:Vec<String>});
value!(AnalysisStarted {
    job_id: String,
    run_id: String
});
value!(AnalysisJob{job_id:String,run_id:String,stage:String,stage_label:String,error_message:String,started_at:String,finished_at:Option<String>,matter_id:String,title:String,package_id:Option<String>});
value!(GlobalHit {
    domain: String,
    id: String,
    matter: String,
    label: String,
    title: String,
    snippet: String,
    ordinal: u32,
    total: u32
});
value!(SummaryReport {
    markdown: String,
    handle: String,
    hash: String,
    intake: u32,
    closed: u32,
    active: u32,
    overdue: u32,
    soon: u32,
    series: u32,
    rounds: u32,
    exports: u32,
    responded: u32,
    unanswered: u32,
    unknown: u32
});
