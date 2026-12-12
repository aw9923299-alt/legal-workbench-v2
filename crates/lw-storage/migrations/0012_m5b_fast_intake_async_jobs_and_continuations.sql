CREATE TABLE opinion_jobs (
 job_id TEXT PRIMARY KEY REFERENCES jobs, run_id TEXT NOT NULL UNIQUE REFERENCES agent_runs,
 stage TEXT NOT NULL CHECK(stage IN ('preparing','running','validating','succeeded','failed','cancelled')),
 started_at INTEGER NOT NULL, finished_at INTEGER, stage_label TEXT NOT NULL,
 error_message TEXT NOT NULL DEFAULT '', preview_params_json TEXT NOT NULL CHECK(json_valid(preview_params_json)),
 supersedes_package_id TEXT REFERENCES review_packages
) STRICT;
CREATE UNIQUE INDEX pending_continuation ON opinion_jobs(supersedes_package_id)
 WHERE supersedes_package_id IS NOT NULL AND stage IN ('preparing','running','validating','succeeded');
CREATE INDEX recent_analyses ON opinion_jobs(started_at DESC);
ALTER TABLE run_coverage ADD COLUMN ranges_json TEXT CHECK(ranges_json IS NULL OR json_valid(ranges_json));
-- The existing unique successor index covers both internal and external packages.
ALTER TABLE review_packages ADD COLUMN version_no INTEGER GENERATED ALWAYS AS (version) VIRTUAL;
ALTER TABLE case_files ADD COLUMN source_kind TEXT NOT NULL DEFAULT 'local';
ALTER TABLE matter_update_proposals ADD COLUMN category TEXT GENERATED ALWAYS AS (json_extract(changes,'$.category')) VIRTUAL;
ALTER TABLE matter_update_proposals ADD COLUMN risk_level TEXT GENERATED ALWAYS AS (json_extract(changes,'$.risk_level')) VIRTUAL;
ALTER TABLE matter_update_proposals ADD COLUMN counterparty TEXT GENERATED ALWAYS AS (json_extract(changes,'$.counterparty')) VIRTUAL;
ALTER TABLE matter_update_proposals ADD COLUMN requester TEXT GENERATED ALWAYS AS (json_extract(changes,'$.requester')) VIRTUAL;
ALTER TABLE matter_update_proposals ADD COLUMN new_actions_json TEXT GENERATED ALWAYS AS (json_extract(changes,'$.new_actions')) VIRTUAL;
ALTER TABLE matter_update_proposals ADD COLUMN new_deadlines_json TEXT GENERATED ALWAYS AS (json_extract(changes,'$.new_deadlines')) VIRTUAL;
PRAGMA user_version = 12;
