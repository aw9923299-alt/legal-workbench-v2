-- Migration transaction and hash-chain append are owned by Store::open.
ALTER TABLE knowledge_versions ADD COLUMN category TEXT NOT NULL DEFAULT 'unknown'
 CHECK(category IN ('statute','company_policy','business_rule','contract_template','internal_precedent','unknown'));
ALTER TABLE knowledge_versions ADD COLUMN title TEXT NOT NULL DEFAULT '';
ALTER TABLE knowledge_versions ADD COLUMN source_filename TEXT NOT NULL DEFAULT '';
ALTER TABLE knowledge_versions ADD COLUMN supersedes_version_id TEXT REFERENCES knowledge_versions(id);
ALTER TABLE knowledge_versions ADD COLUMN tokenizer_version TEXT NOT NULL DEFAULT 'lw_zh_v1' CHECK(tokenizer_version='lw_zh_v1');
ALTER TABLE knowledge_versions ADD COLUMN authority_weight INTEGER GENERATED ALWAYS AS (
 CASE category WHEN 'statute' THEN 100 WHEN 'company_policy' THEN 80 WHEN 'business_rule' THEN 60
 WHEN 'contract_template' THEN 30 WHEN 'internal_precedent' THEN 20 ELSE 0 END) VIRTUAL;
ALTER TABLE knowledge_versions ADD COLUMN metadata_revision INTEGER NOT NULL DEFAULT 1;
ALTER TABLE knowledge_versions ADD COLUMN superseded_at INTEGER;
UPDATE knowledge_versions SET role='reference',pool=CASE WHEN pool='verified_current' THEN 'pending_lead' ELSE pool END;
CREATE TRIGGER category_insert BEFORE INSERT ON knowledge_versions BEGIN
 SELECT RAISE(ABORT,'invalid eligibility') WHERE NEW.role NOT IN ('formal','reference')
   OR (NEW.role='formal' AND NEW.category NOT IN ('statute','company_policy','business_rule'))
   OR NEW.pool='verified_current';
 SELECT RAISE(ABORT,'non-monotone series') WHERE EXISTS(
   SELECT 1 FROM knowledge_versions WHERE series=NEW.series AND revision>=NEW.revision);
 UPDATE knowledge_versions SET pool='historical_only',metadata_revision=metadata_revision+1
   WHERE series=NEW.series AND revision<NEW.revision AND pool!='historical_only';
END;
CREATE TRIGGER category_update BEFORE UPDATE ON knowledge_versions BEGIN
 SELECT RAISE(ABORT,'invalid eligibility') WHERE NEW.role NOT IN ('formal','reference')
   OR (NEW.role='formal' AND NEW.category NOT IN ('statute','company_policy','business_rule'))
   OR (OLD.category IN ('contract_template','internal_precedent') AND OLD.category!=NEW.category)
   OR NEW.series!=OLD.series OR NEW.revision!=OLD.revision OR NEW.blob_hash!=OLD.blob_hash
   OR (NEW.pool='verified_current' AND (NEW.role!='formal' OR NEW.available!=1
       OR NEW.valid_from IS NULL OR length(trim(coalesce(NEW.verified_by,'')))=0
       OR NEW.superseded_at IS NOT NULL OR EXISTS(
       SELECT 1 FROM knowledge_versions k WHERE k.series=NEW.series AND k.revision>NEW.revision)));
END;
CREATE INDEX kb_filter ON knowledge_versions(access_scope,subject,jurisdiction,available,pool,valid_from,valid_until);
CREATE TABLE knowledge_chunks(
 row_id INTEGER PRIMARY KEY,chunk_id TEXT UNIQUE NOT NULL,version_id TEXT NOT NULL REFERENCES knowledge_versions,
 chunk_index INTEGER NOT NULL,clause_path TEXT NOT NULL,paragraph_index INTEGER NOT NULL,
 byte_start INTEGER NOT NULL CHECK(byte_start>=0),byte_end INTEGER NOT NULL,
 text_content TEXT NOT NULL,text_sha256 BLOB NOT NULL CHECK(length(text_sha256)=32),
 token_estimate INTEGER NOT NULL CHECK(token_estimate>0),locator_json TEXT NOT NULL CHECK(json_valid(locator_json)),
 CHECK(byte_end>byte_start AND byte_end-byte_start=length(CAST(text_content AS BLOB))),
 UNIQUE(version_id,chunk_index),UNIQUE(version_id,chunk_id,byte_start,byte_end,text_sha256)
) STRICT;
CREATE INDEX paragraph_order ON knowledge_chunks(version_id,paragraph_index,chunk_index);
CREATE TRIGGER frozen_chunk BEFORE UPDATE ON knowledge_chunks BEGIN SELECT RAISE(ABORT,'frozen chunk'); END;
CREATE TRIGGER keep_chunk BEFORE DELETE ON knowledge_chunks BEGIN SELECT RAISE(ABORT,'frozen chunk'); END;
CREATE VIRTUAL TABLE knowledge_chunks_fts USING fts5(text_content,tokenize='lw_zh_v1');
CREATE TRIGGER index_chunk AFTER INSERT ON knowledge_chunks BEGIN
 INSERT INTO knowledge_chunks_fts(rowid,text_content) VALUES(NEW.row_id,NEW.text_content);
