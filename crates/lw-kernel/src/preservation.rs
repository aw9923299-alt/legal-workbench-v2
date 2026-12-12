use serde::{Deserialize, Serialize};
use specta::Type;
macro_rules! contract{
 ($n:ident{$($f:ident:$t:ty),+})=>{
 #[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize,Type)]
 #[serde(deny_unknown_fields)]
 pub struct $n{$(pub $f:$t),+}
 }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type, schemars::JsonSchema)]
pub enum EditKind {
    ReplaceText,
    InsertAfter,
    DeleteText,
    AddCommentOnly,
}
contract!(RedlineEdit {
    paragraph_index: u32,
    clause_path: String,
    kind: EditKind,
    expected: String,
    replacement: String,
    comment: String,
    author: String,
    utc: String
});
contract!(RedlinePlan{matter_id:Option<String>,confirmed:Option<Vec<u32>>,version_id:String,edits:Vec<RedlineEdit>});
contract!(SkippedEdit {
    index: u32,
    reason: String
});
contract!(RedlineResult{export_id:String,display_name:String,docx:String,markdown:String,preview:String,applied:u32,skipped_edits:Vec<SkippedEdit>});
contract!(BatchItem{filename:String,version_id:Option<String>,error:Option<String>});
contract!(BackupRecord{filename:String,created_at_ms:String,digest:String,managed:bool,verified_at_ms:Option<String>,objects:u32,head_seq:String});
contract!(DrillReport {
    rto_ms: String,
    objects: u32,
    head_seq: String,
    head_hash: String,
    db_id: String,
    restored: bool,
    revoked: u32
});
contract!(ProofReport {
    db_id: String,
    latest_seq: String,
    public_key_hex: String,
    verified: u32,
    pending: u32
});
contract!(Checkpoint {
    checkpoint_version: u32,
    db_id: String,
    seq: i64,
    at_ms: i64,
    event_hash: String,
    schema_version: u32,
    prev_checkpoint_hash: String,
    public_key_hex: String,
    signature_hex: String
});
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(transparent)]
pub struct RecoveryPass(pub String);
impl std::fmt::Debug for RecoveryPass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[redacted]")
    }
}
impl Drop for RecoveryPass {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.0)
    }
}
contract!(BackupInput {
    path: String,
    passphrase: RecoveryPass
});
contract!(RestoreInput {
    backup: BackupInput,
    target: String
});

contract!(ParagraphQuery {
    version_id: String,
    expected: String
});
contract!(ParagraphHit {
    paragraph_index: u32,
    clause_path: String,
    excerpt: String
});
