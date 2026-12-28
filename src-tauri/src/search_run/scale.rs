//! SQLite is the durable queue. Each connector commits its rows and its own cursor together.
use super::*;
use crate::overture;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
};
mod federal;
mod irs;
mod sources;
#[cfg(test)]
mod tests;

#[derive(Default, Serialize, Deserialize)]
struct Ledger {
    tasks: Vec<Task>,
    retryable: bool,
    areas: BTreeMap<String, i64>,
    categories: BTreeMap<String, i64>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct Task {
    source: String,
    target: String,
    cursor: Option<String>,
    summary: Coverage,
    version: String,
    #[serde(default)]
    last_attempt_at: Option<String>,
    #[serde(default)]
    retry_at: Option<String>,
    #[serde(default)]
    retries: i64,
}
impl Task {
    fn wait_for_retry(&mut self, message: &str) {
        use crate::workflow::queue::{retry_at, transient};
        self.summary.status = "waiting".into();
        self.retry_at = transient(message)
            .then(|| retry_at(self.retries, message))
            .flatten();
        self.summary.detail = match self.retry_at.as_ref() {
            Some(date) => format!("{message} · Next check {date}"),
            None if self.retries >= 3 => {
                format!("{message} · Retry limit reached. Resume manually.")
            }
            None => message.to_string(),
        };
    }

