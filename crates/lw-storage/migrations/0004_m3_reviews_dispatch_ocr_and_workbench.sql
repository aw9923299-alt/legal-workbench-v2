-- Writer disables FK enforcement outside BEGIN IMMEDIATE, checks foreign_key_check before commit.
DROP TRIGGER check_final;
CREATE TABLE draft_artifacts_new (
  id TEXT PRIMARY KEY, origin TEXT NOT NULL DEFAULT 'agent' CHECK(origin IN ('agent','human')), run_id TEXT REFERENCES agent_runs, revision INTEGER NOT NULL CHECK(revision>0),
  body_hash BLOB NOT NULL REFERENCES blobs, CHECK(origin='human' OR run_id IS NOT NULL), UNIQUE(run_id,revision)
) STRICT;
INSERT INTO draft_artifacts_new(id,run_id,revision,body_hash) SELECT * FROM draft_artifacts;
DROP TABLE draft_artifacts;
ALTER TABLE draft_artifacts_new RENAME TO draft_artifacts;
CREATE TABLE review_packages_new (
  id TEXT PRIMARY KEY, artifact_id TEXT NOT NULL REFERENCES draft_artifacts,
  manifest_hash BLOB NOT NULL REFERENCES evidence_manifests, version INTEGER NOT NULL CHECK(version>0),
  purpose TEXT NOT NULL CHECK(purpose IN ('internal','external')), target_hash BLOB,
  derived_from_package_id TEXT REFERENCES review_packages(id),
  supersedes_package_id TEXT REFERENCES review_packages(id),
  target_json TEXT, CHECK((purpose='internal' AND target_json IS NULL) OR
    (purpose='external' AND target_json IS NOT NULL AND json_valid(target_json))),
  CHECK((purpose='internal' AND target_hash IS NULL) OR
        (purpose='external' AND target_hash IS NOT NULL AND length(target_hash)=32)),
  UNIQUE(id,purpose), UNIQUE(id,target_hash)
) STRICT;
INSERT INTO review_packages_new(id,artifact_id,manifest_hash,version,purpose,target_hash,target_json) SELECT *,CASE WHEN purpose='external' THEN '{"legacy":true}' END FROM review_packages;
DROP TABLE review_packages;
ALTER TABLE review_packages_new RENAME TO review_packages;
CREATE TABLE review_records_new (
  id TEXT PRIMARY KEY, package_id TEXT NOT NULL UNIQUE, purpose TEXT NOT NULL, actor TEXT NOT NULL, decided_at INTEGER NOT NULL,
  decision TEXT NOT NULL CHECK(decision IN ('as_is','edited','needs_information','rejected')),
  final_hash BLOB REFERENCES blobs, diff_summary TEXT, approval_hash BLOB, reason TEXT,
  CHECK(decision!='needs_information' OR (reason IS NOT NULL AND length(trim(reason))>0)),
  FOREIGN KEY(package_id,purpose) REFERENCES review_packages(id,purpose),
  CHECK((decision IN ('needs_information','rejected') AND final_hash IS NULL AND approval_hash IS NULL) OR
        (decision IN ('as_is','edited') AND final_hash IS NOT NULL AND approval_hash IS NOT NULL AND length(approval_hash)=32)),
  CHECK((decision='edited' AND diff_summary IS NOT NULL AND length(trim(diff_summary))>0)
        OR (decision!='edited' AND diff_summary IS NULL)),
  UNIQUE(id,package_id,purpose,approval_hash,final_hash)
) STRICT;
INSERT INTO review_records_new(id,package_id,purpose,actor,decided_at,decision,final_hash,diff_summary,approval_hash) SELECT * FROM review_records;
DROP TABLE review_records;
ALTER TABLE review_records_new RENAME TO review_records;
CREATE TABLE communications_new (
  id TEXT PRIMARY KEY, review_id TEXT NOT NULL UNIQUE, package_id TEXT NOT NULL, purpose TEXT NOT NULL CHECK(purpose='external'),
  approval_hash BLOB NOT NULL, final_hash BLOB NOT NULL, target_hash BLOB NOT NULL, receipt TEXT,
  delivery_mode TEXT NOT NULL DEFAULT 'feishu_api' CHECK(delivery_mode IN ('manual_handoff','feishu_api')),
  auth_method TEXT CHECK(auth_method IN ('touch_id','device_password','test_mock','device_owner')),
  reconciliation_note TEXT, dispatched_at INTEGER, reconciled_at INTEGER, archived_at INTEGER,
  state TEXT NOT NULL CHECK(state IN ('queued','sending','accepted','unknown','not_sent','cancelled')),
  FOREIGN KEY(review_id,package_id,purpose,approval_hash,final_hash)
    REFERENCES review_records(id,package_id,purpose,approval_hash,final_hash),
  FOREIGN KEY(package_id,target_hash) REFERENCES review_packages(id,target_hash)
) STRICT;
INSERT INTO communications_new(id,review_id,package_id,purpose,approval_hash,final_hash,target_hash,receipt,state) SELECT * FROM communications;
DROP TABLE communications;
ALTER TABLE communications_new RENAME TO communications;
CREATE TABLE message_attachments_new(
 identity_id BLOB NOT NULL,message_id TEXT NOT NULL,revision INTEGER NOT NULL,attachment_id TEXT NOT NULL,import_source TEXT NOT NULL DEFAULT 'feishu_personal' CHECK(import_source IN ('feishu_personal','manual_local_bind')),
 manual_bound_at INTEGER, file_key TEXT NOT NULL,filename TEXT NOT NULL,
 download_state TEXT NOT NULL CHECK(download_state IN ('pending','ready','failed','manual_import_required')),blob_hash BLOB REFERENCES blobs,excerpt TEXT,
 analysis_authorized INTEGER NOT NULL DEFAULT 0 CHECK(analysis_authorized IN (0,1)),auth_version INTEGER NOT NULL DEFAULT 1,
 PRIMARY KEY(identity_id,message_id,revision,attachment_id),
 FOREIGN KEY(identity_id,message_id,revision) REFERENCES messages ON DELETE CASCADE
) STRICT;
INSERT INTO message_attachments_new(identity_id,message_id,revision,attachment_id,file_key,filename,download_state,blob_hash,excerpt,analysis_authorized,auth_version) SELECT * FROM message_attachments;
DROP TABLE message_attachments;
ALTER TABLE message_attachments_new RENAME TO message_attachments;
CREATE TRIGGER immutable_review BEFORE UPDATE ON review_records BEGIN SELECT RAISE(ABORT,'reviewed'); END;
CREATE TRIGGER keep_review BEFORE DELETE ON review_records BEGIN SELECT RAISE(ABORT,'reviewed'); END;
CREATE TRIGGER frozen_package BEFORE UPDATE ON review_packages BEGIN SELECT RAISE(ABORT,'frozen'); END;
CREATE TRIGGER IF NOT EXISTS pin_run BEFORE UPDATE OF manifest_hash ON agent_runs BEGIN SELECT RAISE(ABORT,'frozen'); END;
CREATE TRIGGER check_final BEFORE INSERT ON review_records WHEN NEW.decision IN ('edited','as_is') BEGIN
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

