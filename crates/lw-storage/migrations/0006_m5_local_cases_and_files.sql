ALTER TABLE legal_matters ADD COLUMN source_channel TEXT CHECK(source_channel IN ('local','wechat','email','verbal','feishu'));
ALTER TABLE legal_matters ADD COLUMN intake_at INTEGER;
ALTER TABLE legal_matters ADD COLUMN updated_at INTEGER;
ALTER TABLE legal_matters ADD COLUMN requester TEXT;
ALTER TABLE legal_matters ADD COLUMN counterparty TEXT;
ALTER TABLE legal_matters ADD COLUMN category TEXT;
ALTER TABLE legal_matters ADD COLUMN risk_level TEXT;
ALTER TABLE legal_matters ADD COLUMN summary TEXT;
CREATE INDEX case_title_lookup ON legal_matters(owner,title);
CREATE TABLE case_files (
 file_id TEXT PRIMARY KEY, matter_id TEXT NOT NULL REFERENCES legal_matters,
 series_id TEXT NOT NULL, version_no INTEGER NOT NULL CHECK(version_no>0),
 filename TEXT NOT NULL, blob_hash BLOB NOT NULL REFERENCES blobs,
 parser_kind TEXT NOT NULL, page_count INTEGER, segment_count INTEGER NOT NULL CHECK(segment_count>0),
 analysis_authorized INTEGER NOT NULL DEFAULT 0 CHECK(analysis_authorized IN(0,1)),
 auth_version INTEGER NOT NULL DEFAULT 1, created_at INTEGER NOT NULL,
 UNIQUE(matter_id,series_id,version_no), UNIQUE(matter_id,file_id)
) STRICT;
CREATE TABLE case_segments (
 file_id TEXT NOT NULL REFERENCES case_files, ordinal INTEGER NOT NULL,
 body TEXT NOT NULL, locator TEXT NOT NULL CHECK(json_valid(locator)),
 PRIMARY KEY(file_id,ordinal)
) STRICT;
PRAGMA user_version = 6;
