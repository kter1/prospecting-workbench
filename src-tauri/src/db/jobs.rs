//! Research and drafting jobs, and the daily refresh queue.

use super::*;

pub fn save_generated_package(
    connection: &Connection,
    account_id: &str,
    assessment: &FitAssessment,
    draft: &DraftArtifact,
    brief: &CallBrief,
    evidence_ids: &[String],
) -> AppResult<()> {
    connection.execute(
        "INSERT INTO draft_artifacts(id,account_id,json,created_at) VALUES(?1,?2,?3,?4)
         ON CONFLICT(id) DO UPDATE SET json=excluded.json,created_at=excluded.created_at",
        params![
            draft.id,
            account_id,
            serde_json::to_string(draft)?,
            draft.created_at
        ],
    )?;
    connection.execute(
        "INSERT INTO packages(account_id,assessment_json,draft_json,call_brief_json,evidence_set_json,model_tag,model_digest,prompt_version,updated_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
         ON CONFLICT(account_id) DO UPDATE SET assessment_json=excluded.assessment_json,draft_json=excluded.draft_json,
         call_brief_json=excluded.call_brief_json,evidence_set_json=excluded.evidence_set_json,model_tag=excluded.model_tag,
         model_digest=excluded.model_digest,prompt_version=excluded.prompt_version,updated_at=excluded.updated_at",
        params![
            account_id,
            serde_json::to_string(assessment)?,
            serde_json::to_string(draft)?,
            serde_json::to_string(brief)?,
            serde_json::to_string(evidence_ids)?,
            draft.model_tag,
            draft.model_digest,
            draft.prompt_version,
            now()
        ],
    )?;
    connection.execute(
        "UPDATE accounts SET score=?2,score_label=?3,status='needs_review',updated_at=?4 WHERE id=?1",
        params![account_id, assessment.total, score_label(assessment.total), now()],
    )?;
    Ok(())
}

pub fn complete_generated_job(
    connection: &mut Connection,
    job_id: &str,
    account_id: &str,
    assessment: &FitAssessment,
    draft: &DraftArtifact,
    brief: &CallBrief,
    evidence_ids: &[String],
) -> AppResult<()> {
    let transaction = connection.transaction()?;
    save_generated_package(
        &transaction,
        account_id,
        assessment,
        draft,
        brief,
        evidence_ids,
    )?;
    transaction.execute(
        "UPDATE accounts SET saved_at=COALESCE(saved_at,?2),updated_at=?2 WHERE id=?1",
        params![account_id, now()],
    )?;
    transaction.execute(
        "UPDATE jobs SET status='complete',progress_percent=100,progress_stage='Complete',last_error=NULL,completed_at=?2 WHERE id=?1",
        params![job_id, now()],
    )?;
    transaction.commit()?;
    Ok(())
}

pub fn due_for_daily_scan(connection: &Connection) -> AppResult<bool> {
    let last: Option<String> = connection
        .query_row(
            "SELECT value FROM settings WHERE key='last_daily_scan'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let due = last
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(&value).ok())
        .map_or(true, |timestamp| {
            timestamp < Utc::now() - Duration::hours(20)
        });
    Ok(due)
}

pub fn queue_daily_scan(connection: &Connection) -> AppResult<i64> {
    let ids = {
        let mut statement =
            connection.prepare("SELECT id FROM accounts WHERE saved_at IS NOT NULL AND trashed_at IS NULL AND status != 'suppressed' AND NOT EXISTS(SELECT 1 FROM suppressions s WHERE s.account_id=accounts.id)")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let timestamp = now();
    for account_id in &ids {
        connection.execute(
            "INSERT INTO jobs(id,account_id,kind,status,scheduled_at) VALUES(?1,?2,'public_refresh','pending',?3)",
            params![Uuid::new_v4().to_string(), account_id, timestamp],
        )?;
    }
    connection.execute(
        "INSERT INTO settings(key,value) VALUES('last_daily_scan',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![timestamp],
    )?;
    Ok(ids.len() as i64)
}

pub fn list_jobs(connection: &Connection) -> AppResult<Vec<ResearchJob>> {
    let mut statement = connection.prepare("SELECT id,account_id,kind,status,attempts,last_error,scheduled_at,completed_at,progress_percent,progress_stage,request_json FROM jobs ORDER BY scheduled_at DESC")?;
    let rows = statement.query_map([], |row| {
        let request_json: Option<String> = row.get(10)?;
        Ok(ResearchJob {
            id: row.get(0)?,
            account_id: row.get(1)?,
            kind: row.get(2)?,
            status: row.get(3)?,
            attempts: row.get(4)?,
            last_error: row.get(5)?,
            scheduled_at: row.get(6)?,
            completed_at: row.get(7)?,
            progress_percent: row.get(8)?,
            progress_stage: row.get(9)?,
            request: request_json.and_then(|json| serde_json::from_str(&json).ok()),
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn get_job(connection: &Connection, job_id: &str) -> AppResult<ResearchJob> {
    list_jobs(connection)?
        .into_iter()
        .find(|job| job.id == job_id)
        .ok_or_else(|| AppError::Message("Local job not found.".into()))
}

pub fn latest_search_state(connection: &Connection, account_id: &str) -> AppResult<Option<String>> {
    connection.query_row(
        "SELECT ra.state FROM search_run_accounts ra JOIN search_runs r ON r.id=ra.search_run_id WHERE ra.account_id=?1 ORDER BY r.started_at DESC LIMIT 1",
        params![account_id],
        |row| row.get(0),
    ).optional().map_err(AppError::from)
}

pub fn recover_interrupted_jobs(connection: &Connection) -> AppResult<usize> {
    Ok(connection.execute(
        "UPDATE jobs SET status='pending' WHERE status='running'",
        [],
    )?)
}
