//! Decisions are private to a project and never inferred from a draft, click or score.
use crate::{
    db,
    error::{AppError, AppResult},
    models::*,
    projects::{self, Project, Workspace},
    qualification, signals, AppState,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, State};
use time::Duration;
use uuid::Uuid;

pub(crate) mod queue;
pub(crate) use queue::{
    check_focus, check_version, lookup_allowed, next_source, office_pending, research_slot,
};

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Notes {
    #[serde(skip_serializing)]
    run_id: Option<String>,
    note: String,
    decision: String,
    reason: String,
    follow_up: Option<String>,
    paused: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    id: String,
    account_id: String,
    name: String,
    detail: String,
    run_id: Option<String>,
    at: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Schedule {
    brief_id: String,
    interval_hours: i64,
    watch_enabled: bool,
    next_run_at: Option<String>,
    next_check_at: Option<String>,
    run_id: String,
    query: String,
    due_checks: i64,
    retrying: i64,
    exhausted: i64,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Inbox {
    activity: Vec<Entry>,
    due: Vec<Entry>,
    schedules: Vec<Schedule>,
    passes: Vec<(String, i64)>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Detail {
    package: ProspectPackage,
    notes: Notes,
    prior_contact: bool,
    blocked_elsewhere: bool,
    history: Vec<(String, String)>,
    next_check_at: Option<String>,
    check_gap: Option<String>,
    retry_attempt: i64,
    retry_exhausted: bool,
    next_source: Option<String>,
    last_attempt_at: Option<String>,
    draft_blocker: Option<String>,
    contacted: bool,
    token: String,
    tv: bool,
    primary_contact_id: Option<String>,
    usable_contacts: std::collections::BTreeMap<String, Vec<String>>,
    route_blocker: Option<String>,
}
fn err(s: &str) -> AppError {
    AppError::Message(s.to_string())
}
pub fn require_idle(c: &Connection) -> AppResult<()> {
    if c.query_row("SELECT EXISTS(SELECT 1 FROM search_runs WHERE status='running') OR EXISTS(SELECT 1 FROM jobs WHERE status IN ('pending','running'))",[],|r|r.get::<_,bool>(0))?{
        return Err(err("Finish or cancel work before replacing or clearing project data."))
    }
    Ok(())
}
fn contacted(c: &Connection, id: &str) -> AppResult<bool> {
    Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM outcomes WHERE account_id=?1 AND outcome IN ('contacted','replied','meeting'))",[id],|r|r.get(0))?)
}
#[tauri::command]
pub(crate) fn save_notes(state: Project, account_id: String, notes: Notes) -> AppResult<()> {
    let c = state.connection()?;
    let tx = c.unchecked_transaction()?;
    if notes.decision == "worth" {
        if let Some(run) = &notes.run_id {
            let pkg = db::get_package_for_run(&tx, &account_id, Some(run))?;
            if check_route(&tx, &pkg, Some(run)).is_ok() {
                crate::pilot::mark_worth(&tx, run, &account_id)?;
            }
        }
    }
    save_note(&tx, &account_id, notes)?;
    tx.commit()?;
    Ok(())
}
fn save_note(c: &Connection, id: &str, notes: Notes) -> AppResult<()> {
    if !matches!(notes.decision.as_str(), "" | "worth" | "pass")
        || notes.note.len() > 12000
        || notes.reason.len() > 256
    {
        return Err(err("Invalid prospect decision or notes are too long."));
    }
    if let Some(date) = notes.follow_up.as_ref() {
        if !contacted(c, id)? || crate::dates::iso(date).is_err() {
            return Err(err(
                "Record contact first, then choose a valid follow-up date.",
            ));
        }
    }
    c.execute("INSERT INTO prospect_notes(account_id,note,decision,reason,follow_up,paused,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7)
        ON CONFLICT(account_id) DO UPDATE SET note=excluded.note,decision=excluded.decision,reason=excluded.reason,
        follow_up=excluded.follow_up,paused=excluded.paused,updated_at=excluded.updated_at",params![id,notes.note,notes.decision,notes.reason,notes.follow_up,notes.paused,db::now()])?;
    if notes.decision == "pass" {
        c.execute("UPDATE activity SET seen=1 WHERE account_id=?1", [id])?;
    }
    Ok(())
}
#[tauri::command]
pub(crate) fn read_activity(state: Project, id: String) -> AppResult<()> {
    state
        .connection()?
        .execute("UPDATE activity SET seen=1 WHERE id=?1", [id])?;
    Ok(())
}
fn read_inbox(c: &Connection) -> AppResult<Inbox> {
    let entries = |sql: &str| -> AppResult<Vec<Entry>> {
        let mut stmt = c.prepare(sql)?;
        let list = stmt
            .query_map([], |r| {
                Ok(Entry {
                    id: r.get(0)?,
                    account_id: r.get(1)?,
                    name: r.get(2)?,
                    detail: r.get(3)?,
                    run_id: r.get(4)?,
                    at: r.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(list)
    };
    let mut due=entries("SELECT n.account_id,n.account_id,a.name,'Follow up',NULL,n.follow_up FROM prospect_notes n JOIN accounts a ON a.id=n.account_id
      WHERE n.follow_up<=date('now','localtime') AND n.decision!='pass' AND a.trashed_at IS NULL AND NOT EXISTS(SELECT 1 FROM suppressions s WHERE s.account_id=a.id) ORDER BY n.follow_up")?;
    due.retain(|item| !projects::blocked_elsewhere(c, &item.account_id).unwrap_or(true));
    let activity=entries("SELECT e.id,a.id,a.name,e.detail,e.run_id,e.created_at FROM activity e JOIN accounts a ON a.id=e.account_id
        LEFT JOIN prospect_notes n ON n.account_id=a.id WHERE e.seen=0 AND a.trashed_at IS NULL AND coalesce(n.decision,'')!='pass' ORDER BY e.created_at DESC LIMIT 100")?;
    let schedules=c.prepare("WITH checks AS (
       SELECT w.brief_id,min(w.next_check_at) AS next,
         count(*) FILTER (WHERE w.next_check_at<=?1) AS due,
         count(*) FILTER (WHERE w.tier='retry' AND w.next_check_at IS NOT NULL) AS retrying,
         count(*) FILTER (WHERE w.tier='retry' AND w.next_check_at IS NULL) AS exhausted
       FROM watch_entries w JOIN search_runs r ON r.id=w.run_id JOIN accounts a ON a.id=w.account_id
       LEFT JOIN prospect_notes n ON w.account_id=n.account_id
       WHERE r.status IN ('running','complete') AND coalesce(n.paused,0)=0 AND coalesce(n.decision,'')!='pass'
       AND a.trashed_at IS NULL AND NOT EXISTS(SELECT 1 FROM suppressions WHERE account_id=a.id)
       GROUP BY w.brief_id)
       SELECT s.brief_id,s.interval_hours,s.watch_enabled,s.next_run_at,checks.next,
       (SELECT id FROM search_runs WHERE brief_id=s.brief_id ORDER BY started_at DESC LIMIT 1),b.query,
       coalesce(checks.due,0),coalesce(checks.retrying,0),coalesce(checks.exhausted,0)
       FROM search_schedules s JOIN search_briefs b ON b.id=s.brief_id LEFT JOIN checks ON checks.brief_id=s.brief_id AND s.watch_enabled
       WHERE EXISTS(SELECT 1 FROM search_runs WHERE brief_id=s.brief_id) ORDER BY b.created_at DESC")?
        .query_map([db::now()],|r|Ok(Schedule{brief_id:r.get(0)?,interval_hours:r.get(1)?,watch_enabled:r.get(2)?,next_run_at:r.get(3)?,next_check_at:r.get(4)?,run_id:r.get(5)?,query:r.get(6)?,due_checks:r.get(7)?,retrying:r.get(8)?,exhausted:r.get(9)?}))?.collect::<Result<Vec<_>,_>>()?;
    let passes=c.prepare("SELECT reason,count(*) FROM prospect_notes WHERE decision='pass' AND reason<>'' GROUP BY reason COLLATE NOCASE HAVING count(*)>=2 ORDER BY count(*) DESC LIMIT 3")?
        .query_map([],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<Result<Vec<_>,_>>()?;
    Ok(Inbox {
        activity,
        due,
        schedules,
        passes,
    })
}
#[tauri::command]
pub(crate) fn inbox(state: Project) -> AppResult<Inbox> {
    read_inbox(&*state.connection()?)
}

#[tauri::command]
pub(crate) fn set_schedule(
    state: Project,
    brief_id: String,
    interval_hours: i64,
    watch_enabled: bool,
) -> AppResult<()> {
    schedule(
        &*state.connection()?,
        &brief_id,
        interval_hours,
        watch_enabled,
    )
}
fn schedule(c: &Connection, brief: &str, hours: i64, watch: bool) -> AppResult<()> {
    if hours != 0
        && !db::get_search_brief(c, brief)?
            .discovery_lanes
            .iter()
            .any(|lane| lane.mode == "automatic")
    {
        return Err(err(
            "This search needs an automatic discovery source before it can recur.",
        ));
    }
    if !matches!(hours, 0 | 24 | 168) || !db::get_search_brief(c, brief)?.approved {
        return Err(err("Choose an approved search and a supported schedule."));
    }
    let next = (hours != 0)
        .then(|| crate::dates::stamp(time::OffsetDateTime::now_utc() + Duration::hours(hours)));
    c.execute("INSERT INTO search_schedules(brief_id,interval_hours,watch_enabled,next_run_at) VALUES(?1,?2,?3,?4)
     ON CONFLICT(brief_id) DO UPDATE SET next_run_at=CASE WHEN search_schedules.interval_hours=excluded.interval_hours THEN search_schedules.next_run_at ELSE excluded.next_run_at END,
       interval_hours=excluded.interval_hours,watch_enabled=excluded.watch_enabled",params![brief,hours,watch,next])?;
    Ok(())
}

pub(crate) fn record_run(c: &Connection, run: &SearchRun, checked: Option<&str>) -> AppResult<()> {
    record_rows(
        c,
        &run.id,
        &db::get_search_brief(c, &run.brief_id)?,
        &run.accounts,
        checked,
    )
}
pub(crate) fn record_candidate(
    c: &Connection,
    run_id: &str,
    id: &str,
    brief: &SearchBrief,
) -> AppResult<()> {
    record_rows(
        c,
        run_id,
        brief,
        &[db::get_search_row(c, run_id, id)?],
        Some(id),
    )
}
fn record_rows(
    c: &Connection,
    run_id: &str,
    brief: &SearchBrief,
    accounts: &[SearchRunAccount],
    checked: Option<&str>,
) -> AppResult<()> {
    let tx = c.unchecked_transaction()?;
    tx.execute(
        "INSERT OR IGNORE INTO search_schedules(brief_id) VALUES(?1)",
        [&brief.id],
    )?;

    for row in accounts {
        let id = &row.account.id;
        if checked.is_some_and(|x| x != id)
            || matches!(
                row.state.as_str(),
                "discovered" | "screening" | "researching"
            )
        {
            continue;
        }
        let old: Option<(String, String, i64)> = tx
            .query_row(
                "SELECT tier,gap,attempts FROM watch_entries WHERE brief_id=?1 AND account_id=?2",
                params![brief.id, id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let tier = if row.state == "qualified" && db::is_search_eligible(&tx, run_id, id)? {
            "strong"
        } else {
            row.result_tier.as_str()
        };
        let source = if office_pending(&tx, run_id, id)?
            && !qualification::invitation_search(brief)
            && row.account.website_url.is_some()
        {
            queue::OFFICE
        } else {
            next_source(brief, &row.account, &row.rejection_reasons)
        };
        if let Some(message) = queue::failure(row) {
            let retry_source = if message.starts_with("Public business records") {
                queue::REGISTRY
            } else {
                source
            };
            queue::record_failure(&tx, run_id, id, brief, retry_source, message, 0)?;
            continue;
        }
        let opening = queue::closed_window(&tx, run_id, row, brief)?;
        if tier == "excluded" && old.is_none() && opening.is_none() {
            continue;
        }
        let gap = row.rejection_reasons.first().cloned().unwrap_or_else(|| {
            if tier == "strong" {
                "Required evidence confirmed".into()
            } else {
                "Review supporting evidence".into()
            }
        });
        let unchanged = old.as_ref().is_some_and(|v| v.0 == tier && v.1 == gap);
        let attempts = if unchanged {
            old.as_ref().map_or(0, |v| v.2 + 1)
        } else {
            0
        };
        let delay = if tier == "strong" {
            if qualification::invitation_search(brief) {
                6
            } else {
                27
            }
        } else {
            match attempts {
                0 => 1,
                1 => 3,
                _ => 7,
            }
        };
        let next = opening.or_else(|| {
            (tier != "excluded").then(|| {
                crate::dates::stamp(time::OffsetDateTime::now_utc() + Duration::days(delay))
            })
        });
        tx.execute("INSERT INTO watch_entries(brief_id,account_id,run_id,tier,gap,next_check_at,attempts,last_attempt_at,next_source) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
        ON CONFLICT(brief_id,account_id) DO UPDATE SET run_id=excluded.run_id,tier=excluded.tier,gap=excluded.gap,next_check_at=excluded.next_check_at,attempts=excluded.attempts,last_attempt_at=excluded.last_attempt_at,next_source=excluded.next_source",
            params![brief.id,id,run_id,tier,gap,next,attempts,db::now(),source])?;
        if !unchanged && (tier == "strong" || old.is_some()) {
            let detail = if tier == "strong" {
                format!(
                    "Ready to review · {}",
                    row.matched_features
                        .iter()
                        .find(|f| f.component == "signal")
                        .map_or(gap.as_str(), |f| f.label.as_str())
                )
            } else {
                format!(
                    "{} → {} · {gap}",
                    if old.as_ref().is_some_and(|v| v.0 == "strong") {
                        "Shortlist"
                    } else {
                        "Watchlist"
                    },
                    if tier == "excluded" {
                        "Excluded"
                    } else {
                        "Watchlist"
                    }
                )
            };
            tx.execute("UPDATE activity SET seen=1 WHERE account_id=?1 AND run_id IN (SELECT id FROM search_runs WHERE brief_id=?2)",params![id,brief.id])?;
            tx.execute(
                "INSERT INTO activity VALUES(?1,?2,?3,?4,?5,0)",
                params![Uuid::new_v4().to_string(), id, run_id, detail, db::now()],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub(crate) fn reassess(c: &Connection, run_id: &str, id: &str) -> AppResult<()> {
    reassess_since(c, run_id, id, None)
}

fn reassess_since(
    c: &Connection,
    run_id: &str,
    id: &str,
    started: Option<time::OffsetDateTime>,
) -> AppResult<()> {
    let brief_id: String = c.query_row(
        "SELECT brief_id FROM search_runs WHERE id=?1",
        [run_id],
        |row| row.get(0),
    )?;
    let brief = db::get_search_brief(c, &brief_id)?;
    let mut pkg = db::get_package_for_run(c, id, Some(run_id))?;
    let brief = db::verification::scoped(c, run_id, id, &brief)?;
    // Re-reading the homepage must not revive an earlier invitation if its
    // own instructions could not be checked on this pass.
    if let Some(start) = started.filter(|_| qualification::invitation_search(&brief)) {
        pkg.evidence.retain(|ev| {
            ev.source_kind.ends_with("_record")
                || crate::dates::parse(&ev.retrieved_at).is_ok_and(|t| t >= start)
        });
    }
    let mut decision = qualification::assess_for_search(&pkg, &brief);
    let tx = c.unchecked_transaction()?;
    db::verification::assess(c, run_id, &pkg, &mut decision)?;
    db::update_search_run_account(
        c,
        run_id,
        id,
        db::SearchRunAccountUpdate {
            state: &decision.state,
            score: Some(decision.assessment.total),
            confidence: &decision.evidence_confidence,
            rejection_reasons: &decision.rejection_reasons,
            features: &decision.features,
            assessment: Some(&decision.assessment),
            rank: None,
            result_tier: "near_match",
        },
    )?;
    db::finalize_search_ranking(
        c,
        run_id,
        brief.qualification_threshold,
        brief.quality_band,
        brief.result_limit,
    )?;
    tx.commit()?;
    record_candidate(c, run_id, id, &brief)
}
pub(crate) fn refresh_assessments(c: &Connection, id: &str) -> AppResult<()> {
    let ids = c
        .prepare("SELECT run_id FROM watch_entries WHERE account_id=?1")?
        .query_map([id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for run in ids {
        reassess(c, &run, id)?
    }
    Ok(())
}

fn claim_search(c: &Connection) -> AppResult<Option<String>> {
    let tx = c.unchecked_transaction()?;
    let next: Option<(String, i64)> = tx
        .query_row(
            "SELECT s.brief_id,interval_hours FROM search_schedules s WHERE interval_hours IN (24,168)
        AND NOT EXISTS(SELECT 1 FROM search_runs r WHERE r.brief_id=s.brief_id AND r.status='paused')
        AND julianday(next_run_at)<=julianday('now') ORDER BY next_run_at LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((id, hours)) = next else {
        return Ok(None);
    };
    let brief = db::get_search_brief(&tx, &id)?;
    let run = db::create_search_run(&tx, &brief)?;
    tx.execute(
        "UPDATE search_schedules SET next_run_at=?1 WHERE brief_id=?2",
        params![
            crate::dates::stamp(time::OffsetDateTime::now_utc() + Duration::hours(hours)),
            id
        ],
    )?;
    tx.commit()?;
    Ok(Some(run.id))
}
// Expiry is a local eligibility decision. A paused monitor makes no requests
// and cannot turn the last successful visit into permanent permission.
fn expire(state: &AppState) -> AppResult<()> {
    let c = state.connection()?;
    db::verification::expire_registrations(&c)?;
    let rows = c
        .prepare(
            "SELECT w.run_id,w.account_id,w.brief_id FROM watch_entries w
          JOIN search_runs r ON r.id=w.run_id
          JOIN search_run_accounts ra ON ra.account_id=w.account_id AND ra.search_run_id=r.id
          WHERE w.tier IN ('strong','retry','blocked') AND ra.state='qualified' AND r.status IN ('running','complete','paused')",
        )?
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(c);
    for (run, id, brief_id) in rows {
        let c = &*state.connection()?;
        let pkg = db::get_package_for_run(c, &id, Some(&run))?;
        let brief = db::get_search_brief(c, &brief_id)?;
        let brief = db::verification::scoped(c, &run, &id, &brief)?;
        if qualification::assess_for_search(&pkg, &brief).state != "qualified" {
            // Local expiry is not a network attempt. In particular, an
            // overdue permission check must still run on reopening the app.
            let previous = c
                .query_row(
                    "SELECT tier,attempts,last_attempt_at,next_check_at,gap,next_source
               FROM watch_entries WHERE run_id=?1 AND account_id=?2",
                    params![run, id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, Option<String>>(2)?,
                            r.get::<_, Option<String>>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, Option<String>>(5)?,
                        ))
                    },
                )
                .optional()?;
            reassess(c, &run, &id)?;
            if let Some((tier, attempts, last, next, gap, source)) = previous {
                if tier == "strong" {
                    c.execute("UPDATE watch_entries SET last_attempt_at=?3,next_check_at=CASE
                      WHEN next_check_at IS NOT NULL THEN min(next_check_at,?4) END WHERE run_id=?1 AND account_id=?2",
                       params![run,id,last,db::now()])?;
                } else {
                    c.execute("UPDATE watch_entries SET tier=?3,attempts=?4,last_attempt_at=?5,next_check_at=?6,gap=?7,next_source=?8
                       WHERE run_id=?1 AND account_id=?2",params![run,id,tier,attempts,last,next,gap,source])?;
                }
            }
        }
    }
    Ok(())
}
#[tauri::command]
pub(crate) async fn run_due(workspace: State<'_, Workspace>, app: AppHandle) -> AppResult<()> {
    let mut states = workspace.states()?;
    states.sort_by(|a, b| a.project_id.cmp(&b.project_id));
    for state in &states {
        expire(state)?;
        let run = {
            let c = state.connection()?;
            if db::running_search_run_ids(&c)?.is_empty() {
                match claim_search(&c)? {
                    Some(id) => Some(id),
                    None => crate::search_run::scale::claim_retry(&c)?,
                }
            } else {
                None
            }
        };
        if let Some(id) = run {
            crate::commands::launch_search(app.clone(), state.clone(), id);
        }
    }
    queue::check_due(&states).await
}

pub(crate) fn fingerprint(pkg: &ProspectPackage, play: Option<&SalesPlay>) -> AppResult<String> {
    let mut facts = pkg
        .evidence
        .iter()
        .map(|e| {
            (
                &e.id,
                &e.content_hash,
                &e.quality_flags,
                &e.retrieved_at,
                &e.source_url,
            )
        })
        .collect::<Vec<_>>();
    facts.sort_by_key(|e| e.0);
    let mut contacts = pkg
        .contacts
        .iter()
        .map(|e| (&e.evidence_id, &e.value))
        .collect::<Vec<_>>();
    contacts.sort_unstable();
    let run = pkg.discovery_context.as_ref().map(|v| &v.search_run_id);
    let bytes = serde_json::to_vec(&(&pkg.account.id, run, facts, contacts, play, pkg.suppressed))?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}
// Forms have an official URL and policy citation instead of a contacts row.
// Validate the stored URL against the current policy before every action.
pub(crate) fn saved_query_form(pkg: &ProspectPackage) -> Option<&Evidence> {
    let saved = pkg
        .discovery_context
        .as_ref()?
        .matched_features
        .iter()
        .find(|f| f.rule_id == "tv_route")?;
    pkg.evidence.iter().find(|e| {
        e.source_kind == "tv_form"
            && saved.evidence_ids.contains(&e.id)
            && e.source_url == saved.value
            && qualification::official(pkg, e)
    })
}

pub(crate) fn check_route(
    c: &Connection,
    pkg: &ProspectPackage,
    requested: Option<&str>,
) -> AppResult<()> {
    if pkg.suppressed || pkg.account.trashed_at.is_some() {
        return Err(err("Outreach blocked for this company."));
    }
    let blocked: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM prospect_notes WHERE account_id=?1 AND decision='pass')",
        [&pkg.account.id],
        |r| r.get(0),
    )?;
    if blocked {
        return Err(err("Reopen this passed prospect before outreach."));
    }
    if let Some(context) = &pkg.discovery_context {
        if requested.is_some_and(|r| r != context.search_run_id) {
            return Err(err("The selected search changed."));
        }
        let brief_id: String = c.query_row(
            "SELECT brief_id FROM search_runs WHERE id=?1",
            [&context.search_run_id],
            |r| r.get(0),
        )?;
        let brief = db::get_search_brief(c, &brief_id)?;
        let brief = db::verification::scoped(c, &context.search_run_id, &pkg.account.id, &brief)?;
        let mut current = pkg.clone();
        let age = if qualification::invitation_search(&brief) {
            7
        } else {
            30
        };
        current.evidence.retain(|ev| {
            crate::dates::parse(&ev.retrieved_at)
                .is_ok_and(|time| time >= time::OffsetDateTime::now_utc() - Duration::days(age))
        });
        let decision = qualification::assess_for_search(&current, &brief);
        let saved_form = saved_query_form(pkg);
        let current_form = signals::is_tv_search(&brief)
            && saved_form.is_some_and(|form| {
                decision.features.iter().any(|f| {
                    f.rule_id == "tv_route"
                        && f.value == form.source_url
                        && f.evidence_ids.contains(&form.id)
                })
            });
        let held=c.query_row("SELECT EXISTS(SELECT 1 FROM operator_decisions WHERE search_run_id=?1 AND account_id=?2 AND state<>'confirmed')",
            params![context.search_run_id,pkg.account.id],|r|r.get::<_,bool>(0))?;
        if !brief.approved
            || held
            || !db::is_search_eligible(c, &context.search_run_id, &pkg.account.id)?
            || decision.state != "qualified"
            || (saved_form.is_some() && !current_form)
            || (qualification::invitation_search(&brief)
                && !current_form
                && db::verification::permitted_routes(c, &current)?.0.is_none())
        {
            return Err(err("Required evidence is missing, outdated or no longer qualifies. Recheck the prospect before outreach."));
        }
    } else if requested.is_some() || !qualification::has_business_contact(pkg) {
        return Err(err(
            "A published contact and verified company evidence are required.",
        ));
    }
    Ok(())
}
pub(crate) fn validate_context(
    c: &Connection,
    job_id: &str,
    id: &str,
) -> AppResult<(ProspectPackage, SalesPlay)> {
    let context=c.query_row("SELECT run_id,play_json,fingerprint FROM draft_contexts WHERE job_id=?1 AND account_id=?2",params![job_id,id],
        |r|Ok((r.get::<_,Option<String>>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?))).optional()?;
    let Some((run, play, hash)) = context else {
        return Err(err(
            "This draft predates evidence tracking. Generate a new one.",
        ));
    };
    let pkg = db::get_package_for_run(c, id, run.as_deref())?;
    let current = db::require_approved_play(c)?;
    check_route(c, &pkg, run.as_deref())?;
    if hash != fingerprint(&pkg, Some(&current))? || serde_json::to_string(&current)? != play {
        return Err(err(
            "The offer or evidence changed. Review the new facts and regenerate.",
        ));
    }
    Ok((pkg, current))
}

fn detail(c: &Connection, id: &str, run: Option<&str>) -> AppResult<Detail> {
    let pkg = db::get_package_for_run(c, id, run)?;
    let notes = c
        .query_row(
            "SELECT note,decision,reason,follow_up,paused FROM prospect_notes WHERE account_id=?1",
            [id],
            |r| {
                Ok(Notes {
                    run_id: None,
                    note: r.get(0)?,
                    decision: r.get(1)?,
                    reason: r.get(2)?,
                    follow_up: r.get(3)?,
                    paused: r.get(4)?,
                })
            },
        )
        .optional()?
        .unwrap_or_default();
    let history=c.prepare("SELECT outcome,created_at FROM outcomes WHERE account_id=?1 ORDER BY created_at DESC,rowid DESC")?
        .query_map([id],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<Result<Vec<_>,_>>()?;
    let (mut next_check_at,check_gap,retry_attempt,retry_exhausted,next_source,last_attempt_at)=c.query_row(
       "SELECT CASE WHEN s.watch_enabled AND r.status IN ('running','complete') THEN w.next_check_at END,w.gap,
       CASE WHEN w.tier='retry' THEN w.attempts ELSE 0 END,w.tier='retry' AND w.next_check_at IS NULL,w.next_source,w.last_attempt_at
       FROM watch_entries w JOIN search_schedules s ON w.brief_id=s.brief_id JOIN search_runs r ON r.id=w.run_id
       WHERE w.account_id=?1 AND (?2 IS NULL OR w.run_id=?2) ORDER BY w.next_check_at IS NULL,w.next_check_at LIMIT 1",
       params![id,run],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).optional()?.unwrap_or_default();
    if notes.paused
        || notes.decision == "pass"
        || pkg.suppressed
        || pkg.account.trashed_at.is_some()
        || projects::blocked_elsewhere(c, id)?
    {
        next_check_at = None;
    }
    let route_blocker = check_route(c, &pkg, run).err().map(|e| e.to_string());
    let draft_blocker = pkg.draft.as_ref().and_then(|d| {
        if !d.verified {
            return Some("This draft contains unverified claims.".into());
        }
        match validate_context(c, &d.id, id) {
            Ok((original, _))
                if original
                    .discovery_context
                    .as_ref()
                    .map(|v| &v.search_run_id)
                    == pkg.discovery_context.as_ref().map(|v| &v.search_run_id) =>
            {
                None
            }
            Ok(_) => Some("The previous draft belongs to another search.".into()),
            Err(e) => Some(e.to_string()),
        }
    });
    let tv = pkg
        .discovery_context
        .as_ref()
        .is_some_and(|v| signals::is_tv_query(&v.query));
    let (primary_contact_id, usable_contacts) = if route_blocker.is_none() {
        db::verification::permitted_routes(c, &pkg)?
    } else {
        Default::default()
    };
    Ok(Detail {
        primary_contact_id,
        usable_contacts,
        package: pkg.clone(),
        notes,
        history,
        prior_contact: projects::previous_contact(c, id)?,
        blocked_elsewhere: projects::blocked_elsewhere(c, id)?,
        next_check_at,
        check_gap,
        retry_attempt,
        retry_exhausted,
        next_source,
        last_attempt_at,
        draft_blocker,
        contacted: contacted(c, id)?,
        token: fingerprint(&pkg, db::load_sales_play(c)?.as_ref())?,
        tv,
        route_blocker,
    })
}
#[tauri::command]
pub(crate) fn prospect_detail(
    state: Project,
    account_id: String,
    run_id: Option<String>,
) -> AppResult<Detail> {
    detail(&*state.connection()?, &account_id, run_id.as_deref())
}
#[tauri::command]
pub(crate) fn validate_outreach(
    state: Project,
    account_id: String,
    run_id: Option<String>,
    token: String,
    draft_id: Option<String>,
) -> AppResult<()> {
    let c = state.connection()?;
    let pkg = db::get_package_for_run(&c, &account_id, run_id.as_deref())?;
    check_route(&c, &pkg, run_id.as_deref())?;
    if token != fingerprint(&pkg, db::load_sales_play(&c)?.as_ref())? {
        return Err(err("The prospect changed. Refresh before continuing."));
    }
    if let Some(job) = draft_id {
        if !pkg.draft.is_some_and(|d| d.id == job && d.verified) {
            return Err(err("This draft needs another review."));
        }
        validate_context(&c, &job, &account_id)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::{ranking_brief, seed_ranked_candidate};
    fn database() -> Connection {
        db::open(std::path::Path::new(":memory:")).unwrap()
    }
    fn seed(name: &str) -> AccountSeed {
        AccountSeed {
            company_name: name.into(),
            domain: Some(format!("{name}.example")),
            website_url: None,
            person_name: None,
            person_title: None,
            work_email: None,
            business_phone: None,
        }
    }
    #[test]
    fn an_import_checks_only_the_requested_companies_and_is_atomic() {
        let mut c = database();
        db::import_accounts(&mut c, vec![seed("other")]).unwrap();
        let run = crate::commands::seed_search(
            &mut c,
            ranking_brief(4),
            vec![seed("target"), seed("target")],
        )
        .unwrap();
        assert_eq!(run.accounts.len(), 1);
        assert_eq!(run.accounts[0].account.name, "target");
        assert!(
            crate::commands::seed_search(&mut c, ranking_brief(4), vec![seed("third")]).is_err()
        );
        assert_eq!(db::list_accounts(&c).unwrap().len(), 2);
    }
    #[test]
    fn a_missed_interval_catches_up_once_and_cancellation_stays_terminal() {
        let c = database();
        let brief = ranking_brief(4);
        let run = db::create_search_run(&c, &brief).unwrap();
        db::finish_search_run(&c, &run.id, "complete", None).unwrap();
        record_run(&c, &run, None).unwrap();
        let row = read_inbox(&c).unwrap().schedules.remove(0);
        assert!(row.watch_enabled);
        assert_eq!(row.interval_hours, 0);
        schedule(&c, &brief.id, 24, false).unwrap();
        assert!(claim_search(&c).unwrap().is_none());
        c.execute("UPDATE search_schedules SET next_run_at='2000-01-01'", [])
            .unwrap();
        let id = claim_search(&c).unwrap().unwrap();
        db::cancel_search_run(&c, &id).unwrap();
        assert!(claim_search(&c).unwrap().is_none());
        assert!(db::running_search_run_ids(&c).unwrap().is_empty());
        assert!(db::search_run_is_cancelled(&c, &id).unwrap());
        schedule(&c, &brief.id, 0, true).unwrap();
        assert!(read_inbox(&c).unwrap().schedules[0].next_run_at.is_none());
    }
    #[test]
    fn a_pass_or_suppression_stops_alerts_and_follow_ups_require_contact() {
        let mut c = database();
        let brief = ranking_brief(4);
        let run = db::create_search_run(&c, &brief).unwrap();
        let id = seed_ranked_candidate(&mut c, &run.id, 1, 95);
        db::finalize_search_ranking(&c, &run.id, 70, 4, 10).unwrap();
        db::finish_search_run(&c, &run.id, "complete", None).unwrap();
        let run = db::get_search_run(&c, &run.id).unwrap();
        record_run(&c, &run, None).unwrap();
        record_run(&c, &run, None).unwrap();
        assert_eq!(read_inbox(&c).unwrap().activity.len(), 1);
        c.execute("UPDATE watch_entries SET next_check_at='2000-01-01'", [])
            .unwrap();
        schedule(&c, &brief.id, 0, false).unwrap();
        assert!(queue::take_watch(&c).unwrap().is_none());
        schedule(&c, &brief.id, 0, true).unwrap();
        assert!(queue::take_watch(&c).unwrap().is_some());
        assert!(queue::take_watch(&c).unwrap().is_none());
        let mut notes = Notes {
            follow_up: Some("2020-01-01".into()),
            ..Default::default()
        };
        assert!(save_note(&c, &id, notes.clone()).is_err());
        db::set_outcome(&c, &id, "contacted").unwrap();
        save_note(&c, &id, notes.clone()).unwrap();
        assert_eq!(read_inbox(&c).unwrap().due.len(), 1);
        notes.decision = "pass".into();
        save_note(&c, &id, notes).unwrap();
        let inbox = read_inbox(&c).unwrap();
        assert!(inbox.due.is_empty() && inbox.activity.is_empty());
        assert_eq!(db::get_search_run(&c, &run.id).unwrap().strong_count, 0);
        save_note(&c, &id, Notes::default()).unwrap();
        assert_eq!(db::get_search_run(&c, &run.id).unwrap().strong_count, 1);
        db::set_suppression(&c, &id, true).unwrap();
        assert_eq!(db::get_search_run(&c, &run.id).unwrap().strong_count, 0);
        assert!(check_route(&c, &db::get_package(&c, &id).unwrap(), None).is_err());
    }
}
