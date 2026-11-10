//! The commands the interface can invoke. Each is a thin, typed entry point
//! over the database, research and local-model layers.

use crate::error::AppError;
use crate::error::AppResult;
use crate::jobs::{
    create_job, create_job_with_request, execute_generation_job, execute_research, fail_job,
    process_pending_jobs,
};
use crate::models::*;
use crate::search_run::{execute_search_run, publish_search_finished};
use crate::window_progress_sink;
use crate::AppState;
use crate::{adapters, db, local_model, safety, signals};
use rusqlite::params;
use tauri::AppHandle;
use tauri::Emitter;
use tauri::State;

#[tauri::command]
pub(crate) fn bootstrap_app(state: State<'_, AppState>) -> AppResult<DashboardSnapshot> {
    let connection = state.connection()?;
    // Freshness is a pure function of `retrieved_at`, so it is derived in the
    // read query rather than persisted. This used to rewrite the entire
    // evidence table and then recompute quality flags for every account on
    // every bootstrap, and the frontend bootstraps on mount, after each search
    // run, after each draft, after imports and deletes, and hourly. Flags are
    // recomputed on the write path, where evidence actually changes.
    db::recover_interrupted_jobs(&connection)?;
    let pending_jobs = connection.query_row(
        "SELECT count(*) FROM jobs WHERE status='pending'",
        [],
        |row| row.get(0),
    )?;
    Ok(DashboardSnapshot {
        sales_play: db::load_sales_play(&connection)?,
        offer_profile: db::load_offer_profile(&connection)?,
        accounts: db::list_accounts(&connection)?,
        pending_jobs,
        due_for_daily_scan: db::due_for_daily_scan(&connection)?,
        source_capabilities: db::source_capabilities(&connection)?,
        search_runs: db::list_search_runs(&connection)?,
    })
}

#[tauri::command]
pub(crate) fn save_sales_play(
    state: State<'_, AppState>,
    sales_play: SalesPlay,
) -> AppResult<SalesPlay> {
    db::save_sales_play(&*state.connection()?, sales_play)
}

#[tauri::command]
pub(crate) async fn propose_sales_play(
    state: State<'_, AppState>,
    context: String,
    current: SalesPlay,
) -> AppResult<SalesPlay> {
    let context = context.trim();
    if context.len() < 12 {
        return Err(AppError::Message(
            "Add a website URL or a short description of the offer first.".into(),
        ));
    }
    let source_text = if context.starts_with("http://") || context.starts_with("https://") {
        let target = url::Url::parse(context)?;
        if let Ok(robots_url) = target.join("/robots.txt") {
            if let Ok(robots) = safety::fetch_public(&state.client, robots_url).await {
                if !safety::robots_allows(&robots.text, target.path()) {
                    return Err(AppError::Message(
                        "The website excludes this page in robots.txt.".into(),
                    ));
                }
            }
        }
        let page = safety::fetch_public(&state.client, target).await?;
        format!(
            "Source URL: {}\nTitle: {}\nSanitized public text:\n{}",
            page.final_url, page.title, page.text
        )
    } else {
        context.chars().take(5_000).collect()
    };
    local_model::propose_sales_play(&state.local_client, &source_text, current).await
}

