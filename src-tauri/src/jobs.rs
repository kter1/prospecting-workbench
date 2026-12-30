//! Background jobs: researching one account, and drafting with the local model.

use crate::commands::draft_status_allowed;
use crate::error::AppError;
use crate::error::AppResult;
use crate::models::*;
use crate::AppState;
use crate::{adapters, db, local_model, research, signals};
use rusqlite::params;
use std::time::Duration;
use std::time::Instant;
use tauri::AppHandle;
use tauri::Emitter;
use uuid::Uuid;

pub(crate) fn create_job(
    state: &AppState,
    account_id: Option<&str>,
    kind: &str,
) -> AppResult<String> {
    let id = Uuid::new_v4().to_string();
    state.connection()?.execute(
        "INSERT INTO jobs(id,account_id,kind,status,scheduled_at) VALUES(?1,?2,?3,'pending',?4)",
        params![id, account_id, kind, db::now()],
    )?;
    Ok(id)
}

pub(crate) fn create_job_with_request(
    state: &AppState,
    request: &DraftGenerationRequest,
) -> AppResult<String> {
    if !matches!(request.provider.as_str(), "ollama" | "fake")
        || !matches!(request.kind.as_str(), "initial" | "follow_up")
    {
        return Err(AppError::Message("Unknown local draft request.".into()));
    }
    let id = Uuid::new_v4().to_string();
    let mut c = state.connection()?;
    let tx = c.transaction()?;
    let package =
        db::get_package_for_run(&tx, &request.account_id, request.search_run_id.as_deref())?;
    crate::workflow::check_route(&tx, &package, request.search_run_id.as_deref())?;
    let play = db::require_approved_play(&tx)?;
    if request.kind == "follow_up" && !local_model::can_follow_up(&package) {
        return Err(AppError::Message(
            "Record a contact before following up.".into(),
        ));
    }
    if request.provider != "ollama" {
        return Err(AppError::Message(
            "Choose the installed local model.".into(),
        ));
    }
    tx.execute(
        "INSERT INTO jobs(id,account_id,kind,status,scheduled_at,progress_percent,progress_stage,request_json)
         VALUES(?1,?2,'generate','pending',?3,0,'Queued',?4)",
        params![id, request.account_id, db::now(), serde_json::to_string(request)?],
    )?;
    tx.execute(
        "INSERT INTO draft_contexts VALUES(?1,?2,?3,?4,?5)",
        params![
            id,
            request.account_id,
            package.discovery_context.as_ref().map(|v| &v.search_run_id),
            serde_json::to_string(&play)?,
            crate::workflow::fingerprint(&package, Some(&play))?
        ],
    )?;
    tx.commit()?;
    Ok(id)
}

fn publish_job_progress(
    state: &AppState,
    app: &AppHandle,
    job_id: &str,
    percent: i64,
    stage: &str,
) -> AppResult<()> {
    let job = {
        let connection = state.connection()?;
        connection.execute(
            "UPDATE jobs SET status=CASE WHEN ?2>=100 THEN 'complete' ELSE 'running' END,attempts=CASE WHEN status='pending' THEN attempts+1 ELSE attempts END,progress_percent=?2,progress_stage=?3 WHERE id=?1",
            params![job_id, percent.clamp(0, 100), stage.chars().take(160).collect::<String>()],
        )?;
        db::get_job(&connection, job_id)?
    };
    let _ = app.emit(&state.event("draft-job-progress"), job);
    Ok(())
}

pub(crate) async fn execute_generation_job(
    state: &AppState,
    app: &AppHandle,
    job_id: &str,
) -> AppResult<()> {
    let job = db::get_job(&*state.connection()?, job_id)?;
    let request: DraftGenerationRequest = job
        .request
        .ok_or_else(|| AppError::Message("Draft job is missing its persisted request.".into()))
        .and_then(|value| serde_json::from_value(value).map_err(AppError::from))?;
    publish_job_progress(state, app, job_id, 10, "Preparing and validating evidence")?;
    let (package, play, latest_state) = {
        let connection = state.connection()?;
        let (package, play) =
            crate::workflow::validate_context(&connection, job_id, &request.account_id)?;
        let latest_state = package
            .discovery_context
            .as_ref()
            .map(|v| v.state.clone())
            .unwrap_or_else(|| package.account.status.clone());
        (package, play, latest_state)
    };
    if package.account.trashed_at.is_some() {
        return Err(AppError::Message(
            "Restore this prospect from Trash before drafting.".into(),
        ));
    }
    if !draft_status_allowed(&latest_state, request.override_review) {
        return Err(AppError::Message(
            "This prospect is not qualified; an explicit review override is required.".into(),
        ));
    }
    publish_job_progress(state, app, job_id, 20, "Composing locally")?;
    let (assessment, mut draft, brief) = local_model::generate_with_progress(
        &state.local_client,
        &package,
        &play,
        &request.provider,
        &request.kind,
        |percent, stage| publish_job_progress(state, app, job_id, percent, stage),
    )
    .await?;
    draft.id = job_id.to_string();
    publish_job_progress(state, app, job_id, 95, "Saving verified artifacts")?;
    let evidence_ids = package
        .evidence
        .iter()
        .map(|item| item.id.clone())
        .collect::<Vec<_>>();
    {
        let mut c = state.connection()?;
        crate::workflow::validate_context(&c, job_id, &request.account_id)?;
        db::complete_generated_job(
            &mut c,
            job_id,
            &request.account_id,
            &assessment,
            &draft,
            &brief,
            &evidence_ids,
        )?;
    }
    let _ = app.emit(
        &state.event("draft-job-progress"),
        db::get_job(&*state.connection()?, job_id)?,
    );
    Ok(())
}

