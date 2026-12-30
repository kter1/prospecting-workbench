//! Search briefs and runs: candidates, progress, ranking and signal health.

use super::*;
mod pages;
pub use pages::*;

pub fn save_search_brief(connection: &Connection, brief: &SearchBrief) -> AppResult<()> {
    if brief.query.trim().len() < 12 {
        return Err(AppError::Message(
            "Describe the product and desired customer in at least twelve characters.".into(),
        ));
    }
    if !(1..=50).contains(&brief.result_limit)
        || !(1..=100).contains(&brief.qualification_threshold)
        || !(0..=20).contains(&brief.quality_band)
    {
        return Err(AppError::Message(
            "Search result limit or qualification threshold is outside the supported range.".into(),
        ));
    }
    connection.execute(
        "INSERT INTO search_briefs(id,query,json,approved,created_at) VALUES(?1,?2,?3,?4,?5)
         ON CONFLICT(id) DO UPDATE SET query=excluded.query,json=excluded.json,approved=excluded.approved",
        params![
            brief.id,
            brief.query,
            serde_json::to_string(brief)?,
            brief.approved,
            brief.created_at
        ],
    )?;
    Ok(())
}

pub fn get_search_brief(connection: &Connection, brief_id: &str) -> AppResult<SearchBrief> {
    let json: Option<String> = connection
        .query_row(
            "SELECT json FROM search_briefs WHERE id=?1",
            params![brief_id],
            |row| row.get(0),
        )
        .optional()?;
    json.map(|value| serde_json::from_str(&value).map_err(AppError::from))
        .transpose()?
        .ok_or_else(|| AppError::Message("Search brief not found.".into()))
}

pub fn list_search_briefs(connection: &Connection) -> AppResult<Vec<SearchBrief>> {
    let mut statement = connection.prepare("SELECT json FROM search_briefs ORDER BY created_at")?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    rows.map(|row| {
        let json = row?;
        serde_json::from_str(&json).map_err(AppError::from)
    })
    .collect()
}

