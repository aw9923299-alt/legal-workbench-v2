ALTER TABLE redline_exports RENAME TO previous_exports;
CREATE TABLE redline_exports(
 id INTEGER PRIMARY KEY,version_id TEXT REFERENCES knowledge_versions,
 doc_hash BLOB NOT NULL REFERENCES blobs,table_hash BLOB NOT NULL REFERENCES blobs,
 display_name TEXT NOT NULL,applied INTEGER NOT NULL,skipped INTEGER NOT NULL,created_at INTEGER NOT NULL,
 matter_id TEXT REFERENCES legal_matters,case_file_id TEXT REFERENCES case_files,
 saved_hash BLOB REFERENCES blobs, CHECK((version_id IS NULL) != (case_file_id IS NULL)),
 FOREIGN KEY(matter_id,case_file_id) REFERENCES case_files(matter_id,file_id)
) STRICT;
INSERT INTO redline_exports(id,version_id,doc_hash,table_hash,display_name,applied,skipped,created_at)
 SELECT * FROM previous_exports;
DROP TABLE previous_exports;
CREATE TABLE delivery_links(
 review_package_id TEXT PRIMARY KEY REFERENCES review_packages,matter_id TEXT NOT NULL REFERENCES legal_matters,
 redline_export_id INTEGER REFERENCES redline_exports,copy_hash BLOB REFERENCES blobs,
 channel TEXT CHECK(channel IN ('wechat','email','offline_handoff')),recipient TEXT,description TEXT
) STRICT;
CREATE TABLE handoff_events(
 seq INTEGER PRIMARY KEY,comm_id TEXT NOT NULL REFERENCES communications,kind TEXT NOT NULL,
 note TEXT,at_ms INTEGER NOT NULL
) STRICT;
CREATE TRIGGER keep_link BEFORE UPDATE ON delivery_links BEGIN SELECT RAISE(ABORT,'frozen'); END;
CREATE TRIGGER keep_handoff BEFORE UPDATE ON handoff_events BEGIN SELECT RAISE(ABORT,'frozen'); END;
CREATE TRIGGER keep_handoff_history BEFORE DELETE ON handoff_events BEGIN SELECT RAISE(ABORT,'history'); END;
CREATE TRIGGER manual_only BEFORE INSERT ON communications WHEN NEW.delivery_mode='feishu_api' AND EXISTS(
 SELECT 1 FROM delivery_links WHERE review_package_id=NEW.package_id AND (channel IS NOT NULL OR redline_export_id IS NOT NULL))
 BEGIN SELECT RAISE(ABORT,'manual only'); END;
CREATE TRIGGER parent_changed AFTER INSERT ON review_records WHEN NEW.purpose='internal' AND NEW.decision IN ('edited','rejected','needs_information')
 BEGIN INSERT INTO handoff_events(comm_id,kind,at_ms)
 SELECT c.id,'source_changed',NEW.decided_at FROM communications c JOIN review_packages p ON p.id=c.package_id WHERE c.state='queued' AND p.derived_from_package_id=NEW.package_id; END;
PRAGMA user_version = 9;
