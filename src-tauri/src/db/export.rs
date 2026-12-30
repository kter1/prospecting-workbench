//! Export, restore and deletion of local data.

use super::*;

use serde_json::Value;

mod snapshot;
#[cfg(test)]
pub use snapshot::export_json;
pub use snapshot::{export_stream, restore_stream};

/// Bound whole-document webview imports. Native v5 streams are row-bounded.
pub const BACKUP_MAX_BYTES: usize = 256 * 1024 * 1024;

pub fn restore_json(connection: &mut Connection, payload: &str) -> AppResult<()> {
    if payload.len() > BACKUP_MAX_BYTES {
        return Err(AppError::Message(
            "This backup exceeds the 256 MiB safety limit.".into(),
        ));
    }
    if payload.starts_with(snapshot::HEADER)
        || payload.starts_with(snapshot::V6)
        || payload.starts_with(snapshot::PREVIOUS)
    {
        return restore_stream(connection, payload.as_bytes());
    }
    let document: Value = serde_json::from_str(payload)?;
    let contract_version = document["contractVersion"].as_u64().unwrap_or(0);
    if document["format"] != "prospecting-workbench-export" {
        return Err(AppError::Message(
            "This is not a Prospecting Workbench backup.".into(),
        ));
    }
    if matches!(contract_version, 4 | 5 | 6 | snapshot::VERSION) {
        return snapshot::restore(connection, &document);
    }
    if !(1..=u64::from(CONTRACT_VERSION)).contains(&contract_version)
        || !document["packages"].is_array()
    {
        return Err(AppError::Message(
            "Incomplete backup or unsupported backup version.".into(),
        ));
    }
    let sales_play: Option<SalesPlay> = document
        .get("salesPlay")
        .filter(|value| !value.is_null())
        .cloned()
        .map(serde_json::from_value)
        .transpose()?;
    let offer_profile: Option<OfferProfile> = document
        .get("offerProfile")
        .filter(|value| !value.is_null())
        .cloned()
        .map(serde_json::from_value)
        .transpose()?;
    let search_briefs: Vec<SearchBrief> = serde_json::from_value(
        document
            .get("searchBriefs")
            .cloned()
            .unwrap_or_else(|| serde_json::json!([])),
    )?;
    let search_runs: Vec<SearchRun> = serde_json::from_value(
        document
            .get("searchRuns")
            .cloned()
            .unwrap_or_else(|| serde_json::json!([])),
    )?;
    let source_identities: Vec<SourceIdentity> = serde_json::from_value(
        document
            .get("sourceIdentities")
            .cloned()
            .unwrap_or_else(|| serde_json::json!([])),
    )?;
    let packages: Vec<ProspectPackage> = serde_json::from_value(
        document
            .get("packages")
            .cloned()
            .unwrap_or_else(|| serde_json::json!([])),
    )?;
    let jobs: Vec<ResearchJob> = serde_json::from_value(
        document
            .get("jobs")
            .cloned()
            .unwrap_or_else(|| serde_json::json!([])),
    )?;
    if let Some(accounts) = document["accounts"].as_array() {
        let package_ids = packages
            .iter()
            .map(|package| package.account.id.as_str())
            .collect::<std::collections::HashSet<_>>();
        if accounts.len() != package_ids.len()
            || accounts.iter().any(|account| {
                !account["id"]
                    .as_str()
                    .is_some_and(|id| package_ids.contains(id))
            })
        {
            return Err(AppError::Message(
                "Backup accounts do not match the saved packages.".into(),
            ));
        }
    }
    for package in &packages {
        let owner = &package.account.id;
        if package.people.iter().any(|item| &item.account_id != owner)
            || package
                .contacts
                .iter()
                .any(|item| &item.account_id != owner)
            || package.signals.iter().any(|item| &item.account_id != owner)
            || package
                .evidence
                .iter()
                .any(|item| &item.account_id != owner)
        {
            return Err(AppError::Message(
                "Evidence or contact belongs to another account.".into(),
            ));
        }
        let evidence_ids = package
            .evidence
            .iter()
            .map(|item| item.id.as_str())
            .collect::<std::collections::HashSet<_>>();
        if package
            .contacts
            .iter()
            .any(|contact| !evidence_ids.contains(contact.evidence_id.as_str()))
            || package
                .signals
                .iter()
                .any(|signal| !evidence_ids.contains(signal.evidence_id.as_str()))
        {
            return Err(AppError::Message(
                "Import contains a contact or signal with a missing evidence reference.".into(),
            ));
        }
    }

    let transaction = connection.transaction()?;
    delete_all(&transaction)?;
    if let Some(play) = sales_play {
        save_sales_play(&transaction, play)?;
    }
    if let Some(profile) = offer_profile {
        save_offer_profile(&transaction, profile)?;
    }
    for brief in &search_briefs {
        save_search_brief(&transaction, brief)?;
    }
    for package in packages {
        let evidence_set = package
            .evidence
            .iter()
            .map(|evidence| evidence.id.clone())
            .collect::<Vec<_>>();
        let mut account = package.account;
        if contract_version < 3 && account.saved_at.is_none() {
            account.saved_at = Some(account.created_at.clone());
        }
        transaction.execute(
            "INSERT INTO accounts(id,name,domain,website_url,industry,employee_band,location,status,score,score_label,researched_at,created_at,updated_at,saved_at,favorited_at,trashed_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
            params![account.id,account.name,account.domain,account.website_url,account.industry,account.employee_band,account.location,account.status,account.score,account.score_label,account.researched_at,account.created_at,now(),account.saved_at,account.favorited_at,account.trashed_at],
        )?;
        for person in package.people {
            transaction.execute(
                "INSERT INTO people(id,account_id,name,title) VALUES(?1,?2,?3,?4)",
                params![person.id, person.account_id, person.name, person.title],
            )?;
        }
        for evidence in package.evidence {
            transaction.execute(
                "INSERT INTO evidence(id,account_id,source_url,source_kind,title,excerpt,retrieved_at,published_at,content_hash,confidence,freshness,quality_flags,first_seen_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?7)",
                params![evidence.id,evidence.account_id,evidence.source_url,evidence.source_kind,evidence.title,evidence.excerpt,evidence.retrieved_at,evidence.published_at,evidence.content_hash,evidence.confidence,evidence.freshness,serde_json::to_string(&evidence.quality_flags)?],
            )?;
        }
        for contact in package.contacts {
            transaction.execute(
                "INSERT INTO contacts(id,account_id,person_id,kind,value,evidence_id,confidence) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![contact.id,contact.account_id,contact.person_id,contact.kind,contact.value,contact.evidence_id,contact.confidence],
            )?;
        }
        for signal in package.signals {
            transaction.execute(
                "INSERT INTO signals(id,account_id,category,summary,occurred_at,evidence_id,confidence) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![signal.id,signal.account_id,signal.category,signal.summary,signal.occurred_at,signal.evidence_id,signal.confidence],
            )?;
        }
        if package.assessment.is_some() || package.draft.is_some() || package.call_brief.is_some() {
            let model_tag = package.draft.as_ref().map(|draft| draft.model_tag.clone());
            let model_digest = package
                .draft
                .as_ref()
                .map(|draft| draft.model_digest.clone());
            let prompt_version = package
                .draft
                .as_ref()
                .map(|draft| draft.prompt_version.clone());
            if let Some(draft) = package.draft.as_ref() {
                transaction.execute(
                    "INSERT INTO draft_artifacts(id,account_id,json,created_at) VALUES(?1,?2,?3,?4)",
                    params![draft.id,account.id,serde_json::to_string(draft)?,draft.created_at],
                )?;
            }
            transaction.execute(
                "INSERT INTO packages(account_id,assessment_json,draft_json,call_brief_json,evidence_set_json,model_tag,model_digest,prompt_version,updated_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![account.id,package.assessment.map(|value| serde_json::to_string(&value)).transpose()?,package.draft.map(|value| serde_json::to_string(&value)).transpose()?,package.call_brief.map(|value| serde_json::to_string(&value)).transpose()?,serde_json::to_string(&evidence_set)?,model_tag,model_digest,prompt_version,now()],
            )?;
        }
        if let Some(outcome) = package.latest_outcome {
            transaction.execute(
                "INSERT INTO outcomes(id,account_id,outcome,created_at) VALUES(?1,?2,?3,?4)",
                params![Uuid::new_v4().to_string(), account.id, outcome, now()],
            )?;
        }
        if package.suppressed {
            transaction.execute(
                "INSERT INTO suppressions(account_id,reason,created_at) VALUES(?1,'restored',?2)",
                params![account.id, now()],
            )?;
        }
    }
    for job in jobs {
        transaction.execute(
            "INSERT INTO jobs(id,account_id,kind,status,attempts,last_error,scheduled_at,completed_at,progress_percent,progress_stage,request_json) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![job.id,job.account_id,job.kind,job.status,job.attempts,job.last_error,job.scheduled_at,job.completed_at,job.progress_percent,job.progress_stage,job.request.map(|value| serde_json::to_string(&value)).transpose()?],
        )?;
    }
    for identity in source_identities {
        transaction.execute(
            "INSERT INTO source_identities(id,account_id,source_name,source_external_id,source_record_url,identity_confidence,created_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![identity.id,identity.account_id,identity.source_name,identity.source_external_id,identity.source_record_url,identity.identity_confidence,identity.created_at],
        )?;
    }
    for run in search_runs {
        let brief_id = (!run.brief_id.is_empty()).then_some(run.brief_id.clone());
        let restored_status = if run.status == "running" {
            "cancelled"
        } else {
            run.status.as_str()
        };
        let restored_percent = if restored_status == "complete" {
            100
        } else {
            run.progress_percent
        };
        let restored_stage = if run.status == "running" {
            "Cancelled during import"
        } else {
            run.progress_stage.as_str()
        };
        transaction.execute(
            "INSERT INTO search_runs(id,brief_id,query,status,progress_completed,progress_total,progress_percent,progress_stage,result_limit,prompt_version,candidate_count,researched_count,strong_count,near_match_count,warnings_json,started_at,completed_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
            params![run.id,brief_id,run.query,restored_status,run.progress_completed,run.progress_total,restored_percent,restored_stage,run.result_limit,SEARCH_PROMPT_VERSION,run.candidate_count,run.researched_count,run.strong_count,run.near_match_count,serde_json::to_string(&run.warnings)?,run.started_at,run.completed_at],
        )?;
        for item in run.accounts {
            transaction.execute(
                "INSERT INTO search_run_accounts(search_run_id,account_id,state,discovery_source,discovery_reason,score,evidence_confidence,rejection_reasons_json,matched_features_json,assessment_json,rank,result_tier,created_at,updated_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?13)",
                params![run.id,item.account.id,item.state,item.discovery_source,item.discovery_reason,item.score,item.evidence_confidence,serde_json::to_string(&item.rejection_reasons)?,serde_json::to_string(&item.matched_features)?,item.assessment.map(|value| serde_json::to_string(&value)).transpose()?,item.rank,item.result_tier,now()],
            )?;
        }
    }
    backfill_assessment_ok(&transaction)?;
    if contract_version == 1 {
        migrate_prompt_first_data(&transaction)?;
    }
    snapshot::finish_restore(&transaction)?;
    transaction.commit()?;
    Ok(())
}

