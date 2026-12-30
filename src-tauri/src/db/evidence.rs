//! Evidence, signals and contacts for an account, and the package that gathers them.

use super::*;

pub(super) fn migrate_evidence_v2(connection: &Connection) -> AppResult<()> {
    // SQLite cannot drop UNIQUE(domain) in-place. Keep the old, nullable
    // column empty to avoid rebuilding the parent of all the cascading FKs.
    connection.execute_batch(
        "ALTER TABLE accounts RENAME COLUMN domain TO legacy_domain;
         ALTER TABLE accounts ADD COLUMN domain TEXT;
         UPDATE accounts SET domain=legacy_domain,legacy_domain=NULL;
         CREATE INDEX idx_accounts_domain ON accounts(domain);
         CREATE INDEX idx_identity_record ON source_identities(source_name,source_external_id);
         CREATE INDEX idx_identity_url ON source_identities(source_name,source_record_url);
         ALTER TABLE evidence ADD COLUMN first_seen_at TEXT;
         ALTER TABLE evidence ADD COLUMN retired_at TEXT;
         UPDATE evidence SET first_seen_at=retrieved_at;
         ALTER TABLE page_cache ADD COLUMN tv_form TEXT;",
    )?;
    Ok(())
}

pub fn upsert_evidence(
    connection: &Connection,
    account_id: &str,
    source_url: &str,
    source_kind: &str,
    title: &str,
    excerpt: &str,
    confidence: &str,
) -> AppResult<String> {
    observe_evidence(
        connection,
        account_id,
        (source_url, source_kind),
        title,
        excerpt,
        confidence,
        None,
    )?
    .ok_or_else(|| AppError::Message("Unable to save current evidence.".into()))
}

/// A cached observation may supply a new excerpt for a new search rule,
/// but can never revalidate an existing citation or resurrect a withdrawal.
pub(super) fn observe_evidence(
    connection: &Connection,
    account_id: &str,
    source: (&str, &str),
    title: &str,
    excerpt: &str,
    confidence: &str,
    cached_at: Option<&str>,
) -> AppResult<Option<String>> {
    let (source_url, source_kind) = source;
    if let Some(cached) = cached_at {
        // A provider can replay an older snapshot under a different cache
        // key. Never re-introduce a superseded route, even when the excerpt
        // is unchanged and only the on-record phone number changed.
        if connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM evidence
                WHERE account_id=?1 AND source_url=?2 AND source_kind=?3
                  AND julianday(COALESCE(retired_at,retrieved_at))>julianday(?4))",
            params![account_id, source_url, source_kind, cached],
            |row| row.get::<_, bool>(0),
        )? {
            return Ok(None);
        }
    }
    let clean_excerpt: String = excerpt.chars().take(500).collect();
    // Form markup is evidence distinct from the same sentence in plain text.
    // Keep legacy hashes for ordinary excerpts to preserve existing citations.
    let mut digest = Sha256::new();
    if matches!(
        source_kind,
        "tv_form"
            | "tv_policy"
            | "size_excerpt"
            | "contact_record"
            | "verified_phone_record"
            | "verified_fit_record"
    ) {
        digest.update(source_kind.as_bytes());
        digest.update([0]);
    }
    digest.update(clean_excerpt.as_bytes());
    let content_hash = format!("{:x}", digest.finalize());
    let timestamp = cached_at.map(str::to_owned).unwrap_or_else(now);
    let id = Uuid::new_v4().to_string();
    cached_write(connection,
        "INSERT INTO evidence(id,account_id,source_url,source_kind,title,excerpt,retrieved_at,first_seen_at,content_hash,confidence,freshness)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?7,?8,?9,'fresh')
         ON CONFLICT(account_id,source_url,content_hash) DO UPDATE SET
           first_seen_at=COALESCE(evidence.first_seen_at,evidence.retrieved_at),
           retrieved_at=excluded.retrieved_at, retired_at=NULL, confidence=excluded.confidence,
           quality_flags='[]',freshness='fresh'
         WHERE ?10 AND (evidence.retired_at IS NOT NULL OR evidence.retrieved_at<>excluded.retrieved_at)",
        params![id, account_id, source_url, source_kind, title, clean_excerpt, timestamp, content_hash, confidence,cached_at.is_none()],
    )?;
    Ok(connection.prepare_cached("SELECT id FROM evidence WHERE account_id=?1 AND source_url=?2 AND content_hash=?3 AND retired_at IS NULL")?.query_row(
        params![account_id,source_url,content_hash], |row|row.get(0)).optional()?)
}