    fn new(source: &str, name: &str, target: &str, area: &str) -> Self {
        Self {
            source: source.into(),
            target: target.into(),
            version: if source == "overture" {
                overture::RELEASE.into()
            } else {
                "1".into()
            },
            summary: Coverage {
                source: name.into(),
                area: area.into(),
                status: "pending".into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}
fn load(c: &Connection, id: &str) -> AppResult<Option<Ledger>> {
    let raw: Option<String> = c.query_row(
        "SELECT json_extract(source_versions_json,'$.scale') FROM search_runs WHERE id=?1",
        [id],
        |r| r.get(0),
    )?;
    Ok(raw.map(|v| serde_json::from_str(&v)).transpose()?)
}
fn save(c: &Connection, id: &str, l: &Ledger) -> AppResult<()> {
    c.execute("UPDATE search_runs SET source_versions_json=json_set(source_versions_json,'$.scale',json(?2)) WHERE id=?1 AND status='running'",params![id,serde_json::to_string(l)?])?;
    Ok(())
}
pub(super) fn enabled(c: &Connection, id: &str, brief: &SearchBrief) -> AppResult<bool> {
    Ok(brief.prompt_version == SEARCH_PROMPT_VERSION || load(c, id)?.is_some())
}
pub(crate) fn overview(c: &Connection, id: &str) -> AppResult<SearchRun> {
    let mut run = db::get_search_overview(c, id)?;
    decorate(c, &mut run)?;
    Ok(run)
}
pub(crate) fn decorate(c: &Connection, run: &mut SearchRun) -> AppResult<()> {
    if let Some(l) = load(c, &run.id)? {
        let done = l.tasks.iter().all(|t| t.summary.status == "complete");
        run.coverage = l
            .tasks
            .into_iter()
            .map(|mut t| {
                if t.summary.status == "running" && run.status != "running" {
                    t.summary.status = "waiting".into();
                }
                t.summary
            })
            .collect();
        for (target, records) in l.categories {
            run.coverage.push(Coverage {
                source: "Market".into(),
                area: target,
                status: if done { "complete" } else { "partial" }.into(),
                records,
                detail: "Source records before identity matching".into(),
                bytes: 0,
            });
        }
        for (area, records) in l.areas {
            run.coverage.push(Coverage {
                source: "US coverage".into(),
                area,
                status: if records > 0 { "partial" } else { "pending" }.into(),
                records,
                detail: if records > 0 {
                    "Records observed. Directory coverage varies."
                } else {
                    "No matching record seen yet."
                }
                .into(),
                bytes: 0,
            });
        }
    }
    Ok(())
}
// Reclaim a due cursor only for the latest approved pass of an enabled
// search. An automatic retry never starts a new discovery run or restarts
// an unrelated blocked/exhausted source.
pub(crate) fn claim_retry(c: &Connection) -> AppResult<Option<String>> {
    let tx = c.unchecked_transaction()?;
    let due:Option<String>=tx.query_row("SELECT r.id FROM search_runs r
        JOIN search_schedules s ON s.brief_id=r.brief_id JOIN search_briefs b ON b.id=s.brief_id,
        json_each(r.source_versions_json,'$.scale.tasks') task
        WHERE r.status='complete' AND s.watch_enabled AND b.approved AND r.query=b.query
        AND NOT EXISTS(SELECT 1 FROM search_runs WHERE status='running')
        AND NOT EXISTS(SELECT 1 FROM search_runs other WHERE other.brief_id=r.brief_id AND other.started_at>r.started_at)
        AND json_extract(task.value,'$.summary.status')='waiting'
        AND json_extract(task.value,'$.retry_at')<=?1
        ORDER BY json_extract(task.value,'$.retry_at') LIMIT 1",
        [db::now()],|r|r.get(0)).optional()?;
    if let Some(id) = &due {
        tx.execute("UPDATE search_runs SET status='running',completed_at=NULL,progress_stage='Retrying sources' WHERE id=?1",[id])?;
    }
    tx.commit()?;
    Ok(due)
}

fn initialize(
    c: &Connection,
    id: &str,
    brief: &SearchBrief,
    reuse: Option<&str>,
) -> AppResult<Vec<Task>> {
    let tx = c.unchecked_transaction()?;
    let mut l = if let Some(mut ledger) = load(&tx, id)? {
        let manual = tx.query_row(
            "SELECT progress_stage='Resuming' FROM search_runs WHERE id=?1",
            [id],
            |r| r.get::<_, bool>(0),
        )?;
        for task in &mut ledger.tasks {
            if task.summary.status == "waiting" && manual && task.retry_at.is_none() {
                task.retries = 0;
                task.summary.status = "pending".into();
            }
        }
        ledger.retryable = ledger
            .tasks
            .iter()
            .any(|task| task.summary.status == "waiting");
        ledger
    } else {
        let seeded: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM search_run_accounts WHERE search_run_id=?1)",
            [id],
            |r| r.get(0),
        )?;
        if let Some(from) = reuse.filter(|_| !seeded) {
            if db::copy_search_candidates(&tx, from, id)?.is_empty() {
                return Err(AppError::Message("No earlier candidates to check.".into()));
            }
        }
        let mut l = Ledger::default();
        if !seeded && reuse.is_none() {
            l.tasks = sources::plan(brief);
            if regions::place(&brief.geography).is_none() {
                for area in regions::state_names() {
                    l.areas.insert(area.into(), 0);
                }
            }
            for s in brief.segments.iter().chain(&brief.related_segments) {
                l.categories.insert(s.id.clone(), 0);
            }
        }
        l
    };
    for t in &mut l.tasks {
        if t.summary.status == "pending" {
            t.summary.status = "running".into();
        }
    }
    tx.execute("UPDATE search_run_accounts SET state='discovered' WHERE search_run_id=?1 AND state IN ('screening','researching')",[id])?;
    tx.execute(
        "INSERT OR IGNORE INTO search_schedules(brief_id) VALUES(?1)",
        [&brief.id],
    )?;
    save(&tx, id, &l)?;
    tx.commit()?;
    Ok(l.tasks)
}

fn update(c: &Connection, id: &str, b: &SearchBrief) -> AppResult<(i64, i64)> {
    let (total,checked):(i64,i64)=c.query_row("SELECT count(*),count(*) FILTER(WHERE state NOT IN ('researching','screening','discovered')) FROM search_run_accounts WHERE search_run_id=?1 AND related=0",[id],|r|Ok((r.get(0)?,r.get(1)?)))?;
    db::set_search_run_counts(c, id, total, checked)?;
    db::set_search_run_progress(c, id, checked, total)?;
    db::finalize_search_ranking(
        c,
        id,
        b.qualification_threshold,
        b.quality_band,
        b.result_limit,
    )?;
    Ok((total, checked))
}

async fn produce(
    state: &AppState,
    id: &str,
    b: &SearchBrief,
    tasks: &[Task],
    lane: &str,
) -> AppResult<()> {
    let mut queue = tasks
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            (t.summary.status == "running" || t.retry_at.is_some())
                && match t.source.as_str() {
                    "overture" | "wa_li" => t.source == lane,
                    _ => lane == "other",
                }
        })
        .map(|(i, t)| (i, t.clone()))
        .collect::<std::collections::VecDeque<_>>();
    while !queue.is_empty() {
        if db::search_run_is_cancelled(&*state.connection()?, id)? {
            break;
        }
        // Keep the lane available to other sources while a provider cools
        // down. Leave future work to the app-open tick once research drains.
        let now = db::now();
        let Some(index) = queue
            .iter()
            .position(|(_, task)| task.retry_at.as_ref().map_or(true, |date| date <= &now))
        else {
            let pending = state.connection()?.query_row(
                "SELECT EXISTS(SELECT 1 FROM search_run_accounts
                WHERE search_run_id=?1 AND state='discovered')",
                [id],
                |r| r.get::<_, bool>(0),
            )?;
            if !pending {
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        };
        let (i, mut task) = queue.remove(index).expect("position is in this queue");
        if task.retry_at.take().is_some() {
            let enabled = state.connection()?.query_row(
                "SELECT watch_enabled FROM search_schedules WHERE brief_id=?1",
                [&b.id],
                |r| r.get::<_, bool>(0),
            )?;
            if !enabled {
                continue;
            }
            task.retries += 1;
            task.summary.status = "running".into();
        }
        task.last_attempt_at = Some(now);
        let fetched = sources::fetch(state, id, b, &task).await;
        let page = match fetched {
            Ok(page) => page,
            Err(e) => {
                record_rate_limit_backoff(state, &task.source, &e)?;
                let message = e.to_string().chars().take(350).collect::<String>();
                let c = state.connection()?;
                let mut l = load(&c, id)?
                    .ok_or_else(|| AppError::Message("Missing search checkpoint".into()))?;
                task.wait_for_retry(&message);
                if task.retry_at.is_some() {
                    queue.push_back((i, task.clone()));
                }
                l.tasks[i] = task.clone();
                l.retryable = true;
                save(&c, id, &l)?;
                db::add_search_warning(
                    &c,
                    id,
                    SourceWarning {
                        source: task.summary.source,
                        message,
                        used_cached_results: false,
                        cache_age_hours: None,
                    },
                )?;
                continue;
            }
        };
        let pending = {
            let mut c = state.connection()?;
            if db::search_run_is_cancelled(&c, id)? {
                break;
            }
            let mut l = load(&c, id)?
                .ok_or_else(|| AppError::Message("Missing search checkpoint".into()))?;
            let mut rows = page
                .rows
                .into_iter()
                .filter_map(|(key, r)| {
                    let original = b.segments.iter().any(|s| s.id == key);
                    if !original && !b.related_segments.iter().any(|s| s.id == key) {
                        return None;
                    }
                    if !sources::in_scope(b, &r) {
                        return None;
                    }
                    if let Some(place) = r.location.as_deref().and_then(regions::place) {
                        *l.areas.entry(place.state.to_string()).or_default() += 1;
                    }
                    *l.categories.entry(key).or_default() += 1;
                    Some((r, !original))
                })
                .collect::<Vec<_>>();
            rows.sort_by_key(|(r, _)| (r.website_url.is_none(), r.business_phone.is_none()));
            task.retries = 0;
            task.summary.bytes += page.bytes;
            task.summary.area = page.area;
            task.summary.records += rows.len() as i64;
            task.summary.detail = page.warnings.join(" · ");
            if task.cursor.is_some() && task.cursor == page.next_cursor {
                task.summary.status = "waiting".into();
                task.summary.detail = "Source returned the same page twice.".into();
                l.retryable = true;
            } else {
                task.cursor = page.next_cursor;
                if task.cursor.is_none() {
                    task.summary.status = if task.summary.detail.is_empty() {
                        "complete"
                    } else {
                        "partial"
                    }
                    .into();
                }
            }
            l.tasks[i] = task.clone();
            l.retryable = l.tasks.iter().any(|t| t.summary.status == "waiting");
            db::import_discovery_batch(&mut c, id, &rows, |tx| save(tx, id, &l))?;
            c.query_row("SELECT count(*) FROM search_run_accounts WHERE search_run_id=?1 AND state='discovered'",[id],|r|r.get::<_,i64>(0))?
        };
        if task.summary.status == "running" {
            queue.push_back((i, task));
        }
        let delay = if lane == "other" {
            700
        } else if pending > 5000 {
            (pending as u64).min(60000)
        } else if pending > 1000 {
            250
        } else {
            15
        };
        tokio::time::sleep(Duration::from_millis(delay)).await;
    }
    Ok(())
}

