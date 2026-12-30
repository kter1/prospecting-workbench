//! The commands the interface can invoke. Each is a thin, typed entry point
//! over the database, research and local-model layers.

use crate::error::AppError;
use crate::error::AppResult;
use crate::jobs::{
    create_job, create_job_with_request, execute_generation_job, execute_research, fail_job,
    process_pending_jobs,
};
use crate::models::*;
use crate::projects::Project;
use crate::search_run::scale;
use crate::search_run::{execute_search_run, publish_search_finished};
use crate::window_progress_sink;
use crate::AppState;
use crate::{adapters, db, local_model, safety, signals};
use rusqlite::params;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, Weak};

#[derive(Default)]
struct SearchSlot {
    lock: tokio::sync::Mutex<()>,
    interrupt: tokio::sync::Notify,
}

fn search_slot(id: &str) -> Arc<SearchSlot> {
    static SLOTS: LazyLock<Mutex<HashMap<String, Weak<SearchSlot>>>> =
        LazyLock::new(Default::default);
    let mut slots = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    slots.retain(|_, entry| entry.strong_count() > 0);
    if let Some(slot) = slots.get(id).and_then(Weak::upgrade) {
        return slot;
    }
    let slot = Arc::new(SearchSlot::default());
    slots.insert(id.into(), Arc::downgrade(&slot));
    slot
}

use tauri::AppHandle;
use tauri::Emitter;

// Approval freezes the plan and releases the local model for drafting.
fn suggestions(project: &str) -> Arc<tokio::sync::Notify> {
    static REQUESTS: LazyLock<Mutex<HashMap<String, Weak<tokio::sync::Notify>>>> =
        LazyLock::new(Default::default);
    let mut requests = REQUESTS.lock().unwrap_or_else(|p| p.into_inner());
    requests.retain(|_, req| req.strong_count() > 0);
    if let Some(req) = requests.get(project).and_then(Weak::upgrade) {
        return req;
    }
    let req = Arc::new(tokio::sync::Notify::new());
    requests.insert(project.to_owned(), Arc::downgrade(&req));
    req
}