/// Begin replacing one authoritative source inside the caller's transaction.
/// Its surviving facts will immediately regain the same IDs and first-seen
/// dates. A cached read, timeout, blocked page or unvisited URL never comes here.
pub(super) fn retire_source(
    connection: &Connection,
    account_id: &str,
    url: &str,
    record_kind: Option<&str>,
) -> AppResult<()> {
    cached_write(connection,
        "UPDATE evidence SET retired_at=?3
         WHERE account_id=?1 AND source_url=?2 AND retired_at IS NULL AND
          (source_kind=?4 OR (?4 IS NULL AND source_kind IN
          ('contact_page','company_page','company_news','careers_page','leadership_page',
           'rule_excerpt','persona_excerpt','technology_detected','contact_record','size_excerpt','tv_form','tv_policy')))",
        params![account_id,url,now(),record_kind],
    )?;
    // Derived rows must be rebuilt even if only a contact in the tail of a
    // long page changed, leaving the first 500 characters identical.
    // A withdrawn page must not discard a surviving independent citation.
    cached_write(connection,"UPDATE contacts AS c SET evidence_id=COALESCE((
        SELECT e.id FROM contact_observations o JOIN evidence e ON e.id=o.evidence_id
        WHERE o.account_id=c.account_id AND o.value=c.value AND e.retired_at IS NULL
        AND e.account_id=c.account_id ORDER BY e.source_kind LIKE '%_record',e.retrieved_at DESC,e.id LIMIT 1),c.evidence_id)
        WHERE c.account_id=?1 AND c.evidence_id IN (SELECT id FROM evidence WHERE account_id=?1 AND retired_at IS NOT NULL)",[account_id])?;
    for table in ["contacts", "signals"] {
        cached_write(connection,
            &format!("DELETE FROM {table} WHERE account_id=?1 AND evidence_id IN
                (SELECT id FROM evidence WHERE account_id=?1 AND source_url=?2 AND retired_at IS NOT NULL)"),
            params![account_id,url])?;
    }
    Ok(())
}

pub fn apply_crawl(
    connection: &Connection,
    account_id: &str,
    report: crate::research::CrawlReport,
) -> AppResult<()> {
    for url in &report.checked {
        retire_source(connection, account_id, url, None)?;
    }
    for fact in report.facts {
        let cached_at = report.cached.get(&fact.source_url).map(String::as_str);
        let Some(evidence_id) = observe_evidence(
            connection,
            account_id,
            (&fact.source_url, &fact.source_kind),
            &fact.title,
            &fact.excerpt,
            &fact.confidence,
            cached_at,
        )?
        else {
            continue;
        };
        if cached_at.is_none() {
            set_evidence_http_metadata(
                connection,
                &evidence_id,
                fact.etag.as_deref(),
                fact.modified_at.as_deref(),
            )?;
        }
        for (kind, value, confidence) in fact.contacts {
            add_contact(
                connection,
                account_id,
                &kind,
                &value,
                &evidence_id,
                &confidence,
            )?;
        }
        for (category, summary, confidence) in fact.signals {
            add_signal(
                connection,
                account_id,
                &category,
                &summary,
                &evidence_id,
                &confidence,
            )?;
        }
    }
    if !report.checked.is_empty() {
        mark_researched(connection, account_id)?;
    }
    update_quality_flags(connection, account_id)?;
    Ok(())
}

pub fn add_signal(
    connection: &Connection,
    account_id: &str,
    category: &str,
    summary: &str,
    evidence_id: &str,
    confidence: &str,
) -> AppResult<()> {
    // A careers page yields its opening text and, separately, the hiring line
    // inside it. Keep one: skip a summary that repeats, or is repeated by, a
    // signal already stored for this account and category.
    let summary_key = crate::matcher::normalized(summary);
    let mut statement =
        connection.prepare("SELECT summary FROM signals WHERE account_id=?1 AND category=?2")?;
    let repeats = statement
        .query_map(params![account_id, category], |row| row.get::<_, String>(0))?
        .filter_map(Result::ok)
        .map(|existing| crate::matcher::normalized(&existing))
        .any(|existing| existing.contains(&summary_key) || summary_key.contains(&existing));
    if repeats {
        return Ok(());
    }
    connection.execute(
        "INSERT OR IGNORE INTO signals(id,account_id,category,summary,evidence_id,confidence)
         VALUES(?1,?2,?3,?4,?5,?6)",
        params![
            Uuid::new_v4().to_string(),
            account_id,
            category,
            summary,
            evidence_id,
            confidence
        ],
    )?;
    Ok(())
}