END;
CREATE TABLE knowledge_retrieval_audits(
 id INTEGER PRIMARY KEY,parameters_json TEXT NOT NULL CHECK(json_valid(parameters_json)),
 hit_count INTEGER NOT NULL,selected_count INTEGER NOT NULL,
 exclusions_json TEXT NOT NULL CHECK(json_valid(exclusions_json)),at_ms INTEGER NOT NULL
) STRICT;
CREATE TABLE opinion_contexts(
 manifest_hash BLOB PRIMARY KEY REFERENCES evidence_manifests,
 context_json TEXT NOT NULL CHECK(json_valid(context_json))
) STRICT;
CREATE TRIGGER immutable_context BEFORE UPDATE ON opinion_contexts BEGIN SELECT RAISE(ABORT,'frozen context'); END;
CREATE TRIGGER keep_context BEFORE DELETE ON opinion_contexts BEGIN SELECT RAISE(ABORT,'frozen context'); END;
CREATE TABLE local_opinions(
 artifact_id TEXT PRIMARY KEY REFERENCES draft_artifacts,run_id TEXT NOT NULL UNIQUE REFERENCES agent_runs,
 package_id TEXT NOT NULL UNIQUE REFERENCES review_packages,question_json TEXT NOT NULL CHECK(json_valid(question_json)),
 opinion_json TEXT NOT NULL CHECK(json_valid(opinion_json)),replayed INTEGER NOT NULL CHECK(replayed IN(0,1)),
 archived INTEGER NOT NULL DEFAULT 0 CHECK(archived IN(0,1)),created_at INTEGER NOT NULL,
 UNIQUE(artifact_id,run_id)
) STRICT;
CREATE TRIGGER frozen_opinion BEFORE UPDATE OF artifact_id,run_id,package_id,question_json,opinion_json,replayed,created_at ON local_opinions
 BEGIN SELECT RAISE(ABORT,'frozen opinion'); END;
CREATE TRIGGER keep_opinion BEFORE DELETE ON local_opinions BEGIN SELECT RAISE(ABORT,'frozen opinion'); END;
CREATE TABLE opinion_citations(
 artifact_id TEXT NOT NULL,run_id TEXT NOT NULL,version_id TEXT NOT NULL,chunk_id TEXT NOT NULL,
 byte_start INTEGER NOT NULL,byte_end INTEGER NOT NULL,text_sha256 BLOB NOT NULL,
 cited_pool TEXT NOT NULL CHECK(cited_pool IN ('verified_current','pending_lead','historical_only')),
 highlights_json TEXT NOT NULL CHECK(json_valid(highlights_json)),
 FOREIGN KEY(artifact_id,run_id) REFERENCES local_opinions(artifact_id,run_id),
 FOREIGN KEY(version_id,chunk_id,byte_start,byte_end,text_sha256)
   REFERENCES knowledge_chunks(version_id,chunk_id,byte_start,byte_end,text_sha256),
 PRIMARY KEY(artifact_id,chunk_id)
) STRICT;
CREATE INDEX impact_lookup ON opinion_citations(version_id,artifact_id);
CREATE TRIGGER frozen_citation BEFORE UPDATE ON opinion_citations BEGIN SELECT RAISE(ABORT,'frozen citation'); END;
CREATE TRIGGER keep_citation BEFORE DELETE ON opinion_citations BEGIN SELECT RAISE(ABORT,'frozen citation'); END;
PRAGMA user_version = 2;
