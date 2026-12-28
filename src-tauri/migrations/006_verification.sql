-- Preserve each provider's claims before grouping locations into operators.
CREATE TABLE business_observations (
 id TEXT PRIMARY KEY,
 account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
 source TEXT NOT NULL, record_key TEXT NOT NULL, observed_at TEXT NOT NULL,
 details_json TEXT NOT NULL, UNIQUE(account_id,source,record_key,observed_at)
);
CREATE INDEX observation_origin ON business_observations(source,record_key,observed_at);
CREATE INDEX observations_by_account ON business_observations(account_id,observed_at DESC);
CREATE TABLE contact_observations (
 account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
 value TEXT NOT NULL, evidence_id TEXT NOT NULL REFERENCES evidence(id) ON DELETE CASCADE,
 PRIMARY KEY(account_id,value,evidence_id)
);
CREATE INDEX observations_by_evidence ON contact_observations(evidence_id);
INSERT INTO contact_observations SELECT account_id,value,evidence_id FROM contacts;
CREATE TABLE operator_decisions (
 search_run_id TEXT NOT NULL REFERENCES search_runs(id) ON DELETE CASCADE,
 account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
 operator_id TEXT NOT NULL, group_key TEXT NOT NULL, state TEXT NOT NULL CHECK(state IN ('pending','provisional','confirmed','excluded')),
 reason TEXT NOT NULL, primary_contact_id TEXT, usable_json TEXT NOT NULL DEFAULT '{}',
 updated_at TEXT NOT NULL, revision INTEGER NOT NULL DEFAULT 1,
 PRIMARY KEY(search_run_id,account_id)
);
CREATE INDEX by_operator ON operator_decisions(search_run_id,operator_id,state);
CREATE INDEX by_group ON operator_decisions(search_run_id,group_key);
CREATE INDEX by_decision_account ON operator_decisions(account_id);
CREATE TABLE operator_history (
 search_run_id TEXT NOT NULL REFERENCES search_runs(id) ON DELETE CASCADE,
 account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
 revision INTEGER NOT NULL, operator_id TEXT NOT NULL, state TEXT NOT NULL,
 reason TEXT NOT NULL, updated_at TEXT NOT NULL,
 PRIMARY KEY(search_run_id,account_id,revision)
);
CREATE TRIGGER record_operator_history BEFORE UPDATE ON operator_decisions
WHEN old.revision <> new.revision
BEGIN
 INSERT INTO operator_history VALUES(old.search_run_id,old.account_id,old.revision,
 old.operator_id,old.state,old.reason,old.updated_at);
END;
