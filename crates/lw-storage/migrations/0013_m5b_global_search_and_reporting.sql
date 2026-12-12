-- case_segments already stores the immutable, bounded private chunks.
CREATE VIRTUAL TABLE case_file_chunks USING fts5(body, tokenize='lw_zh_v1');
CREATE VIRTUAL TABLE matter_fts USING fts5(title,counterparty,requester,progress, tokenize='lw_zh_v1');
INSERT INTO case_file_chunks(rowid,body) SELECT rowid,body FROM case_segments;
INSERT INTO matter_fts(rowid,title,counterparty,requester,progress)
 SELECT rowid,title,counterparty,requester,json_extract(confirmed_fields,'$.progress') FROM legal_matters;
CREATE TRIGGER chunk_insert AFTER INSERT ON case_segments BEGIN
 INSERT INTO case_file_chunks(rowid,body) VALUES(new.rowid,new.body);
END;
CREATE TRIGGER chunk_change AFTER UPDATE ON case_segments BEGIN
 DELETE FROM case_file_chunks WHERE rowid=old.rowid;
 INSERT INTO case_file_chunks(rowid,body) VALUES(new.rowid,new.body);
END;
CREATE TRIGGER chunk_remove AFTER DELETE ON case_segments BEGIN
 DELETE FROM case_file_chunks WHERE rowid=old.rowid;
END;
CREATE TRIGGER matter_insert AFTER INSERT ON legal_matters BEGIN
 INSERT INTO matter_fts(rowid,title,counterparty,requester,progress)
 VALUES(new.rowid,new.title,new.counterparty,new.requester,json_extract(new.confirmed_fields,'$.progress'));
END;
CREATE TRIGGER matter_change AFTER UPDATE OF title,counterparty,requester,confirmed_fields ON legal_matters BEGIN
 DELETE FROM matter_fts WHERE rowid=old.rowid;
 INSERT INTO matter_fts(rowid,title,counterparty,requester,progress)
 VALUES(new.rowid,new.title,new.counterparty,new.requester,json_extract(new.confirmed_fields,'$.progress'));
END;
CREATE TRIGGER matter_remove AFTER DELETE ON legal_matters BEGIN
 DELETE FROM matter_fts WHERE rowid=old.rowid;
END;
CREATE INDEX period_activity ON case_lifecycle_events(at_ms,kind,matter_id);
CREATE INDEX period_intake ON legal_matters(owner,intake_at,state);
CREATE INDEX period_exports ON redline_exports(created_at,matter_id);
CREATE INDEX period_opinions ON local_opinions(replayed,created_at,run_id);
CREATE INDEX response_times ON communications(package_id,state,dispatched_at);
PRAGMA user_version = 13;
