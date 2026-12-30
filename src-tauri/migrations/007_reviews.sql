-- Search feedback stays private to the approved brief. The evidence and
-- automatic decisions remain intact, including when an edit is undone.
CREATE TABLE review_changes (
 id TEXT NOT NULL,
 brief_id TEXT NOT NULL REFERENCES search_briefs(id) ON DELETE CASCADE,
 account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
 action TEXT NOT NULL CHECK(action IN ('wrong_office','wrong_fit','same','separate')),
 before_json TEXT NOT NULL CHECK(json_valid(before_json)),
 created_at TEXT NOT NULL,
 undone_at TEXT,
 PRIMARY KEY(id,account_id)
);
CREATE UNIQUE INDEX active_review ON review_changes(brief_id,account_id) WHERE undone_at IS NULL;
CREATE VIEW review_holds AS
 SELECT r.id search_run_id,x.account_id,x.action,x.id,x.created_at
 FROM review_changes x JOIN search_runs r ON r.brief_id=x.brief_id WHERE x.undone_at IS NULL;
CREATE VIEW reviewed_operators AS
 SELECT d.search_run_id,d.account_id,
 CASE h.action WHEN 'same' THEN 'review:'||h.id WHEN 'separate' THEN d.account_id ELSE d.operator_id END operator_id,
 CASE WHEN h.action IN ('same','separate') THEN 'provisional' ELSE d.state END state
 FROM operator_decisions d LEFT JOIN review_holds h USING(search_run_id,account_id);
ALTER TABLE watch_entries ADD COLUMN last_attempt_at TEXT;
ALTER TABLE watch_entries ADD COLUMN next_source TEXT;
CREATE INDEX watch_by_run ON watch_entries(run_id,account_id);
