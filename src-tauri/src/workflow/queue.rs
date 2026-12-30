//! Watch and discovery share a single process-wide research budget. A job is
//! the lease. Its due time is left intact until the result is persisted, so a
//! crash reclaims the work when interrupted jobs are recovered on open.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::{Semaphore, SemaphorePermit};

static REGULAR: Semaphore = Semaphore::const_new(10);
static RESERVED: Semaphore = Semaphore::const_new(2);
static PROJECT: AtomicUsize = AtomicUsize::new(0);
static LANE: AtomicUsize = AtomicUsize::new(0);

pub(crate) async fn research_slot() -> (SemaphorePermit<'static>, bool) {
    if let Ok(permit) = REGULAR.try_acquire() {
        return (permit, false);
    }
    if let Ok(permit) = RESERVED.try_acquire() {
        return (permit, true);
    }
    (
        REGULAR.acquire().await.expect("permanent research pool"),
        false,
    )
}

pub(crate) fn lookup_allowed(c: &Connection, run: &str, id: &str) -> AppResult<bool> {
    let allowed = c.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM search_run_accounts ra
         JOIN search_runs r ON r.id=ra.search_run_id JOIN search_briefs b ON b.id=r.brief_id
         JOIN accounts a ON a.id=ra.account_id LEFT JOIN prospect_notes n ON n.account_id=a.id
         WHERE r.id=?1 AND a.id=?2 AND b.approved AND r.status IN ('running','complete')
         AND a.trashed_at IS NULL AND a.status<>'suppressed' AND coalesce(n.paused,0)=0
         AND coalesce(n.decision,'')!='pass' AND NOT EXISTS(SELECT 1 FROM suppressions WHERE account_id=a.id)
         AND ((r.status='running' AND ra.state IN ('discovered','screening','researching'))
         OR EXISTS(SELECT 1 FROM watch_entries w JOIN search_schedules s ON s.brief_id=w.brief_id
                   WHERE w.account_id=a.id AND w.run_id=r.id AND s.watch_enabled)))")?
        .query_row(params![run,id],|r| r.get::<_,bool>(0))?;
    Ok(allowed && !projects::blocked_elsewhere(c, id)?)
}

// Re-read this in the transaction that applies the response. Changing the
// approved rules, operator, business location, notes or evidence invalidates
// the response. A transient ranking update is not an input to research.
pub(crate) fn check_version(c: &Connection, run: &str, id: &str) -> AppResult<String> {
    if !lookup_allowed(c, run, id)? {
        return Err(err("This check is paused or no longer allowed."));
    }
    Ok(c.prepare_cached("SELECT json_array(a.name,a.website_url,a.domain,a.location,a.employee_band,a.researched_at,
        ra.related,b.json,d.revision,n.updated_at,(SELECT max(retrieved_at) FROM evidence WHERE account_id=a.id),
        (SELECT json_array(max(created_at),max(undone_at)) FROM review_changes WHERE brief_id=b.id AND account_id=a.id))
        FROM accounts a JOIN search_run_accounts ra ON ra.account_id=a.id
        JOIN search_runs r ON r.id=ra.search_run_id JOIN search_briefs b ON b.id=r.brief_id
        LEFT JOIN operator_decisions d ON d.search_run_id=r.id AND d.account_id=a.id
        LEFT JOIN prospect_notes n ON n.account_id=a.id WHERE r.id=?1 AND a.id=?2")?
        .query_row(params![run,id],|r|r.get(0))?)
}

pub(crate) fn office_pending(c: &Connection, run: &str, id: &str) -> AppResult<bool> {
    Ok(c.prepare_cached("SELECT EXISTS(SELECT 1 FROM operator_decisions WHERE search_run_id=?1 AND account_id=?2 AND state='provisional')")?
       .query_row(params![run,id],|r|r.get(0))?)
}

pub(super) const OFFICE: &str = "Office and location pages";
const SERVICE: &str = "Services and booking pages";
pub(super) const REGISTRY: &str = "Business registers and independent profiles";
const POLICY: &str = "Official submission instructions";

pub(crate) fn next_source(brief: &SearchBrief, a: &Account, reasons: &[String]) -> &'static str {
    if qualification::invitation_search(brief) {
        return POLICY;
    }
    if a.domain.is_none() && a.website_url.is_none() {
        return REGISTRY;
    }
    let missing = reasons.join(" ").to_ascii_lowercase();
    if [
        "contact", "office", "phone", "branch", "address", "location", "email", "channel",
    ]
    .iter()
    .any(|v| missing.contains(v))
    {
        return OFFICE;
    }
    if ["operator", "identity", "ownership"]
        .iter()
        .any(|v| missing.contains(v))
    {
        return REGISTRY;
    }
    SERVICE
}