/// Full research outside a search. It looks for evidence of the rules from the
/// most recent search that found this account, or the phone-intake defaults
/// when no search did.
pub(crate) async fn execute_research(
    state: &AppState,
    account_id: &str,
    job_id: &str,
) -> AppResult<()> {
    let brief = db::latest_brief_for_account(&*state.connection()?, account_id)?;
    let (focus, personas) = match brief {
        Some(brief) => (brief.positive_signals, brief.target_personas),
        None => (signals::default_focus(), Vec::new()),
    };
    execute_research_with_depth(state, account_id, job_id, false, &focus, &personas, None).await
}

pub(crate) async fn execute_research_with_depth(
    state: &AppState,
    account_id: &str,
    job_id: &str,
    quick: bool,
    focus: &[QualificationRule],
    personas: &[String],
    run: Option<&str>,
) -> AppResult<()> {
    let (account, kind, version) = {
        let connection = state.connection()?;
        if connection.execute(
            "UPDATE jobs SET status='running',attempts=attempts+1 WHERE id=?1 AND status IN ('pending','running')",
            params![job_id],
        )? == 0 {
            return Err(AppError::Message("Check no longer active.".into()));
        }
        (
            db::get_account(&connection, account_id)?,
            connection.query_row("SELECT kind FROM jobs WHERE id=?1", [job_id], |r| {
                r.get::<_, String>(0)
            })?,
            run.map(|id| crate::workflow::check_version(&connection, id, account_id))
                .transpose()?,
        )
    };
    let manual = matches!(kind.as_str(), "crawl" | "public_refresh" | "daily_scan");
    // A deadline rather than a timeout around the whole crawl: a slow site
    // still yields the pages it served in time, instead of nothing at all.
    let (page_budget, allowance) = if quick {
        (3, Duration::from_secs(12))
    } else if manual {
        (8, Duration::from_secs(60))
    } else {
        (6, Duration::from_secs(18))
    };
    let mut report = research::Crawl {
        fetcher: state.fetcher.as_ref(),
        cache: state,
        focus,
        personas,
        page_budget,
        deadline: Instant::now() + allowance,
    }
    .observe(&account, !quick)
    .await?;
    if !quick && manual {
        report
            .facts
            .extend(adapters::refresh_public_signals(&state.client, &account).await);
    }
    {
        let mut connection = state.connection()?;
        let transaction = connection.transaction()?;
        if let Some(run) = run {
            if Some(crate::workflow::check_version(
                &transaction,
                run,
                account_id,
            )?) != version
            {
                return Err(AppError::Message(
                    "The prospect changed during research. Recheck the current evidence.".into(),
                ));
            }
        }
        db::apply_crawl(&transaction, account_id, report)?;
        // A watch job also leases its account through re-assessment.
        if kind != "watch" {
            transaction.execute(
                "UPDATE jobs SET status='complete',completed_at=?2,last_error=NULL WHERE id=?1",
                params![job_id, db::now()],
            )?;
        }
        transaction.commit()?;
    }
    Ok(())
}

pub(crate) fn fail_job(state: &AppState, job_id: &str, message: &str) -> AppResult<()> {
    state.connection()?.execute(
        "UPDATE jobs SET status='failed',progress_stage='Failed',last_error=?2,completed_at=?3 WHERE id=?1",
        params![
            job_id,
            message.chars().take(500).collect::<String>(),
            db::now()
        ],
    )?;
    Ok(())
}

pub(crate) async fn process_pending_jobs(state: AppState) -> AppResult<()> {
    loop {
        let jobs = {
            let connection = state.connection()?;
            let mut statement = connection.prepare("SELECT id,account_id FROM jobs WHERE status='pending' AND kind IN ('crawl','public_refresh','daily_scan') AND julianday(scheduled_at)<=julianday('now') AND account_id IS NOT NULL ORDER BY scheduled_at LIMIT 10")?;
            let rows = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        if jobs.is_empty() {
            break;
        }
        for (job_id, account_id) in jobs {
            if let Err(error) = execute_research(&state, &account_id, &job_id).await {
                let _ = fail_job(&state, &job_id, &error.to_string());
            }
        }
    }
    Ok(())
}

pub(crate) async fn process_pending_generation_jobs(
    state: AppState,
    app: AppHandle,
) -> AppResult<()> {
    let ids = {
        let connection = state.connection()?;
        let mut statement = connection.prepare(
            "SELECT id FROM jobs WHERE status='pending' AND kind='generate' AND julianday(scheduled_at)<=julianday('now') ORDER BY scheduled_at",
        )?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    for job_id in ids {
        if let Err(error) = execute_generation_job(&state, &app, &job_id).await {
            let _ = fail_job(&state, &job_id, &error.to_string());
        }
    }
    Ok(())
}