#[cfg(test)]
pub fn list_source_identities(connection: &Connection) -> AppResult<Vec<SourceIdentity>> {
    let mut statement = connection.prepare(
        "SELECT id,account_id,source_name,source_external_id,source_record_url,identity_confidence,created_at FROM source_identities ORDER BY created_at",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(SourceIdentity {
            id: row.get(0)?,
            account_id: row.get(1)?,
            source_name: row.get(2)?,
            source_external_id: row.get(3)?,
            source_record_url: row.get(4)?,
            identity_confidence: row.get(5)?,
            created_at: row.get(6)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn create_search_run(connection: &Connection, brief: &SearchBrief) -> AppResult<SearchRun> {
    if !brief.approved {
        return Err(AppError::Message(
            "Approve the interpreted search plan before discovery begins.".into(),
        ));
    }
    if let Some(active_id) = connection
        .query_row(
            "SELECT id FROM search_runs WHERE status='running' ORDER BY started_at DESC LIMIT 1",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    {
        return Err(AppError::Message(format!(
            "SEARCH_CONFLICT:{active_id}:Another automatic search is already running."
        )));
    }
    save_search_brief(connection, brief)?;
    let id = Uuid::new_v4().to_string();
    let profile_json = load_offer_profile(connection)?
        .map(|profile| serde_json::to_string(&profile))
        .transpose()?;
    connection.execute(
        "INSERT INTO search_runs(id,brief_id,query,status,result_limit,offer_profile_json,model_tag,model_digest,prompt_version,source_versions_json,started_at)
         VALUES(?1,?2,?3,'running',?4,?5,?6,?7,?8,'{\"contracts\":3}',?9)",
        params![
            id,
            brief.id,
            brief.query,
            brief.result_limit,
            profile_json,
            brief.model_tag.as_deref().unwrap_or("manual-rules:v1"),
            brief.model_digest.as_deref(),
            brief.prompt_version.as_str(),
            now()
        ],
    )?;
    get_search_run(connection, &id)
}

pub fn list_search_runs(connection: &Connection) -> AppResult<Vec<SearchRunSummary>> {
    // Seek by state within the latest thirty runs. Scanning every search
    // ever performed made startup cost grow with the entire project.
    let hidden = pages::hidden_expr(connection)?;
    let eligible = pages::ELIGIBLE.replace("?2", "r.threshold");
    let mut statement = connection.prepare(&format!(
        "WITH recent AS MATERIALIZED (
            SELECT r.id,r.query,r.status,r.progress_completed,r.progress_total,r.progress_percent,
                   r.progress_stage,r.strong_count,r.started_at,
                   COALESCE(json_extract(b.json,'$.qualificationThreshold'),70) threshold
            FROM search_runs r LEFT JOIN search_briefs b ON b.id=r.brief_id
            ORDER BY r.started_at DESC LIMIT 30)
         SELECT r.id,r.query,r.status,r.progress_completed,r.progress_total,r.progress_percent,r.progress_stage,
            (SELECT count(*) FROM search_run_accounts ra JOIN accounts a ON a.id=ra.account_id
             WHERE ra.search_run_id=r.id AND ra.related=0 AND {eligible} AND NOT {hidden}),
            (SELECT count(*) FROM search_run_accounts ra JOIN accounts a ON a.id=ra.account_id
             WHERE ra.search_run_id=r.id AND ra.related=0 AND ra.state='needs_review' AND NOT {hidden}),
            r.strong_count,r.started_at
         FROM recent r ORDER BY r.started_at DESC"
    ))?;
    let rows = statement.query_map([], |row| {
        Ok(SearchRunSummary {
            id: row.get(0)?,
            query: row.get(1)?,
            status: row.get(2)?,
            progress_completed: row.get(3)?,
            progress_total: row.get(4)?,
            progress_percent: row.get(5)?,
            progress_stage: row.get(6)?,
            qualified_count: row.get::<_, Option<i64>>(7)?.unwrap_or(0),
            review_count: row.get::<_, Option<i64>>(8)?.unwrap_or(0),
            strong_count: row.get(9)?,
            started_at: row.get(10)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn running_search_run_ids(connection: &Connection) -> AppResult<Vec<String>> {
    let mut statement = connection
        .prepare("SELECT id FROM search_runs WHERE status='running' ORDER BY started_at")?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// The brief of the most recent search that discovered this account.
pub fn latest_brief_for_account(
    connection: &Connection,
    account_id: &str,
) -> AppResult<Option<SearchBrief>> {
    let brief_id: Option<String> = connection
        .query_row(
            "SELECT r.brief_id FROM search_run_accounts a JOIN search_runs r ON r.id=a.search_run_id
             WHERE a.account_id=?1 AND r.brief_id IS NOT NULL ORDER BY r.started_at DESC LIMIT 1",
            params![account_id],
            |row| row.get(0),
        )
        .optional()?;
    brief_id
        .map(|id| get_search_brief(connection, &id))
        .transpose()
}

fn hidden(c: &Connection, id: &str) -> AppResult<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM suppressions WHERE account_id=?1)
      OR EXISTS(SELECT 1 FROM prospect_notes WHERE account_id=?1 AND decision='pass')
      OR EXISTS(SELECT 1 FROM accounts WHERE id=?1 AND (trashed_at IS NOT NULL OR status='suppressed'))",
        [id],
        |r| r.get::<_, bool>(0),
    )? || crate::projects::blocked_elsewhere(c, id)?)
}

pub fn get_search_run(connection: &Connection, run_id: &str) -> AppResult<SearchRun> {
    read_run(connection, run_id, None)
}

fn read_run(
    connection: &Connection,
    run_id: &str,
    request: Option<&SearchPageRequest>,
) -> AppResult<SearchRun> {
    let base: Option<SearchRunDbRow> = connection
        .query_row(
            "SELECT id,query,brief_id,status,progress_completed,progress_total,progress_percent,progress_stage,result_limit,candidate_count,researched_count,strong_count,near_match_count,warnings_json,started_at,completed_at,last_error FROM search_runs WHERE id=?1",
            params![run_id],
            |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?,row.get(6)?,row.get(7)?,row.get(8)?,row.get(9)?,row.get(10)?,row.get(11)?,row.get(12)?,row.get(13)?,row.get(14)?,row.get(15)?,row.get(16)?)),
        )
        .optional()?;
    let (
        id,
        query,
        brief_id,
        status,
        progress_completed,
        progress_total,
        progress_percent,
        progress_stage,
        result_limit,
        candidate_count,
        researched_count,
        strong_count,
        near_match_count,
        warnings_json,
        started_at,
        completed_at,
        last_error,
    ) = base.ok_or_else(|| AppError::Message("Search run not found.".into()))?;
    let (page, ids) = match request {
        Some(request) => {
            let (page, ids) = pages::select_page(connection, run_id, brief_id.as_deref(), request)?;
            (Some(page), Some(serde_json::to_string(&ids)?))
        }
        None => (None, None),
    };
    let mut accounts = selected_accounts(connection, run_id, ids)?;
    let (mut strong_count, mut near_match_count) = (strong_count, near_match_count);
    for row in &mut accounts {
        if row.result_tier != "excluded" && hidden(connection, &row.account.id)? {
            row.result_tier = "excluded".into();
            row.rank = None;
            row.rejection_reasons
                .insert(0, "Passed, blocked or moved to Trash.".into());
        }
    }
    if let Some(page) = &page {
        strong_count = page.original.shortlist;
        near_match_count = page.original.watchlist;
    } else if !accounts.is_empty() {
        strong_count = accounts
            .iter()
            .filter(|r| !r.related && r.result_tier == "strong")
            .count() as i64;
        near_match_count = accounts
            .iter()
            .filter(|r| !r.related && r.result_tier == "near_match")
            .count() as i64;
    }
    let rule_health = brief_id
        .as_deref()
        .filter(|_| page.is_none())
        .and_then(|id| get_search_brief(connection, id).ok())
        .map(|brief| rule_hit_rates(&brief.positive_signals, &accounts))
        .unwrap_or_default();
    Ok(SearchRun {
        id,
        query,
        brief_id: brief_id.unwrap_or_default(),
        status,
        progress_completed,
        progress_total,
        progress_percent,
        progress_stage,
        result_limit,
        candidate_count,
        researched_count,
        strong_count,
        near_match_count,
        warnings: serde_json::from_str(&warnings_json).unwrap_or_default(),
        started_at,
        completed_at,
        last_error,
        rule_health,
        page,
        coverage: Vec::new(),
        accounts,
    })
}

pub fn set_search_run_reuse(connection: &Connection, run_id: &str, source: &str) -> AppResult<()> {
    let exists: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM search_runs WHERE id=?1)",
        params![source],
        |row| row.get(0),
    )?;
    if !exists {
        return Err(AppError::Message(
            "The search to re-score no longer exists.".into(),
        ));
    }
    connection.execute(
        "UPDATE search_runs SET reuse_from=?2 WHERE id=?1",
        params![run_id, source],
    )?;
    Ok(())
}

pub fn search_run_reuse_source(connection: &Connection, run_id: &str) -> AppResult<Option<String>> {
    Ok(connection
        .query_row(
            "SELECT reuse_from FROM search_runs WHERE id=?1",
            params![run_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}

/// Copy an earlier run's candidates into a new run, best first, for
/// re-scoring under edited rules. Returns their account ids in that order.
pub fn copy_search_candidates(
    connection: &Connection,
    from_run: &str,
    to_run: &str,
) -> AppResult<Vec<String>> {
    let timestamp = now();
    connection.execute(
        "INSERT OR IGNORE INTO search_run_accounts(search_run_id,account_id,state,discovery_source,discovery_reason,created_at,updated_at,result_tier,related)
         SELECT ?2,account_id,'screening',discovery_source,discovery_reason,?3,?3,'excluded',related
         FROM search_run_accounts WHERE search_run_id=?1",
        params![from_run, to_run, timestamp],
    )?;
    connection.execute("INSERT OR IGNORE INTO operator_decisions(search_run_id,account_id,operator_id,group_key,state,reason,updated_at)
        SELECT ?2,account_id,operator_id,group_key,state,reason,?3 FROM operator_decisions WHERE search_run_id=?1",params![from_run,to_run,timestamp])?;
    let mut statement = connection.prepare(
        "SELECT account_id FROM search_run_accounts WHERE search_run_id=?1
         ORDER BY COALESCE(rank,9999),COALESCE(score,-1) DESC,created_at",
    )?;
    let ids = statement
        .query_map(params![from_run], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ids)
}

/// How often each rule fired across a run's assessed candidates.
///
/// A rule that fires on nearly everyone cannot tell candidates apart, and one
/// that never fires is probably worded differently from how sites write. Both
/// are worth telling the user before they trust the ranking.
pub fn rule_hit_rates(
    rules: &[QualificationRule],
    accounts: &[SearchRunAccount],
) -> Vec<RuleHitRate> {
    let assessed = accounts
        .iter()
        .filter(|item| {
            matches!(
                item.state.as_str(),
                "qualified" | "needs_review" | "rejected"
            )
        })
        .collect::<Vec<_>>();
    rules
        .iter()
        .map(|rule| {
            let hits = assessed
                .iter()
                .filter(|item| {
                    item.matched_features
                        .iter()
                        .any(|feature| feature.rule_id == rule.id)
                })
                .count() as i64;
            let total = assessed.len() as i64;
            let verdict = if total < 5 {
                "too_few"
            } else if hits == 0 {
                "never_found"
            } else if hits * 10 > total * 8 {
                "not_discriminating"
            } else {
                "ok"
            };
            RuleHitRate {
                rule_id: rule.id.clone(),
                label: rule.label.clone(),
                hits,
                assessed: total,
                verdict: verdict.into(),
            }
        })
        .collect()
}

/// Counters and status for a run, without touching `search_run_accounts`.
///
/// This is the read behind every progress tick, so it must stay O(1) in the
/// size of the candidate pool.
pub fn get_search_run_progress(
    connection: &Connection,
    run_id: &str,
) -> AppResult<SearchRunProgress> {
    connection
        .query_row(
            "SELECT id,status,progress_completed,progress_total,progress_percent,progress_stage,result_limit,candidate_count,researched_count,strong_count,near_match_count
             FROM search_runs WHERE id=?1",
            params![run_id],
            |row| {
                let status: String = row.get(1)?;
                Ok(SearchRunProgress {
                    changed:vec![],
                    id: row.get(0)?,
                    finished: matches!(status.as_str(), "complete" | "failed" | "cancelled"),
                    status,
                    progress_completed: row.get(2)?,
                    progress_total: row.get(3)?,
                    progress_percent: row.get(4)?,
                    progress_stage: row.get(5)?,
                    result_limit: row.get(6)?,
                    candidate_count: row.get(7)?,
                    researched_count: row.get(8)?,
                    strong_count: row.get(9)?,
                    near_match_count: row.get(10)?,
                })
            },
        )
        .optional()?
        .ok_or_else(|| AppError::Message("Search run not found.".into()))
}

pub fn set_search_run_progress(
    connection: &Connection,
    run_id: &str,
    completed: i64,
    total: i64,
) -> AppResult<()> {
    connection.execute(
        "UPDATE search_runs SET progress_completed=?2,progress_total=?3 WHERE id=?1 AND status='running'",
        params![run_id, completed, total],
    )?;
    Ok(())
}

pub fn set_search_run_stage(
    connection: &Connection,
    run_id: &str,
    percent: i64,
    stage: &str,
) -> AppResult<()> {
    connection.execute(
        "UPDATE search_runs SET progress_percent=MAX(progress_percent,?2),progress_stage=?3 WHERE id=?1 AND status='running'",
        params![
            run_id,
            percent.clamp(0, 99),
            stage.chars().take(160).collect::<String>()
        ],
    )?;
    Ok(())
}

pub fn finish_search_run(
    connection: &Connection,
    run_id: &str,
    status: &str,
    error: Option<&str>,
) -> AppResult<()> {
    if !matches!(status, "complete" | "failed" | "cancelled") {
        return Err(AppError::Message(
            "Invalid terminal search-run status.".into(),
        ));
    }
    connection.execute(
        "UPDATE search_runs SET status=?2,completed_at=?3,last_error=?4,
         progress_percent=CASE WHEN ?2='complete' THEN 100 ELSE progress_percent END,
         progress_stage=CASE WHEN ?2='complete' THEN 'Complete' WHEN ?2='failed' THEN 'Failed' ELSE progress_stage END
         WHERE id=?1 AND status='running'",
        params![
            run_id,
            status,
            now(),
            error.map(|value| value.chars().take(500).collect::<String>())
        ],
    )?;
    Ok(())
}

pub fn cancel_search_run(connection: &Connection, run_id: &str) -> AppResult<SearchRun> {
    connection.execute(
        "UPDATE search_runs SET status='cancelled',completed_at=?2,progress_stage='Cancelled' WHERE id=?1 AND status IN ('running','paused')",
        params![run_id, now()],
    )?;
    get_search_overview(connection, run_id)
}

/// How many searches ran before this one.
///
/// Used to rotate which bounded regions a run samples first, so repeating a
/// search explores new ground instead of re-reading one bounding box.
pub fn search_rotation(connection: &Connection, run_id: &str) -> AppResult<usize> {
    let count: i64 = connection.query_row(
        "SELECT count(*) FROM search_runs WHERE started_at < (SELECT started_at FROM search_runs WHERE id=?1)",
        params![run_id],
        |row| row.get(0),
    )?;
    Ok(count.max(0) as usize)
}

pub fn search_run_is_cancelled(connection: &Connection, run_id: &str) -> AppResult<bool> {
    Ok(connection.query_row(
        "SELECT status IN ('cancelled','paused') FROM search_runs WHERE id=?1",
        params![run_id],
        |row| row.get(0),
    )?)
}

pub fn import_discovery_result(
    connection: &mut Connection,
    run_id: &str,
    result: &DiscoveryResult,
) -> AppResult<String> {
    import_discovery_result_at(connection, run_id, result, None)
}

pub fn import_discovery_result_at(
    connection: &mut Connection,
    run_id: &str,
    result: &DiscoveryResult,
    cached_at: Option<&str>,
) -> AppResult<String> {
    let transaction = connection.transaction()?;
    let id = import_one(&transaction, run_id, result, cached_at, false, false)?;
    transaction.commit()?;
    Ok(id)
}

/// Atomically publish the page, queue its new members and advance the source
/// cursor. Any failed checkpoint rolls back the entire page.
pub fn import_discovery_batch(
    c: &mut Connection,
    run_id: &str,
    results: &[(DiscoveryResult, bool)],
    checkpoint: impl FnOnce(&Transaction<'_>) -> AppResult<()>,
) -> AppResult<Vec<String>> {
    let tx = c.transaction()?;
    if !tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM search_runs WHERE id=?1 AND status='running')",
        [run_id],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(AppError::Message("Search is no longer running.".into()));
    }
    let mut seen = std::collections::HashSet::new();
    let mut ids = Vec::with_capacity(results.len());
    for (result, related) in results {
        let id = import_one(&tx, run_id, result, None, *related, true)?;
        if seen.insert(id.clone()) {
            ids.push(id);
        }
    }
    checkpoint(&tx)?;
    tx.commit()?;
    Ok(ids)
}

fn import_one(
    transaction: &Transaction<'_>,
    run_id: &str,
    result: &DiscoveryResult,
    cached_at: Option<&str>,
    related: bool,
    bulk: bool,
) -> AppResult<String> {
    if result.company_name.trim().is_empty()
        || result.source.trim().is_empty()
        || result.source_url.trim().is_empty()
    {
        return Err(AppError::Message(
            "A company and attributable public source are required.".into(),
        ));
    }

    let candidate_domain = result
        .domain
        .as_deref()
        .and_then(normalize_domain)
        .or_else(|| result.website_url.as_deref().and_then(normalize_domain));
    let public_index = candidate_domain.as_deref().is_some_and(|domain| {
        matches!(
            domain,
            "sec.gov"
                | "usaspending.gov"
                | "openstreetmap.org"
                | "wikidata.org"
                | "overturemaps.org"
                | "ror.org"
                | "irs.gov"
        )
    });
    let domain = (!public_index).then_some(candidate_domain).flatten();
    let company_website = result
        .website_url
        .as_deref()
        .and_then(normalize_public_url)
        .filter(|url| normalize_domain(url).is_some_and(|url_domain| Some(url_domain) == domain));
    let source_name = result.source.trim();
    let key = accounts::business_name_key(&result.company_name);
    let phone = result
        .business_phone
        .as_deref()
        .and_then(normalize_us_phone);
    let external = result
        .source_external_id
        .as_deref()
        .or(result.external_id.as_deref())
        .filter(|v| !v.is_empty());
    let mut existing_id = accounts::match_account(
        transaction,
        &result.company_name,
        domain.as_deref(),
        company_website.as_deref(),
        result.location.as_deref(),
        Some((source_name, external, &result.source_url)),
        phone.as_deref(),
    )?;
    if existing_id.is_none() && bulk {
        // Reconcile conservative aliases across feeds, including companies
        // without websites. A matching name plus a shared brand domain alone
        // cannot combine independent operators at conflicting locations.
        let mut stmt=transaction.prepare_cached("SELECT DISTINCT d.account_id FROM discovery_locations d JOIN accounts a ON a.id=d.account_id
          WHERE d.name_key=?1 AND (a.domain IS NULL OR ?2 IS NULL OR a.domain=?2)
           AND ((d.source_name=?3 AND d.external_id=?4)
             OR ((a.website_url IS NULL OR ?7 IS NULL OR a.website_url=?7)
                 AND NOT EXISTS (SELECT 1 FROM source_identities i WHERE i.account_id=a.id
                    AND i.source_name=?3 AND i.source_external_id<>?4)
                 AND ((d.phone=?5 AND trim(d.location)<>'' AND d.location=?6 COLLATE NOCASE)
                    OR (d.source_name<>?3 AND d.location=?6 COLLATE NOCASE AND d.location GLOB '[0-9]* *'
                        AND (d.phone IS NULL OR ?5 IS NULL OR d.phone=?5)))))
          LIMIT 2")?;
        let mut matches = stmt.query(params![
            key,
            domain,
            source_name,
            external,
            phone,
            result.location,
            company_website
        ])?;
        if let Some(first) = matches.next()? {
            let id = first.get(0)?;
            if matches.next()?.is_none() {
                existing_id = Some(id);
            }
        }
    }
    let account_id = existing_id
        .clone()
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let timestamp = now();
    let resolved_site = existing_id.is_some()
        && company_website.is_some()
        && transaction.query_row(
            "SELECT website_url IS NULL FROM accounts WHERE id=?1",
            [&account_id],
            |r| r.get::<_, bool>(0),
        )?;
    if existing_id.is_some() {
        cached_write(transaction,
            "UPDATE accounts SET name=?2,domain=COALESCE(domain,?3),website_url=COALESCE(website_url,?4),location=COALESCE(location,?5),updated_at=?6 WHERE id=?1",
            params![account_id,result.company_name,domain,company_website,result.location,timestamp],
        )?;
    } else {
        cached_write(
            transaction,
            "INSERT INTO accounts(id,name,domain,website_url,location,status,created_at,updated_at)
             VALUES(?1,?2,?3,?4,?5,'new',?6,?6)",
            params![
                account_id,
                result.company_name,
                domain,
                company_website,
                result.location,
                timestamp
            ],
        )?;
    }
    cached_write(transaction,
        "INSERT OR IGNORE INTO source_identities(id,account_id,source_name,source_external_id,source_record_url,identity_confidence,created_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![Uuid::new_v4().to_string(),account_id,source_name,result.source_external_id.as_ref().or(result.external_id.as_ref()),result.source_url,result.identity_confidence.as_deref().unwrap_or("medium"),timestamp],
    )?;
    cached_write(transaction,"INSERT INTO discovery_locations (account_id,source_name,source_url,external_id,name_key,location,phone)
          VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(account_id,source_name,source_url) DO UPDATE
          SET external_id=excluded.external_id,name_key=excluded.name_key,location=excluded.location,phone=excluded.phone",
          params![account_id,source_name,result.source_url,external,key,result.location,phone])?;
    let kind = format!(
        "{}_record",
        source_name.to_ascii_lowercase().replace(' ', "_")
    );
    if existing_id.is_some() && cached_at.is_none() {
        retire_source(transaction, &account_id, &result.source_url, Some(&kind))?;
    }
    let mut excerpt = format!("{}: {}", result.company_name, result.reason);
    if let Some(area) = result
        .location
        .as_deref()
        .filter(|v| !v.is_empty() && !excerpt.contains(*v))
    {
        excerpt.push_str(&format!(" · {area}"));
    }
    let public_phone = phone.as_deref().filter(|_| kind == "openstreetmap_record");
    if let Some(number) = public_phone {
        excerpt = format!("{number} · {excerpt}");
    }
    if let Some(evidence_id) = observe_evidence(
        transaction,
        &account_id,
        (&result.source_url, &kind),
        &format!("{source_name} discovery record"),
        &excerpt,
        result.identity_confidence.as_deref().unwrap_or("medium"),
        cached_at,
    )? {
        if let Some(phone) = public_phone {
            add_contact(
                transaction,
                &account_id,
                "company_main",
                phone,
                &evidence_id,
                "medium",
            )?;
        }
    }
    cached_write(transaction,
        "INSERT INTO search_run_accounts(search_run_id,account_id,state,discovery_source,discovery_reason,evidence_confidence,created_at,updated_at,related,result_tier)
         VALUES(?1,?2,'discovered',?3,?4,?5,?6,?6,?7,'excluded')
         ON CONFLICT(search_run_id,account_id) DO UPDATE SET
          related=min(related,excluded.related),
          discovery_source=CASE WHEN related>excluded.related THEN excluded.discovery_source ELSE discovery_source END,
          discovery_reason=CASE WHEN related>excluded.related THEN excluded.discovery_reason ELSE discovery_reason END,
          updated_at=excluded.updated_at",
        params![run_id,account_id,source_name,result.reason,result.identity_confidence.as_deref().unwrap_or("medium"),timestamp,related],
    )?;
    verification::observe(transaction, run_id, &account_id, result, cached_at)?;
    if resolved_site {
        cached_write(transaction,"UPDATE search_run_accounts SET state='discovered',result_tier='excluded',rank=NULL,score=NULL,assessment_ok=0,assessment_json=NULL,rejection_reasons_json='[]',matched_features_json='[]' WHERE search_run_id=?1 AND account_id=?2 AND state IN ('failed','needs_review')",params![run_id,account_id])?;
    }
    Ok(account_id)
}

/// Branches keep their own histories. A second location using the same
/// brand, host and published channel needs an operator check before it can
/// be counted as another outreach opportunity in the same audience.
fn shares_qualified_contact(c: &Connection, run: &str, id: &str) -> AppResult<bool> {
    let mut q = c.prepare_cached(
        "SELECT DISTINCT a.name, b.name
         FROM accounts a
         JOIN search_run_accounts here ON here.account_id=a.id AND here.search_run_id=?1
         JOIN accounts b ON b.domain=a.domain AND b.id<>a.id
         JOIN search_run_accounts prior ON prior.account_id=b.id AND prior.search_run_id=?1
            AND prior.related=here.related AND prior.state='qualified' AND prior.assessment_ok=1
         JOIN contacts ca ON ca.account_id=a.id
         JOIN contacts cb ON cb.account_id=b.id AND cb.value=ca.value
         JOIN evidence ea ON ea.id=ca.evidence_id AND ea.account_id=a.id
         JOIN evidence eb ON eb.id=cb.evidence_id AND eb.account_id=b.id
         WHERE a.id=?2 AND a.domain IS NOT NULL AND ea.retired_at IS NULL AND eb.retired_at IS NULL
           AND ea.source_kind<>'user_import' AND eb.source_kind<>'user_import'
           AND ea.retrieved_at>=?3 AND eb.retrieved_at>=?3",
    )?;
    let cutoff = crate::dates::stamp(time::OffsetDateTime::now_utc() - Duration::days(30));
    let mut rows = q.query(params![run, id, cutoff])?;
    let brand = |name: &str| {
        let base = [" - ", " – ", " — "]
            .iter()
            .fold(name, |s, sep| s.split_once(sep).map_or(s, |(head, _)| head));
        accounts::business_name_key(&base.replace('&', " and "))
    };
    while let Some(row) = rows.next()? {
        let key = brand(&row.get::<_, String>(0)?);
        if !key.is_empty() && key == brand(&row.get::<_, String>(1)?) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn update_search_run_account(
    connection: &Connection,
    run_id: &str,
    account_id: &str,
    mut update: SearchRunAccountUpdate<'_>,
) -> AppResult<()> {
    let mut reasons = update.rejection_reasons.to_vec();
    if update.state == "qualified" && shares_qualified_contact(connection, run_id, account_id)? {
        update.state = "needs_review";
        update.result_tier = "near_match";
        update.rank = None;
        reasons.push("Another qualified location shares this company name, website and contact. Check for an independent operator before treating it as a separate opportunity.".into());
    }
    let assessment_ok = i64::from(update.assessment.is_some_and(assessment_is_promotable));
    let tier = if matches!(update.state, "rejected" | "failed") {
        "excluded"
    } else {
        update.result_tier
    };
    connection.execute(
        "UPDATE search_run_accounts SET state=?3,score=?4,evidence_confidence=?5,rejection_reasons_json=?6,matched_features_json=?7,assessment_json=?8,rank=?9,result_tier=?10,assessment_ok=?11,updated_at=?12
         WHERE search_run_id=?1 AND account_id=?2",
        params![run_id,account_id,update.state,update.score,update.confidence,serde_json::to_string(&reasons)?,serde_json::to_string(update.features)?,update.assessment.map(serde_json::to_string).transpose()?,update.rank,tier,assessment_ok,now()],
    )?;
    Ok(())
}

pub fn set_search_run_counts(
    connection: &Connection,
    run_id: &str,
    candidate_count: i64,
    researched_count: i64,
) -> AppResult<()> {
    connection.execute(
        "UPDATE search_runs SET candidate_count=?2,researched_count=?3 WHERE id=?1",
        params![run_id, candidate_count, researched_count],
    )?;
    Ok(())
}

pub fn add_search_warning(
    connection: &Connection,
    run_id: &str,
    warning: SourceWarning,
) -> AppResult<()> {
    let current: String = connection.query_row(
        "SELECT warnings_json FROM search_runs WHERE id=?1",
        params![run_id],
        |row| row.get(0),
    )?;
    let mut warnings: Vec<SourceWarning> = serde_json::from_str(&current).unwrap_or_default();
    warnings.push(warning);
    connection.execute(
        "UPDATE search_runs SET warnings_json=?2 WHERE id=?1",
        params![run_id, serde_json::to_string(&warnings)?],
    )?;
    Ok(())
}

pub fn finalize_search_ranking(
    connection: &Connection,
    run_id: &str,
    threshold: i64,
    quality_band: i64,
    result_limit: i64,
) -> AppResult<(i64, i64)> {
    // Only the previous and next top K may change display ranks. Other
    // candidates stay ordered by score and stable ID when their page opens.
    // Use an existing transaction when called by a watch refresh or preview.
    let tx = connection
        .is_autocommit()
        .then(|| connection.unchecked_transaction())
        .transpose()?;
    let hidden = pages::hidden_expr(connection)?;
    let sql = format!(
        "SELECT ra.account_id,ra.score FROM search_run_accounts ra
        JOIN accounts a ON a.id=ra.account_id WHERE ra.search_run_id=?1 AND ra.related=?3
          AND {} AND NOT {hidden}
        ORDER BY ra.score DESC,ra.created_at,ra.account_id LIMIT ?4",
        pages::ELIGIBLE
    );
    let mut top = connection.prepare_cached(&sql)?;
    let mut strong = 0;
    for related in [false, true] {
        let mut rows = top.query(params![
            run_id,
            threshold,
            related,
            result_limit.clamp(1, 50)
        ])?;
        let mut best = None;
        let mut winners = Vec::<String>::new();
        while let Some(row) = rows.next()? {
            let score: i64 = row.get(1)?;
            if *best.get_or_insert(score) - score > quality_band {
                break;
            }
            winners.push(row.get(0)?);
        }
        let json = serde_json::to_string(&winners)?;
        connection.execute(
           "UPDATE search_run_accounts SET result_tier=CASE WHEN state IN ('qualified','needs_review') THEN 'near_match' ELSE 'excluded' END,rank=NULL,updated_at=?4
            WHERE search_run_id=?1 AND related=?2 AND result_tier='strong'
                AND account_id NOT IN (SELECT value FROM json_each(?3))",
           params![run_id,related,json,now()])?;
        connection.execute(
            "UPDATE search_run_accounts SET result_tier='strong',rank=chosen.key+1,updated_at=?4
             FROM json_each(?3) chosen WHERE search_run_id=?1 AND related=?2 AND account_id=chosen.value
                 AND (result_tier<>'strong' OR rank IS NOT chosen.key+1)",
            params![run_id,related,json,now()])?;
        if !related {
            strong = winners.len() as i64;
        }
    }
    let near=connection.query_row(&format!("SELECT count(*) FROM search_run_accounts ra JOIN accounts a ON a.id=ra.account_id WHERE ra.search_run_id=?1 AND ra.related=0 AND ra.result_tier='near_match' AND NOT {hidden}"),[run_id],|row|row.get::<_,i64>(0))?;
    connection.execute(
        "UPDATE search_runs SET strong_count=?2,near_match_count=?3 WHERE id=?1",
        params![run_id, strong, near],
    )?;
    crate::pilot::capture(connection, run_id)?;
    if let Some(tx) = tx {
        tx.commit()?;
    }
    Ok((strong, near))
}

fn selected_accounts(
    connection: &Connection,
    run_id: &str,
    ids: Option<String>,
) -> AppResult<Vec<SearchRunAccount>> {
    let source = if ids.is_some() {
        "json_each(?2) chosen CROSS JOIN search_run_accounts ra ON ra.account_id=chosen.value"
    } else {
        "search_run_accounts ra"
    };
    let order = if ids.is_some() {
        "chosen.key"
    } else {
        "ra.related,CASE ra.result_tier WHEN 'strong' THEN 0 WHEN 'near_match' THEN 1 ELSE 2 END,COALESCE(ra.rank,9999),COALESCE(ra.score,-1) DESC,ra.created_at,ra.account_id"
    };
    let mut statement = connection.prepare(&format!(
        "SELECT a.id,a.name,a.domain,a.website_url,a.industry,a.employee_band,a.location,a.status,a.score,a.score_label,a.researched_at,a.created_at,a.saved_at,a.favorited_at,a.trashed_at,
                ra.state,ra.discovery_source,ra.discovery_reason,ra.score,ra.evidence_confidence,ra.rejection_reasons_json,ra.matched_features_json,ra.assessment_json,ra.rank,ra.result_tier,ra.related
         FROM {source} JOIN accounts a ON a.id=ra.account_id WHERE ra.search_run_id=?1
         ORDER BY {order}"
    ))?;
    let mut bindings: Vec<&dyn rusqlite::ToSql> = vec![&run_id];
    if let Some(ids) = &ids {
        bindings.push(ids);
    }
    let rows = statement.query_map(bindings.as_slice(), |row| {
        let account = account_from_row(row)?;
        Ok((
            account,
            row.get::<_, String>(15)?,
            row.get::<_, String>(16)?,
            row.get::<_, String>(17)?,
            row.get::<_, Option<i64>>(18)?,
            row.get::<_, String>(19)?,
            row.get::<_, String>(20)?,
            row.get::<_, String>(21)?,
            row.get::<_, Option<String>>(22)?,
            row.get::<_, Option<i64>>(23)?,
            row.get::<_, String>(24)?,
            row.get::<_, bool>(25)?,
        ))
    })?;
    let accounts = rows
        .map(|result| {
            let (
                account,
                state,
                discovery_source,
                discovery_reason,
                score,
                evidence_confidence,
                rejection_json,
                features_json,
                assessment_json,
                rank,
                result_tier,
                related,
            ) = result?;
            let rejection_reasons = {
                let mut reasons: Vec<String> =
                    serde_json::from_str(&rejection_json).unwrap_or_default();
                // Ranking demotes a qualified company that scores well
                // below the best one. That is decided after scoring, so
                // without this the listing gave no reason at all.
                if reasons.is_empty() && result_tier == "near_match" {
                    reasons.push(if state == "qualified" {
                        "Qualified outside the current shortlist range or limit.".into()
                    } else {
                        "One or more checks could not be confirmed from public evidence.".into()
                    });
                }
                reasons
            };
            let mut item = SearchRunAccount {
                verification: verification::details(connection, run_id, &account.id)?,
                related,
                account,
                state,
                discovery_source,
                discovery_reason,
                score,
                evidence_confidence,
                rejection_reasons,
                matched_features: serde_json::from_str(&features_json).unwrap_or_default(),
                assessment: assessment_json.and_then(|json| serde_json::from_str(&json).ok()),
                rank,
                result_tier,
            };
            crate::reviews::annotate(connection, run_id, &mut item)?;
            Ok(item)
        })
        .collect::<Result<Vec<_>, rusqlite::Error>>()?;

    Ok(accounts)
}

pub fn get_search_row(
    c: &Connection,
    run_id: &str,
    account_id: &str,
) -> AppResult<SearchRunAccount> {
    let mut row = selected_accounts(c, run_id, Some(serde_json::to_string(&[account_id])?))?
        .pop()
        .ok_or_else(|| AppError::Message("The company is not part of this search.".into()))?;
    if hidden(c, account_id)? {
        row.result_tier = "excluded".into();
        row.rank = None;
    }
    Ok(row)
}