pub(crate) fn check_focus(brief: &SearchBrief, source: &str) -> Vec<QualificationRule> {
    let mut focus = brief.positive_signals.clone();
    if signals::is_tv_search(brief) {
        if !focus.iter().any(|rule| rule.id.starts_with("tv_")) {
            focus.extend(signals::tv_rules());
        }
    } else if matches!(source, OFFICE | SERVICE) {
        focus.push(QualificationRule {
            id: if source == OFFICE {
                "search_office_priority"
            } else {
                "search_service_priority"
            }
            .into(),
            label: "Page ordering".into(),
            component: "research".into(),
            keywords: vec![],
            points: 0,
            hard_gate: false,
            origin: "research".into(),
        });
    }
    focus
}

fn provider_delay(message: &str) -> Option<i64> {
    if let Some((_, tail)) = message.split_once("RATE_LIMIT:") {
        return tail.split(':').nth(1)?.parse().ok();
    }
    let retry = message
        .split_once("retry after ")?
        .1
        .trim()
        .trim_end_matches('.');
    retry.parse().ok().or_else(|| {
        crate::dates::http(retry).ok().map(|when| {
            (when - time::OffsetDateTime::now_utc())
                .whole_seconds()
                .max(1)
        })
    })
}

pub(crate) fn transient(message: &str) -> bool {
    let text = message.to_ascii_lowercase();
    if [
        "http 401",
        "http 403",
        "http 404",
        "http 410",
        "does not permit",
        "access denied",
        "forbidden",
    ]
    .iter()
    .any(|s| text.contains(s))
    {
        return false;
    }
    [
        "timed out",
        "timeout",
        "time budget",
        "rate_limit:",
        "rate-limited",
        "temporarily unavailable",
        "network error",
        "connection reset",
        "unable to connect",
        "could not verify robots.txt",
        "http 429",
        "http 408",
        "http 5",
        "502 bad gateway",
        "503 service unavailable",
        "504 gateway timeout",
        "error sending request",
        "changed during research",
    ]
    .iter()
    .any(|p| text.contains(p))
}

pub(crate) fn retry_at(attempts: i64, message: &str) -> Option<String> {
    let delay = *[300, 3600, 86400].get(attempts as usize)?;
    let seconds = delay.max(provider_delay(message).unwrap_or(0));
    // An invalid or unrepresentable provider deadline must never cause an
    // immediate retry.
    time::OffsetDateTime::now_utc()
        .checked_add(Duration::seconds(seconds))
        .map(crate::dates::stamp)
}

fn reopening(c: &Connection, run: &str, id: &str) -> AppResult<Option<String>> {
    use std::sync::LazyLock;
    static OPEN: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"(?i)\b(?:re-?opens?|opens?)\s+(?:on\s+)?(\d{4}-\d\d-\d\d|[a-z]{3,9}\s+\d{1,2},?\s+\d{4})\b").unwrap()
    });
    let pkg = db::get_package_for_run(c, id, Some(run))?;
    Ok(pkg
        .evidence
        .iter()
        .filter(|e| e.source_kind == "tv_policy" && qualification::official(&pkg, e))
        .filter_map(|e| {
            let date = OPEN.captures(&e.excerpt)?.get(1)?.as_str().replace(',', "");
            let when = crate::dates::reopening(&date)?.midnight().assume_utc();
            (when > time::OffsetDateTime::now_utc()).then(|| crate::dates::stamp(when))
        })
        .min())
}

// A retry is distinct from the slower normal refresh cycle. Exhaustion is
// durable and leaves the row available for a new edition or manual recheck.
pub(super) fn record_failure(
    c: &Connection,
    run: &str,
    id: &str,
    brief: &SearchBrief,
    source: &str,
    message: &str,
    attempts: i64,
) -> AppResult<()> {
    let retry = transient(message);
    let next = if retry {
        retry_at(attempts, message)
    } else {
        None
    };
    c.execute("INSERT INTO watch_entries(brief_id,account_id,run_id,tier,gap,next_check_at,attempts,last_attempt_at,next_source)
      VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
      ON CONFLICT(brief_id,account_id) DO UPDATE SET run_id=excluded.run_id,tier=excluded.tier,gap=excluded.gap,
        next_check_at=excluded.next_check_at,attempts=excluded.attempts,last_attempt_at=excluded.last_attempt_at,next_source=excluded.next_source",
        params![brief.id,id,run,if retry{"retry"}else{"blocked"},message.chars().take(320).collect::<String>(),next,
            attempts,db::now(),source])?;
    Ok(())
}

