//! A search run from approved plan to ranked results: discovery across the
//! enabled sources, research of each candidate, and final ranking.

use crate::error::AppError;
use crate::error::AppResult;
use crate::jobs::{create_job, execute_research_with_depth, fail_job};
use crate::models::*;
use crate::signals::producer_sites;
use crate::AppState;
use crate::ProgressSink;
use crate::{adapters, db, local_model, photon, qualification, regions, wikidata};
use std::time::Duration;

pub(crate) mod scale;

pub(crate) struct SearchJob<'a>(pub(crate) &'a AppState, pub(crate) &'a str);
impl Drop for SearchJob<'_> {
    fn drop(&mut self) {
        if let Ok(c) = self.0.connection() {
            let _=c.execute("UPDATE jobs SET status='cancelled',completed_at=?2 WHERE id=?1 AND status IN ('pending','running')",rusqlite::params![self.1,db::now()]);
        }
    }
}

async fn process_search_candidate(
    state: &AppState,
    run_id: &str,
    account_id: &str,
    brief: &SearchBrief,
) -> AppResult<()> {
    // All search paths, including TV and small imports, share the same
    // permits. An ordinary check may borrow a free watch permit for at
    // most 40s. Due work has first refusal when that permit returns.
    let (_permit, borrowed) = crate::workflow::research_slot().await;
    let work = check_candidate(state, run_id, account_id, brief);
    if borrowed {
        tokio::time::timeout(Duration::from_secs(40), work)
            .await
            .map_err(|_| AppError::Message("Public research timed out.".into()))?
    } else {
        work.await
    }
}

async fn check_candidate(
    state: &AppState,
    run_id: &str,
    account_id: &str,
    brief: &SearchBrief,
) -> AppResult<()> {
    if db::search_run_is_cancelled(&*state.connection()?, run_id)? {
        return Ok(());
    }
    if !crate::workflow::lookup_allowed(&*state.connection()?, run_id, account_id)? {
        return hold_check(state, run_id, account_id);
    }
    let account = db::get_account(&*state.connection()?, account_id)?;
    let original_brief = brief;
    let scoped =
        db::verification::scoped(&*state.connection()?, run_id, account_id, original_brief)?;
    let brief = &scoped;
    let tv = crate::signals::is_tv_search(brief);
    let invitation = qualification::invitation_search(brief);
    let registry_error =
        if !tv && db::search_run_reuse_source(&*state.connection()?, run_id)?.is_none() {
            db::verification::lookup(state, run_id, &account)
                .await
                .err()
        } else {
            None
        };
    let checked_since = time::OffsetDateTime::now_utc();
    if !crate::workflow::lookup_allowed(&*state.connection()?, run_id, account_id)? {
        return hold_check(state, run_id, account_id);
    }
    let research_error = if account.website_url.is_some() || account.domain.is_some() {
        db::update_search_run_account(
            &*state.connection()?,
            run_id,
            account_id,
            db::SearchRunAccountUpdate {
                state: "researching",
                score: None,
                confidence: "medium",
                rejection_reasons: &[],
                features: &[],
                assessment: None,
                rank: None,
                result_tier: "excluded",
            },
        )?;
        // All search crawls have a durable owner. An aborted worker cannot
        // leave a running job that prevents a restore or project reset.
        let job_id = create_job(
            state,
            Some(account_id),
            if invitation {
                "deep_check"
            } else {
                "quick_crawl"
            },
        )?;
        let _guard = SearchJob(state, &job_id);
        // Invitation and eligibility are checked together in a single bounded
        // live pass, including on a re-score. Do not repeat the same requests.
        let focus = crate::workflow::check_focus(brief, "");
        let result = execute_research_with_depth(
            state,
            account_id,
            &job_id,
            !invitation,
            &focus,
            &brief.target_personas,
            Some(run_id),
        )
        .await;
        result.err().map(|error| {
            let _ = fail_job(state, &job_id, &error.to_string());
            error.to_string()
        })
    } else {
        None
    };
    if db::search_run_is_cancelled(&*state.connection()?, run_id)? {
        return Ok(());
    }
    let load_current = |c: &rusqlite::Connection| -> AppResult<_> {
        let mut package = db::get_package_for_run(c, account_id, Some(run_id))?;
        if invitation {
            // A readable homepage alone must not make a prior permission or
            // query address usable again after its policy page stopped responding.
            package.evidence.retain(|item| {
                item.source_kind.ends_with("_record")
                    || crate::dates::parse(&item.retrieved_at).is_ok_and(|at| at >= checked_since)
            });
        }
        Ok(package)
    };
    let package = load_current(&*state.connection()?)?;
    let decision = qualification::assess_for_search(&package, brief);
    // Follow the missing evidence. A saved business or an unresolved office
    // can justify a deeper check even without an early positive sales signal.
    let source = crate::workflow::next_source(brief, &package.account, &decision.rejection_reasons);
    let mut deep_error = None;
    if research_error.is_none()
        && decision.state == "needs_review"
        && (account.website_url.is_some() || account.domain.is_some())
        && !invitation
        && (account.saved_at.is_some()
            || decision.features.iter().any(|f| f.component == "signal")
            || qualification::has_business_contact(&package)
            || crate::workflow::office_pending(&*state.connection()?, run_id, account_id)?)
        && db::search_run_reuse_source(&*state.connection()?, run_id)?.is_none()
        && crate::workflow::lookup_allowed(&*state.connection()?, run_id, account_id)?
    {
        let job_id = create_job(state, Some(account_id), "deep_check")?;
        let _guard = SearchJob(state, &job_id);
        match crate::jobs::execute_research_with_depth(
            state,
            account_id,
            &job_id,
            false,
            &crate::workflow::check_focus(brief, source),
            &brief.target_personas,
            Some(run_id),
        )
        .await
        {
            Ok(()) => {
                if db::search_run_is_cancelled(&*state.connection()?, run_id)? {
                    return Ok(());
                }
            }
            Err(e) => {
                fail_job(state, &job_id, &e.to_string())?;
                deep_error = Some(e.to_string());
            }
        }
    }
    let connection = state.connection()?;
    if db::search_run_is_cancelled(&connection, run_id)? {
        return Ok(());
    }
    if !crate::workflow::lookup_allowed(&connection, run_id, account_id)? {
        drop(connection);
        return hold_check(state, run_id, account_id);
    }
    let tx = connection.unchecked_transaction()?;
    let package = load_current(&tx)?;
    let scoped = db::verification::scoped(&tx, run_id, account_id, original_brief)?;
    let mut decision = qualification::assess_for_search(&package, &scoped);
    if let Some(error) = research_error {
        decision.state = "failed".into();
        decision.rejection_reasons.push(format!(
            "Public research failed: {}",
            error.chars().take(240).collect::<String>()
        ));
    } else if account.website_url.is_none()
        && account.domain.is_none()
        && decision.state != "qualified"
        && !decision
            .assessment
            .hard_gates
            .iter()
            .any(|g| g.status == "fail")
    {
        decision.state = "needs_review".into();
        decision
            .rejection_reasons
            .push(if let Some(error) = registry_error.as_ref() {
                format!(
                    "Public business records are temporarily unavailable. {}",
                    error.to_string().chars().take(220).collect::<String>()
                )
            } else {
                "Checking independent business records for the missing evidence.".into()
            });
    }
    if let Some(error) = deep_error {
        decision.rejection_reasons.push(format!(
            "Further research failed: {}",
            error.chars().take(240).collect::<String>()
        ));
    }
    db::verification::assess(&tx, run_id, &package, &mut decision)?;
    if decision.state == "needs_review"
        && (account.domain.is_some() || account.website_url.is_some())
    {
        if let Some(error) = registry_error {
            decision.rejection_reasons.push(format!(
                "Public business records are temporarily unavailable. {}",
                error.to_string().chars().take(220).collect::<String>()
            ));
        }
    }
    db::update_search_run_account(
        &connection,
        run_id,
        account_id,
        db::SearchRunAccountUpdate {
            state: &decision.state,
            score: Some(decision.assessment.total),
            confidence: &decision.evidence_confidence,
            rejection_reasons: &decision.rejection_reasons,
            features: &decision.features,
            assessment: Some(&decision.assessment),
            rank: None,
            result_tier: if matches!(decision.state.as_str(), "qualified" | "needs_review") {
                "near_match"
            } else {
                "excluded"
            },
        },
    )?;
    tx.commit()?;
    Ok(())
}

