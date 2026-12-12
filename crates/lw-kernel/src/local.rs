use crate::{PortError, Question};
use serde::{Deserialize, Serialize};
use specta::Type;
macro_rules! value{
 ($n:ident{$($f:ident:$t:ty),+})=>{
 #[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize,Type)]
 #[serde(deny_unknown_fields)]
 pub struct $n{$(pub $f:$t),+}
 }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ScopeState {
    Unapproved,
    Allowed,
    Paused,
    Excluded,
}
impl ScopeState {
    pub fn key(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::Unapproved => "unapproved",
            Self::Excluded => "excluded",
            Self::Paused => "paused",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "allowed" => Some(Self::Allowed),
            "paused" => Some(Self::Paused),
            "unapproved" => Some(Self::Unapproved),
            "excluded" => Some(Self::Excluded),
            _ => None,
        }
    }
}
value!(Account {
    id: String,
    active: bool,
    generation: u32,
    fence: u32
});
value!(Accounts{mode:String,locked:bool,accounts:Vec<Account>});
value!(Scope{id:String,account:String,name:String,kind:String,state:ScopeState,days:u32,version:u32,error:Option<String>});
value!(Approval {
    id: String,
    state: ScopeState,
    days: u32,
    version: u32
});
value!(SourceRef {
    scope: String,
    message: String,
    revision: u32
});
value!(Material {
    id: String,
    name: String,
    document: bool,
    available: bool,
    authorized: bool,
    version: u32
});
value!(Message{source:SourceRef,body:String,materials:Vec<Material>});
value!(Authorization {
    source: SourceRef,
    material: Material,
    allow: bool
});
value!(SourceRange {
    key: String,
    start: u32,
    end: u32,
    omit: bool
});
value!(FilePick {
    file_id: String,
    version: u32,
    auth_version: u32
});
value!(Coverage{ranges:Option<Vec<(u32,u32)>>,key:String,parent_key:Option<String>,name:String,message:Option<SourceRef>,summary:String,total:u32,included:u32,start:u32,end:u32,excluded:String});
value!(Selection{supersedes_package_id:Option<String>,ranges:Option<Vec<SourceRange>>,case_files:Option<Vec<FilePick>>,replace_ticket:Option<String>,matter_id:Option<String>,question:Question,messages:Vec<SourceRef>,references:Vec<String>});
value!(Preview{coverage:Vec<Coverage>,blocked:Option<String>,ticket:String,message_count:u32,files:Vec<String>,versions:Vec<String>,excluded:Vec<String>,bytes:u32,tokens:u32,live:bool});
value!(Deadline{case_title:String,title:String,legacy_ack:bool,id:String,matter:String,revision:u32,due:String,pre:Option<String>,overdue:bool,missed:bool,acked:bool});
value!(Ack {
    id: String,
    revision: u32
});
value!(OAuthStart { url: String });
value!(Callback {
    state: String,
    code: String
});
#[derive(Clone, Debug)]
pub struct Conversation {
    pub id: String,
    pub kind: String,
    pub name: String,
}
#[derive(Clone, Debug)]
pub struct Incoming {
    pub id: String,
    pub body: String,
    pub updated: i64,
    pub source_revision: i64,
    pub parent: Option<String>,
    pub root: Option<String>,
    pub recalled: bool,
    pub files: Vec<RemoteFile>,
    pub documents: Vec<Document>,
}
#[derive(Clone, Debug)]
pub struct RemoteFile {
    pub key: String,
    pub name: String,
    pub data: Option<Vec<u8>>,
}
#[derive(Clone, Debug)]
pub struct Document {
    pub id: String,
    pub title: String,
    pub body: String,
    pub revision: i64,
}
#[derive(Clone, Debug)]
pub struct Batch {
    pub items: Vec<Incoming>,
    pub next: Option<String>,
}
#[derive(Clone, Debug)]
pub struct Window {
    pub conversation: String,
    pub start: i64,
    pub end: i64,
    pub cursor: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportError {
    RateLimited,
    Unauthorized,
    Unavailable,
    Invalid,
}
pub trait FeishuTransport: Send + Sync {
    fn spot(&self, _id: &str) -> Result<Incoming, TransportError> {
        Err(TransportError::Unavailable)
    }
    fn may_send(&self) -> bool {
        false
    }
    fn send(&self, _approved: &crate::ApprovedExternalDispatch) -> Result<String, TransportError> {
        Err(TransportError::Unauthorized)
    }
    fn matches(
        &self,
        _chat: &str,
        _at: i64,
        _hash: crate::Hash,
    ) -> Result<Vec<String>, TransportError> {
        Err(TransportError::Unavailable)
    }
    fn discover(&self) -> Result<Vec<Conversation>, TransportError>;
    fn page(&self, window: &Window) -> Result<Batch, TransportError>;
}
pub struct SourceAccessPolicy;
impl SourceAccessPolicy {
    pub fn check(
        active: bool,
        allowed: bool,
        fence_matches: bool,
        recalled: bool,
        same_matter: bool,
        authorized: bool,
    ) -> Result<(), PortError> {
        if active && allowed && fence_matches && !recalled && same_matter && authorized {
            Ok(())
        } else {
            Err(PortError::Rejected)
        }
    }
    pub fn safe_text(s: &str) -> bool {
        let s = s.to_ascii_lowercase();
        ![
            "access_token",
            "refresh_token",
            "client_secret",
            "app_secret",
            "authorization:",
            "bearer ",
            "sk-",
            "private key",
            "password",
            "passwd=",
            "token=",
            "secret=",
            "secret_key",
            "x-api-key",
            "auth_token",
            "ghp_",
            "github_pat_",
            "xoxb-",
            "密码:",
            "密码=",
            "令牌:",
            "密钥：",
            "api_key",
            "api-key",
            "凭证：",
            "密码：",
            "令牌：",
        ]
        .iter()
        .any(|p| s.contains(p))
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub id: String,
    pub revision: u32,
    pub tier: String,
    pub scheduled: i64,
    pub missed: bool,
}
pub trait DeadlineNotifier: Send + Sync {
    fn deliver(&self, notice: &Notice) -> Result<(), PortError>;
}
pub trait WorkCalendar: Send + Sync {
    fn previous_reminder(&self, due: i64) -> Option<i64>;
    fn display(&self, at: i64) -> String;
}
