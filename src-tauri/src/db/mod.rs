//! The local SQLite database: schema, migrations and every query.
//!
//! Queries are grouped by what they store. Everything is re-exported here, so
//! callers use `db::name` whichever file a query lives in.

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use sha2::{Digest, Sha256};
use time::Duration;
use url::Url;
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::models::*;
use crate::safety::FetchResult;

mod accounts;
mod cache;
mod evidence;
mod export;
mod jobs;
mod plays;
mod search_runs;
pub(crate) mod verification;

pub use accounts::*;
pub use cache::*;
pub use evidence::*;
pub use export::*;
pub use jobs::*;
pub use plays::*;
pub use search_runs::*;

pub(super) type SearchRunDbRow = (
    String,
    String,
    Option<String>,
    String,
    i64,
    i64,
    i64,
    String,
    i64,
    i64,
    i64,
    i64,
    i64,
    String,
    String,
    Option<String>,
    Option<String>,
);

pub(super) type DiscoveryContextDbRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    Option<i64>,
    Option<String>,
);

pub struct SearchRunAccountUpdate<'a> {
    pub state: &'a str,
    pub score: Option<i64>,
    pub confidence: &'a str,
    pub rejection_reasons: &'a [String],
    pub features: &'a [FitFeature],
    pub assessment: Option<&'a FitAssessment>,
    pub rank: Option<i64>,
    pub result_tier: &'a str,
}

/// The schema version this build reads and writes, stored in SQLite's
/// `user_version`. Raise it by adding a migration to [`MIGRATIONS`].
const SCHEMA_VERSION: i64 = 5;

/// One step from the previous schema version to `version`.
struct Migration {
    version: i64,
    /// Whether the step runs inside a transaction. The baseline does not: it
    /// sets the journal mode, which SQLite refuses inside one, and each of its
    /// statements is safe to repeat if it is interrupted.
    transactional: bool,
    run: fn(&Connection) -> AppResult<()>,
}

/// Every schema change, in order. A database is brought forward one step at a
/// time and its version recorded after each, so a step runs exactly once.
const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        transactional: false,
        run: baseline,
    },
    Migration {
        version: 2,
        transactional: true,
        run: |connection| {
            evidence::migrate_evidence_v2(connection)?;
            connection.execute_batch(include_str!("../../migrations/004_projects.sql"))?;
            Ok(())
        },
    },
    Migration {
        version: 3,
        transactional: true,
        run: |connection| {
            connection.execute_batch(include_str!("../../migrations/005_discovery.sql"))?;
            Ok(())
        },
    },
    Migration {
        version: 4,
        transactional: true,
        run: |connection| {
            connection.execute_batch(include_str!("../../migrations/006_verification.sql"))?;
            Ok(())
        },
    },
    Migration {
        version: 5,
        transactional: true,
        run: |connection| {
            connection.execute_batch(include_str!("../../migrations/007_reviews.sql"))?;
            Ok(())
        },
    },
];

// Reuse compiled statements across the thousands of writes in a batch.
fn cached_write(c: &Connection, sql: &str, args: impl rusqlite::Params) -> rusqlite::Result<usize> {
    c.prepare_cached(sql)?.execute(args)
}

pub fn open(path: &Path) -> AppResult<Connection> {
    crate::private_storage::database(path)?;
    let connection = Connection::open(path)?;
    connection.set_prepared_statement_cache_capacity(48);
    connection.busy_timeout(std::time::Duration::from_secs(5))?;
    // Per-connection settings. These were once set only by the first schema
    // script, which ran on every open; now that it runs once, they are set here.
    connection.pragma_update(None, "journal_mode", "WAL")?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    connection.pragma_update(None, "cache_size", -16384)?;
    migrate(&connection)?;
    purge_page_cache(&connection)?;
    Ok(connection)
}

fn schema_version(connection: &Connection) -> AppResult<i64> {
    Ok(connection.query_row("PRAGMA user_version", [], |row| row.get(0))?)
}

