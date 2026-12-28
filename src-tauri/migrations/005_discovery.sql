-- A row belongs to a single audience in each pass. Original target wins
-- regardless of which source discovered the company first.
ALTER TABLE search_run_accounts ADD COLUMN related INTEGER NOT NULL DEFAULT 0 CHECK(related IN (0,1));
CREATE INDEX run_ranking ON search_run_accounts(search_run_id, related, state, assessment_ok, score DESC, created_at, account_id);
CREATE INDEX run_tier ON search_run_accounts(search_run_id, related, result_tier, rank, account_id);
CREATE INDEX account_runs ON search_run_accounts(account_id, search_run_id);
CREATE INDEX company_phone ON contacts(value, account_id);
CREATE INDEX company_name ON accounts(name COLLATE NOCASE, location);
CREATE INDEX worker_queue ON search_run_accounts(search_run_id, state, related, created_at, account_id);

-- Preserve branch and identity evidence without treating directory numbers
-- as verified outreach contacts.
CREATE TABLE discovery_locations (
 account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
 source_name TEXT NOT NULL,
 source_url TEXT NOT NULL,
 external_id TEXT,
 name_key TEXT NOT NULL,
 location TEXT,
 phone TEXT,
 PRIMARY KEY(account_id,source_name,source_url)
);
CREATE INDEX match_phone ON discovery_locations(name_key,phone);
CREATE INDEX match_place ON discovery_locations(name_key,location);
CREATE INDEX match_record ON discovery_locations(source_name,external_id);

-- Cover the stage counters without loading evidence JSON or account pages.
CREATE INDEX run_stage_totals ON search_run_accounts(search_run_id,related,state,result_tier,assessment_ok,evidence_confidence,score);
CREATE INDEX hidden_accounts ON accounts(id) WHERE trashed_at IS NOT NULL OR status='suppressed';
CREATE INDEX passed_accounts ON prospect_notes(account_id) WHERE decision='pass';