pub fn set_evidence_http_metadata(
    connection: &Connection,
    evidence_id: &str,
    etag: Option<&str>,
    modified_at: Option<&str>,
) -> AppResult<()> {
    connection.execute(
        "UPDATE evidence SET etag=?2,modified_at=?3 WHERE id=?1",
        params![evidence_id, etag, modified_at],
    )?;
    Ok(())
}

pub fn add_contact(
    connection: &Connection,
    account_id: &str,
    kind: &str,
    value: &str,
    evidence_id: &str,
    confidence: &str,
) -> AppResult<()> {
    if !matches!(
        kind,
        "company_main" | "work_direct" | "role_email" | "work_email"
    ) {
        return Err(AppError::Message(
            "Unsupported contact classification.".into(),
        ));
    }
    let value = if kind.ends_with("email") {
        normalize_email(value)
    } else {
        normalize_us_phone(value)
    }
    .ok_or_else(|| AppError::Message("Contact value failed normalization.".into()))?;
    if cached_write(connection,"INSERT OR IGNORE INTO contact_observations(account_id,value,evidence_id)
        SELECT ?1,?2,id FROM evidence WHERE id=?3 AND account_id=?1 AND retired_at IS NULL",
        params![account_id,value,evidence_id])? == 0 && !connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM evidence WHERE id=?1 AND account_id=?2 AND retired_at IS NULL)",
        params![evidence_id,account_id], |r|r.get::<_,bool>(0))?{
          return Err(AppError::Message("Contact citation belongs to a different business or was withdrawn.".into()));
    }
    connection.execute(
        // A directory or imported value must not mask the original
        // citation when the official website publishes the same number.
        "INSERT INTO contacts(id,account_id,kind,value,evidence_id,confidence)
         VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(account_id,value) DO UPDATE SET evidence_id=excluded.evidence_id,
          confidence=excluded.confidence,kind=excluded.kind
         WHERE EXISTS (SELECT 1 FROM evidence old JOIN evidence fresh ON fresh.id=excluded.evidence_id
           WHERE old.id=contacts.evidence_id AND old.account_id=fresh.account_id
             AND (old.source_kind IN ('openstreetmap_record','user_import') OR (old.source_kind='verified_phone_record' AND fresh.source_kind<>'verified_phone_record'))
             AND fresh.source_kind NOT IN ('openstreetmap_record','user_import') AND fresh.retired_at IS NULL)",
        params![
            Uuid::new_v4().to_string(),
            account_id,
            kind,
            value,
            evidence_id,
            confidence
        ],
    )?;
    Ok(())
}

pub fn mark_researched(connection: &Connection, account_id: &str) -> AppResult<()> {
    let timestamp = now();
    connection.execute(
        "UPDATE accounts SET status=CASE WHEN status='suppressed' THEN status ELSE 'researched' END, researched_at=?2, updated_at=?2 WHERE id=?1",
        params![account_id, timestamp],
    )?;
    Ok(())
}