pub(super) fn failure(row: &SearchRunAccount) -> Option<&str> {
    row.rejection_reasons
        .iter()
        .rev()
        .find(|s| {
            row.state == "failed"
                || s.starts_with("Further research failed:")
                || s.starts_with("Public business records are temporarily unavailable.")
        })
        .map(String::as_str)
}

pub(super) fn closed_window(
    c: &Connection,
    run: &str,
    row: &SearchRunAccount,
    brief: &SearchBrief,
) -> AppResult<Option<String>> {
    if !signals::is_tv_search(brief) || row.state == "qualified" {
        return Ok(None);
    }
    if let Some(date) = reopening(c, run, &row.account.id)? {
        return Ok(Some(date));
    }
    Ok(row
        .rejection_reasons
        .iter()
        .any(|s| s.contains("window is closed"))
        .then(|| crate::dates::stamp(time::OffsetDateTime::now_utc() + Duration::days(7))))
}

pub(super) struct Watch {
    id: String,
    run: String,
    brief: SearchBrief,
    source: String,
    job: String,
    attempts: i64,
}

pub(super) fn take_watch(c: &Connection) -> AppResult<Option<Watch>> {
    let tx = c.unchecked_transaction()?;
    // Oldest-first every other claim prevents a constant stream of new
    // failures, saves or upcoming expiries from starving older records.
    let lane = LANE.fetch_add(1, Ordering::Relaxed) % 10;
    let mut stmt=tx.prepare_cached("WITH due AS MATERIALIZED (
        SELECT * FROM watch_entries INDEXED BY watch_due WHERE next_check_at<=?1)
        SELECT w.account_id,w.run_id,w.brief_id,w.next_source,
        CASE WHEN w.tier='retry' THEN w.attempts+1 ELSE 0 END
        FROM due w JOIN search_runs r ON r.id=w.run_id
        JOIN search_schedules s ON s.brief_id=w.brief_id JOIN accounts a ON a.id=w.account_id
        JOIN search_run_accounts ra ON ra.search_run_id=w.run_id AND ra.account_id=w.account_id
        JOIN search_briefs b ON b.id=s.brief_id
        LEFT JOIN prospect_notes n ON n.account_id=a.id
        WHERE s.watch_enabled AND b.approved
        AND r.status IN ('running','complete') AND a.trashed_at IS NULL AND a.status!='suppressed'
        AND coalesce(n.paused,0)=0 AND coalesce(n.decision,'')!='pass'
        AND NOT EXISTS(SELECT 1 FROM suppressions WHERE account_id=a.id)
        AND NOT EXISTS(SELECT 1 FROM jobs WHERE status IN ('pending','running') AND kind!='generate' AND account_id=a.id)
        AND NOT EXISTS(SELECT 1 FROM search_run_accounts inflight JOIN search_runs rr ON rr.id=inflight.search_run_id
           WHERE inflight.account_id=a.id AND rr.status='running' AND inflight.state IN ('screening','researching'))
        ORDER BY CASE WHEN (?2=0 AND a.saved_at IS NOT NULL) OR (?2=2 AND w.tier='strong')
           OR (?2=4 AND w.tier='retry') OR (?2=6 AND a.website_url IS NULL) OR (?2=8 AND ra.related=1)
           THEN 0 ELSE 1 END,w.next_check_at,w.account_id LIMIT 16")?;
    let rows = stmt
        .query_map(params![db::now(), lane as i64], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut picked = None;
    for (id, run, brief_id, source, attempts) in rows {
        if projects::blocked_elsewhere(&tx, &id)? {
            tx.execute(
                "UPDATE watch_entries SET next_check_at=?1 WHERE run_id=?2 AND account_id=?3",
                params![
                    crate::dates::stamp(time::OffsetDateTime::now_utc() + Duration::hours(1)),
                    run,
                    id
                ],
            )?;
            continue;
        }
        let brief = db::get_search_brief(&tx, &brief_id)?;
        let job = Uuid::new_v4().to_string();
        let now = db::now();
        tx.execute("INSERT INTO jobs(id,account_id,kind,status,scheduled_at) VALUES(?1,?2,'watch','running',?3)",
           params![job,id,now])?;
        tx.execute(
            "UPDATE watch_entries SET last_attempt_at=?1 WHERE run_id=?2 AND account_id=?3",
            params![now, run, id],
        )?;
        picked = Some(Watch {
            id,
            run,
            brief,
            job,
            source: source.unwrap_or_default(),
            attempts,
        });
        break;
    }
    tx.commit()?;
    Ok(picked)
}

async fn check_watch(state: &AppState, w: &Watch) -> AppResult<()> {
    let account = db::get_account(&*state.connection()?, &w.id)?;
    let tv = signals::is_tv_search(&w.brief);
    if !lookup_allowed(&*state.connection()?, &w.run, &w.id)? {
        return Ok(());
    }
    if !tv {
        let result = db::verification::lookup(state, &w.run, &account).await;
        let siteless = account.domain.is_none() && account.website_url.is_none();
        if w.source == REGISTRY || siteless {
            result?;
        }
        if siteless {
            return Ok(());
        }
    }
    let focus = check_focus(&w.brief, &w.source);
    crate::jobs::execute_research_with_depth(
        state,
        &w.id,
        &w.job,
        false,
        &focus,
        &w.brief.target_personas,
        Some(&w.run),
    )
    .await
}

async fn next_check(states: &[AppState]) -> AppResult<()> {
    let first = PROJECT.fetch_add(1, Ordering::Relaxed) % states.len();
    for state in states.iter().cycle().skip(first).take(states.len()) {
        let Some(w) = take_watch(&*state.connection()?)? else {
            continue;
        };
        let _lease = crate::search_run::SearchJob(state, &w.job);
        let started = time::OffsetDateTime::now_utc();
        // Watch tasks run outside the discovery future. Stop a slow fetch
        // promptly when its project or monitor is paused.
        let cancelled = async {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                if !lookup_allowed(&*state.connection()?, &w.run, &w.id)? {
                    return Ok(());
                }
            }
        };
        let result = tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_secs(45)) => Err(err("Public research timed out.")),
            cancelled=cancelled => return cancelled,
            result=check_watch(state,&w)=> result,
        };
        let c = state.connection()?;
        if !lookup_allowed(&c, &w.run, &w.id)? {
            c.execute(
                "UPDATE jobs SET status='cancelled',completed_at=?2 WHERE id=?1",
                params![w.job, db::now()],
            )?;
        } else if let Err(error) = result {
            let tx = c.unchecked_transaction()?;
            let message = error.to_string();
            record_failure(
                &tx, &w.run, &w.id, &w.brief, &w.source, &message, w.attempts,
            )?;
            tx.execute(
                "UPDATE jobs SET status='failed',completed_at=?2,last_error=?3 WHERE id=?1",
                params![w.job, db::now(), message],
            )?;
            tx.commit()?;
        } else {
            reassess_since(&c, &w.run, &w.id, Some(started))?;
            c.execute(
                "UPDATE jobs SET status='complete',completed_at=?2 WHERE id=?1",
                params![w.job, db::now()],
            )?;
        }
        break;
    }
    Ok(())
}

