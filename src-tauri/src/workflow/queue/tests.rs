use super::*;
use crate::db::tests::{ranking_brief, seed_ranked_candidate};

fn seed() -> (Connection, SearchBrief, String, String) {
    let mut c = db::open(std::path::Path::new(":memory:")).unwrap();
    let brief = ranking_brief(4);
    let run = db::create_search_run(&c, &brief).unwrap().id;
    let id = seed_ranked_candidate(&mut c, &run, 4, 95);
    db::finalize_search_ranking(&c, &run, 70, 4, 10).unwrap();
    record_candidate(&c, &run, &id, &brief).unwrap();
    (c, brief, run, id)
}

#[test]
fn retries_survive_interruptions_and_respect_provider_limits() {
    let (c, b, run, id) = seed();
    for (attempt, seconds) in [300, 3600, 86400].into_iter().enumerate() {
        record_failure(&c, &run, &id, &b, OFFICE, "Network error", attempt as i64).unwrap();
        let next: String = c
            .query_row("SELECT next_check_at FROM watch_entries", [], |r| r.get(0))
            .unwrap();
        let delay =
            (crate::dates::parse(&next).unwrap() - time::OffsetDateTime::now_utc()).whole_seconds();
        assert!((seconds - 2..=seconds).contains(&delay));
        assert!(take_watch(&c).unwrap().is_none());
    }
    record_failure(&c, &run, &id, &b, OFFICE, "Network error", 3).unwrap();
    assert_eq!(read_inbox(&c).unwrap().schedules[0].exhausted, 1);
    assert!(take_watch(&c).unwrap().is_none());
    let next = retry_at(0, "Source rate-limited the request; retry after 7200.").unwrap();
    assert!(
        crate::dates::parse(&next).unwrap()
            > time::OffsetDateTime::now_utc() + Duration::minutes(119)
    );
    assert!(!transient("Source returned HTTP 403 Forbidden."));
    assert!(!transient("Source returned HTTP 410 Gone."));
    assert!(!transient(
        "The company's robots.txt does not permit reading this page."
    ));
    assert!(transient("Public research reached its time budget."));
    c.execute(
        "UPDATE watch_entries SET next_check_at='2000-01-01',attempts=0",
        [],
    )
    .unwrap();
    assert!(take_watch(&c).unwrap().is_some());
    assert!(take_watch(&c).unwrap().is_none());
    db::recover_interrupted_jobs(&c).unwrap();
    assert!(take_watch(&c).unwrap().is_some());
    assert!(take_watch(&c).unwrap().is_none());
}

#[test]
fn stale_office_or_approval_cannot_apply_research() {
    let (c, b, run, id) = seed();
    let stamp = check_version(&c, &run, &id).unwrap();
    c.execute("UPDATE accounts SET location='Other office'", [])
        .unwrap();
    assert_ne!(check_version(&c, &run, &id).unwrap(), stamp);
    let stamp = check_version(&c, &run, &id).unwrap();
    c.execute("INSERT INTO review_changes(id,brief_id,account_id,action,before_json,created_at) VALUES('a',?1,?2,'wrong_office','{}',?3)",params![b.id,id,db::now()]).unwrap();
    assert_ne!(check_version(&c, &run, &id).unwrap(), stamp);
    let stamp = check_version(&c, &run, &id).unwrap();
    c.execute("UPDATE review_changes SET undone_at=?1", [db::now()])
        .unwrap();
    assert_ne!(check_version(&c, &run, &id).unwrap(), stamp);
    schedule(&c, &b.id, 0, false).unwrap();
    assert!(!lookup_allowed(&c, &run, &id).unwrap());
    schedule(&c, &b.id, 0, true).unwrap();
    assert!(lookup_allowed(&c, &run, &id).unwrap());
    c.execute("UPDATE search_runs SET status='paused'", [])
        .unwrap();
    assert!(!lookup_allowed(&c, &run, &id).unwrap());
}

struct Offline {
    starts: std::sync::Mutex<Vec<std::time::Instant>>,
}

#[async_trait::async_trait]
impl crate::research::Fetcher for Offline {
    async fn fetch(&self, url: url::Url) -> AppResult<crate::safety::FetchResult> {
        if url.path() == "/robots.txt" {
            return Err(err("Source returned HTTP 404 Not Found."));
        }
        self.starts.lock().unwrap().push(std::time::Instant::now());
        tokio::time::sleep(std::time::Duration::from_millis(8)).await;
        Err(err("Source rate-limited the request; retry after 1800."))
    }
}