UPDATE message_attachments SET download_state='manual_import_required',analysis_authorized=0 WHERE download_state!='ready';
CREATE TRIGGER checked_target BEFORE INSERT ON communications WHEN NOT EXISTS(
 SELECT 1 FROM review_packages WHERE id=NEW.package_id AND target_hash=lw_sha256(target_json))
 BEGIN SELECT RAISE(ABORT,'missing target'); END;
CREATE TRIGGER target_binding BEFORE INSERT ON review_packages WHEN NEW.purpose='external' AND
  (lw_sha256(NEW.target_json) IS NOT NEW.target_hash OR json_extract(NEW.target_json,'$.name') IS NULL
   OR json_extract(NEW.target_json,'$.tail') IS NULL OR json_extract(NEW.target_json,'$.kind') IS NULL
   OR json_extract(NEW.target_json,'$.target_type') IS NULL)
 BEGIN SELECT RAISE(ABORT,'target mismatch'); END;
CREATE TRIGGER freeze_artifact BEFORE UPDATE ON draft_artifacts BEGIN SELECT RAISE(ABORT,'frozen'); END;
CREATE TRIGGER no_parallel_resend BEFORE INSERT ON communications WHEN EXISTS(
 SELECT 1 FROM communications old WHERE old.target_hash=NEW.target_hash AND old.final_hash=NEW.final_hash
 AND old.state IN ('unknown','sending','queued'))
 BEGIN SELECT RAISE(ABORT,'unresolved delivery'); END;
CREATE TRIGGER frozen_delivery BEFORE UPDATE OF review_id,package_id,approval_hash,final_hash,target_hash,delivery_mode ON communications BEGIN SELECT RAISE(ABORT,'frozen'); END;
CREATE TRIGGER keep_delivery BEFORE DELETE ON communications BEGIN SELECT RAISE(ABORT,'delivery history'); END;
CREATE TRIGGER reconcile_first BEFORE UPDATE OF state ON communications WHEN
 (OLD.state='unknown' AND length(trim(coalesce(NEW.reconciliation_note,'')))=0) OR OLD.state='not_sent'
 BEGIN SELECT RAISE(ABORT,'explicit reconciliation or new approval required'); END;
