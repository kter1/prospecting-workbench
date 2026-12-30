CREATE TABLE IF NOT EXISTS prospect_notes (
 account_id TEXT PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
 note TEXT NOT NULL DEFAULT '', decision TEXT NOT NULL DEFAULT '', reason TEXT NOT NULL DEFAULT '',
 follow_up TEXT, paused INTEGER NOT NULL DEFAULT 0, updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS search_schedules (
 brief_id TEXT PRIMARY KEY REFERENCES search_briefs(id) ON DELETE CASCADE,
 interval_hours INTEGER NOT NULL DEFAULT 0 CHECK(interval_hours IN (0,24,168)),
 watch_enabled INTEGER NOT NULL DEFAULT 1, next_run_at TEXT
);
CREATE TABLE IF NOT EXISTS watch_entries (
 brief_id TEXT NOT NULL REFERENCES search_briefs(id) ON DELETE CASCADE,
 account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
 run_id TEXT NOT NULL REFERENCES search_runs(id) ON DELETE CASCADE,
 tier TEXT NOT NULL, gap TEXT NOT NULL, next_check_at TEXT, attempts INTEGER NOT NULL DEFAULT 0,
 PRIMARY KEY(brief_id,account_id)
);
CREATE INDEX IF NOT EXISTS watch_due ON watch_entries(next_check_at);
CREATE TABLE IF NOT EXISTS activity (
 id TEXT PRIMARY KEY, account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
 run_id TEXT REFERENCES search_runs(id) ON DELETE CASCADE,
 detail TEXT NOT NULL, created_at TEXT NOT NULL, seen INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS draft_contexts (
 job_id TEXT PRIMARY KEY REFERENCES jobs(id) ON DELETE CASCADE,
 account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
 run_id TEXT, play_json TEXT NOT NULL, fingerprint TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS activity_inbox ON activity(seen,created_at);