fn hold_check(state: &AppState, run: &str, id: &str) -> AppResult<()> {
    let c = state.connection()?;
    if !db::search_run_is_cancelled(&c, run)? {
        db::update_search_run_account(
            &c,
            run,
            id,
            db::SearchRunAccountUpdate {
                state: "rejected",
                score: None,
                confidence: "low",
                rejection_reasons: &["Research is on hold for this business.".into()],
                features: &[],
                assessment: None,
                rank: None,
                result_tier: "excluded",
            },
        )?;
    }
    Ok(())
}

/// Emit a progress tick.
///
/// The window adds changed rows at ranking boundaries. This fires once per researched
/// candidate, so reading the full run here made the cost of each tick grow
/// with the pool already researched, quadratic overall, and megabytes of IPC
/// per tick at high candidate targets.
fn publish_search_progress(
    state: &AppState,
    sink: &ProgressSink,
    run_id: &str,
    percent: i64,
    stage: &str,
) -> AppResult<()> {
    let progress = {
        let connection = state.connection()?;
        db::set_search_run_stage(&connection, run_id, percent, stage)?;
        db::get_search_run_progress(&connection, run_id)?
    };
    sink(&progress);
    Ok(())
}

/// Emit the terminal tick for a run that has reached a final state.
pub(crate) fn publish_search_finished(
    state: &AppState,
    sink: &ProgressSink,
    run_id: &str,
) -> AppResult<()> {
    let progress = db::get_search_run_progress(&*state.connection()?, run_id)?;
    sink(&progress);
    Ok(())
}

/// Record a source backoff when an adapter reports `RATE_LIMIT:<source>:<secs>:`.
///
/// Both the map and reference-data lanes encode throttling in the error string,
/// and both must leave a persistent backoff so the next run does not walk
/// straight back into it.
fn record_rate_limit_backoff(state: &AppState, source: &str, error: &AppError) -> AppResult<()> {
    let message = error.to_string();
    let prefix = format!("RATE_LIMIT:{source}:");
    if let Some(rest) = message.strip_prefix(&prefix) {
        let mut parts = rest.splitn(2, ':');
        let seconds = parts
            .next()
            .and_then(|value| value.parse().ok())
            .unwrap_or(60);
        let detail = parts.next().unwrap_or(&message);
        db::set_source_backoff(&*state.connection()?, source, seconds, detail)?;
    }
    Ok(())
}