fn claim_priority(c: &Connection, id: &str, condition: &'static str) -> AppResult<Option<String>> {
    let sql=format!("SELECT ra.account_id FROM search_run_accounts ra
        JOIN accounts a ON a.id=ra.account_id JOIN operator_decisions d ON d.search_run_id=ra.search_run_id AND d.account_id=ra.account_id
        WHERE ra.search_run_id=?1 AND ra.state='discovered' AND ra.related=0 AND {condition}
        ORDER BY ra.created_at,ra.account_id LIMIT 1");
    let picked: Option<String> = c
        .prepare_cached(&sql)?
        .query_row([id], |r| r.get(0))
        .optional()?;
    if let Some(key) = &picked {
        c.execute("UPDATE search_run_accounts SET state='screening' WHERE search_run_id=?1 AND account_id=?2",params![id,key])?;
    }
    Ok(picked)
}

fn claim_rotating(c: &Connection, id: &str, index: usize) -> AppResult<Option<String>> {
    if db::search_run_is_cancelled(c, id)? {
        return Ok(None);
    }
    // Every round includes oldest-first slots independent of evidence or
    // source. Empty priority lanes immediately fall back to those queues.
    let priority = match index % 12 {
        2 | 8 => claim_priority(c, id, "a.website_url IS NULL AND a.domain IS NULL")?,
        4 => claim_priority(c, id, "d.state='provisional'")?,
        6 => claim_priority(c, id, "a.trashed_at IS NULL AND a.saved_at IS NOT NULL")?,
        0 | 1 | 3 | 7 => claim_priority(c, id, "a.website_url IS NOT NULL AND d.state='pending'")?,
        _ => None,
    };
    match priority {
        Some(key) => Ok(Some(key)),
        None => claim(c, id, index % 6 == 5),
    }
}

fn claim(c: &Connection, id: &str, related: bool) -> AppResult<Option<String>> {
    let select = |audience: bool| -> rusqlite::Result<Option<String>> {
        c.prepare_cached("SELECT account_id FROM search_run_accounts WHERE search_run_id=?1 AND state='discovered' AND related=?2 ORDER BY created_at,account_id LIMIT 1")?.query_row(params![id,audience],|r|r.get(0)).optional()
    };
    let picked = match select(related)? {
        Some(a) => Some(a),
        None => select(!related)?,
    };
    if let Some(key) = &picked {
        c.execute("UPDATE search_run_accounts SET state='screening' WHERE search_run_id=?1 AND account_id=?2",params![id,key])?;
    }
    Ok(picked)
}

async fn research(
    state: &AppState,
    id: &str,
    b: &SearchBrief,
    done: &AtomicBool,
    worker: usize,
) -> AppResult<()> {
    let mut index = worker;
    loop {
        let finished = done.load(Ordering::Acquire);
        let picked = {
            let c = state.connection()?;
            if db::search_run_is_cancelled(&c, id)? {
                return Ok(());
            }
            claim_rotating(&c, id, index)?
        };
        let Some(key) = picked else {
            if finished {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(180)).await;
            continue;
        };
        index += 1;
        if let Err(e) = process_search_candidate(state, id, &key, b).await {
            let c = state.connection()?;
            if db::search_run_is_cancelled(&c, id)? {
                return Ok(());
            }
            let reasons =
                serde_json::to_string(&[e.to_string().chars().take(220).collect::<String>()])?;
            c.execute("UPDATE search_run_accounts SET state='failed',rejection_reasons_json=?3 WHERE search_run_id=?1 AND account_id=?2",params![id,key,reasons])?;
        }
        crate::workflow::record_candidate(&*state.connection()?, id, &key, b)?;
        tokio::task::yield_now().await;
    }
}
pub(super) async fn execute(
    state: &AppState,
    sink: &ProgressSink,
    id: &str,
    b: &SearchBrief,
    reuse: Option<&str>,
) -> AppResult<()> {
    let tasks = initialize(&*state.connection()?, id, b, reuse)?;
    let done = AtomicBool::new(false);
    let discover = async {
        tokio::try_join!(
            produce(state, id, b, &tasks, "overture"),
            produce(state, id, b, &tasks, "wa_li"),
            produce(state, id, b, &tasks, "other")
        )?;
        done.store(true, Ordering::Release);
        Ok::<(), AppError>(())
    };
    let worker = |n| research(state, id, b, &done, n);
    let work = async {
        tokio::try_join!(
            discover,
            worker(0),
            worker(1),
            worker(2),
            worker(3),
            worker(4),
            worker(5),
            worker(6),
            worker(7),
            worker(8),
            worker(9),
            worker(10),
            worker(11)
        )?;
        Ok::<(), AppError>(())
    };
    tokio::pin!(work);
    let mut clock = tokio::time::interval(Duration::from_secs(1));
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
           result=&mut work=>{result?;break;}
           _=clock.tick()=>{
               let (total,checked)=update(&*state.connection()?,id,b)?;
               let (stage,percent)=if done.load(Ordering::Acquire){("Checking evidence",50+49*checked/total.max(1))}else{("Discovering and checking",5)};
               publish_search_progress(state,sink,id,percent,&format!("{stage} · {checked} of {total} original prospects checked"))?;
           }
        }
    }
    {
        let c = state.connection()?;
        if db::search_run_is_cancelled(&c, id)? {
            return Ok(());
        }
        update(&c, id, b)?;
        let partial =
            load(&c, id)?.is_some_and(|l| l.tasks.iter().any(|t| t.summary.status != "complete"));
        db::finish_search_run(&c, id, "complete", None)?;
        if partial {
            c.execute("UPDATE search_runs SET progress_stage='Checks finished · partial source coverage' WHERE id=?1",[id])?;
        }
    }
    publish_search_finished(state, sink, id)
}
