-- Executed in one writer transaction. Instants are UTC Unix milliseconds.
CREATE TABLE identities (
  identity_id BLOB PRIMARY KEY CHECK(length(identity_id)=16),
  tenant_key TEXT NOT NULL CHECK(length(trim(tenant_key))>0),
  open_id TEXT NOT NULL CHECK(length(trim(open_id))>0),
  auth_generation INTEGER NOT NULL CHECK(auth_generation>0),
  revocation_fence INTEGER NOT NULL CHECK(revocation_fence>=0),
  state TEXT NOT NULL CHECK(state IN ('active','revoked')),
  UNIQUE(tenant_key,open_id),
  UNIQUE(identity_id,auth_generation,revocation_fence,state)
) STRICT;
CREATE TABLE token_envelopes (
  identity_id BLOB PRIMARY KEY, auth_generation INTEGER NOT NULL, revocation_fence INTEGER NOT NULL,
  state TEXT NOT NULL DEFAULT 'active' CHECK(state='active'),
  ciphertext BLOB NOT NULL CHECK(length(ciphertext)>113 AND substr(ciphertext,1,1)=x'01'),
  FOREIGN KEY(identity_id,auth_generation,revocation_fence,state)
    REFERENCES identities(identity_id,auth_generation,revocation_fence,state) DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE TABLE messages (
  identity_id BLOB NOT NULL REFERENCES identities, message_id TEXT NOT NULL, revision INTEGER NOT NULL CHECK(revision>0),
  channel TEXT NOT NULL, conversation TEXT NOT NULL, source_hash BLOB NOT NULL CHECK(length(source_hash)=32),
  recalled_at INTEGER, access_version INTEGER NOT NULL DEFAULT 1,
  PRIMARY KEY(identity_id,message_id,revision)
) STRICT;
CREATE TABLE blobs (
  sha256 BLOB PRIMARY KEY CHECK(length(sha256)=32), byte_size INTEGER NOT NULL CHECK(byte_size>=0),
  created_at INTEGER NOT NULL, legal_hold INTEGER NOT NULL DEFAULT 0 CHECK(legal_hold IN (0,1))
) STRICT;
CREATE TABLE knowledge_versions (
  id TEXT PRIMARY KEY, series TEXT NOT NULL, revision INTEGER NOT NULL CHECK(revision>0),
  blob_hash BLOB NOT NULL REFERENCES blobs, pool TEXT NOT NULL DEFAULT 'pending_lead'
    CHECK(pool IN ('verified_current','pending_lead','historical_only')),
  subject TEXT NOT NULL, jurisdiction TEXT NOT NULL, role TEXT NOT NULL,
  access_scope TEXT NOT NULL, available INTEGER NOT NULL DEFAULT 0 CHECK(available IN (0,1)),
  valid_from INTEGER, valid_until INTEGER, verified_by TEXT,
  CHECK(valid_until IS NULL OR valid_from IS NULL OR valid_until>valid_from),
  CHECK(pool!='verified_current' OR (valid_from IS NOT NULL AND verified_by IS NOT NULL AND role='formal')),
  UNIQUE(series,revision)
) STRICT;
CREATE UNIQUE INDEX one_current_version ON knowledge_versions(series) WHERE pool='verified_current';
CREATE TABLE legal_matters (
  id TEXT PRIMARY KEY, owner TEXT NOT NULL, state TEXT NOT NULL, version INTEGER NOT NULL CHECK(version>0),
  confirmed_fields TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(confirmed_fields))
) STRICT;
CREATE TABLE evidence_manifests (
  digest BLOB PRIMARY KEY CHECK(length(digest)=32), identity_id BLOB NOT NULL REFERENCES identities,
  matter_id TEXT REFERENCES legal_matters, frozen_json TEXT NOT NULL CHECK(json_valid(frozen_json)),
  created_at INTEGER NOT NULL
) STRICT;
CREATE TABLE message_candidates (
  id TEXT PRIMARY KEY, manifest_hash BLOB NOT NULL REFERENCES evidence_manifests, matter_id TEXT REFERENCES legal_matters,
  state TEXT NOT NULL CHECK(state IN ('pending','confirmed','ignored','superseded')), version INTEGER NOT NULL CHECK(version>0)
) STRICT;
CREATE TABLE work_items (
  id TEXT PRIMARY KEY, matter_id TEXT NOT NULL REFERENCES legal_matters, state TEXT NOT NULL,
  owner TEXT NOT NULL, planned_at INTEGER, version INTEGER NOT NULL CHECK(version>0),
  UNIQUE(id,matter_id)
) STRICT;
CREATE TABLE deadlines (
  id TEXT PRIMARY KEY, matter_id TEXT NOT NULL REFERENCES legal_matters, work_item_id TEXT,
  source_key TEXT NOT NULL, revision INTEGER NOT NULL CHECK(revision>0), due_at INTEGER NOT NULL,
  kind TEXT NOT NULL CHECK(kind IN ('hard','soft')), active INTEGER NOT NULL CHECK(active IN (0,1)),
  FOREIGN KEY(work_item_id,matter_id) REFERENCES work_items(id,matter_id),
  UNIQUE(matter_id,source_key,kind,revision)
) STRICT;
CREATE UNIQUE INDEX one_live_deadline ON deadlines(matter_id,source_key,kind) WHERE active=1;
CREATE INDEX hard_due ON deadlines(due_at,id) WHERE active=1 AND kind='hard';
CREATE TABLE agent_plans (
  id TEXT PRIMARY KEY, work_item_id TEXT NOT NULL REFERENCES work_items, effective_at INTEGER NOT NULL,
  historical_as_of INTEGER, plan_json TEXT NOT NULL CHECK(json_valid(plan_json)), version INTEGER NOT NULL CHECK(version>0)
) STRICT;
CREATE TABLE agent_runs (
  id TEXT PRIMARY KEY, plan_id TEXT REFERENCES agent_plans, manifest_hash BLOB NOT NULL REFERENCES evidence_manifests,
  current_attempt INTEGER NOT NULL DEFAULT 0 CHECK(current_attempt>=0),
  state TEXT NOT NULL CHECK(state IN ('queued','running','succeeded','failed','cancelled')),
  idempotency_key TEXT NOT NULL UNIQUE
) STRICT;
CREATE TABLE agent_attempts (
  run_id TEXT NOT NULL REFERENCES agent_runs, attempt INTEGER NOT NULL CHECK(attempt>0),
  lease_token BLOB NOT NULL UNIQUE CHECK(length(lease_token)=16), expires_at INTEGER NOT NULL,
  state TEXT NOT NULL CHECK(state IN ('running','expired','succeeded','failed','cancelled')),
  PRIMARY KEY(run_id,attempt)
) STRICT;
CREATE UNIQUE INDEX single_live_attempt ON agent_attempts(run_id) WHERE state='running';
CREATE TABLE draft_artifacts (
  id TEXT PRIMARY KEY, run_id TEXT NOT NULL REFERENCES agent_runs, revision INTEGER NOT NULL CHECK(revision>0),
  body_hash BLOB NOT NULL REFERENCES blobs, UNIQUE(run_id,revision)
) STRICT;
CREATE TABLE review_packages (
  id TEXT PRIMARY KEY, artifact_id TEXT NOT NULL REFERENCES draft_artifacts,
  manifest_hash BLOB NOT NULL REFERENCES evidence_manifests, version INTEGER NOT NULL CHECK(version>0),
  purpose TEXT NOT NULL CHECK(purpose IN ('internal','external')), target_hash BLOB,
  CHECK((purpose='internal' AND target_hash IS NULL) OR
        (purpose='external' AND target_hash IS NOT NULL AND length(target_hash)=32)),
  UNIQUE(id,purpose), UNIQUE(id,target_hash)
) STRICT;
CREATE TABLE review_records (
  id TEXT PRIMARY KEY, package_id TEXT NOT NULL UNIQUE, purpose TEXT NOT NULL, actor TEXT NOT NULL, decided_at INTEGER NOT NULL,
  decision TEXT NOT NULL CHECK(decision IN ('as_is','edited','rejected')),
  final_hash BLOB REFERENCES blobs, diff_summary TEXT, approval_hash BLOB,
  FOREIGN KEY(package_id,purpose) REFERENCES review_packages(id,purpose),
  CHECK((decision='rejected' AND final_hash IS NULL AND approval_hash IS NULL) OR
        (decision!='rejected' AND final_hash IS NOT NULL AND approval_hash IS NOT NULL AND length(approval_hash)=32)),
  CHECK((decision='edited' AND diff_summary IS NOT NULL AND length(trim(diff_summary))>0)
        OR (decision!='edited' AND diff_summary IS NULL)),
  UNIQUE(id,package_id,purpose,approval_hash,final_hash)
) STRICT;
CREATE TABLE communications (
  id TEXT PRIMARY KEY, review_id TEXT NOT NULL UNIQUE, package_id TEXT NOT NULL, purpose TEXT NOT NULL CHECK(purpose='external'),
  approval_hash BLOB NOT NULL, final_hash BLOB NOT NULL, target_hash BLOB NOT NULL, receipt TEXT,
  state TEXT NOT NULL CHECK(state IN ('queued','sending','accepted','unknown','not_sent','cancelled')),
  FOREIGN KEY(review_id,package_id,purpose,approval_hash,final_hash)
    REFERENCES review_records(id,package_id,purpose,approval_hash,final_hash),
  FOREIGN KEY(package_id,target_hash) REFERENCES review_packages(id,target_hash)
) STRICT;
CREATE TABLE jobs (
  id TEXT PRIMARY KEY, kind TEXT NOT NULL CHECK(kind IN ('verify_ledger','inspect_vault')),
  idempotency_key TEXT NOT NULL UNIQUE, available_at INTEGER NOT NULL, attempt INTEGER NOT NULL DEFAULT 0,
  state TEXT NOT NULL CHECK(state IN ('requested','claimed','succeeded','suppressed','retry_wait','terminal'))
) STRICT;
CREATE TABLE audit_events (
  seq INTEGER PRIMARY KEY AUTOINCREMENT, at_ms INTEGER NOT NULL, action TEXT NOT NULL,
  object_hash BLOB NOT NULL CHECK(length(object_hash)=32),
  prev_hash BLOB NOT NULL CHECK(length(prev_hash)=32), event_hash BLOB NOT NULL UNIQUE CHECK(length(event_hash)=32)
) STRICT;
CREATE TRIGGER audit_no_update BEFORE UPDATE ON audit_events BEGIN SELECT RAISE(ABORT,'immutable'); END;
CREATE TRIGGER audit_no_delete BEFORE DELETE ON audit_events BEGIN SELECT RAISE(ABORT,'immutable'); END;
CREATE TRIGGER immutable_manifest BEFORE UPDATE ON evidence_manifests BEGIN SELECT RAISE(ABORT,'frozen'); END;
CREATE TRIGGER keep_manifest BEFORE DELETE ON evidence_manifests BEGIN SELECT RAISE(ABORT,'frozen'); END;
CREATE TRIGGER immutable_review BEFORE UPDATE ON review_records BEGIN SELECT RAISE(ABORT,'reviewed'); END;
CREATE TRIGGER keep_review BEFORE DELETE ON review_records BEGIN SELECT RAISE(ABORT,'reviewed'); END;
CREATE TRIGGER frozen_package BEFORE UPDATE ON review_packages BEGIN SELECT RAISE(ABORT,'frozen'); END;
CREATE TRIGGER pin_run BEFORE UPDATE OF manifest_hash ON agent_runs BEGIN SELECT RAISE(ABORT,'frozen'); END;
CREATE TRIGGER check_final BEFORE INSERT ON review_records WHEN NEW.decision!='rejected' BEGIN
  SELECT RAISE(ABORT,'decision mismatch') WHERE (NEW.decision='as_is') != (NEW.final_hash=(
    SELECT d.body_hash FROM review_packages p JOIN draft_artifacts d ON p.artifact_id=d.id WHERE p.id=NEW.package_id));
END;
CREATE TRIGGER no_blind_retry BEFORE UPDATE OF state ON communications
  WHEN (OLD.state='unknown' AND NEW.state NOT IN ('accepted','not_sent'))
    OR (OLD.state='sending' AND NEW.state NOT IN ('accepted','unknown','not_sent'))
    OR OLD.state IN ('accepted','cancelled')
    OR (NEW.state='sending' AND OLD.state!='queued')
    OR (NEW.state='queued' AND OLD.state!='not_sent')
  BEGIN SELECT RAISE(ABORT,'delivery not confirmed safe'); END;
PRAGMA user_version=1;