pub(super) async fn check_due(states: &[AppState]) -> AppResult<()> {
    // Don't queue behind borrowed slots just to poll an empty project.
    // Up to ten free discovery slots can service an idle project's backlog.
    let mut due = 0;
    for state in states {
        due+=state.connection()?.query_row(
            "SELECT count(*) FROM (SELECT 1 FROM watch_entries w INDEXED BY watch_due
              JOIN search_schedules s ON s.brief_id=w.brief_id JOIN search_runs r ON r.id=w.run_id
              WHERE w.next_check_at<=?1 AND s.watch_enabled AND r.status IN ('running','complete') LIMIT 12)",
            [db::now()], |r| r.get::<_,i64>(0))?;
        if due >= 12 {
            break;
        }
    }
    let mut workers = tokio::task::JoinSet::new();
    for i in 0..due.min(12) {
        let permit = if i < 2 {
            None
        } else if let Ok(slot) = REGULAR.try_acquire() {
            Some(slot)
        } else {
            break;
        };
        let projects = states.to_vec();
        workers.spawn(async move {
            let _slot = match permit {
                Some(slot) => slot,
                None => RESERVED.acquire().await.expect("permanent watch pool"),
            };
            next_check(&projects).await
        });
    }
    let mut outcome = Ok(());
    while let Some(worker) = workers.join_next().await {
        outcome = outcome.and(
            worker.unwrap_or_else(|_| Err(err("A scheduled research check stopped unexpectedly."))),
        );
    }
    outcome
}

#[cfg(test)]
mod tests;