#[tokio::test]
async fn two_due_projects_start_during_ten_thousand_queued_checks() {
    use std::{
        sync::{Arc, Mutex},
        time::{Duration as Span, Instant},
    };
    let provider = Arc::new(Offline {
        starts: Mutex::new(vec![]),
    });
    let directory = tempfile::tempdir().unwrap();
    let mut projects = vec![];
    for index in 0..2 {
        let (c, _, run, _) = seed();
        if index == 0 {
            c.execute_batch("WITH RECURSIVE entries(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM entries WHERE i<10000)
                INSERT INTO accounts(id,name,created_at,updated_at) SELECT 'bulk-'||i,'Company '||i,'2020','2020' FROM entries").unwrap();
            assert_eq!(c.execute("INSERT INTO search_run_accounts(search_run_id,account_id,discovery_source,discovery_reason,created_at,updated_at)
                SELECT ?1,id,'fixture','Trade','2020','2020' FROM accounts WHERE id LIKE 'bulk-%'",[&run]).unwrap(),10000);
        }
        c.execute("UPDATE watch_entries SET next_check_at='2000-01-01'", [])
            .unwrap();
        c.execute("INSERT INTO jobs(id,account_id,kind,status,scheduled_at) SELECT 'local-draft',account_id,'generate','running',?1 FROM watch_entries",[db::now()]).unwrap();
        assert_eq!(read_inbox(&c).unwrap().schedules[0].due_checks, 1);
        projects.push(AppState {
            database: Arc::new(Mutex::new(c)),
            project_id: index.to_string(),
            client: crate::build_client().unwrap(),
            local_client: crate::build_local_client().unwrap(),
            app_data_dir: directory.path().into(),
            robots: Arc::default(),
            fetcher: provider.clone(),
        });
    }
    // Simulate occupied discovery workers and an unresponsive local model
    // without reaching a network or running a real model in the unit suite.
    let busy = REGULAR.acquire_many(10).await.unwrap();
    let borrowed = RESERVED.acquire_many(2).await.unwrap();
    let start = Instant::now();
    let discovery = async {
        tokio::time::sleep(Span::from_millis(30)).await;
        drop(borrowed);
    };
    let model = tokio::time::timeout(Span::from_millis(5), std::future::pending::<()>());
    let (due, _, model) = tokio::join!(check_due(&projects), discovery, model);
    drop(busy);
    due.unwrap();
    assert!(model.is_err());
    let elapsed = provider
        .starts
        .lock()
        .unwrap()
        .iter()
        .map(|t| t.duration_since(start))
        .collect::<Vec<_>>();
    eprintln!("Two due checks under load started at {elapsed:?}");
    assert_eq!(elapsed.len(), 2);
    assert!(elapsed.iter().all(|t| *t < Span::from_secs(60)));
    check_due(&projects).await.unwrap();
    assert_eq!(provider.starts.lock().unwrap().len(), 2);
    for project in &projects {
        let c = project.connection().unwrap();
        let schedule = read_inbox(&c).unwrap().schedules.remove(0);
        assert_eq!((schedule.retrying, schedule.due_checks), (1, 0));
        assert!(
            crate::dates::parse(&schedule.next_check_at.unwrap()).unwrap()
                > time::OffsetDateTime::now_utc() + Duration::minutes(29)
        );
        c.execute("UPDATE watch_entries SET next_check_at='2000-01-01'", [])
            .unwrap();
        let start = Instant::now();
        c.execute("UPDATE search_runs SET status='paused'", [])
            .unwrap();
        assert!(take_watch(&c).unwrap().is_none());
        eprintln!("Pause took {:?}", start.elapsed());
        assert!(start.elapsed() < Span::from_secs(2));
    }
}

#[test]
fn a_dated_reopening_is_only_a_reminder() {
    let (c, mut b, run, id) = seed();
    b.query = "Find TV production companies accepting unsolicited queries".into();
    b.segments.push(TargetSegment {
        id: signals::TV_SEGMENT.into(),
        label: "Producer".into(),
        discovery_category: None,
    });
    b.positive_signals = signals::tv_rules();
    db::save_search_brief(&c, &b).unwrap();
    let date = (time::OffsetDateTime::now_utc() + Duration::days(21)).date();
    let text = format!(
        "The query window is closed. Submissions reopen on {}.",
        date.format(time::macros::format_description!(
            "[month repr:long] [day padding:none], [year]"
        ))
        .unwrap()
    );
    db::upsert_evidence(
        &c,
        &id,
        "https://company4.example/submissions",
        "tv_policy",
        "Queries",
        &text,
        "high",
    )
    .unwrap();
    let when = reopening(&c, &run, &id).unwrap().unwrap();
    assert_eq!(crate::dates::parse(&when).unwrap().date(), date);
    reassess(&c, &run, &id).unwrap();
    let detail = detail(&c, &id, Some(&run)).unwrap();
    assert_eq!(detail.next_check_at, Some(when));
    assert_eq!(detail.next_source.as_deref(), Some(POLICY));
    assert!(detail.route_blocker.is_some());
    assert!(detail.usable_contacts.is_empty());
    assert!(take_watch(&c).unwrap().is_none());
}

#[test]
fn follow_up_chooses_the_missing_fact_without_creating_a_scoring_signal() {
    let (c, b, _, id) = seed();
    let mut a = db::get_account(&c, &id).unwrap();
    for (reason, expected, priority) in [
        ("No published contact", OFFICE, "search_office_priority"),
        (
            "No direct service evidence",
            SERVICE,
            "search_service_priority",
        ),
    ] {
        let source = next_source(&b, &a, &[reason.into()]);
        assert_eq!(source, expected);
        let focus = check_focus(&b, source);
        let last = focus.last().unwrap();
        assert_eq!(last.id, priority);
        assert!(last.keywords.is_empty() && last.points == 0 && !last.hard_gate);
    }
    a.domain = None;
    a.website_url = None;
    assert_eq!(
        next_source(&b, &a, &["No published contact".into()]),
        REGISTRY
    );
}