/// Remove every past search run, its candidate list, and its cached discoveries.
///
/// Accounts survive: a saved prospect is worth keeping even when the run that
/// found it is not.
pub fn clear_search_history(connection: &Connection) -> AppResult<()> {
    connection.execute_batch(
        "DELETE FROM search_run_accounts;
         DELETE FROM search_runs;
         DELETE FROM search_briefs;
         DELETE FROM discovery_cache;",
    )?;
    Ok(())
}

/// Remove every prospect and everything attached to it.
///
/// Search history goes too, because a run whose candidates no longer exist is
/// an empty row that can only confuse. The offer profile, sales play, and
/// settings are preserved, this clears work, not configuration.
pub fn clear_prospects(connection: &Connection) -> AppResult<()> {
    connection.execute_batch(
        "DELETE FROM activity;
         DELETE FROM watch_entries;
         DELETE FROM prospect_notes;
         DELETE FROM draft_contexts;
         DELETE FROM search_run_accounts;
         DELETE FROM search_runs;
         DELETE FROM search_briefs;
         DELETE FROM discovery_cache;
         DELETE FROM source_identities;
         DELETE FROM outcomes;
         DELETE FROM suppressions;
         DELETE FROM jobs;
         DELETE FROM draft_artifacts;
         DELETE FROM packages;
         DELETE FROM contacts;
         DELETE FROM signals;
         DELETE FROM evidence;
         DELETE FROM people;
         DELETE FROM page_cache;
         DELETE FROM accounts;",
    )?;
    Ok(())
}

pub fn delete_all(connection: &Connection) -> AppResult<()> {
    connection.execute_batch(
        "DELETE FROM search_schedules; DELETE FROM activity; DELETE FROM watch_entries; DELETE FROM prospect_notes; DELETE FROM draft_contexts;
         DELETE FROM search_run_accounts; DELETE FROM search_runs; DELETE FROM search_briefs; DELETE FROM source_identities; DELETE FROM discovery_cache; DELETE FROM source_backoff; DELETE FROM offer_profile;
         DELETE FROM outcomes; DELETE FROM suppressions; DELETE FROM jobs; DELETE FROM draft_artifacts; DELETE FROM packages;
         DELETE FROM contacts; DELETE FROM signals; DELETE FROM evidence; DELETE FROM people; DELETE FROM page_cache; DELETE FROM accounts;
         DELETE FROM sales_play; DELETE FROM settings;",
    )?;
    Ok(())
}