#[tauri::command]
pub(crate) async fn interpret_prospecting_query(
    state: State<'_, AppState>,
    query: String,
    geography: String,
    result_limit: i64,
    product_website: Option<String>,
) -> AppResult<SearchBrief> {
    let clean_query = query.trim().chars().take(5_000).collect::<String>();
    let product_reference = product_website
        .filter(|value| !value.trim().is_empty())
        .map(|value| value.trim().chars().take(500).collect::<String>());
    let play = db::load_sales_play(&*state.connection()?)?;
    let mut brief = local_model::interpret_search_brief(
        &clean_query,
        product_reference.as_deref(),
        &geography,
        result_limit,
        play.as_ref(),
    )
    .await?;
    if !adapters::get_searxng_url(&*state.connection()?)?.is_empty() {
        brief.discovery_lanes.push(DiscoveryLane {
            id: "local-search".into(),
            label: "User-operated web search".into(),
            mode: "automatic".into(),
            source: "searxng".into(),
            reason: "A local SearXNG instance is configured for broader public-web discovery."
                .into(),
            limitation: "Coverage depends on the engines enabled in the user's local instance."
                .into(),
        });
    }
    Ok(brief)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SignalSuggestions {
    rules: Vec<QualificationRule>,
    message: String,
}

#[tauri::command]
pub(crate) async fn suggest_signal_rules(
    state: State<'_, AppState>,
    query: String,
    segment_labels: Vec<String>,
    existing: Vec<QualificationRule>,
) -> AppResult<SignalSuggestions> {
    let query = query.trim().chars().take(5_000).collect::<String>();
    let segment_labels = segment_labels
        .into_iter()
        .take(8)
        .map(|label| label.chars().take(80).collect())
        .collect::<Vec<String>>();
    // The current rules are shown to the model as examples, so they get the
    // same bounds as any rule the plan editor sends.
    let mut existing = existing;
    existing.truncate(10);
    signals::sanitize_rules(&mut existing);
    match local_model::propose_signal_rules(&state.local_client, &query, &segment_labels, &existing)
        .await
    {
        Ok((rules, message)) => Ok(SignalSuggestions { rules, message }),
        // A suggestion failure never blocks a search; the plan already has rules.
        Err(error) => Ok(SignalSuggestions {
            rules: Vec::new(),
            message: format!("The local model could not suggest signals: {error}"),
        }),
    }
}

#[tauri::command]
pub(crate) async fn start_search_run(
    app: AppHandle,
    state: State<'_, AppState>,
    mut brief: SearchBrief,
    reuse_candidates_from: Option<String>,
) -> AppResult<SearchRun> {
    if !brief
        .discovery_lanes
        .iter()
        .any(|lane| lane.mode == "automatic")
    {
        return Err(AppError::Message(
            "This brief has no compliant automatic discovery lane. Use its guided searches or import account seeds.".into(),
        ));
    }
    // Rules arrive from the plan editor and the local model; neither is
    // trusted to have bounded them.
    signals::sanitize_rules(&mut brief.positive_signals);
    brief.approved = true;
    let run = {
        let connection = state.connection()?;
        let run = db::create_search_run(&connection, &brief)?;
        if let Some(source) = reuse_candidates_from.as_deref() {
            if let Err(error) = db::set_search_run_reuse(&connection, &run.id, source) {
                db::finish_search_run(&connection, &run.id, "failed", Some(&error.to_string()))?;
                return Err(error);
            }
        }
        run
    };
    let background = state.inner().clone();
    let run_id = run.id.clone();
    tauri::async_runtime::spawn(async move {
        let sink = window_progress_sink(&app);
        if let Err(error) = execute_search_run(&background, &sink, &run_id).await {
            if let Ok(connection) = background.connection() {
                let _ =
                    db::finish_search_run(&connection, &run_id, "failed", Some(&error.to_string()));
            }
            let _ = publish_search_finished(&background, &sink, &run_id);
        }
    });
    Ok(run)
}

#[tauri::command]
pub(crate) fn get_search_brief(
    state: State<'_, AppState>,
    brief_id: String,
) -> AppResult<SearchBrief> {
    db::get_search_brief(&*state.connection()?, &brief_id)
}

#[tauri::command]
pub(crate) fn list_search_runs(state: State<'_, AppState>) -> AppResult<Vec<SearchRunSummary>> {
    db::list_search_runs(&*state.connection()?)
}

#[tauri::command]
pub(crate) fn get_search_run(state: State<'_, AppState>, run_id: String) -> AppResult<SearchRun> {
    db::get_search_run(&*state.connection()?, &run_id)
}

#[tauri::command]
pub(crate) fn cancel_search_run(
    state: State<'_, AppState>,
    run_id: String,
) -> AppResult<SearchRun> {
    db::cancel_search_run(&*state.connection()?, &run_id)
}

#[tauri::command]
pub(crate) fn import_accounts(
    state: State<'_, AppState>,
    seeds: Vec<AccountSeed>,
) -> AppResult<Vec<Account>> {
    db::import_accounts(&mut *state.connection()?, seeds)
}

#[tauri::command]
pub(crate) fn list_accounts(state: State<'_, AppState>) -> AppResult<Vec<Account>> {
    db::list_accounts(&*state.connection()?)
}

#[tauri::command]
pub(crate) fn get_prospect_package(
    state: State<'_, AppState>,
    account_id: String,
    search_run_id: Option<String>,
) -> AppResult<ProspectPackage> {
    db::get_package_for_run(&*state.connection()?, &account_id, search_run_id.as_deref())
}

#[tauri::command]
pub(crate) fn apply_library_action(
    state: State<'_, AppState>,
    account_ids: Vec<String>,
    action: String,
) -> AppResult<Vec<Account>> {
    db::apply_library_action(&mut *state.connection()?, &account_ids, &action)
}

#[tauri::command]
pub(crate) fn permanently_delete_accounts(
    state: State<'_, AppState>,
    account_ids: Vec<String>,
) -> AppResult<Vec<Account>> {
    db::permanently_delete_accounts(&mut *state.connection()?, &account_ids)
}

#[tauri::command]
pub(crate) async fn research_account(
    state: State<'_, AppState>,
    account_id: String,
) -> AppResult<ProspectPackage> {
    let app = state.inner().clone();
    let package = db::get_package(&*app.connection()?, &account_id)?;
    if package.account.trashed_at.is_some() {
        return Err(AppError::Message(
            "Restore this prospect from Trash before researching it.".into(),
        ));
    }
    let job_id = create_job(&app, Some(&account_id), "crawl")?;
    match execute_research(&app, &account_id, &job_id).await {
        Ok(()) => db::get_package(&*app.connection()?, &account_id),
        Err(error) => {
            fail_job(&app, &job_id, &error.to_string())?;
            Err(error)
        }
    }
}

fn default_sales_play(package: &ProspectPackage) -> SalesPlay {
    SalesPlay {
        id: "active".into(),
        name: "Prospect outreach".into(),
        offer: package
            .discovery_context
            .as_ref()
            .map(|context| context.query.clone())
            .unwrap_or_default(),
        icp_industries: Vec::new(),
        company_sizes: Vec::new(),
        target_personas: Vec::new(),
        exclusions: Vec::new(),
        proof_points: Vec::new(),
        tone: "Concise, specific, and respectful".into(),
        cta: "Ask for a short exploratory conversation".into(),
        sender_name: String::new(),
        sender_company: String::new(),
        postal_address: String::new(),
        opt_out_text: "If this is not relevant, reply and I will not contact you again.".into(),
        approved: false,
        updated_at: None,
    }
}

async fn draft_readiness_for(state: &AppState, account_id: &str) -> AppResult<DraftReadiness> {
    let (package, mut suggested_play, latest_state) = {
        let connection = state.connection()?;
        let package = db::get_package(&connection, account_id)?;
        let mut play =
            db::load_sales_play(&connection)?.unwrap_or_else(|| default_sales_play(&package));
        if let Some(context) = &package.discovery_context {
            if let Ok(run) = db::get_search_run(&connection, &context.search_run_id) {
                if let Ok(brief) = db::get_search_brief(&connection, &run.brief_id) {
                    if play.offer.trim().is_empty() {
                        play.offer = brief.product_summary;
                    }
                    if play.target_personas.is_empty() {
                        play.target_personas = brief.target_personas;
                    }
                    if play.exclusions.is_empty() {
                        play.exclusions = brief.exclusions;
                    }
                }
            }
        }
        let latest_state = db::latest_search_state(&connection, account_id)?
            .unwrap_or_else(|| package.account.status.clone());
        (package, play, latest_state)
    };
    if suggested_play.offer.trim().is_empty() {
        if let Some(context) = &package.discovery_context {
            suggested_play.offer = context.query.clone();
        }
    }
    let mut missing_fields = Vec::new();
    for (name, value) in [
        ("offer", suggested_play.offer.as_str()),
        ("senderName", suggested_play.sender_name.as_str()),
        ("senderCompany", suggested_play.sender_company.as_str()),
        ("postalAddress", suggested_play.postal_address.as_str()),
        ("optOutText", suggested_play.opt_out_text.as_str()),
    ] {
        if value.trim().is_empty() {
            missing_fields.push(name.into());
        }
    }
    let mut blockers = Vec::new();
    if package.account.trashed_at.is_some() {
        blockers.push("Restore this prospect from Trash before drafting.".into());
    }
    if package.suppressed {
        blockers.push("This prospect is on the local do-not-contact list.".into());
    }
    if package.evidence.is_empty() {
        blockers.push("Research must produce cited evidence before drafting.".into());
    }
    let ollama = local_model::ollama_health(&state.local_client).await;
    if !ollama.reachable || !ollama.model_installed {
        blockers.push(ollama.message.clone());
    }
    let requires_review_override = latest_state != "qualified";
    let requires_play_approval = !suggested_play.approved;
    Ok(DraftReadiness {
        ready: missing_fields.is_empty()
            && blockers.is_empty()
            && !requires_review_override
            && !requires_play_approval,
        missing_fields,
        blockers,
        requires_review_override,
        requires_play_approval,
        suggested_play,
        ollama,
    })
}

#[tauri::command]
pub(crate) async fn get_draft_readiness(
    state: State<'_, AppState>,
    account_id: String,
) -> AppResult<DraftReadiness> {
    draft_readiness_for(state.inner(), &account_id).await
}

#[tauri::command]
pub(crate) async fn start_draft_generation(
    app: AppHandle,
    state: State<'_, AppState>,
    request: DraftGenerationRequest,
) -> AppResult<ResearchJob> {
    let readiness = draft_readiness_for(state.inner(), &request.account_id).await?;
    if !readiness.missing_fields.is_empty() {
        return Err(AppError::Message(
            "DRAFT_SETUP_REQUIRED:Complete the highlighted offer and sender fields.".into(),
        ));
    }
    if !readiness.blockers.is_empty() {
        return Err(AppError::Message(readiness.blockers.join(" ")));
    }
    if readiness.requires_review_override && !request.override_review {
        return Err(AppError::Message("Review this prospect's evidence and explicitly allow drafting for a non-qualified match.".into()));
    }
    let job_id = create_job_with_request(state.inner(), &request)?;
    let background = state.inner().clone();
    let background_app = app.clone();
    let spawned_id = job_id.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(error) = execute_generation_job(&background, &background_app, &spawned_id).await
        {
            let _ = fail_job(&background, &spawned_id, &error.to_string());
            if let Ok(connection) = background.connection() {
                if let Ok(job) = db::get_job(&connection, &spawned_id) {
                    let _ = background_app.emit("draft-job-progress", job);
                }
            }
        }
    });
    db::get_job(&*state.connection()?, &job_id)
}