pub fn update_quality_flags(connection: &Connection, account_id: &str) -> AppResult<()> {
    let records = {
        let sql = format!(
            "SELECT id,source_kind,excerpt,{DERIVED_FRESHNESS} FROM evidence WHERE account_id=?1 AND retired_at IS NULL"
        );
        let mut statement = connection.prepare(&sql)?;
        let rows = statement.query_map(params![account_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    // Compiled once; this runs for every account touched by research.
    static EMPLOYEE_PATTERN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\b([0-9][0-9,]{1,8})\s*\+?\s+employees\b").unwrap()
    });
    let employee_pattern = &*EMPLOYEE_PATTERN;
    let employee_values = records
        .iter()
        .filter_map(|(_, _, excerpt, _)| {
            employee_pattern
                .captures(excerpt)
                .and_then(|capture| capture.get(1))
                .map(|value| value.as_str().replace(',', ""))
        })
        .collect::<std::collections::HashSet<_>>();
    let employee_conflict = employee_values.len() > 1;
    for (id, source_kind, excerpt, freshness) in records {
        if matches!(
            source_kind.as_str(),
            "verified_phone_record" | "verified_fit_record" | "verified_identity_record"
        ) {
            continue;
        }
        let mut flags = Vec::new();
        if freshness == "stale" {
            flags.push("stale");
        }
        if source_kind != "user_import" && excerpt.trim().chars().count() < 48 {
            flags.push("incomplete");
        }
        if employee_conflict && employee_pattern.is_match(&excerpt) {
            flags.push("contradictory");
        }
        connection.execute(
            "UPDATE evidence SET quality_flags=?2 WHERE id=?1",
            params![id, serde_json::to_string(&flags)?],
        )?;
    }
    Ok(())
}

pub fn get_package(connection: &Connection, account_id: &str) -> AppResult<ProspectPackage> {
    get_package_for_run(connection, account_id, None)
}

pub fn get_package_for_run(
    connection: &Connection,
    account_id: &str,
    search_run_id: Option<&str>,
) -> AppResult<ProspectPackage> {
    let account = get_account(connection, account_id)?;
    let people = query_people(connection, account_id)?;
    let contacts = query_contacts(connection, account_id)?;
    let evidence = query_evidence(connection, account_id)?;
    let signals = query_signals(connection, account_id)?;
    let package_json: Option<(Option<String>, Option<String>, Option<String>)> = connection
        .query_row(
            "SELECT assessment_json,draft_json,call_brief_json FROM packages WHERE account_id=?1",
            params![account_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let (assessment, draft, call_brief) = if let Some((assessment, draft, brief)) = package_json {
        (
            assessment
                .map(|json| serde_json::from_str(&json))
                .transpose()?,
            draft.map(|json| serde_json::from_str(&json)).transpose()?,
            brief.map(|json| serde_json::from_str(&json)).transpose()?,
        )
    } else {
        (None, None, None)
    };
    let suppressed = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM suppressions WHERE account_id=?1)",
        params![account_id],
        |row| row.get::<_, bool>(0),
    )? || crate::projects::blocked_elsewhere(connection, account_id)?;
    let latest_outcome = connection
        .query_row(
            "SELECT outcome FROM outcomes WHERE account_id=?1 ORDER BY created_at DESC,rowid DESC LIMIT 1",
            params![account_id],
            |row| row.get(0),
        )
        .optional()?;
    let context_row: Option<DiscoveryContextDbRow> = if let Some(run_id) = search_run_id {
        connection.query_row(
            "SELECT ra.search_run_id,r.query,ra.discovery_source,ra.discovery_reason,ra.state,ra.rejection_reasons_json,ra.matched_features_json,ra.evidence_confidence,ra.rank,ra.assessment_json
             FROM search_run_accounts ra JOIN search_runs r ON r.id=ra.search_run_id
             WHERE ra.account_id=?1 AND ra.search_run_id=?2",
            params![account_id, run_id],
            |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?,row.get(6)?,row.get(7)?,row.get(8)?,row.get(9)?)),
        ).optional()?
    } else {
        connection.query_row(
            "SELECT ra.search_run_id,r.query,ra.discovery_source,ra.discovery_reason,ra.state,ra.rejection_reasons_json,ra.matched_features_json,ra.evidence_confidence,ra.rank,ra.assessment_json
             FROM search_run_accounts ra JOIN search_runs r ON r.id=ra.search_run_id
             WHERE ra.account_id=?1 ORDER BY r.started_at DESC LIMIT 1",
            params![account_id],
            |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?,row.get(6)?,row.get(7)?,row.get(8)?,row.get(9)?)),
        ).optional()?
    };
    let discovery_context = context_row
        .map(
            |(
                search_run_id,
                query,
                discovery_source,
                discovery_reason,
                state,
                rejections,
                features,
                evidence_confidence,
                rank,
                assessment,
            )|
             -> AppResult<DiscoveryContext> {
                let result_tier = connection.query_row(
            "SELECT result_tier FROM search_run_accounts WHERE search_run_id=?1 AND account_id=?2",
            params![search_run_id, account_id],
            |row| row.get(0),
        )?;
                Ok(DiscoveryContext {
                    search_run_id,
                    query,
                    discovery_source,
                    discovery_reason,
                    state,
                    rejection_reasons: serde_json::from_str(&rejections).unwrap_or_default(),
                    matched_features: serde_json::from_str(&features).unwrap_or_default(),
                    evidence_confidence,
                    result_tier,
                    rank,
                    assessment: assessment
                        .map(|json| serde_json::from_str(&json))
                        .transpose()?,
                })
            },
        )
        .transpose()?;
    Ok(ProspectPackage {
        account,
        people,
        contacts,
        evidence,
        signals,
        assessment,
        draft,
        call_brief,
        suppressed,
        latest_outcome,
        discovery_context,
    })
}

