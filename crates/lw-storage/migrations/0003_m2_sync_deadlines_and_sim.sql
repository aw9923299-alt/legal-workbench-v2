-- Executed inside the same transaction as schema.m2 in Store::open.
ALTER TABLE identities ADD COLUMN identity_kind TEXT NOT NULL DEFAULT 'feishu_personal' CHECK(identity_kind IN ('local_placeholder','feishu_personal'));
ALTER TABLE identities ADD COLUMN refresh_claim_token BLOB CHECK(length(refresh_claim_token)=16);
ALTER TABLE identities ADD COLUMN refresh_claim_expires_at INTEGER;
UPDATE identities SET identity_kind='local_placeholder' WHERE identity_id=zeroblob(16) AND tenant_key='local' AND open_id='self';
CREATE TRIGGER identity_namespace BEFORE INSERT ON identities WHEN
 (NEW.identity_kind='local_placeholder')!=(NEW.identity_id=zeroblob(16)) OR
 (NEW.identity_kind='local_placeholder' AND (NEW.state!='revoked' OR NEW.tenant_key!='local' OR NEW.open_id!='self'))
 BEGIN SELECT RAISE(ABORT,'identity namespace'); END;
CREATE TRIGGER fixed_identity BEFORE UPDATE ON identities WHEN NEW.identity_kind!=OLD.identity_kind OR NEW.identity_id!=OLD.identity_id
 OR NEW.open_id!=OLD.open_id OR NEW.tenant_key!=OLD.tenant_key OR OLD.identity_kind='local_placeholder'
 BEGIN SELECT RAISE(ABORT,'identity namespace'); END;
ALTER TABLE knowledge_versions ADD COLUMN restricted INTEGER NOT NULL DEFAULT 0 CHECK(restricted IN (0,1));
UPDATE knowledge_versions SET restricted=1 WHERE category='internal_precedent' OR instr(source_filename,'专案') OR instr(source_filename,'保密') OR instr(source_filename,'机密');
CREATE TABLE sync_scopes(
 scope_id TEXT PRIMARY KEY, identity_id BLOB NOT NULL REFERENCES identities, conversation_id TEXT NOT NULL, chat_kind TEXT NOT NULL CHECK(chat_kind IN ('p2p','group')),
 display_name TEXT NOT NULL,state TEXT NOT NULL DEFAULT 'unapproved' CHECK(state IN ('unapproved','allowed','paused','excluded')),
 backfill_days INTEGER NOT NULL DEFAULT 7 CHECK(backfill_days IN (7,30,90)),scope_version INTEGER NOT NULL DEFAULT 1,sync_fence INTEGER NOT NULL DEFAULT 0,last_error TEXT,
 UNIQUE(identity_id,conversation_id),UNIQUE(identity_id,scope_id)
) STRICT;
CREATE TRIGGER personal_only BEFORE INSERT ON sync_scopes WHEN NOT EXISTS(SELECT 1 FROM identities WHERE identity_id=NEW.identity_id AND identity_kind='feishu_personal' AND state='active') BEGIN SELECT RAISE(ABORT,'inactive identity');END;
CREATE TABLE sync_checkpoints(
 scope_id TEXT PRIMARY KEY REFERENCES sync_scopes,cursor TEXT,watermark INTEGER,window_start INTEGER,window_end INTEGER,pages INTEGER NOT NULL DEFAULT 0,
 seen TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(seen)),lease_token BLOB,lease_expires_at INTEGER,retry_at INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE TABLE message_tombstones(identity_id BLOB NOT NULL REFERENCES identities,message_id TEXT NOT NULL,recalled_at INTEGER NOT NULL,event_id TEXT NOT NULL,PRIMARY KEY(identity_id,message_id)) STRICT;