pub(crate) fn draft_status_allowed(status: &str, override_review: bool) -> bool {
    status == "qualified" || override_review
}

#[tauri::command]
pub(crate) fn set_outcome(
    state: State<'_, AppState>,
    account_id: String,
    outcome: String,
) -> AppResult<ProspectPackage> {
    let connection = state.connection()?;
    db::set_outcome(&connection, &account_id, &outcome)?;
    db::get_package(&connection, &account_id)
}

#[tauri::command]
pub(crate) fn set_suppression(
    state: State<'_, AppState>,
    account_id: String,
    suppressed: bool,
) -> AppResult<ProspectPackage> {
    let connection = state.connection()?;
    db::set_suppression(&connection, &account_id, suppressed)?;
    db::get_package(&connection, &account_id)
}

#[tauri::command]
pub(crate) async fn discover_public(
    state: State<'_, AppState>,
    source: String,
    query: String,
) -> AppResult<Vec<DiscoveryResult>> {
    let searxng = {
        let connection = state.connection()?;
        adapters::get_searxng_url(&connection)?
    };
    let client = if source == "searxng" {
        state.searxng_client(&searxng)
    } else {
        &state.client
    };
    adapters::discover(
        client,
        (!searxng.is_empty()).then_some(searxng),
        &source,
        &query,
    )
    .await
}