pub(super) fn query_people(connection: &Connection, account_id: &str) -> AppResult<Vec<Person>> {
    let mut statement = connection
        .prepare("SELECT id,account_id,name,title FROM people WHERE account_id=?1 ORDER BY name")?;
    let rows = statement.query_map(params![account_id], |row| {
        Ok(Person {
            id: row.get(0)?,
            account_id: row.get(1)?,
            name: row.get(2)?,
            title: row.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub(super) fn query_contacts(
    connection: &Connection,
    account_id: &str,
) -> AppResult<Vec<ContactPoint>> {
    let mut statement = connection.prepare("SELECT id,account_id,person_id,kind,value,evidence_id,confidence FROM contacts WHERE account_id=?1 AND evidence_id IN (SELECT id FROM evidence WHERE account_id=?1 AND retired_at IS NULL AND julianday(retrieved_at)>=julianday('now','-90 days')) ORDER BY kind,value")?;
    let rows = statement.query_map(params![account_id], |row| {
        Ok(ContactPoint {
            id: row.get(0)?,
            account_id: row.get(1)?,
            person_id: row.get(2)?,
            kind: row.get(3)?,
            value: row.get(4)?,
            evidence_id: row.get(5)?,
            confidence: row.get(6)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Freshness derived from `retrieved_at`.
///
/// Kept in one place so the read path and the quality-flag pass cannot
/// disagree. The stored `freshness` column is retained only so exports written
/// by older versions remain importable; it is no longer the source of truth.
pub(super) const DERIVED_FRESHNESS: &str = "CASE
   WHEN julianday(retrieved_at) IS NULL OR julianday('now')-julianday(retrieved_at) > 90 THEN 'stale'
   WHEN julianday('now')-julianday(retrieved_at) > 30 THEN 'aging'
   ELSE 'fresh' END";

pub(super) fn query_evidence(
    connection: &Connection,
    account_id: &str,
) -> AppResult<Vec<Evidence>> {
    let sql = format!("SELECT id,account_id,source_url,source_kind,title,excerpt,retrieved_at,published_at,content_hash,confidence,{DERIVED_FRESHNESS},quality_flags FROM evidence WHERE account_id=?1 AND retired_at IS NULL ORDER BY retrieved_at DESC");
    let mut statement = connection.prepare(&sql)?;
    let rows = statement.query_map(params![account_id], |row| {
        let flags: String = row.get(11)?;
        Ok(Evidence {
            id: row.get(0)?,
            account_id: row.get(1)?,
            source_url: row.get(2)?,
            source_kind: row.get(3)?,
            title: row.get(4)?,
            excerpt: row.get(5)?,
            retrieved_at: row.get(6)?,
            published_at: row.get(7)?,
            content_hash: row.get(8)?,
            confidence: row.get(9)?,
            freshness: row.get(10)?,
            quality_flags: serde_json::from_str(&flags).unwrap_or_default(),
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub(super) fn query_signals(connection: &Connection, account_id: &str) -> AppResult<Vec<Signal>> {
    let mut statement = connection.prepare("SELECT id,account_id,category,summary,occurred_at,evidence_id,confidence FROM signals WHERE account_id=?1 AND evidence_id IN (SELECT id FROM evidence WHERE account_id=?1 AND retired_at IS NULL AND julianday(retrieved_at)>=julianday('now','-90 days')) ORDER BY rowid DESC")?;
    let rows = statement.query_map(params![account_id], |row| {
        Ok(Signal {
            id: row.get(0)?,
            account_id: row.get(1)?,
            category: row.get(2)?,
            summary: row.get(3)?,
            occurred_at: row.get(4)?,
            evidence_id: row.get(5)?,
            confidence: row.get(6)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}