fn migrate(connection: &Connection) -> AppResult<()> {
    let version = schema_version(connection)?;
    if version > SCHEMA_VERSION {
        return Err(AppError::Message(format!(
            "This database was written by a newer version of the app (schema {version}; this build reads up to {SCHEMA_VERSION}). Update the app to open it."
        )));
    }
    for migration in MIGRATIONS.iter().filter(|step| step.version > version) {
        if migration.transactional {
            connection.execute_batch("BEGIN IMMEDIATE")?;
            let outcome = (migration.run)(connection).and_then(|()| {
                Ok(connection.pragma_update(None, "user_version", migration.version)?)
            });
            match outcome {
                Ok(()) => connection.execute_batch("COMMIT")?,
                Err(error) => {
                    let _ = connection.execute_batch("ROLLBACK");
                    return Err(error);
                }
            }
        } else {
            (migration.run)(connection)?;
            connection.pragma_update(None, "user_version", migration.version)?;
        }
    }
    Ok(())
}

/// Schema version 1: everything up to the first versioned release.
///
/// Before versions were recorded, each open re-ran the schema scripts and
/// probed for columns to add. Those steps are kept here unchanged, so a
/// database from any earlier build arrives at the same schema as a new one.
/// They used to run on every start; they now run once.
fn baseline(connection: &Connection) -> AppResult<()> {
    connection.execute_batch(include_str!("../../migrations/001_init.sql"))?;
    connection.execute_batch(include_str!("../../migrations/002_prompt_first.sql"))?;
    connection.execute_batch(include_str!("../../migrations/003_page_cache.sql"))?;
    if !table_has_column(connection, "evidence", "quality_flags")? {
        connection.execute(
            "ALTER TABLE evidence ADD COLUMN quality_flags TEXT NOT NULL DEFAULT '[]'",
            [],
        )?;
    }
    // The FTS5 index was written on every evidence insert but never queried:
    // there is no MATCH anywhere in the codebase. It was a write tax on the
    // hottest insert path and could silently desync, since a contentless FTS5
    // table gets no ON DELETE CASCADE.
    connection.execute_batch("DROP TABLE IF EXISTS evidence_fts;")?;
    migrate_search_progress_schema(connection)?;
    migrate_quality_first_schema(connection)?;
    migrate_prompt_first_data(connection)?;
    if !table_has_column(connection, "search_runs", "reuse_from")? {
        // A re-score run reuses the candidate list of this earlier run.
        connection.execute("ALTER TABLE search_runs ADD COLUMN reuse_from TEXT", [])?;
    }
    Ok(())
}

pub(super) fn table_has_column(
    connection: &Connection,
    table: &str,
    column: &str,
) -> AppResult<bool> {
    let mut statement = connection.prepare(&format!("PRAGMA table_info({table})"))?;
    let columns = statement.query_map([], |row| row.get::<_, String>(1))?;
    Ok(columns
        .collect::<Result<Vec<_>, _>>()?
        .iter()
        .any(|candidate| candidate == column))
}