#[tauri::command]
pub(crate) fn run_daily_scan(state: State<'_, AppState>) -> AppResult<i64> {
    let count = db::queue_daily_scan(&*state.connection()?)?;
    let app = state.inner().clone();
    tauri::async_runtime::spawn(async move {
        let _ = process_pending_jobs(app).await;
    });
    Ok(count)
}

#[tauri::command]
pub(crate) fn list_jobs(state: State<'_, AppState>) -> AppResult<Vec<ResearchJob>> {
    db::list_jobs(&*state.connection()?)
}

#[tauri::command]
pub(crate) async fn ollama_health(state: State<'_, AppState>) -> Result<OllamaHealth, AppError> {
    Ok(local_model::ollama_health(&state.local_client).await)
}

#[tauri::command]
pub(crate) fn get_searxng_url(state: State<'_, AppState>) -> AppResult<String> {
    adapters::get_searxng_url(&*state.connection()?)
}

#[tauri::command]
pub(crate) fn set_searxng_url(state: State<'_, AppState>, url: String) -> AppResult<String> {
    adapters::set_searxng_url(&*state.connection()?, &url)
}

#[tauri::command]
pub(crate) fn export_data(state: State<'_, AppState>) -> AppResult<String> {
    let payload = db::export_json(&*state.connection()?)?;
    let export_dir = state.app_data_dir.join("exports");
    std::fs::create_dir_all(&export_dir)?;
    let filename = format!(
        "prospecting-workbench-{}.json",
        chrono::Utc::now().format("%Y%m%d-%H%M%S")
    );
    let path = export_dir.join(filename);
    std::fs::write(&path, serde_json::to_vec_pretty(&payload)?)?;
    Ok(path.to_string_lossy().into_owned())
}

