CREATE INDEX cases_activity ON legal_matters(owner,updated_at DESC,id DESC);
CREATE INDEX cases_party ON legal_matters(owner,counterparty,requester);
CREATE INDEX cases_filters ON legal_matters(owner,state,category,risk_level,intake_at);
CREATE INDEX files_by_case ON case_files(matter_id,filename,series_id,version_no);
CREATE INDEX letters_by_case ON evidence_links(matter_id,message_id,revision);
CREATE INDEX approvals_state ON review_records(decision,package_id);
CREATE INDEX deliveries_state ON communications(state,package_id,dispatched_at);
CREATE INDEX knowledge_by_group ON knowledge_versions(category,pool,superseded_at,id);
PRAGMA user_version = 10;
