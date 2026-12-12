CREATE TABLE run_coverage (
 run_id TEXT PRIMARY KEY REFERENCES agent_runs, matter_id TEXT NOT NULL REFERENCES legal_matters,
 matter_version INTEGER NOT NULL, selection_json TEXT NOT NULL CHECK(json_valid(selection_json)),
 coverage_json TEXT NOT NULL CHECK(json_valid(coverage_json)),
 facts_json TEXT NOT NULL CHECK(json_valid(facts_json))
) STRICT;
CREATE TRIGGER freeze_coverage BEFORE UPDATE ON run_coverage BEGIN SELECT RAISE(ABORT,'frozen run'); END;
-- Older excerpts at the legacy limit cannot establish completeness.
UPDATE message_attachments SET download_state='manual_import_required', analysis_authorized=0,
 auth_version=auth_version+1 WHERE length(excerpt)>=2048 AND download_state='ready';
PRAGMA user_version = 7;