#[tauri::command]
pub(crate) async fn export_diagnostics(state: State<'_, AppState>) -> AppResult<String> {
    let health = local_model::ollama_health(&state.local_client).await;
    let payload = {
        let connection = state.connection()?;
        let account_count: i64 =
            connection.query_row("SELECT count(*) FROM accounts", [], |row| row.get(0))?;
        let evidence_count: i64 =
            connection.query_row("SELECT count(*) FROM evidence", [], |row| row.get(0))?;
        let job_counts = ["pending", "running", "complete", "failed"]
            .into_iter()
            .map(|status| {
                connection
                    .query_row(
                        "SELECT count(*) FROM jobs WHERE status=?1",
                        params![status],
                        |row| row.get::<_, i64>(0),
                    )
                    .map(|count| (status, count))
            })
            .collect::<Result<std::collections::BTreeMap<_, _>, _>>()?;
        let active_jobs = db::list_jobs(&connection)?.into_iter().filter(|job| matches!(job.status.as_str(), "pending" | "running")).map(|job| serde_json::json!({"kind":job.kind,"status":job.status,"progressPercent":job.progress_percent,"progressStage":job.progress_stage})).collect::<Vec<_>>();
        serde_json::json!({
            "format":"prospecting-workbench-diagnostics","generatedAt":db::now(),"appVersion":env!("CARGO_PKG_VERSION"),
            "platform":std::env::consts::OS,"architecture":std::env::consts::ARCH,"accountCount":account_count,"evidenceCount":evidence_count,
            "jobCounts":job_counts,"activeJobs":active_jobs,"ollama":health,"sources":db::source_capabilities(&connection)?
        })
    };
    let export_dir = state.app_data_dir.join("exports");
    std::fs::create_dir_all(&export_dir)?;
    let path = export_dir.join(format!(
        "prospecting-diagnostics-{}.json",
        chrono::Utc::now().format("%Y%m%d-%H%M%S")
    ));
    std::fs::write(&path, serde_json::to_vec_pretty(&payload)?)?;
    Ok(path.to_string_lossy().into_owned())
}

#[tauri::command]
pub(crate) fn import_data(state: State<'_, AppState>, payload: String) -> AppResult<()> {
    db::restore_json(&mut *state.connection()?, &payload)
}

#[tauri::command]
pub(crate) fn clear_search_history(state: State<'_, AppState>) -> AppResult<()> {
    db::clear_search_history(&*state.connection()?)
}

#[tauri::command]
pub(crate) fn clear_prospects(state: State<'_, AppState>) -> AppResult<()> {
    db::clear_prospects(&*state.connection()?)
}

#[tauri::command]
pub(crate) fn delete_all_data(state: State<'_, AppState>) -> AppResult<()> {
    db::delete_all(&*state.connection()?)?;
    let exports = state.app_data_dir.join("exports");
    if exports.is_dir() {
        std::fs::remove_dir_all(exports)?;
    }
    Ok(())
}

#[cfg(test)]
mod command_policy_tests {
    use super::*;
    #[test]
    fn unqualified_drafts_require_an_explicit_override() {
        assert!(draft_status_allowed("qualified", false));
        assert!(!draft_status_allowed("needs_review", false));
        assert!(!draft_status_allowed("researched", false));
        assert!(draft_status_allowed("needs_review", true));
    }
}
