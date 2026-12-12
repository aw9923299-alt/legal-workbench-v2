CREATE TABLE engine_identity(
 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
 db_id BLOB UNIQUE NOT NULL CHECK(length(db_id)=32),
 checkpoint_dir TEXT, signing_key BLOB CHECK(length(signing_key)=32)
) STRICT;
INSERT INTO engine_identity(singleton,db_id) VALUES(1,randomblob(32));
CREATE TRIGGER permanent_db_id BEFORE UPDATE OF db_id,singleton ON engine_identity BEGIN SELECT RAISE(ABORT,'fixed identity'); END;
CREATE TRIGGER permanent_engine BEFORE DELETE ON engine_identity BEGIN SELECT RAISE(ABORT,'fixed identity'); END;
CREATE TRIGGER single_engine BEFORE INSERT ON engine_identity WHEN EXISTS(SELECT 1 FROM engine_identity) BEGIN SELECT RAISE(ABORT,'fixed identity'); END;
CREATE TRIGGER pinned_public_key BEFORE UPDATE OF signing_key ON engine_identity
 WHEN OLD.signing_key IS NOT NULL AND NEW.signing_key IS NOT OLD.signing_key
 BEGIN SELECT RAISE(ABORT,'pinned signing key'); END;
CREATE TABLE redline_exports(
 id INTEGER PRIMARY KEY, version_id TEXT NOT NULL REFERENCES knowledge_versions,
 doc_hash BLOB NOT NULL REFERENCES blobs, table_hash BLOB NOT NULL REFERENCES blobs,
 display_name TEXT NOT NULL, applied INTEGER NOT NULL, skipped INTEGER NOT NULL, created_at INTEGER NOT NULL
) STRICT;
CREATE TABLE backup_records(
 id INTEGER PRIMARY KEY, filename TEXT NOT NULL UNIQUE, created_at INTEGER NOT NULL, digest TEXT NOT NULL,
 managed INTEGER NOT NULL CHECK(managed IN(0,1)), removed_at INTEGER, verified_at INTEGER,
 file_hash BLOB NOT NULL CHECK(length(file_hash)=32), object_count INTEGER NOT NULL, head INTEGER NOT NULL
) STRICT;
CREATE TABLE ledger_checkpoints(
 seq INTEGER PRIMARY KEY REFERENCES audit_events(seq), at_ms INTEGER NOT NULL,
 checkpoint_hash BLOB CHECK(length(checkpoint_hash)=32), signed_json TEXT CHECK(json_valid(signed_json)),
 published INTEGER NOT NULL DEFAULT 0 CHECK(published IN(0,1)),
 CHECK(published=0 OR (signed_json IS NOT NULL AND checkpoint_hash IS NOT NULL))
) STRICT;
CREATE TRIGGER queue_checkpoint AFTER INSERT ON audit_events
 WHEN NEW.action IN ('review.as_is','review.edited','delivery.accepted','backup.created','checkpoint.manual')
 AND EXISTS(SELECT 1 FROM engine_identity WHERE checkpoint_dir IS NOT NULL)
 BEGIN INSERT INTO ledger_checkpoints(seq,at_ms) VALUES(NEW.seq,NEW.at_ms); END;
PRAGMA user_version = 5;