CREATE TABLE message_content(
 identity_id BLOB NOT NULL,message_id TEXT NOT NULL,revision INTEGER NOT NULL,scope_id TEXT NOT NULL,body TEXT NOT NULL,source_time INTEGER NOT NULL,source_revision INTEGER NOT NULL,
 parent_id TEXT,root_id TEXT,PRIMARY KEY(identity_id,message_id,revision),
 FOREIGN KEY(identity_id,scope_id) REFERENCES sync_scopes(identity_id,scope_id),
 FOREIGN KEY(identity_id,message_id,revision) REFERENCES messages ON DELETE CASCADE
) STRICT;
CREATE INDEX thread_order ON message_content(scope_id,source_time,message_id);
CREATE TABLE evidence_links(
 identity_id BLOB NOT NULL,message_id TEXT NOT NULL,revision INTEGER NOT NULL,matter_id TEXT NOT NULL REFERENCES legal_matters,
 reason TEXT NOT NULL CHECK(reason IN ('matter','confirmed','opinion','review')),PRIMARY KEY(identity_id,message_id,revision,matter_id,reason),
 FOREIGN KEY(identity_id,message_id,revision) REFERENCES messages
) STRICT;
CREATE TABLE message_attachments(
 identity_id BLOB NOT NULL,message_id TEXT NOT NULL,revision INTEGER NOT NULL,attachment_id TEXT NOT NULL,file_key TEXT NOT NULL,filename TEXT NOT NULL,
 download_state TEXT NOT NULL CHECK(download_state IN ('pending','ready','failed')),blob_hash BLOB REFERENCES blobs,excerpt TEXT,
 analysis_authorized INTEGER NOT NULL DEFAULT 0 CHECK(analysis_authorized IN (0,1)),auth_version INTEGER NOT NULL DEFAULT 1,
 PRIMARY KEY(identity_id,message_id,revision,attachment_id),
 FOREIGN KEY(identity_id,message_id,revision) REFERENCES messages ON DELETE CASCADE
) STRICT;
CREATE TABLE content_blobs(sha256 BLOB PRIMARY KEY CHECK(length(sha256)=32),body TEXT NOT NULL) STRICT;
CREATE TABLE cloud_documents(
 identity_id BLOB NOT NULL,message_id TEXT NOT NULL,revision INTEGER NOT NULL,document_id TEXT NOT NULL,title TEXT NOT NULL,
 current_revision INTEGER NOT NULL,analysis_authorized INTEGER NOT NULL DEFAULT 0 CHECK(analysis_authorized IN (0,1)),auth_version INTEGER NOT NULL DEFAULT 1,
 PRIMARY KEY(identity_id,message_id,revision,document_id),FOREIGN KEY(identity_id,message_id,revision) REFERENCES messages ON DELETE CASCADE
) STRICT;
CREATE TABLE cloud_document_revisions(
 identity_id BLOB NOT NULL,message_id TEXT NOT NULL,revision INTEGER NOT NULL,document_id TEXT NOT NULL,source_revision INTEGER NOT NULL,
 content_hash BLOB NOT NULL REFERENCES content_blobs,
 PRIMARY KEY(identity_id,message_id,revision,document_id,source_revision),
 FOREIGN KEY(identity_id,message_id,revision,document_id) REFERENCES cloud_documents ON DELETE CASCADE
) STRICT;
ALTER TABLE deadlines ADD COLUMN acked_at INTEGER;
CREATE INDEX pending_hard ON deadlines(due_at,id) WHERE active=1 AND kind='hard' AND acked_at IS NULL;
CREATE TABLE deadline_notifications(
 deadline_id TEXT NOT NULL REFERENCES deadlines,deadline_revision INTEGER NOT NULL,tier TEXT NOT NULL CHECK(tier IN ('workday_pre','h72','h24','h2','due','overdue_wake')),
 scheduled_at INTEGER NOT NULL,delivered_at INTEGER,acked_at INTEGER,missed_during_sleep INTEGER NOT NULL DEFAULT 0 CHECK(missed_during_sleep IN(0,1)),
 suppressed INTEGER NOT NULL DEFAULT 0,clicked_at INTEGER,
 UNIQUE(deadline_id,deadline_revision,tier)
) STRICT;
CREATE TABLE power_state(id INTEGER PRIMARY KEY CHECK(id=1),slept_at INTEGER,last_wake INTEGER) STRICT;
INSERT INTO power_state VALUES(1,NULL,NULL);
ALTER TABLE jobs RENAME TO legacy_jobs;
CREATE TABLE jobs(
 id TEXT PRIMARY KEY,kind TEXT NOT NULL CHECK(kind IN ('verify_ledger','inspect_vault','recover_archives','scan_deadlines','sync_scope','codex_opinion')),
 idempotency_key TEXT NOT NULL UNIQUE,available_at INTEGER NOT NULL,attempt INTEGER NOT NULL DEFAULT 0,
 state TEXT NOT NULL CHECK(state IN ('requested','claimed','succeeded','suppressed','retry_wait','terminal')),
 lane TEXT NOT NULL DEFAULT 'fast_io' CHECK(lane IN ('fast_io','feishu_sync','codex_exec')),
 payload_json TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(payload_json)),lease_token BLOB,lease_expires_at INTEGER,last_error TEXT,
 CHECK(lane=CASE kind WHEN 'sync_scope' THEN 'feishu_sync' WHEN 'codex_opinion' THEN 'codex_exec' ELSE 'fast_io' END)
) STRICT;
INSERT INTO jobs(id,kind,idempotency_key,available_at,attempt,state) SELECT * FROM legacy_jobs;
DROP TABLE legacy_jobs;
CREATE INDEX ready_jobs ON jobs(lane,state,available_at,id);
PRAGMA user_version = 3;