ALTER TABLE knowledge_versions ADD COLUMN low_confidence INTEGER NOT NULL DEFAULT 0 CHECK(low_confidence IN (0,1));
CREATE UNIQUE INDEX one_revision_successor ON review_packages(supersedes_package_id) WHERE supersedes_package_id IS NOT NULL;
ALTER TABLE legal_matters ADD COLUMN title TEXT NOT NULL DEFAULT '';
ALTER TABLE work_items ADD COLUMN label TEXT NOT NULL DEFAULT '';
ALTER TABLE work_items ADD COLUMN priority INTEGER NOT NULL DEFAULT 2 CHECK(priority BETWEEN 1 AND 3);
CREATE TABLE matter_update_proposals(
 id TEXT PRIMARY KEY, candidate_id TEXT NOT NULL REFERENCES message_candidates, matter_id TEXT NOT NULL REFERENCES legal_matters,
 base_version INTEGER NOT NULL, changes TEXT NOT NULL CHECK(json_valid(changes)), state TEXT NOT NULL DEFAULT 'pending'
 CHECK(state IN ('pending','approved','partially_approved','rejected','superseded','closed')), version INTEGER NOT NULL DEFAULT 1
) STRICT;
CREATE TABLE work_item_dependencies(
 item TEXT NOT NULL, requires TEXT NOT NULL, matter_id TEXT NOT NULL,PRIMARY KEY(item,requires),
 FOREIGN KEY(item,matter_id) REFERENCES work_items(id,matter_id),FOREIGN KEY(requires,matter_id) REFERENCES work_items(id,matter_id)
) STRICT;
CREATE TRIGGER dag BEFORE INSERT ON work_item_dependencies BEGIN
 SELECT RAISE(ABORT,'cycle') WHERE EXISTS(WITH RECURSIVE parents(id) AS
 (SELECT NEW.requires UNION SELECT requires FROM work_item_dependencies JOIN parents ON item=id)
 SELECT 1 FROM parents WHERE id=NEW.item);
 SELECT RAISE(ABORT,'closed') WHERE EXISTS(SELECT 1 FROM work_items WHERE id IN (NEW.item,NEW.requires) AND state='done');
END;
CREATE TRIGGER lock_edge BEFORE UPDATE ON work_item_dependencies BEGIN SELECT RAISE(ABORT,'immutable edge'); END;
CREATE TRIGGER block_item AFTER INSERT ON work_item_dependencies BEGIN UPDATE work_items SET state='blocked',version=version+1 WHERE id=NEW.item; END;
CREATE TRIGGER resolve_first BEFORE UPDATE OF state ON work_items WHEN NEW.state!='blocked' AND
 ((OLD.state='blocked' AND NEW.state='done') OR EXISTS(SELECT 1 FROM work_item_dependencies d JOIN work_items w ON w.id=d.requires WHERE d.item=OLD.id AND w.state!='done'))
 BEGIN SELECT RAISE(ABORT,'resolve then resume'); END;
CREATE TABLE work_item_priority_confirmations(id INTEGER PRIMARY KEY, item TEXT NOT NULL REFERENCES work_items,priority INTEGER NOT NULL,actor TEXT NOT NULL,at_ms INTEGER NOT NULL) STRICT;
CREATE TABLE document_pages(blob_hash BLOB NOT NULL REFERENCES blobs,page_index INTEGER NOT NULL,width REAL NOT NULL,height REAL NOT NULL,
 extraction_kind TEXT NOT NULL CHECK(extraction_kind IN ('pdf_text','vision_ocr')),confidence REAL NOT NULL CHECK(confidence BETWEEN 0 AND 1),
 low_confidence INTEGER NOT NULL CHECK(low_confidence IN (0,1)),PRIMARY KEY(blob_hash,page_index)) STRICT;
CREATE TABLE document_bboxes(chunk_id TEXT PRIMARY KEY REFERENCES knowledge_chunks(chunk_id),blob_hash BLOB NOT NULL,page_index INTEGER NOT NULL,
 bboxes_json TEXT NOT NULL CHECK(json_valid(bboxes_json)),FOREIGN KEY(blob_hash,page_index) REFERENCES document_pages) STRICT;
CREATE TABLE message_spot_checks(id INTEGER PRIMARY KEY,identity_id BLOB NOT NULL,message_id TEXT NOT NULL,revision INTEGER NOT NULL,
 checked_at INTEGER NOT NULL, outcome TEXT NOT NULL CHECK(outcome IN ('manual','matched','changed','recalled')),scope_version INTEGER NOT NULL,
 FOREIGN KEY(identity_id,message_id,revision) REFERENCES messages ON DELETE CASCADE) STRICT;
CREATE TABLE triage(identity_id BLOB NOT NULL,message_id TEXT NOT NULL,revision INTEGER NOT NULL,candidate_id TEXT UNIQUE NOT NULL REFERENCES message_candidates,
 status TEXT NOT NULL,PRIMARY KEY(identity_id,message_id,revision),FOREIGN KEY(identity_id,message_id,revision) REFERENCES messages ON DELETE CASCADE) STRICT;
UPDATE legal_matters SET title=coalesce((SELECT json_extract(o.question_json,'$.matter') FROM local_opinions o JOIN review_packages p ON p.id=o.package_id JOIN evidence_manifests e ON e.digest=p.manifest_hash WHERE e.matter_id=legal_matters.id LIMIT 1),'');
CREATE TRIGGER immutable_opinion BEFORE UPDATE OF opinion_json,question_json,package_id,artifact_id ON local_opinions BEGIN SELECT RAISE(ABORT,'frozen'); END;
PRAGMA user_version = 4;
