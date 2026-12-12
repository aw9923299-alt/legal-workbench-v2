CREATE TABLE redline_drafts (
 matter_id TEXT NOT NULL REFERENCES legal_matters,
 source_kind TEXT NOT NULL CHECK(source_kind IN ('case_file','knowledge')),
 source_id TEXT NOT NULL, edits_json TEXT NOT NULL CHECK(json_valid(edits_json) AND json_type(edits_json)='array'),
 author TEXT NOT NULL, updated_at INTEGER NOT NULL,
 PRIMARY KEY(matter_id,source_kind,source_id)
) STRICT;
-- Historical opinion_json is already immutable and covered by the opinion archive.
ALTER TABLE local_opinions ADD COLUMN product_version INTEGER NOT NULL DEFAULT 1 CHECK(product_version IN(1,2));
PRAGMA user_version = 11;