/// Resolve the description to organization classes, then collect U.S.
/// organizations of those types.
///
/// The resolved class is recorded as a run warning so the user can see exactly
/// what the search was interpreted as before reviewing any candidate.
async fn resolve_and_discover_reference_data(
    state: &AppState,
    run_id: &str,
    query: &str,
    terms: &str,
    geography: &str,
    limit: usize,
    rotation: usize,
) -> AppResult<Vec<DiscoveryResult>> {
    // A description names a need, not a directory heading. The local model
    // proposes the kinds of organization that serve it, and those go first
    // because they are far likelier to be real Wikidata classes than raw
    // keywords from the sentence. Keyword pairs remain the offline fallback.
    let tv = crate::signals::is_tv_query(query);
    let mut phrases = if tv {
        Vec::new()
    } else {
        local_model::propose_audience_types(&state.local_client, query)
            .await
            .unwrap_or_default()
    };
    let proposed = phrases.clone();
    phrases.extend(wikidata::candidate_phrases(terms));

    let classes = if tv {
        vec![wikidata::production_company_class()]
    } else {
        wikidata::resolve_classes(&state.client, &phrases).await?
    };
    if classes.is_empty() {
        // Say exactly what was tried. "No usable candidates" on its own gives
        // the user nothing to act on.
        db::add_search_warning(
            &*state.connection()?,
            run_id,
            SourceWarning {
                source: "Open reference data".into(),
                message: format!(
                    "Could not match this description to a known type of organization. Tried: {}. Naming the kind of organization you want (for example \"talent agency\" or \"literary agency\") usually resolves it.",
                    phrases.join(", ")
                ),
                used_cached_results: false,
                cache_age_hours: None,
            },
        )?;
        return Ok(Vec::new());
    }
    if !proposed.is_empty() {
        db::add_search_warning(
            &*state.connection()?,
            run_id,
            SourceWarning {
                source: "Open reference data".into(),
                message: format!(
                    "Your description was read as needing: {}. Those were looked up in open reference data.",
                    proposed.join(", ")
                ),
                used_cached_results: false,
                cache_age_hours: None,
            },
        )?;
    }
    let summary = classes
        .iter()
        .map(|class| class.label.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    db::add_search_warning(
        &*state.connection()?,
        run_id,
        SourceWarning {
            source: "Open reference data".into(),
            message: format!(
                "\"{terms}\" was interpreted as: {summary}. This lookup checks Wikidata for matching organizations. A directory entry does not establish eligibility."
            ),
            used_cached_results: false,
            cache_age_hours: None,
        },
    )?;
    // Rotation pages deeper into the same class so a repeat search surfaces
    // organizations the previous run did not reach.
    let offset = rotation.saturating_mul(limit.max(1)) % 1_000;
    let (found, warning) = wikidata::discover_instances(
        &state.client,
        &classes,
        limit,
        offset,
        regions::wikidata_state(geography),
    )
    .await?;
    if let Some(message) = warning {
        db::add_search_warning(
            &*state.connection()?,
            run_id,
            SourceWarning {
                source: "Open reference data".into(),
                message,
                used_cached_results: false,
                cache_age_hours: None,
            },
        )?;
    }
    Ok(found)
}

/// Discovery and import for a fresh run. `None` when the run was cancelled.
async fn discover_candidates(
    state: &AppState,
    sink: &ProgressSink,
    run_id: &str,
    brief: &SearchBrief,
) -> AppResult<Option<Vec<String>>> {
    publish_search_progress(state, sink, run_id, 2, "Preparing enabled sources")?;
    let candidate_budget = (brief.result_limit * 5).max(30).clamp(1, 100) as usize;
    // Shifts which bounded regions this run samples first. Without it, repeat
    // searches re-sample one bounding box and return the same companies.
    let rotation = db::search_rotation(&*state.connection()?, run_id)?;
    let mut results = Vec::new();
    let mut early = tokio::task::JoinSet::new();
    let mut started_ids = std::collections::HashSet::new();
    let mut cached_records = std::collections::HashMap::new();
    let automatic_lanes = brief
        .discovery_lanes
        .iter()
        .filter(|lane| lane.mode == "automatic")
        .collect::<Vec<_>>();
    let lane_total = automatic_lanes.len().max(1) as i64;
    for (lane_index, lane) in automatic_lanes.into_iter().enumerate() {
        let lane_start = 5 + (lane_index as i64 * 20 / lane_total);
        publish_search_progress(
            state,
            sink,
            run_id,
            lane_start,
            &format!("Searching {}", lane.label),
        )?;
        let mut cached_at = None;
        let lane_outcome: AppResult<Vec<DiscoveryResult>> = match lane.source.as_str() {
            "overpass" => {
                let mut categories = brief
                    .segments
                    .iter()
                    .filter_map(|segment| segment.discovery_category.clone())
                    .collect::<Vec<_>>();
                categories.sort();
                // The rotation is part of the key so a repeat search reads its
                // own sample rather than replaying the previous run's cache.
                let cache_key = format!(
                    "overpass:{}:{}:r{rotation}",
                    brief.geography.trim().to_ascii_lowercase(),
                    categories.join(",")
                );
                let cached = db::cached_discoveries(&*state.connection()?, &cache_key)?;
                let backoff = db::source_backoff(&*state.connection()?, "overpass")?;
                if let Some((cached_results, _age, timestamp)) =
                    cached.as_ref().filter(|(_, age, _)| *age < 24)
                {
                    cached_at = Some(timestamp.clone());
                    Ok(cached_results.clone())
                } else if let Some(message) = backoff {
                    if let Some((cached_results, age, timestamp)) = cached {
                        cached_at = Some(timestamp);
                        db::add_search_warning(
                            &*state.connection()?,
                            run_id,
                            SourceWarning {
                                source: "OpenStreetMap Overpass".into(),
                                message,
                                used_cached_results: true,
                                cache_age_hours: Some(age),
                            },
                        )?;
                        Ok(cached_results)
                    } else {
                        Err(AppError::Message(message))
                    }
                } else {
                    match adapters::discover_overpass(
                        &state.client,
                        &categories,
                        &brief.geography,
                        candidate_budget,
                        rotation,
                    )
                    .await
                    {
                        Ok(outcome) => {
                            // Partial throttling: some mirrors limited us but
                            // others answered. Record the backoff anyway so the
                            // next run does not walk straight back into it.
                            if let Some(seconds) = outcome.rate_limited {
                                db::set_source_backoff(
                                    &*state.connection()?,
                                    "overpass",
                                    seconds,
                                    "A public Overpass mirror rate-limited part of this search.",
                                )?;
                            }
                            // A sample too large to parse means real results
                            // were discarded. Say which ones, rather than
                            // letting the highest-yield regions vanish.
                            if !outcome.oversized_samples.is_empty() {
                                db::add_search_warning(
                                    &*state.connection()?,
                                    run_id,
                                    SourceWarning {
                                        source: "OpenStreetMap Overpass".into(),
                                        message: format!(
                                            "{} sample(s) were larger than the parse limit and were skipped: {}. Narrow the geography to cover them.",
                                            outcome.oversized_samples.len(),
                                            outcome.oversized_samples.join("; ")
                                        ),
                                        used_cached_results: false,
                                        cache_age_hours: None,
                                    },
                                )?;
                            }
                            if let Some(problem) = outcome.problem() {
                                db::add_search_warning(
                                    &*state.connection()?,
                                    run_id,
                                    SourceWarning {
                                        source: "OpenStreetMap Overpass".into(),
                                        message: problem,
                                        used_cached_results: false,
                                        cache_age_hours: None,
                                    },
                                )?;
                            }
                            // The map servers failed outright. The same
                            // records can be read through different servers.
                            let mut found = outcome.results;
                            if found.is_empty() && !outcome.failures.is_empty() {
                                let fallback = photon::discover(
                                    &state.client,
                                    &categories,
                                    &brief.geography,
                                    candidate_budget,
                                    rotation,
                                )
                                .await;
                                db::add_search_warning(
                                    &*state.connection()?,
                                    run_id,
                                    SourceWarning {
                                        source: "OpenStreetMap Overpass".into(),
                                        message: if fallback.results.is_empty()
                                            && !fallback.failures.is_empty()
                                        {
                                            "Map lookups were incomplete. Retry this area.".into()
                                        } else if fallback.results.is_empty() {
                                            format!(
                                                "A second route to the same OpenStreetMap data (Photon and the OpenStreetMap API) was tried with {} lookups and also returned nothing.",
                                                fallback.lookups
                                            )
                                        } else {
                                            format!(
                                                "{} businesses were read through a second route to the same OpenStreetMap data (Photon and the OpenStreetMap API). It covers a smaller sample than the usual servers.",
                                                fallback.results.len()
                                            )
                                        },
                                        used_cached_results: false,
                                        cache_age_hours: None,
                                    },
                                )?;
                                if !fallback.failures.is_empty() {
                                    db::add_search_warning(
                                        &*state.connection()?,
                                        run_id,
                                        SourceWarning {
                                            source: "OpenStreetMap fallback".into(),
                                            message: format!(
                                                "{} lookups failed. {}",
                                                fallback.failures.len(),
                                                fallback.failures.join(" · ")
                                            ),
                                            used_cached_results: false,
                                            cache_age_hours: None,
                                        },
                                    )?;
                                }
                                found = fallback.results;
                            }
                            // An empty answer is not cached: it is as likely a
                            // failed source as an empty area, and caching it
                            // would repeat the failure for a day.
                            if !found.is_empty() {
                                db::cache_discoveries(
                                    &*state.connection()?,
                                    &cache_key,
                                    "overpass",
                                    &found,
                                )?;
                            }
                            Ok(found)
                        }
                        Err(error) => {
                            let message = error.to_string();
                            if let Some(rest) = message.strip_prefix("RATE_LIMIT:overpass:") {
                                let mut parts = rest.splitn(2, ':');
                                let seconds = parts
                                    .next()
                                    .and_then(|value| value.parse().ok())
                                    .unwrap_or(60);
                                let detail = parts.next().unwrap_or(&message);
                                db::set_source_backoff(
                                    &*state.connection()?,
                                    "overpass",
                                    seconds,
                                    detail,
                                )?;
                            }
                            if let Some((cached_results, age, timestamp)) = cached {
                                cached_at = Some(timestamp);
                                db::add_search_warning(
                                    &*state.connection()?,
                                    run_id,
                                    SourceWarning {
                                        source: "OpenStreetMap Overpass".into(),
                                        message,
                                        used_cached_results: true,
                                        cache_age_hours: Some(age),
                                    },
                                )?;
                                Ok(cached_results)
                            } else {
                                Err(error)
                            }
                        }
                    }
                }
            }
            producer_sites::SOURCE => {
                let sites = producer_sites::candidates(brief);
                if sites.is_empty() {
                    db::add_search_warning(
                        &*state.connection()?,
                        run_id,
                        SourceWarning {
                            source: producer_sites::LABEL.into(),
                            message: "No reviewed producer sites match this geography and the approved exclusions.".into(),
                            used_cached_results: false,
                            cache_age_hours: None,
                        },
                    )?;
                }
                Ok(sites)
            }
            "wikidata" => {
                let terms = local_model::reference_terms(&brief.query);
                let scope = regions::wikidata_state(&brief.geography)
                    .map(|state| state.id)
                    .unwrap_or("us");
                let cache_key = format!("wikidata:{terms}:{scope}:r{rotation}");
                let cached = db::cached_discoveries(&*state.connection()?, &cache_key)?;
                let backoff = db::source_backoff(&*state.connection()?, "wikidata")?;
                if let Some((cached_results, _age, timestamp)) =
                    cached.as_ref().filter(|(_, age, _)| *age < 24)
                {
                    cached_at = Some(timestamp.clone());
                    Ok(cached_results.clone())
                } else if let Some(message) = backoff {
                    match cached {
                        Some((cached_results, age, timestamp)) => {
                            cached_at = Some(timestamp);
                            db::add_search_warning(
                                &*state.connection()?,
                                run_id,
                                SourceWarning {
                                    source: "Open reference data".into(),
                                    message,
                                    used_cached_results: true,
                                    cache_age_hours: Some(age),
                                },
                            )?;
                            Ok(cached_results)
                        }
                        None => Err(AppError::Message(message)),
                    }
                } else {
                    match resolve_and_discover_reference_data(
                        state,
                        run_id,
                        &brief.query,
                        &terms,
                        &brief.geography,
                        candidate_budget,
                        rotation,
                    )
                    .await
                    {
                        Ok(found) => {
                            db::cache_discoveries(
                                &*state.connection()?,
                                &cache_key,
                                "wikidata",
                                &found,
                            )?;
                            Ok(found)
                        }
                        Err(error) => {
                            record_rate_limit_backoff(state, "wikidata", &error)?;
                            Err(error)
                        }
                    }
                }
            }
            source @ ("sec" | "usaspending") => {
                adapters::discover(
                    &state.client,
                    None,
                    source,
                    &brief
                        .segments
                        .iter()
                        .map(|s| s.label.as_str())
                        .collect::<Vec<_>>()
                        .join(" "),
                )
                .await
            }
            "searxng" => {
                let configured = adapters::get_searxng_url(&*state.connection()?)?;
                let source_query = format!(
                    "{} {} {}",
                    brief
                        .segments
                        .first()
                        .map(|item| item.label.as_str())
                        .unwrap_or("company"),
                    brief
                        .positive_signals
                        .first()
                        .map(|item| item.label.as_str())
                        .unwrap_or("company"),
                    brief.geography
                );
                adapters::discover(
                    state.searxng_client(&configured),
                    (!configured.is_empty()).then_some(configured),
                    "searxng",
                    &source_query,
                )
                .await
            }
            _ => Ok(Vec::new()),
        };
        match lane_outcome {
            Ok(mut lane_results) => {
                if let Some(time) = cached_at {
                    for item in &lane_results {
                        cached_records
                            .insert((item.source.clone(), item.source_url.clone()), time.clone());
                    }
                }
                // Check the first few sites while slower sources are still looking.
                if started_ids.is_empty() && lane_total > 1 {
                    lane_results.sort_by_key(|r| std::cmp::Reverse(discovery_priority(r, brief)));
                    for item in lane_results
                        .iter()
                        .filter(|r| r.website_url.is_some())
                        .take(3)
                    {
                        let id = db::import_discovery_result_at(
                            &mut *state.connection()?,
                            run_id,
                            item,
                            cached_records
                                .get(&(item.source.clone(), item.source_url.clone()))
                                .map(String::as_str),
                        )?;
                        if !started_ids.insert(id.clone()) {
                            continue;
                        }
                        let (worker, task_id, plan, events) = (
                            state.clone(),
                            run_id.to_owned(),
                            brief.clone(),
                            sink.clone(),
                        );
                        early.spawn(async move {
                            process_search_candidate(&worker, &task_id, &id, &plan).await?;
                            db::finalize_search_ranking(
                                &*worker.connection()?,
                                &task_id,
                                plan.qualification_threshold,
                                plan.quality_band,
                                plan.result_limit,
                            )?;
                            publish_search_progress(
                                &worker,
                                &events,
                                &task_id,
                                25,
                                "First evidence ready",
                            )
                        });
                    }
                }
                results.append(&mut lane_results)
            }
            Err(error) => db::add_search_warning(
                &*state.connection()?,
                run_id,
                SourceWarning {
                    source: lane.label.clone(),
                    // reqwest otherwise includes the complete SPARQL query in the search UI.
                    message: match error {
                        AppError::Network(e) if lane.source == "wikidata" => {
                            let detail = if e.is_timeout() {
                                "the request timed out".to_string()
                            } else {
                                e.without_url().to_string()
                            };
                            format!("Wikidata lookup failed ({detail}). Other sources can still return results. Retry this search later.")
                        }
                        other => other.to_string(),
                    },
                    used_cached_results: false,
                    cache_age_hours: None,
                },
            )?,
        }
        publish_search_progress(
            state,
            sink,
            run_id,
            5 + ((lane_index as i64 + 1) * 20 / lane_total),
            &format!("Finished {}", lane.label),
        )?;
        if results.len() >= candidate_budget {
            break;
        }
    }
    results.sort_by(|left, right| {
        discovery_priority(right, brief)
            .cmp(&discovery_priority(left, brief))
            .then_with(|| left.company_name.cmp(&right.company_name))
    });
    let mut seen = std::collections::HashSet::new();
    results.retain(|result| {
        let key = (
            result.company_name.to_lowercase(),
            result.location.clone(),
            result.website_url.clone(),
            result.source_external_id.clone(),
            result.source_url.clone(),
        );
        seen.insert(key)
    });
    results.truncate(candidate_budget);
    publish_search_progress(
        state,
        sink,
        run_id,
        30,
        &format!("Found {} candidate records", results.len()),
    )?;
    if results.is_empty() {
        return Err(AppError::Message(
            "No usable candidates were returned by the enabled free sources. Review the source warning or use guided discovery.".into(),
        ));
    }
    while let Some(result) = early.join_next().await {
        result.map_err(|e| AppError::Message(e.to_string()))??;
    }
    let total = results.len() as i64;
    db::set_search_run_counts(&*state.connection()?, run_id, total, 0)?;
    db::set_search_run_progress(&*state.connection()?, run_id, 0, total)?;
    let mut candidate_ids = Vec::with_capacity(results.len());
    let mut seen_accounts = started_ids;
    for result in results {
        if db::search_run_is_cancelled(&*state.connection()?, run_id)? {
            return Ok(None);
        }
        let account_id = if let Some(time) =
            cached_records.get(&(result.source.clone(), result.source_url.clone()))
        {
            db::import_discovery_result_at(&mut *state.connection()?, run_id, &result, Some(time))?
        } else {
            db::import_discovery_result(&mut *state.connection()?, run_id, &result)?
        };
        if !seen_accounts.insert(account_id.clone()) {
            continue;
        }
        db::update_search_run_account(
            &*state.connection()?,
            run_id,
            &account_id,
            db::SearchRunAccountUpdate {
                state: "screening",
                score: None,
                confidence: result.identity_confidence.as_deref().unwrap_or("medium"),
                rejection_reasons: &[],
                features: &[],
                assessment: None,
                rank: None,
                result_tier: "excluded",
            },
        )?;
        candidate_ids.push(account_id);
    }
    Ok(Some(candidate_ids))
}

pub(crate) async fn execute_search_run(
    state: &AppState,
    sink: &ProgressSink,
    run_id: &str,
) -> AppResult<()> {
    let brief = {
        let connection = state.connection()?;
        let run = db::get_search_overview(&connection, run_id)?;
        db::get_search_brief(&connection, &run.brief_id)?
    };
    // A re-score reuses the candidates of an earlier run instead of
    // discovering new ones, so edited rules can be judged against the same
    // companies. Sales searches may reuse pages, TV policies are checked live.
    let reuse_from = db::search_run_reuse_source(&*state.connection()?, run_id)?;
    if scale::enabled(&*state.connection()?, run_id, &brief)? {
        return scale::execute(state, sink, run_id, &brief, reuse_from.as_deref()).await;
    }
    let existing = db::get_search_run(&*state.connection()?, run_id)?;
    let candidate_ids = if !existing.accounts.is_empty() {
        existing
            .accounts
            .into_iter()
            .filter(|r| matches!(r.state.as_str(), "discovered" | "screening" | "researching"))
            .map(|r| r.account.id)
            .collect()
    } else {
        match reuse_from {
            Some(source) => {
                let ids = db::copy_search_candidates(&*state.connection()?, &source, run_id)?;
                if ids.is_empty() {
                    return Err(AppError::Message(
                        "The earlier search has no candidates to re-score.".into(),
                    ));
                }
                let total = ids.len() as i64;
                db::set_search_run_counts(&*state.connection()?, run_id, total, 0)?;
                publish_search_progress(
                    state,
                    sink,
                    run_id,
                    30,
                    &format!("Re-scoring {total} candidates from the earlier search"),
                )?;
                ids
            }
            None => match discover_candidates(state, sink, run_id, &brief).await? {
                Some(ids) => ids,
                None => return Ok(()),
            },
        }
    };
    let total = db::get_search_run(&*state.connection()?, run_id)?
        .accounts
        .len() as i64;
    let mut completed = total.saturating_sub(candidate_ids.len() as i64);
    db::set_search_run_counts(&*state.connection()?, run_id, total, completed)?;
    db::set_search_run_progress(&*state.connection()?, run_id, completed, total)?;
    crate::pilot::capture(&*state.connection()?, run_id)?;
    publish_search_progress(
        state,
        sink,
        run_id,
        40,
        if total == 0 {
            "No automatic candidates found"
        } else {
            "Candidates ready; checking public evidence"
        },
    )?;

    // Research a broad pre-ranked pool with a constant number of candidates in
    // flight. The requested count is the maximum number of strong matches,
    // never a pre-research truncation. Fixed batches used to wait for their
    // slowest site before starting the next, idling most workers at each
    // boundary. These are all distinct hosts; per-site politeness comes from
    // the delay inside the crawl, not from this width.
    const PARALLEL_RESEARCH: usize = 12;
    let budget = search_budget(brief.result_limit);
    let started = std::time::Instant::now();

    let mut stopped_by_budget = false;
    let finalize_every = brief.result_limit.clamp(1, 5);
    let mut since_finalize = finalize_every - 1;
    // Once the requested number of strong matches exists, research one more
    // request-sized slice to confirm the band, then stop starting new work.
    let mut confirmation_quota: Option<i64> = None;
    let mut pending = candidate_ids.iter().cloned();
    let mut tasks = tokio::task::JoinSet::new();
    loop {
        while tasks.len() < PARALLEL_RESEARCH && confirmation_quota != Some(0) {
            let Some(account_id) = pending.next() else {
                break;
            };
            if let Some(quota) = confirmation_quota.as_mut() {
                *quota -= 1;
            }
            let background = state.clone();
            let task_run_id = run_id.to_string();
            let task_brief = brief.clone();
            tasks.spawn(async move {
                let outcome =
                    process_search_candidate(&background, &task_run_id, &account_id, &task_brief)
                        .await;
                (account_id, outcome)
            });
        }
        if tasks.is_empty() {
            break;
        }
        if db::search_run_is_cancelled(&*state.connection()?, run_id)? {
            tasks.abort_all();
            return Ok(());
        }
        let Some(left) = budget.checked_sub(started.elapsed()) else {
            stopped_by_budget = true;
            tasks.abort_all();
            break;
        };
        let Ok(joined) = tokio::time::timeout(left, tasks.join_next()).await else {
            stopped_by_budget = true;
            tasks.abort_all();
            break;
        };
        let (account_id, outcome) = joined
            .ok_or_else(|| AppError::Message("Search research queue stopped unexpectedly.".into()))?
            .map_err(|error| {
                AppError::Message(format!(
                    "Search research worker stopped unexpectedly: {error}"
                ))
            })?;
        if let Err(error) = outcome {
            let reasons = vec![format!(
                "Candidate processing failed: {}",
                error.to_string().chars().take(240).collect::<String>()
            )];
            db::update_search_run_account(
                &*state.connection()?,
                run_id,
                &account_id,
                db::SearchRunAccountUpdate {
                    state: "failed",
                    score: None,
                    confidence: "low",
                    rejection_reasons: &reasons,
                    features: &[],
                    assessment: None,
                    rank: None,
                    result_tier: "excluded",
                },
            )?;
        }
        completed += 1;
        db::set_search_run_progress(&*state.connection()?, run_id, completed, total)?;
        db::set_search_run_counts(&*state.connection()?, run_id, total, completed)?;
        since_finalize += 1;
        if since_finalize >= finalize_every {
            since_finalize = 0;
            let (strong, _) = db::finalize_search_ranking(
                &*state.connection()?,
                run_id,
                brief.qualification_threshold,
                brief.quality_band,
                brief.result_limit,
            )?;
            if confirmation_quota.is_none() && strong >= brief.result_limit {
                confirmation_quota = Some(brief.result_limit);
            }
        }
        publish_search_progress(
            state,
            sink,
            run_id,
            40 + (completed * 55 / total.max(1)),
            &format!("Researched {completed} of {total} discovered candidates"),
        )?;
    }
    if db::search_run_is_cancelled(&*state.connection()?, run_id)? {
        return Ok(());
    }
    db::set_search_run_progress(&*state.connection()?, run_id, completed, total)?;
    publish_search_progress(state, sink, run_id, 98, "Finalizing ranked results")?;
    db::finalize_search_ranking(
        &*state.connection()?,
        run_id,
        brief.qualification_threshold,
        brief.quality_band,
        brief.result_limit,
    )?;
    // A run stopped by its time budget left candidates unresearched. Recording
    // that keeps "we ran out of time" distinct from "these did not qualify",
    // without it the UI blamed the score band for an unfinished search.
    let unresearched = (total - completed).max(0);
    if stopped_by_budget && unresearched > 0 {
        db::add_search_warning(
            &*state.connection()?,
            run_id,
            SourceWarning {
                source: "Search time budget".into(),
                message: format!(
                    "The search reached its {}-second budget with {unresearched} of {total} discovered candidates still unresearched. Those candidates were not rejected; they were never checked. Run the search again to continue, or request fewer results.",
                    budget.as_secs()
                ),
                used_cached_results: false,
                cache_age_hours: None,
            },
        )?;
    }
    {
        let connection = state.connection()?;
        if db::search_run_is_cancelled(&connection, run_id)? {
            return Ok(());
        }
        crate::workflow::record_run(&connection, &db::get_search_run(&connection, run_id)?, None)?;
        db::finish_search_run(&connection, run_id, "complete", None)?;
    }
    publish_search_finished(state, sink, run_id)?;
    Ok(())
}

/// Rank a discovered record before research.
///
/// This decides which candidates survive truncation to the candidate budget, so
/// relevance to the approved brief leads and metadata completeness breaks ties.
/// Ordering on completeness alone kept the best-documented records rather than
/// the ones most likely to fit.
fn discovery_priority(result: &DiscoveryResult, brief: &SearchBrief) -> i64 {
    let identity = match result.identity_confidence.as_deref() {
        Some("high") => 20,
        Some("medium") => 12,
        _ => 0,
    };
    let completeness = identity
        + if result.website_url.is_some() { 45 } else { 0 }
        + if result.domain.is_some() { 20 } else { 0 }
        + if result.business_phone.is_some() {
            10
        } else {
            0
        }
        + if result.location.is_some() { 5 } else { 0 };
    // This changes only crawl order. No score, permission or route
    // is awarded for appearing in the reviewed list.
    let first_party =
        if result.source == producer_sites::LABEL && crate::signals::is_tv_search(brief) {
            150
        } else {
            0
        };
    relevance_score(result, brief) * 4 + completeness + first_party
}

/// Whole-word overlap between a discovered record and the approved brief.
fn relevance_score(result: &DiscoveryResult, brief: &SearchBrief) -> i64 {
    let haystack = normalized_tokens(&format!("{} {}", result.company_name, result.reason));
    let padded = format!(" {haystack} ");
    let mut score = 0;
    for segment in &brief.segments {
        if term_hit(&padded, &segment.label) {
            score += 12;
        }
        if let Some(category) = &segment.discovery_category {
            if term_hit(&padded, &category.replace('_', " ")) {
                score += 8;
            }
        }
    }
    for rule in &brief.positive_signals {
        if rule
            .keywords
            .iter()
            .any(|keyword| term_hit(&padded, keyword))
        {
            score += 5;
        }
    }
    score.min(60)
}

fn normalized_tokens(value: &str) -> String {
    value
        .to_ascii_lowercase()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// True when any word of `term` (of real length) appears in the padded haystack.
fn term_hit(padded_haystack: &str, term: &str) -> bool {
    normalized_tokens(term)
        .split(' ')
        .filter(|word| word.len() >= 4)
        .any(|word| padded_haystack.contains(&format!(" {word} ")))
}

/// Wall-clock budget for researching a run's candidate pool.
///
/// The old fixed 45 seconds could not research the pool a 25- or 50-result
/// request implies, so large requests silently returned a thin slice.
fn search_budget(result_limit: i64) -> Duration {
    Duration::from_secs((45 + result_limit.max(0) * 3).clamp(45, 240) as u64)
}

#[cfg(test)]
mod ranking_tests {
    use super::*;

    #[test]
    fn research_budget_scales_with_the_requested_result_count() {
        // A fixed 45 seconds could not research the pool that a 25- or
        // 50-result request implies, so large requests silently returned a
        // thin slice and blamed the score band for it.
        assert_eq!(search_budget(10).as_secs(), 75);
        assert_eq!(search_budget(25).as_secs(), 120);
        assert_eq!(search_budget(50).as_secs(), 195);
        // Bounded at both ends so a hand-edited brief cannot stall a search.
        assert_eq!(search_budget(0).as_secs(), 45);
        assert_eq!(search_budget(-5).as_secs(), 45);
        assert_eq!(search_budget(10_000).as_secs(), 240);
    }

    fn discovery(name: &str, reason: &str, website: bool) -> DiscoveryResult {
        DiscoveryResult {
            source: "OpenStreetMap".into(),
            company_name: name.into(),
            domain: website.then(|| "example.com".into()),
            website_url: website.then(|| "https://example.com".into()),
            external_id: None,
            reason: reason.into(),
            source_url: "https://www.openstreetmap.org/node/1".into(),
            source_external_id: None,
            provenance: None,
            business_phone: None,
            location: Some("Ohio, United States".into()),
            identity_confidence: Some("medium".into()),
        }
    }

    fn brief_for(segment: &str, label: &str) -> SearchBrief {
        SearchBrief {
            related_segments: vec![],
            id: "b".into(),
            query: "q".into(),
            product_summary: "p".into(),
            customer_outcome: "o".into(),
            segments: vec![TargetSegment {
                id: segment.into(),
                label: label.into(),
                discovery_category: Some(segment.into()),
            }],
            geography: "Ohio".into(),
            company_sizes: vec![],
            target_personas: vec![],
            positive_signals: vec![QualificationRule {
                id: "after_hours".into(),
                label: "After-hours service".into(),
                component: "signal".into(),
                keywords: vec!["emergency service".into()],
                points: 55,
                hard_gate: false,
                origin: "pack".into(),
            }],
            exclusions: vec![],
            discovery_lanes: vec![],
            result_limit: 10,
            qualification_threshold: 70,
            quality_band: 12,
            approved: true,
            assumptions: vec![],
            interpreter: "manual_rules".into(),
            model_tag: None,
            model_digest: None,
            prompt_version: SEARCH_PROMPT_VERSION.into(),
            created_at: "now".into(),
        }
    }

    #[test]
    fn pre_ranking_prefers_relevance_over_metadata_completeness() {
        let brief = brief_for("plumber", "Plumbing services");
        // Ranking on completeness alone kept the best-documented record even
        // when it had nothing to do with the brief.
        let relevant_sparse = discovery(
            "Reliable Plumbing",
            "Mapped plumber in the bounded Ohio sample.",
            false,
        );
        let irrelevant_complete = discovery(
            "Bloom Florist",
            "Mapped florist in the bounded Ohio sample.",
            true,
        );
        assert!(
            discovery_priority(&relevant_sparse, &brief)
                > discovery_priority(&irrelevant_complete, &brief),
            "a relevant candidate must outrank a merely well-documented one"
        );
    }

    #[test]
    fn completeness_still_breaks_ties_between_equally_relevant_records() {
        let brief = brief_for("plumber", "Plumbing services");
        let reason = "Mapped plumber in the bounded Ohio sample.";
        assert!(
            discovery_priority(&discovery("A Plumbing", reason, true), &brief)
                > discovery_priority(&discovery("B Plumbing", reason, false), &brief)
        );
    }

    #[test]
    fn relevance_scoring_ignores_short_noise_words() {
        let brief = brief_for("plumber", "Plumbing services");
        // "in", "the" and similar must never earn relevance points.
        let noise = discovery("Generic Co", "in the of and", false);
        assert_eq!(relevance_score(&noise, &brief), 0);
    }
}

/// Live yield evaluation against the real public sources.
///
/// Ignored by default: it needs network access and takes minutes. Run it with
/// `scripts/live-search-eval.sh`, before and after a change, and compare. It
/// prints a readable summary and, when `LIVE_EVAL_REPORT` names a file, writes
/// the same results there as JSON, including every quoted reason for the
/// matches, so each one can be checked by hand against its source page.
#[cfg(test)]
mod live_eval {
    use super::*;
    use crate::{build_client, build_local_client, research};
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    /// One request per signal pack and lane, in different parts of the country,
    /// so a result reflects the pipeline rather than one well-mapped city.
    const BRIEFS: &[(&str, &str)] = &[
        (
            "I sell payroll and shift scheduling software to restaurants with hourly staff",
            "Austin, TX",
        ),
        (
            "We sell HIPAA compliance and patient data security software to dental practices",
            "Pennsylvania",
        ),
        (
            "I am a screenwriter with a pilot script looking for literary representation",
            "United States",
        ),
        (
            "I sell an after-hours phone answering service to plumbing companies",
            "Denver, CO",
        ),
        (
            "We sell point of sale and online ordering systems to coffee shops and bakeries",
            "Seattle, WA",
        ),
        (
            "We sell reputation management and local SEO services to HVAC contractors",
            "Phoenix, AZ",
        ),
        (
            "We sell managed IT support and cybersecurity to accounting firms",
            "Ohio",
        ),
        (
            "We sell fleet tracking and logistics software to moving companies",
            "Florida",
        ),
    ];

    /// Near matches listed per request. Strong matches are always all listed.
    const NEAR_MATCHES_REPORTED: usize = 10;

    #[tokio::test]
    #[ignore]
    async fn live_search_yield_eval() {
        let directory = tempfile::tempdir().unwrap();
        let state = AppState {
            database: Arc::new(Mutex::new(
                db::open(&directory.path().join("eval.sqlite3")).unwrap(),
            )),
            client: build_client().unwrap(),
            local_client: build_local_client().unwrap(),
            app_data_dir: directory.path().to_path_buf(),
            project_id: "default".into(),
            robots: Arc::default(),
            fetcher: Arc::new(research::PublicFetcher {
                client: build_client().unwrap(),
            }),
        };
        let sink: ProgressSink = Arc::new(|_| {});
        let mut requests = Vec::new();
        const PILOT: &[(&str, &str)] = &[
            (
                "Find television production companies that accept open queries for TV shows",
                "United States",
            ),
            ("I sell an AI receptionist to plumbers", "Denver, CO"),
            (
                "I sell an AI receptionist to HVAC contractors",
                "Phoenix, AZ",
            ),
        ];
        let briefs = if std::env::var_os("PROSPECTOR_TV_ONLY").is_some() {
            &PILOT[..1]
        } else if std::env::var_os("PROSPECTOR_PILOT").is_some() {
            PILOT
        } else {
            BRIEFS
        };
        for (query, geography) in briefs {
            let mut brief = local_model::interpret_search_brief(query, None, geography, 10, None)
                .await
                .unwrap();
            brief.approved = true;
            let run = db::create_search_run(&state.connection().unwrap(), &brief).unwrap();
            let started = std::time::Instant::now();
            adapters::take_overpass_trace();
            let outcome = execute_search_run(&state, &sink, &run.id).await;
            {
                let c = state.connection().unwrap();
                let mut stmt=c.prepare("SELECT substr(last_error,1,100),count(*) FROM jobs WHERE status='failed' GROUP BY 1 ORDER BY 2 DESC LIMIT 5").unwrap();
                for row in stmt
                    .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
                    .unwrap()
                {
                    eprintln!("Research failures {:?}", row.unwrap());
                }
            }
            let elapsed = started.elapsed().as_secs();
            println!("\n=== {query} ({geography})");
            if let Err(error) = &outcome {
                println!("run error: {error}");
                // As the app does: a run that stopped on an error is closed,
                // or it would block the next request as still running.
                db::finish_search_run(
                    &state.connection().unwrap(),
                    &run.id,
                    "failed",
                    Some(&error.to_string()),
                )
                .unwrap();
            }
            let run = db::get_search_run(&state.connection().unwrap(), &run.id).unwrap();
            for warning in &run.warnings {
                println!("warning [{}]: {}", warning.source, warning.message);
            }
            // What each request to each map server did, so a slow server can
            // be told from a refusing one.
            let map_requests = adapters::take_overpass_trace();
            for attempt in &map_requests {
                println!(
                    "map request {:<24} {:>5.1}s {} ({} businesses{})",
                    attempt.host,
                    attempt.seconds,
                    attempt.outcome,
                    attempt.businesses,
                    if attempt.with_website {
                        ", with website"
                    } else {
                        ""
                    }
                );
            }
            let researched = run
                .accounts
                .iter()
                .filter(|item| !matches!(item.state.as_str(), "screening" | "researching"))
                .collect::<Vec<_>>();
            let with_evidence = researched
                .iter()
                .filter(|item| {
                    db::get_package(&state.connection().unwrap(), &item.account.id)
                        .map(|package| {
                            package
                                .evidence
                                .iter()
                                .any(|evidence| !evidence.source_kind.ends_with("_record"))
                        })
                        .unwrap_or(false)
                })
                .count();
            let with_website = run
                .accounts
                .iter()
                .filter(|item| item.account.website_url.is_some())
                .count();
            println!(
                "wall {elapsed}s · found {} · with website {with_website} · researched {} · with page evidence {with_evidence} · strong {} · near {}",
                run.candidate_count,
                researched.len(),
                run.strong_count,
                run.near_match_count
            );
            if std::env::var_os("PROSPECTOR_COUNTS_ONLY").is_some() {
                assert!(outcome.is_ok(), "Live evaluation did not complete");
                requests.push(json!({
                    "wallSeconds": elapsed, "found": run.candidate_count,
                    "withWebsite": with_website, "researched": researched.len(),
                    "withPageEvidence": with_evidence, "strong": run.strong_count,
                    "near": run.near_match_count,
                }));
                continue;
            }
            let mut rules = Vec::new();
            for rule in &brief.positive_signals {
                let hits = researched
                    .iter()
                    .filter(|item| {
                        item.matched_features
                            .iter()
                            .any(|feature| feature.rule_id == rule.id)
                    })
                    .count();
                println!(
                    "rule {:<28} hit {hits}/{}",
                    rule.id,
                    researched.len().max(1)
                );
                rules.push(json!({ "id": rule.id, "label": rule.label, "hits": hits }));
            }
            let mut by_source: HashMap<&str, usize> = HashMap::new();
            for item in &run.accounts {
                *by_source.entry(item.discovery_source.as_str()).or_default() += 1;
            }
            for item in run
                .accounts
                .iter()
                .filter(|i| i.discovery_source == producer_sites::LABEL)
            {
                let facts = item
                    .matched_features
                    .iter()
                    .map(|f| f.rule_id.as_str())
                    .collect::<Vec<_>>();
                println!(
                    "Producer check [{}] {} {facts:?}",
                    item.result_tier, item.account.name
                );
            }
            let mut ranked = run
                .accounts
                .iter()
                .filter(|item| item.result_tier != "excluded")
                .collect::<Vec<_>>();
            ranked.sort_by_key(|item| item.rank.unwrap_or(i64::MAX));
            let mut matches = Vec::new();
            let mut near_reported = 0;
            for item in &ranked {
                let strong = item.result_tier == "strong";
                if !strong {
                    if near_reported == NEAR_MATCHES_REPORTED {
                        continue;
                    }
                    near_reported += 1;
                }
                let package =
                    db::get_package(&state.connection().unwrap(), &item.account.id).unwrap();
                let signals = item
                    .matched_features
                    .iter()
                    .filter(|feature| feature.component == "signal")
                    .map(|feature| {
                        let evidence = package
                            .evidence
                            .iter()
                            .find(|evidence| feature.evidence_ids.contains(&evidence.id));
                        json!({
                            "label": feature.label,
                            "quote": evidence
                                .map(|evidence| evidence.excerpt.chars().take(240).collect::<String>()),
                            "sourceUrl": evidence.map(|evidence| evidence.source_url.clone()),
                        })
                    })
                    .collect::<Vec<_>>();
                if matches.len() < 5 {
                    println!(
                        "  #{} {} [{}] score {} · {}",
                        item.rank.unwrap_or_default(),
                        item.account.name,
                        item.result_tier,
                        item.score.unwrap_or_default(),
                        item.account.website_url.as_deref().unwrap_or("no website")
                    );
                    for signal in &signals {
                        println!(
                            "      {}: \"{}\"",
                            signal["label"].as_str().unwrap_or_default(),
                            signal["quote"].as_str().unwrap_or_default()
                        );
                    }
                }
                matches.push(json!({
                    "rank": item.rank,
                    "name": item.account.name,
                    "tier": item.result_tier,
                    "score": item.score,
                    "website": item.account.website_url,
                    "location": item.account.location,
                    "industry": item.account.industry,
                    "discoverySource": item.discovery_source,
                    "discoveryReason": item.discovery_reason,
                    "rejectionReasons": item.rejection_reasons,
                    "signals": signals,
                }));
            }
            // Compare the two shortlist settings against identical pages. The
            // diagnostic never changes the saved ranking or fetches a site twice.
            let wider = if std::env::var_os("PROSPECTOR_PILOT").is_some() && outcome.is_ok() {
                let mut conn = state.connection().unwrap();
                let tx = conn.transaction().unwrap();
                let (count, _) = db::finalize_search_ranking(
                    &tx,
                    &run.id,
                    brief.qualification_threshold,
                    20,
                    brief.result_limit,
                )
                .unwrap();
                tx.rollback().unwrap();
                println!(
                    "Shortlist comparison: {} within {} points, {count} within 20 points",
                    run.strong_count, brief.quality_band
                );
                Some(count)
            } else {
                None
            };
            requests.push(json!({
                "wideShortlist": wider,
                "query": query,
                "geography": geography,
                "segments": brief.segments.iter().map(|segment| &segment.label).collect::<Vec<_>>(),
                "lanes": brief
                    .discovery_lanes
                    .iter()
                    .filter(|lane| lane.mode == "automatic")
                    .map(|lane| &lane.source)
                    .collect::<Vec<_>>(),
                "error": outcome.err().map(|error| error.to_string()),
                "warnings": run.warnings,
                "mapRequests": map_requests,
                "wallSeconds": elapsed,
                "found": run.candidate_count,
                "foundBySource": by_source,
                "withWebsite": with_website,
                "researched": researched.len(),
                "withPageEvidence": with_evidence,
                "strong": run.strong_count,
                "near": run.near_match_count,
                "rules": rules,
                "matches": matches,
            }));
        }
        if let Ok(path) = std::env::var("LIVE_EVAL_REPORT") {
            let report = json!({
                "generatedAt": db::now(),
                "commit": std::env::var("GITHUB_SHA").ok(),
                "resultLimit": 10,
                "requests": requests,
            });
            std::fs::write(&path, serde_json::to_string_pretty(&report).unwrap()).unwrap();
            println!("\nreport written to {path}");
        }
    }
}

/// Re-scoring an earlier run's candidates with edited rules.
#[cfg(test)]
mod rescore_tests {
    use super::*;
    use crate::{build_client, build_local_client, research, safety};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    /// Serves each site's homepage, answers 404 for everything else, and
    /// counts every request.
    struct Sites {
        homepages: HashMap<String, String>,
        requests: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl research::Fetcher for Sites {
        async fn fetch(&self, url: url::Url) -> AppResult<safety::FetchResult> {
            self.requests.fetch_add(1, Ordering::SeqCst);
            match self.homepages.get(url.as_str()) {
                Some(text) => Ok(safety::FetchResult {
                    final_url: url.clone(),
                    title: "Home".into(),
                    text: text.clone(),
                    links: vec![],
                    etag: None,
                    modified_at: None,
                    cached_at: None,
                    tv_form: None,
                    contact_blocks: None,
                    technologies: vec![],
                }),
                None => Err(AppError::Message(
                    "Source returned HTTP 404 Not Found.".into(),
                )),
            }
        }
    }

    #[tokio::test]
    async fn live_policy_sites_survive_reference_backoff_without_replaying_old_permission() {
        let directory = tempfile::tempdir().unwrap();
        let mut brief = local_model::interpret_search_brief(
            "Find TV production companies open to unsolicited queries for television shows",
            None,
            "United States",
            10,
            None,
        )
        .await
        .unwrap();
        brief.approved = true;
        // Isolate the policy fallback by disabling the live bulk source.
        brief
            .discovery_lanes
            .retain(|lane| lane.source != "overture");
        let rows = producer_sites::candidates(&brief);
        let first = &rows[0];
        // All responses are fictional. Only one site supplies both producer
        // identity and a policy. The static list must never qualify the rest.
        let text = format!(
            "We are a production company. We accept open TV queries at queries@{}.",
            first.domain.as_ref().unwrap()
        );
        let mut state = AppState {
            database: Arc::new(Mutex::new(
                db::open(&directory.path().join("policy.sqlite3")).unwrap(),
            )),
            client: build_client().unwrap(),
            local_client: build_local_client().unwrap(),
            app_data_dir: directory.path().to_path_buf(),
            project_id: "default".into(),
            robots: Arc::default(),
            fetcher: Arc::new(Sites {
                homepages: HashMap::from([(first.source_url.clone(), text)]),
                requests: AtomicUsize::new(0),
            }),
        };
        db::set_source_backoff(
            &state.connection().unwrap(),
            "wikidata",
            3600,
            "Directory unavailable",
        )
        .unwrap();
        let run = db::create_search_run(&state.connection().unwrap(), &brief).unwrap();
        let sink: ProgressSink = Arc::new(|_| {});
        execute_search_run(&state, &sink, &run.id).await.unwrap();
        let run = db::get_search_run(&state.connection().unwrap(), &run.id).unwrap();
        assert_eq!(run.accounts.len(), rows.len());
        assert!(run
            .warnings
            .iter()
            .any(|w| w.message.contains("Directory unavailable")));
        assert_eq!(run.strong_count, 1);
        assert!(run
            .accounts
            .iter()
            .any(|r| r.result_tier == "strong" && r.discovery_source == producer_sites::LABEL));
        state.fetcher = Arc::new(Sites {
            homepages: HashMap::new(),
            requests: AtomicUsize::new(0),
        });
        brief.id = "second-tv-check".into();
        let next = db::create_search_run(&state.connection().unwrap(), &brief).unwrap();
        db::set_search_run_reuse(&state.connection().unwrap(), &next.id, &run.id).unwrap();
        execute_search_run(&state, &sink, &next.id).await.unwrap();
        let next = db::get_search_run(&state.connection().unwrap(), &next.id).unwrap();
        assert_eq!(next.strong_count, 0);
        assert!(!next
            .accounts
            .iter()
            .flat_map(|r| &r.matched_features)
            .any(|f| f.rule_id == "tv_route"));
    }

    #[tokio::test]
    async fn a_rescore_reuses_candidates_and_cached_pages_without_network() {
        let directory = tempfile::tempdir().unwrap();
        let pages = [
            ("Barton Taqueria", "Barton Taqueria serves tacos at three Austin locations.\nWe're hiring servers and line cooks now.\nFlexible shifts and weekly pay for every team member.\nEmail hello@bartontaqueria.example"),
            ("Quiet Cafe", "A quiet cafe run by two owners on Cesar Chavez.\nWe are not hiring at this time.\nEmail hello@quietcafe.example"),
        ];
        let domain = |name: &str| format!("{}.example", name.to_ascii_lowercase().replace(' ', ""));
        let sites = Arc::new(Sites {
            homepages: pages
                .iter()
                .map(|(name, text)| (format!("https://{}/", domain(name)), text.to_string()))
                .collect(),
            requests: AtomicUsize::new(0),
        });
        let state = AppState {
            database: Arc::new(Mutex::new(
                db::open(&directory.path().join("rescore.sqlite3")).unwrap(),
            )),
            client: build_client().unwrap(),
            local_client: build_local_client().unwrap(),
            app_data_dir: directory.path().to_path_buf(),
            project_id: "default".into(),
            robots: Arc::default(),
            fetcher: sites.clone(),
        };
        let mut brief = local_model::interpret_search_brief(
            "I sell payroll and shift scheduling software to restaurants with hourly staff",
            None,
            "Austin, TX",
            10,
            None,
        )
        .await
        .unwrap();
        brief.approved = true;

        // A first run discovers and researches both candidates.
        let first = db::create_search_run(&state.connection().unwrap(), &brief).unwrap();
        for (index, (name, _)) in pages.iter().enumerate() {
            let result = DiscoveryResult {
                source: "OpenStreetMap".into(),
                company_name: (*name).into(),
                domain: Some(domain(name)),
                website_url: Some(format!("https://{}/", domain(name))),
                external_id: None,
                reason: "Mapped restaurant in the bounded Austin metro sample.".into(),
                source_url: format!("https://www.openstreetmap.org/node/{index}"),
                source_external_id: None,
                provenance: None,
                business_phone: None,
                location: Some("Austin metro, Texas, United States".into()),
                identity_confidence: Some("medium".into()),
            };
            let account_id =
                db::import_discovery_result(&mut state.connection().unwrap(), &first.id, &result)
                    .unwrap();
            process_search_candidate(&state, &first.id, &account_id, &brief)
                .await
                .unwrap();
        }
        db::finish_search_run(&state.connection().unwrap(), &first.id, "complete", None).unwrap();
        let first_requests = sites.requests.load(Ordering::SeqCst);
        assert!(first_requests > 0);

        // The user marks a rule required and re-scores the same candidates.
        let mut edited = brief.clone();
        edited.id = "edited-brief".into();
        edited.positive_signals[0].hard_gate = true;
        let rescore = db::create_search_run(&state.connection().unwrap(), &edited).unwrap();
        db::set_search_run_reuse(&state.connection().unwrap(), &rescore.id, &first.id).unwrap();
        let sink: ProgressSink = Arc::new(|_| {});
        execute_search_run(&state, &sink, &rescore.id)
            .await
            .unwrap();

        assert_eq!(
            sites.requests.load(Ordering::SeqCst),
            first_requests,
            "the re-score made no network request"
        );
        let run = db::get_search_run(&state.connection().unwrap(), &rescore.id).unwrap();
        assert_eq!(run.accounts.len(), 2);
        let state_of = |name: &str| {
            run.accounts
                .iter()
                .find(|item| item.account.name == name)
                .map(|item| item.state.clone())
                .unwrap()
        };
        assert_eq!(state_of("Barton Taqueria"), "qualified");
        assert_ne!(state_of("Quiet Cafe"), "qualified");
        assert!(run
            .rule_health
            .iter()
            .any(|rate| rate.rule_id == edited.positive_signals[0].id && rate.assessed == 2));
    }
}

/// Exports what the interface would show for one search over the bundled
/// evaluation corpus, so screenshots and the README recording can be made
/// without the network.
///
/// The companies are fictional. Everything else is the application's own
/// output: the plan comes from the real planner, and the pages are crawled,
/// quoted, scored and ranked by the same code a live search runs. No draft is
/// included, because a draft needs the local model.
#[cfg(test)]
mod demo_fixture {
    use super::*;
    use crate::{build_client, build_local_client, eval_fixtures, research, safety};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    struct Corpus {
        pages: HashMap<String, (String, String, Vec<url::Url>)>,
    }

    #[async_trait::async_trait]
    impl research::Fetcher for Corpus {
        async fn fetch(&self, url: url::Url) -> AppResult<safety::FetchResult> {
            match self.pages.get(url.as_str()) {
                Some((title, text, links)) => Ok(safety::FetchResult {
                    final_url: url.clone(),
                    title: title.clone(),
                    text: text.clone(),
                    links: links.clone(),
                    etag: None,
                    modified_at: None,
                    cached_at: None,
                    tv_form: None,
                    contact_blocks: None,
                    technologies: vec![],
                }),
                None => Err(AppError::Message(
                    "Source returned HTTP 404 Not Found.".into(),
                )),
            }
        }
    }

    fn domain(name: &str) -> String {
        let slug = name
            .to_ascii_lowercase()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>();
        format!("{slug}.example")
    }

    #[tokio::test]
    #[ignore = "writes demo data to the file named by DEMO_FIXTURE"]
    async fn export_demo_fixture() {
        let Ok(path) = std::env::var("DEMO_FIXTURE") else {
            return;
        };
        let case = &eval_fixtures::CASES[0];
        let mut pages = HashMap::new();
        for site in case.sites {
            let root = format!("https://{}", domain(site.name));
            let links = site
                .pages
                .iter()
                .map(|(page, _, _)| url::Url::parse(&format!("{root}{page}")).unwrap())
                .collect::<Vec<_>>();
            for (page, title, text) in site.pages {
                pages.insert(
                    format!("{root}{page}"),
                    (title.to_string(), text.to_string(), links.clone()),
                );
            }
        }
        let directory = tempfile::tempdir().unwrap();
        let state = AppState {
            database: Arc::new(Mutex::new(
                db::open(&directory.path().join("demo.sqlite3")).unwrap(),
            )),
            client: build_client().unwrap(),
            local_client: build_local_client().unwrap(),
            app_data_dir: directory.path().to_path_buf(),
            project_id: "default".into(),
            robots: Arc::default(),
            fetcher: Arc::new(Corpus { pages }),
        };
        let mut brief =
            local_model::interpret_search_brief(case.query, None, case.geography, 10, None)
                .await
                .unwrap();
        brief.approved = true;

        let first = db::create_search_run(&state.connection().unwrap(), &brief).unwrap();
        for (index, site) in case.sites.iter().enumerate() {
            let result = DiscoveryResult {
                source: "OpenStreetMap".into(),
                company_name: site.name.into(),
                domain: Some(domain(site.name)),
                website_url: Some(format!("https://{}/", domain(site.name))),
                external_id: None,
                reason: site.record.1.into(),
                source_url: format!("https://www.openstreetmap.org/node/{}", 4_100_000 + index),
                source_external_id: None,
                provenance: None,
                business_phone: None,
                location: Some(site.location.into()),
                identity_confidence: Some("medium".into()),
            };
            let account_id =
                db::import_discovery_result(&mut state.connection().unwrap(), &first.id, &result)
                    .unwrap();
            process_search_candidate(&state, &first.id, &account_id, &brief)
                .await
                .unwrap();
        }
        db::finish_search_run(&state.connection().unwrap(), &first.id, "complete", None).unwrap();

        // Ranking runs as part of a search; reuse the candidates just researched.
        let mut ranked_brief = brief.clone();
        ranked_brief.id = "demo-brief".into();
        let run = db::create_search_run(&state.connection().unwrap(), &ranked_brief).unwrap();
        db::set_search_run_reuse(&state.connection().unwrap(), &run.id, &first.id).unwrap();
        let sink: ProgressSink = Arc::new(|_| {});
        execute_search_run(&state, &sink, &run.id).await.unwrap();

        let connection = state.connection().unwrap();
        let run = db::get_search_run(&connection, &run.id).unwrap();
        let packages = run
            .accounts
            .iter()
            .map(|item| {
                (
                    item.account.id.clone(),
                    db::get_package_for_run(&connection, &item.account.id, Some(&run.id)).unwrap(),
                )
            })
            .collect::<HashMap<_, _>>();
        let fixture = serde_json::json!({
            "brief": ranked_brief,
            "run": run,
            "accounts": db::list_accounts(&connection).unwrap(),
            "packages": packages,
            "sourceCapabilities": db::source_capabilities(&connection).unwrap(),
        });
        std::fs::write(&path, serde_json::to_string_pretty(&fixture).unwrap()).unwrap();
    }
}