pub(super) fn migrate_search_progress_schema(connection: &Connection) -> AppResult<()> {
    if !table_has_column(connection, "search_runs", "progress_percent")? {
        connection.execute(
            "ALTER TABLE search_runs ADD COLUMN progress_percent INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    if !table_has_column(connection, "search_runs", "progress_stage")? {
        connection.execute(
            "ALTER TABLE search_runs ADD COLUMN progress_stage TEXT NOT NULL DEFAULT 'Queued'",
            [],
        )?;
    }
    connection.execute(
        "UPDATE search_runs SET progress_percent=100,progress_stage='Complete' WHERE status='complete' AND progress_percent<100",
        [],
    )?;
    Ok(())
}

pub(super) fn migrate_quality_first_schema(connection: &Connection) -> AppResult<()> {
    let initializing_library = !table_has_column(connection, "accounts", "saved_at")?;
    for (column, definition) in [
        ("saved_at", "TEXT"),
        ("favorited_at", "TEXT"),
        ("trashed_at", "TEXT"),
    ] {
        if !table_has_column(connection, "accounts", column)? {
            connection.execute(
                &format!("ALTER TABLE accounts ADD COLUMN {column} {definition}"),
                [],
            )?;
        }
    }
    for (column, definition) in [
        ("candidate_count", "INTEGER NOT NULL DEFAULT 0"),
        ("researched_count", "INTEGER NOT NULL DEFAULT 0"),
        ("strong_count", "INTEGER NOT NULL DEFAULT 0"),
        ("near_match_count", "INTEGER NOT NULL DEFAULT 0"),
        ("warnings_json", "TEXT NOT NULL DEFAULT '[]'"),
    ] {
        if !table_has_column(connection, "search_runs", column)? {
            connection.execute(
                &format!("ALTER TABLE search_runs ADD COLUMN {column} {definition}"),
                [],
            )?;
        }
    }
    let adding_assessment_flag =
        !table_has_column(connection, "search_run_accounts", "assessment_ok")?;
    for (column, definition) in [
        ("assessment_json", "TEXT"),
        ("rank", "INTEGER"),
        ("result_tier", "TEXT NOT NULL DEFAULT 'near_match'"),
        // Precomputed from assessment_json at write time so ranking never has
        // to parse JSON. Ranking runs once per batch over the whole pool, so a
        // per-row parse there is quadratic in the candidate count.
        ("assessment_ok", "INTEGER NOT NULL DEFAULT 0"),
    ] {
        if !table_has_column(connection, "search_run_accounts", column)? {
            connection.execute(
                &format!("ALTER TABLE search_run_accounts ADD COLUMN {column} {definition}"),
                [],
            )?;
        }
    }
    if adding_assessment_flag {
        backfill_assessment_ok(connection)?;
    }
    for (column, definition) in [
        ("progress_percent", "INTEGER NOT NULL DEFAULT 0"),
        ("progress_stage", "TEXT NOT NULL DEFAULT 'Queued'"),
        ("request_json", "TEXT"),
    ] {
        if !table_has_column(connection, "jobs", column)? {
            connection.execute(
                &format!("ALTER TABLE jobs ADD COLUMN {column} {definition}"),
                [],
            )?;
        }
    }
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS discovery_cache (
           cache_key TEXT PRIMARY KEY,
           source TEXT NOT NULL,
           payload_json TEXT NOT NULL,
           fetched_at TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS source_backoff (
           source TEXT PRIMARY KEY,
           not_before TEXT NOT NULL,
           last_error TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_accounts_library ON accounts(trashed_at,saved_at,favorited_at);",
    )?;
    if initializing_library {
        connection.execute("UPDATE accounts SET saved_at=created_at", [])?;
        connection.execute(
            "UPDATE search_run_accounts SET assessment_json=(SELECT assessment_json FROM packages WHERE packages.account_id=search_run_accounts.account_id) WHERE assessment_json IS NULL",
            [],
        )?;
    }
    connection.execute(
        "UPDATE search_run_accounts SET result_tier=CASE WHEN state='qualified' THEN 'near_match' ELSE 'excluded' END WHERE result_tier NOT IN ('strong','near_match','excluded') OR result_tier IS NULL",
        [],
    )?;
    if initializing_library {
        let mut statement = connection.prepare("SELECT id,brief_id,result_limit FROM search_runs WHERE status='complete' AND brief_id IS NOT NULL")?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        let historical = rows.collect::<Result<Vec<_>, _>>()?;
        drop(statement);
        for (run_id, brief_id, limit) in historical {
            if let Ok(brief) = get_search_brief(connection, &brief_id) {
                let _ = finalize_search_ranking(
                    connection,
                    &run_id,
                    brief.qualification_threshold,
                    brief.quality_band,
                    limit,
                );
            }
        }
    }
    connection.execute(
        "DELETE FROM search_briefs WHERE approved=0 AND NOT EXISTS(SELECT 1 FROM search_runs WHERE search_runs.brief_id=search_briefs.id)",
        [],
    )?;
    Ok(())
}

/// Does this assessment clear the non-numeric half of the strong-match bar?
///
/// Split out so it is computed once when a candidate is scored rather than on
/// every ranking pass.
pub(super) fn assessment_is_promotable(assessment: &FitAssessment) -> bool {
    assessment
        .hard_gates
        .iter()
        .all(|gate| gate.status == "pass")
        && !assessment.reasons.is_empty()
}

/// One-time pass to populate `assessment_ok` for rows written before the
/// column existed. Bounded by existing data and only runs on the migration.
pub(super) fn backfill_assessment_ok(connection: &Connection) -> AppResult<()> {
    let rows = {
        let mut statement = connection.prepare(
            "SELECT search_run_id,account_id,assessment_json FROM search_run_accounts WHERE assessment_json IS NOT NULL",
        )?;
        let mapped = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        mapped.collect::<Result<Vec<_>, _>>()?
    };
    for (run_id, account_id, json) in rows {
        let promotable = serde_json::from_str::<FitAssessment>(&json)
            .map(|assessment| assessment_is_promotable(&assessment))
            .unwrap_or(false);
        connection.execute(
            "UPDATE search_run_accounts SET assessment_ok=?3 WHERE search_run_id=?1 AND account_id=?2",
            params![run_id, account_id, i64::from(promotable)],
        )?;
    }
    Ok(())
}

pub(super) fn migrate_prompt_first_data(connection: &Connection) -> AppResult<()> {
    let has_profile: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM offer_profile WHERE id='active')",
        [],
        |row| row.get(0),
    )?;
    if !has_profile {
        if let Some(play) = load_sales_play(connection)? {
            save_offer_profile(connection, OfferProfile::from(&play))?;
        }
    }
    let account_count: i64 =
        connection.query_row("SELECT count(*) FROM accounts", [], |row| row.get(0))?;
    let run_count: i64 =
        connection.query_row("SELECT count(*) FROM search_runs", [], |row| row.get(0))?;
    if account_count > 0 && run_count == 0 {
        let timestamp = now();
        connection.execute(
            "INSERT INTO search_runs(id,query,status,progress_completed,progress_total,result_limit,prompt_version,started_at,completed_at)
             VALUES('legacy-import','Existing accounts imported before prompt-first search','complete',?1,?1,?1,'legacy',?2,?2)",
            params![account_count, timestamp],
        )?;
        connection.execute(
            "INSERT OR IGNORE INTO search_run_accounts(search_run_id,account_id,state,discovery_source,discovery_reason,evidence_confidence,created_at,updated_at)
             SELECT 'legacy-import',id,CASE WHEN status='qualified' THEN 'qualified' WHEN status='failed' THEN 'failed' ELSE 'needs_review' END,
                    'legacy','Existing local account; original discovery query was not recorded.','unknown',?1,?1 FROM accounts",
            params![timestamp],
        )?;
    }
    Ok(())
}