#[tauri::command]
pub(crate) async fn bootstrap_app(state: Project) -> AppResult<DashboardSnapshot> {
    let connection = state.connection()?;
    // Freshness is a pure function of `retrieved_at`, so it is derived in the
    // read query rather than persisted. This used to rewrite the entire
    // evidence table and then recompute quality flags for every account on
    // every bootstrap, and the frontend bootstraps on mount, after each search
    // run, after each draft, after imports and deletes, and hourly. Flags are
    // recomputed on the write path, where evidence actually changes.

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
pub(crate) fn save_sales_play(state: Project, sales_play: SalesPlay) -> AppResult<SalesPlay> {
    db::save_sales_play(&*state.connection()?, sales_play)
}

#[tauri::command]
pub(crate) async fn propose_sales_play(
    state: Project,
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
    state: Project,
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
    state: Project,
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
    let request = suggestions(&state.project_id);
    request.notify_waiters();
    let result = tokio::select! {
        biased;
        _=request.notified()=>return Ok(SignalSuggestions{rules:vec![],message:"Using the approved rules.".into()}),
        result=local_model::propose_signal_rules(&state.local_client,&query,&segment_labels,&existing)=>result,
    };
    match result {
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
    state: Project,
    mut brief: SearchBrief,
    reuse_candidates_from: Option<String>,
) -> AppResult<SearchRun> {
    if reuse_candidates_from.is_none()
        && !brief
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
    // Editing an approved brief creates an immutable new version.
    brief.id = uuid::Uuid::new_v4().to_string();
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
    suggestions(&state.project_id).notify_waiters();
    launch_search(app, state.inner().clone(), run.id.clone());
    Ok(run)
}

pub(crate) fn launch_search(app: AppHandle, background: AppState, run_id: String) {
    let slot = search_slot(&run_id);
    tauri::async_runtime::spawn(async move {
        let _guard = slot.lock.lock().await;
        let interrupted = slot.interrupt.notified();
        if !background
            .connection()
            .is_ok_and(|c| db::running_search_run_ids(&c).is_ok_and(|ids| ids.contains(&run_id)))
        {
            return;
        }
        let sink = window_progress_sink(&app, &background);
        let result = tokio::select! {
            biased;
            _=interrupted=>return,
            outcome=execute_search_run(&background,&sink,&run_id)=>outcome,
        };
        if let Err(error) = result {
            if let Ok(c) = background.connection() {
                if !db::search_run_is_cancelled(&c, &run_id).unwrap_or(true) {
                    let _ = db::finish_search_run(&c, &run_id, "failed", Some(&error.to_string()));
                }
            }
            let _ = publish_search_finished(&background, &sink, &run_id);
        }
    });
}

#[tauri::command]
pub(crate) fn resume_search(
    app: AppHandle,
    state: Project,
    run_id: String,
) -> AppResult<SearchRun> {
    let run = {
        let c = state.connection()?;
        if !db::running_search_run_ids(&c)?.is_empty() {
            return Err(AppError::Message("A search is already running.".into()));
        }
        let changed=c.execute("UPDATE search_runs SET status='running',completed_at=NULL,last_error=NULL,progress_stage='Resuming'
              WHERE id=?1 AND (status='paused' OR (status IN ('complete','failed') AND (EXISTS(SELECT 1 FROM search_run_accounts WHERE search_run_id=?1 AND state IN ('screening','researching','discovered')) OR json_extract(source_versions_json,'$.scale.retryable')=1)))",[&run_id])?;
        if changed == 0 {
            return Err(AppError::Message(
                "No remaining checks for that search.".into(),
            ));
        }
        scale::overview(&c, &run_id)?
    };
    launch_search(app, state.inner().clone(), run_id);
    Ok(run)
}

#[tauri::command]
pub(crate) fn import_for_search(
    app: AppHandle,
    state: Project,
    brief: SearchBrief,
    seeds: Vec<AccountSeed>,
) -> AppResult<SearchRun> {
    let run = seed_search(&mut *state.connection()?, brief, seeds)?;
    suggestions(&state.project_id).notify_waiters();
    launch_search(app, state.inner().clone(), run.id.clone());
    Ok(run)
}

#[tauri::command]
pub(crate) fn get_search_brief(state: Project, brief_id: String) -> AppResult<SearchBrief> {
    db::get_search_brief(&*state.connection()?, &brief_id)
}

#[tauri::command]
pub(crate) async fn list_search_runs(state: Project) -> AppResult<Vec<SearchRunSummary>> {
    db::list_search_runs(&*state.connection()?)
}

#[tauri::command]
pub(crate) async fn get_search_run(state: Project, run_id: String) -> AppResult<SearchRun> {
    scale::overview(&*state.connection()?, &run_id)
}

#[tauri::command]
pub(crate) async fn get_search_page(
    state: Project,
    run_id: String,
    request: SearchPageRequest,
) -> AppResult<SearchRun> {
    let c = state.connection()?;
    let mut run = db::get_search_page(&c, &run_id, &request)?;
    scale::decorate(&c, &mut run)?;
    #[cfg(feature = "native-e2e")]
    crate::native_test::pin_page(&state, &c, &run, &request)?;
    Ok(run)
}

#[tauri::command]
pub(crate) async fn pause_search(state: Project, run_id: String) -> AppResult<SearchRun> {
    let c = state.connection()?;
    if c.execute("UPDATE search_runs SET status='paused',progress_stage='Paused' WHERE id=?1 AND status='running'",[&run_id])?>0 {
        search_slot(&run_id).interrupt.notify_waiters();
    }
    scale::overview(&c, &run_id)
}

#[tauri::command]
pub(crate) async fn cancel_search_run(state: Project, run_id: String) -> AppResult<SearchRun> {
    let c = state.connection()?;
    let mut run = db::cancel_search_run(&c, &run_id)?;
    search_slot(&run_id).interrupt.notify_waiters();
    scale::decorate(&c, &mut run)?;
    Ok(run)
}

#[tauri::command]
pub(crate) fn import_accounts(state: Project, seeds: Vec<AccountSeed>) -> AppResult<Vec<Account>> {
    db::import_accounts(&mut *state.connection()?, seeds)
}

#[tauri::command]
pub(crate) async fn list_accounts(state: Project) -> AppResult<Vec<Account>> {
    db::list_accounts(&*state.connection()?)
}

#[tauri::command]
pub(crate) fn get_prospect_package(
    state: Project,
    account_id: String,
    search_run_id: Option<String>,
) -> AppResult<ProspectPackage> {
    db::get_package_for_run(&*state.connection()?, &account_id, search_run_id.as_deref())
}

#[tauri::command]
pub(crate) fn apply_library_action(
    state: Project,
    account_ids: Vec<String>,
    action: String,
) -> AppResult<Vec<Account>> {
    db::apply_library_action(&mut *state.connection()?, &account_ids, &action)
}

#[tauri::command]
pub(crate) fn permanently_delete_accounts(
    state: Project,
    account_ids: Vec<String>,
) -> AppResult<Vec<Account>> {
    let mut c = state.connection()?;
    let accounts = db::permanently_delete_accounts(&mut c, &account_ids)?;
    crate::projects::clear_shared(&c)?;
    Ok(accounts)
}

#[tauri::command]
pub(crate) async fn research_account(
    state: Project,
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
        Ok(()) => {
            let c = app.connection()?;
            crate::workflow::refresh_assessments(&c, &account_id)?;
            db::get_package(&c, &account_id)
        }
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
        cta: if package
            .discovery_context
            .as_ref()
            .is_some_and(|ctx| crate::signals::is_tv_query(&ctx.query))
        {
            "Ask whether the series fits the current TV brief".into()
        } else {
            "Ask for a short exploratory conversation".into()
        },
        sender_name: String::new(),
        sender_company: String::new(),
        postal_address: String::new(),
        opt_out_text: "If this is not relevant, reply and I will not contact you again.".into(),
        approved: false,
        updated_at: None,
    }
}

async fn draft_readiness_for(
    state: &AppState,
    account_id: &str,
    run_id: Option<&str>,
) -> AppResult<DraftReadiness> {
    let (package, mut suggested_play, latest_state) = {
        let connection = state.connection()?;
        let package = db::get_package_for_run(&connection, account_id, run_id)?;
        let mut play =
            db::load_sales_play(&connection)?.unwrap_or_else(|| default_sales_play(&package));
        if let Some(context) = &package.discovery_context {
            if let Ok(run) = db::get_search_overview(&connection, &context.search_run_id) {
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
        let latest_state = package
            .discovery_context
            .as_ref()
            .map(|v| v.state.clone())
            .unwrap_or_else(|| package.account.status.clone());
        (package, play, latest_state)
    };
    if suggested_play.offer.trim().is_empty() {
        if let Some(context) = &package.discovery_context {
            suggested_play.offer = context.query.clone();
        }
    }
    let tv_query = package
        .discovery_context
        .as_ref()
        .is_some_and(|ctx| signals::is_tv_query(&ctx.query));
    if tv_query
        && package
            .discovery_context
            .as_ref()
            .is_some_and(|ctx| ctx.query.trim() == suggested_play.offer.trim())
    {
        // A prospecting request is private search context, never a writer's premise.
        suggested_play.offer.clear();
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
    if let Err(error) = crate::workflow::check_route(&*state.connection()?, &package, run_id) {
        blockers.push(error.to_string());
    }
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
        tv_query,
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
    state: Project,
    account_id: String,
    search_run_id: Option<String>,
) -> AppResult<DraftReadiness> {
    draft_readiness_for(state.inner(), &account_id, search_run_id.as_deref()).await
}

#[tauri::command]
pub(crate) async fn start_draft_generation(
    app: AppHandle,
    state: Project,
    request: DraftGenerationRequest,
) -> AppResult<ResearchJob> {
    suggestions(&state.project_id).notify_waiters();
    let readiness = draft_readiness_for(
        state.inner(),
        &request.account_id,
        request.search_run_id.as_deref(),
    )
    .await?;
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
                    let _ = background_app.emit(&background.event("draft-job-progress"), job);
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
    state: Project,
    account_id: String,
    outcome: String,
) -> AppResult<ProspectPackage> {
    let connection = state.connection()?;
    db::set_outcome(&connection, &account_id, &outcome)?;
    crate::projects::sync_flags(&connection)?;
    crate::workflow::refresh_assessments(&connection, &account_id)?;
    db::get_package(&connection, &account_id)
}

#[tauri::command]
pub(crate) fn set_suppression(
    state: Project,
    account_id: String,
    suppressed: bool,
) -> AppResult<ProspectPackage> {
    let connection = state.connection()?;
    db::set_suppression(&connection, &account_id, suppressed)?;
    crate::projects::sync_flags(&connection)?;
    crate::workflow::refresh_assessments(&connection, &account_id)?;
    db::get_package(&connection, &account_id)
}

#[tauri::command]
pub(crate) async fn discover_public(
    state: Project,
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
pub(crate) fn run_daily_scan(state: Project) -> AppResult<i64> {
    let count = db::queue_daily_scan(&*state.connection()?)?;
    let app = state.inner().clone();
    tauri::async_runtime::spawn(async move {
        let _ = process_pending_jobs(app).await;
    });
    Ok(count)
}

#[tauri::command]
pub(crate) fn list_jobs(state: Project) -> AppResult<Vec<ResearchJob>> {
    db::list_jobs(&*state.connection()?)
}

#[tauri::command]
pub(crate) async fn ollama_health(state: Project) -> Result<OllamaHealth, AppError> {
    Ok(local_model::ollama_health(&state.local_client).await)
}

#[tauri::command]
pub(crate) fn get_searxng_url(state: Project) -> AppResult<String> {
    adapters::get_searxng_url(&*state.connection()?)
}

#[tauri::command]
pub(crate) fn set_searxng_url(state: Project, url: String) -> AppResult<String> {
    adapters::set_searxng_url(&*state.connection()?, &url)
}

#[tauri::command]
pub(crate) async fn export_data(state: Project) -> AppResult<String> {
    let export_dir = state
        .app_data_dir
        .parent()
        .ok_or_else(|| AppError::Message("Missing backup folder.".into()))?
        .join("Prospecting Workbench Backups");
    crate::private_storage::directory(&export_dir)?;
    let path = export_dir.join(format!(
        "prospects-{}-{}-{}.jsonl",
        state.project_id,
        crate::dates::filename(),
        uuid::Uuid::new_v4()
    ));
    use std::io::Write;
    let tmp = path.with_extension("incomplete");
    crate::private_storage::export(&tmp, |file| {
        let mut writer = std::io::BufWriter::new(file);
        db::export_stream(&*state.connection()?, &mut writer)?;
        writer.flush()?;
        Ok(())
    })?;
    if let Err(err) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.into());
    }
    Ok(path.to_string_lossy().into_owned())
}

// Keep arbitrary job labels, source errors, URLs and model messages out of reports.
fn diagnostics(
    connection: &rusqlite::Connection,
    health: &OllamaHealth,
) -> AppResult<serde_json::Value> {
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
    Ok(serde_json::json!({
        "format": "prospecting-workbench-diagnostics", "generatedAt": db::now(),
        "appVersion": env!("CARGO_PKG_VERSION"), "platform": std::env::consts::OS,
        "architecture": std::env::consts::ARCH, "accountCount": account_count,
        "evidenceCount": evidence_count, "jobCounts": job_counts,
        "ollama": {"reachable": health.reachable, "modelInstalled": health.model_installed}
    }))
}

#[test]
fn diagnostic_reports_exclude_free_text() {
    let connection = db::open(std::path::Path::new(":memory:")).unwrap();
    let marker = "private-contact@example.invalid";
    let health = OllamaHealth {
        reachable: true,
        model_installed: false,
        model_tag: marker.into(),
        model_digest: Some(marker.into()),
        message: marker.into(),
    };
    let report = diagnostics(&connection, &health).unwrap();
    assert_eq!(report["ollama"]["reachable"], true);
    assert_eq!(report["accountCount"], 0);
    assert!(!report.to_string().contains(marker));
    assert!(report.get("activeJobs").is_none());
    assert!(report.get("sources").is_none());
}

#[tauri::command]
pub(crate) async fn export_diagnostics(state: Project) -> AppResult<String> {
    let health = local_model::ollama_health(&state.local_client).await;
    let payload = diagnostics(&*state.connection()?, &health)?;
    let export_dir = state.app_data_dir.join("exports");
    crate::private_storage::directory(&export_dir)?;
    let path = export_dir.join(format!(
        "prospecting-diagnostics-{}-{}.json",
        crate::dates::filename(),
        uuid::Uuid::new_v4()
    ));
    crate::private_storage::export(&path, |file| {
        serde_json::to_writer_pretty(file, &payload)?;
        Ok(())
    })?;
    Ok(path.to_string_lossy().into_owned())
}

#[tauri::command]
pub(crate) async fn restore_backup_path(state: Project, path: String) -> AppResult<()> {
    let path = std::path::Path::new(path.trim());
    if !path.is_absolute()
        || !path.is_file()
        || path.extension().and_then(|v| v.to_str()) != Some("jsonl")
    {
        return Err(AppError::Message(
            "Choose the absolute path to a Prospector .jsonl backup.".into(),
        ));
    }
    let file = std::fs::File::open(path)?;
    let mut c = state.connection()?;
    crate::workflow::require_idle(&c)?;
    db::restore_stream(&mut c, std::io::BufReader::new(file))?;
    crate::projects::clear_shared(&c)
}

#[tauri::command]
pub(crate) fn import_data(state: Project, payload: String) -> AppResult<()> {
    let mut c = state.connection()?;
    crate::workflow::require_idle(&c)?;
    db::restore_json(&mut c, &payload)?;
    crate::projects::clear_shared(&c)
}

#[tauri::command]
pub(crate) fn clear_search_history(state: Project) -> AppResult<()> {
    let c = state.connection()?;
    crate::workflow::require_idle(&c)?;
    db::clear_search_history(&c)
}

#[tauri::command]
pub(crate) fn clear_prospects(state: Project) -> AppResult<()> {
    let c = state.connection()?;
    crate::workflow::require_idle(&c)?;
    db::clear_prospects(&c)?;
    crate::projects::clear_shared(&c)
}

#[tauri::command]
pub(crate) fn delete_all_data(state: Project) -> AppResult<()> {
    let c = state.connection()?;
    crate::workflow::require_idle(&c)?;
    db::delete_all(&c)?;
    crate::projects::clear_shared(&c)
}

pub(crate) fn seed_search(
    c: &mut rusqlite::Connection,
    mut brief: SearchBrief,
    seeds: Vec<AccountSeed>,
) -> AppResult<SearchRun> {
    if seeds.is_empty() || seeds.len() > 100 {
        return Err(AppError::Message(
            "Import between 1 and 100 companies per search.".into(),
        ));
    }
    brief.id = uuid::Uuid::new_v4().to_string();
    brief.approved = true;
    signals::sanitize_rules(&mut brief.positive_signals);
    let run = {
        if !db::running_search_run_ids(c)?.is_empty() {
            return Err(AppError::Message("Finish the current search first.".into()));
        }

        let tx = c.transaction()?;
        let run = db::create_search_run(&tx, &brief)?;
        for seed in seeds {
            let account_id = db::import_seed(&tx, seed)?;
            tx.execute("INSERT OR IGNORE INTO search_run_accounts(search_run_id,account_id,state,discovery_source,discovery_reason,created_at,updated_at,result_tier)
            VALUES(?1,?2,'screening','Import','Provided by you. Website evidence is checked separately.',?3,?3,'excluded')",params![run.id,account_id,db::now()])?;
        }
        let result = db::get_search_run(&tx, &run.id)?;
        tx.commit()?;
        result
    };

    Ok(run)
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