pub fn now() -> String {
    crate::dates::stamp(time::OffsetDateTime::now_utc())
}

pub fn normalize_domain(value: &str) -> Option<String> {
    let trimmed = value.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        return None;
    }
    let candidate = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("https://{trimmed}")
    };
    let host = Url::parse(&candidate)
        .ok()?
        .host_str()?
        .to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    if host == "localhost" || !host.contains('.') {
        return None;
    }
    Some(psl::domain_str(&host).unwrap_or(&host).to_string())
}

pub fn normalize_email(value: &str) -> Option<String> {
    let email = value.trim().to_ascii_lowercase();
    let mut pieces = email.split('@');
    let local = pieces.next()?;
    let domain = pieces.next()?;
    if pieces.next().is_some()
        || local.is_empty()
        || !domain.contains('.')
        || email.chars().any(char::is_whitespace)
    {
        None
    } else {
        Some(email)
    }
}

/// Normalize a website URL supplied by a source or a user, rejecting anything
/// that is not a public web address.
///
/// Delegates the host checks to `safety::validate_url` so a private or
/// loopback address cannot be stored as a company website. Previously this only
/// checked scheme, credentials, and port, so `http://127.0.0.1/admin` from an
/// OpenStreetMap `website` tag, an imported CSV, or a reference-data record was
/// accepted as an account's site. The crawler would still refuse to fetch it,
/// but it had no business being saved as an identity in the first place.
pub fn normalize_public_url(value: &str) -> Option<String> {
    let mut url = Url::parse(value.trim()).ok()?;
    if crate::safety::validate_url(&url).is_err() || normalize_domain(value).is_none() {
        return None;
    }
    url.set_fragment(None);
    Some(url.to_string())
}

pub fn normalize_us_phone(value: &str) -> Option<String> {
    // Keep the dialing extension in the stable contact value. Flattening
    // it into the subscriber digits can silently select a different route.
    static LINE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)^([+0-9 ().-]+?)(?:(?:;ext=|[, ]*(?:ext(?:ension)?\.?|x)[:. ]*)([0-9]{1,8}))?$",
        )
        .unwrap()
    });
    let line = LINE.captures(value.trim())?;
    let digits: String = line[1].chars().filter(char::is_ascii_digit).collect();
    let mut normalized = match digits.len() {
        10 => format!("+1{digits}"),
        11 if digits.starts_with('1') => format!("+{digits}"),
        _ => return None,
    };
    if let Some(ext) = line.get(2) {
        normalized.push_str(";ext=");
        normalized.push_str(ext.as_str());
    }
    Some(normalized)
}

pub fn score_label(score: i64) -> &'static str {
    match score {
        75.. => "Strong fit",
        55..=74 => "Promising",
        35..=54 => "Weak fit",
        _ => "Low fit",
    }
}

#[cfg(test)]
pub(crate) mod tests;
