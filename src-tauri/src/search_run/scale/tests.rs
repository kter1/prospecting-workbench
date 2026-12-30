use super::*;

async fn brief(prompt: &str) -> SearchBrief {
    let mut b = local_model::interpret_search_brief(prompt, None, "United States", 10, None)
        .await
        .unwrap();
    b.approved = true;
    b
}
#[tokio::test]
async fn original_audience_is_independent_of_related_markets() {
    let b = brief("I sell an AI receptionist to small businesses like plumbing and HVAC companies")
        .await;
    let mut ids = b.segments.iter().map(|s| s.id.as_str()).collect::<Vec<_>>();
    ids.sort();
    assert_eq!(ids, ["hvac", "plumber"]);
    assert!(!b.related_segments.is_empty());
    assert!(b
        .related_segments
        .iter()
        .all(|s| !ids.contains(&s.id.as_str())));
    let tasks = sources::plan(&b);
    assert_eq!(tasks.iter().filter(|t| t.source == "overture").count(), 1);
    assert!(!tasks.iter().any(|t| t.source == "usaspending"));
    let b =
        brief("I sell an AI receptionist to plumbers only, excluding HVAC and electricians").await;
    assert!(b.related_segments.is_empty());
    assert_eq!(b.segments.len(), 1);
    assert_eq!(b.segments[0].id, "plumber");
    assert!(b.exclusions.iter().any(|s| s == "HVAC"));
    let b = brief("I sell an AI receptionist to opera companies only").await;
    assert!(b.segments.iter().all(|s| s.discovery_category.is_none()));
    assert!(b.related_segments.is_empty());
}
#[tokio::test]
async fn mixed_and_non_storefront_searches_have_distinct_sources() {
    let b =
        brief("I sell payroll software to restaurants, book publishers and literary agencies only")
            .await;
    assert!(b.related_segments.is_empty());
    assert_eq!(
        b.segments.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        ["restaurant", "book_publisher", "literary_agency"]
    );
    let tasks = sources::plan(&b);
    assert_eq!(tasks.iter().filter(|t| t.source == "wikidata").count(), 2);
    assert!(tasks.iter().any(|t| t.source == "overture"));
    let research = brief("We sell equipment to research institutes").await;
    assert!(sources::plan(&research).iter().any(|t| t.source == "ror"));
    let broad = brief(
        "I sell scheduling to plumbers, electricians, roofers, dentists, restaurants and bakeries",
    )
    .await;
    assert!(broad.segments.len() >= 6);
}
#[tokio::test]
async fn interruption_reclaims_only_unfinished_checks_and_keeps_coverage() {
    let b = brief("I sell an AI receptionist to plumbers").await;
    let dir = tempfile::tempdir().unwrap();
    let mut c = db::open(&dir.path().join("queue.sqlite3")).unwrap();
    let run = db::create_search_run(&c, &b).unwrap();
    let id = &run.id;
    let mut tasks = initialize(&c, id, &b, None).unwrap();
    tasks[0].cursor = Some("test-checkpoint".into());
    let candidate = DiscoveryResult {
        source: "Overture Places".into(),
        source_url: "https://example.org/1".into(),
        company_name: "A Plumbing".into(),
        domain: None,
        website_url: None,
        provenance: None,
        business_phone: None,
        identity_confidence: None,
        reason: "Plumber".into(),
        location: Some("Durango, Colorado, United States".into()),
        external_id: Some("one".into()),
        source_external_id: Some("one".into()),
    };
    let ids = db::import_discovery_batch(&mut c, id, &[(candidate, false)], |tx| {
        save(
            tx,
            id,
            &Ledger {
                tasks: tasks.clone(),
                ..Default::default()
            },
        )
    })
    .unwrap();
    assert_eq!(claim(&c, id, false).unwrap(), Some(ids[0].clone()));
    c.execute("UPDATE search_runs SET status='paused' WHERE id=?1", [id])
        .unwrap();
    assert!(db::running_search_run_ids(&c).unwrap().is_empty());
    assert!(db::search_run_is_cancelled(&c, id).unwrap());
    drop(c);
    let c = db::open(&dir.path().join("queue.sqlite3")).unwrap();
    assert!(db::running_search_run_ids(&c).unwrap().is_empty());
    c.execute("UPDATE search_runs SET status='running' WHERE id=?1", [id])
        .unwrap();
    let next = initialize(&c, id, &b, None).unwrap();
    assert_eq!(next[0].cursor, tasks[0].cursor);
    assert_eq!(claim(&c, id, false).unwrap(), Some(ids[0].clone()));
    assert!(claim(&c, id, false).unwrap().is_none());
}

#[tokio::test]
async fn specialized_sources_are_routed_only_for_supported_requests() {
    for (prompt, expected) in [
        ("I sell payroll to federal contractors", "usaspending"),
        (
            "I sell accounting software to publicly traded companies",
            "sec",
        ),
        ("I sell email services to nonprofits", "irs"),
    ] {
        let b = brief(prompt).await;
        assert!(
            sources::plan(&b).iter().any(|t| t.source == expected),
            "{prompt}"
        );
    }
    let b = brief("I sell an AI receptionist to HVAC contractors").await;
    assert!(sources::plan(&b)
        .iter()
        .all(|t| t.source != "usaspending" && t.source != "sec"));
    assert!(b.segments.iter().all(|s| s.id != "builder"));
}
#[tokio::test]
async fn same_policy_is_reviewable_at_eleven_and_nine_until_withdrawn() {
    use crate::{research, safety, workflow};
    use std::sync::{Arc, Mutex};
    struct Sites;
    #[async_trait::async_trait]
    impl research::Fetcher for Sites {
        async fn fetch(&self, url: url::Url) -> AppResult<safety::FetchResult> {
            if url.path() != "/" {
                return Err(AppError::Message(
                    "Source returned HTTP 404 Not Found.".into(),
                ));
            }
            let form = url.host_str() == Some("producer0.example");
            Ok(safety::FetchResult {
                title: "Home".into(),
                text: if form {
                    "We are a production company. We welcome queries about original television shows. Please use the query form.".into()
                } else {
                    format!(
                        "We are a production company. We accept open TV queries at queries@{}.",
                        url.host_str().unwrap()
                    )
                },
                final_url: url,
                links: vec![],
                etag: None,
                modified_at: None,
                cached_at: None,
                tv_form: form.then(|| "Submit a TV query".into()),
                contact_blocks: None,
                technologies: vec![],
            })
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let b = brief("Find TV production companies open to unsolicited queries for television shows")
        .await;
    let state = AppState {
        database: Arc::new(Mutex::new(
            db::open(&dir.path().join("policies.sqlite3")).unwrap(),
        )),
        project_id: "default".into(),
        client: crate::build_client().unwrap(),
        local_client: crate::build_local_client().unwrap(),
        app_data_dir: dir.path().to_path_buf(),
        robots: Arc::default(),
        fetcher: Arc::new(Sites),
    };
    let id = db::create_search_run(&state.connection().unwrap(), &b)
        .unwrap()
        .id;
    let rows = (0..11)
        .map(|n| {
            let mut record = producer_sites::candidates(&b)[0].clone();
            record.company_name = format!("Producer {n}");
            record.domain = Some(format!("producer{n}.example"));
            record.source_url = format!("https://producer{n}.example/");
            record.website_url = Some(record.source_url.clone());
            (record, false)
        })
        .collect::<Vec<_>>();
    db::import_discovery_batch(&mut state.connection().unwrap(), &id, &rows, |_| Ok(())).unwrap();
    let sink: ProgressSink = Arc::new(|_| {});
    execute_search_run(&state, &sink, &id).await.unwrap();
    let c = state.connection().unwrap();
    let page = db::get_search_page(
        &c,
        &id,
        &SearchPageRequest {
            audience: "original".into(),
            view: "qualified".into(),
            order: "rank".into(),
            focus: "all".into(),
            limit: 50,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(page.accounts.len(), 11);
    let form_id = &page
        .accounts
        .iter()
        .find(|row| row.account.name == "Producer 0")
        .unwrap()
        .account
        .id;
    let form_pkg = db::get_package_for_run(&c, form_id, Some(&id)).unwrap();
    assert!(form_pkg.contacts.is_empty());
    workflow::check_route(&c, &form_pkg, Some(&id)).unwrap();
    let token =
        workflow::fingerprint(&form_pkg, db::load_sales_play(&c).unwrap().as_ref()).unwrap();
    let exported = crate::reviews::export_row(&c, &id, form_id, &token).unwrap();
    assert_eq!(exported["routes"][0]["kind"], "query_form");
    let key = &page.accounts[10].account.id;
    assert_ne!(page.accounts[10].result_tier, "strong");
    let check = || {
        workflow::check_route(
            &c,
            &db::get_package_for_run(&c, key, Some(&id)).unwrap(),
            Some(&id),
        )
    };
    check().unwrap();
    for row in &page.accounts[..2] {
        db::set_suppression(&c, &row.account.id, true).unwrap();
    }
    db::finalize_search_ranking(&c, &id, 70, 4, 10).unwrap();
    assert_eq!(db::get_search_row(&c, &id, key).unwrap().rank, Some(9));
    check().unwrap();
    c.execute(
        "UPDATE evidence SET retrieved_at='2020-01-01T00:00:00Z' WHERE account_id=?1",
        [key],
    )
    .unwrap();
    assert!(check().is_err());
    c.execute(
        "UPDATE evidence SET retired_at=?1 WHERE account_id=?2 AND source_kind='tv_form'",
        params![db::now(), form_id],
    )
    .unwrap();
    assert!(crate::reviews::export_row(&c, &id, form_id, &token).is_err());
}

#[tokio::test]
#[ignore = "Public read-only first-page comparisons. Uses no local model or imported organizations."]
async fn live_non_storefront_samples() {
    let dir = tempfile::tempdir().unwrap();
    let state = comparison_state(&dir);
    for query in [
        "I sell circulation software to book publishers and literary agencies only",
        "We sell equipment to research institutes",
        "Find TV production companies open to unsolicited queries for television shows",
    ] {
        let b = brief(query).await;
        let id = db::create_search_run(&state.connection().unwrap(), &b)
            .unwrap()
            .id;
        for task in sources::plan(&b)
            .iter()
            .filter(|t| matches!(t.source.as_str(), "wikidata" | "ror"))
        {
            match sources::fetch(&state, &id, &b, task).await {
                Ok(page) => {
                    let n = page.rows.len();
                    let sites = page
                        .rows
                        .iter()
                        .filter(|(_, r)| r.website_url.is_some())
                        .count();
                    println!(
                        "{} {} rows, {} sites, more={}, warnings={:?}",
                        task.summary.source,
                        n,
                        sites,
                        page.next_cursor.is_some(),
                        page.warnings
                    );
                    assert!(page.rows.iter().all(|(_, r)| r.source_external_id.is_some()
                        && r.location
                            .as_deref()
                            .is_some_and(|x| x.contains("United States"))));
                }
                Err(error) => println!(
                    "{} unavailable: {}",
                    task.summary.source,
                    error.to_string().chars().take(96).collect::<String>()
                ),
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        db::finish_search_run(&state.connection().unwrap(), &id, "complete", None).unwrap();
    }
}

fn comparison_state(dir: &tempfile::TempDir) -> AppState {
    use std::sync::{Arc, Mutex};
    let client = crate::build_client().unwrap();
    AppState {
        database: Arc::new(Mutex::new(
            db::open(&dir.path().join("comparisons.sqlite3")).unwrap(),
        )),
        project_id: "default".into(),
        client: client.clone(),
        local_client: crate::build_local_client().unwrap(),
        app_data_dir: dir.path().to_path_buf(),
        robots: Arc::default(),
        fetcher: Arc::new(crate::research::PublicFetcher { client }),
    }
}

#[tokio::test]
#[ignore = "Checks live TV policy pages in isolation. Never sends a query or submits a form."]
async fn live_tv_policy_sample() {
    let dir = tempfile::tempdir().unwrap();
    let state = comparison_state(&dir);
    let mut b =
        brief("Find television production companies that accept open queries for TV shows").await;
    b.discovery_lanes
        .retain(|lane| lane.source == producer_sites::SOURCE);
    assert_eq!(b.discovery_lanes.len(), 1);
    let expected = producer_sites::candidates(&b).len();
    assert!(expected > 0);
    let id = db::create_search_run(&state.connection().unwrap(), &b)
        .unwrap()
        .id;
    let sink: ProgressSink = std::sync::Arc::new(|_| {});
    execute_search_run(&state, &sink, &id).await.unwrap();
    let db = state.connection().unwrap();
    let run = db::get_search_run(&db, &id).unwrap();
    assert_eq!(run.accounts.len(), expected);
    let mut policies = 0;
    let mut routes = 0;
    let mut failed = 0;
    for item in &run.accounts {
        let p = db::get_package_for_run(&db, &item.account.id, Some(&id)).unwrap();
        let policy = p.evidence.iter().any(|e| e.source_kind == "tv_policy");
        policies += usize::from(policy);
        failed += usize::from(item.state == "failed");
        if crate::workflow::check_route(&db, &p, Some(&id)).is_ok() {
            assert!(policy);
            routes += 1;
            eprintln!(
                "TV query route requires human verification for {}",
                item.account.name
            );
        }
    }
    eprintln!("Producer sample {expected}, policy evidence {policies}, failed checks {failed}, routes for review {routes}");
}

#[tokio::test]
async fn unmapped_industries_use_local_categories_and_keep_reference_discovery() {
    let b = brief("I sell invoicing to independent telescope repair shops serving commuters").await;
    assert_eq!(b.segments[0].label, "telescope repair shops");
    assert_eq!(
        overture::unlisted_category(&b.segments[0]).as_deref(),
        Some("market:telescope")
    );
    let tasks = sources::plan(&b);
    assert!(tasks.iter().any(|t| t.source == "overture"));
    assert!(tasks.iter().any(|t| t.source == "wikidata"));
    assert!(!tasks.iter().any(|t| t.source == "overpass"));
    let b = brief("I sell software to plumbing companies serving restaurants").await;
    assert!(b.segments.iter().any(|s| s.id == "plumber"));
}

#[tokio::test]
async fn sales_to_television_companies_do_not_require_permission_to_pitch_a_script() {
    let b = brief("I sell payroll software to TV production companies").await;
    assert_eq!(b.segments[0].id, crate::signals::TV_SEGMENT);
    assert!(!crate::signals::is_tv_search(&b));
    let tasks = sources::plan(&b);
    assert!(tasks.iter().any(|t| t.source == "overture"));
    assert!(tasks.iter().any(|t| t.source == "wikidata"));
    assert!(!tasks
        .iter()
        .any(|t| t.source == crate::signals::producer_sites::SOURCE));
}

#[test]
fn rotating_priority_advances_older_saved_provisional_siteless_and_related_records() {
    let mut c = db::open(std::path::Path::new(":memory:")).unwrap();
    let b = db::tests::ranking_brief(4);
    let run = db::create_search_run(&c, &b).unwrap().id;
    let mut ids = vec![];
    for i in 0..30 {
        ids.push(db::tests::seed_ranked_candidate(&mut c, &run, i, 95));
    }
    c.execute("UPDATE search_run_accounts SET state='discovered'", [])
        .unwrap();
    c.execute(
        "UPDATE search_run_accounts SET created_at='2000' WHERE account_id=?1",
        [&ids[0]],
    )
    .unwrap();
    c.execute(
        "UPDATE accounts SET saved_at='2020' WHERE id=?1",
        [&ids[25]],
    )
    .unwrap();
    c.execute(
        "UPDATE accounts SET domain=NULL,website_url=NULL WHERE id=?1",
        [&ids[26]],
    )
    .unwrap();
    c.execute(
        "UPDATE search_run_accounts SET related=1 WHERE account_id=?1",
        [&ids[27]],
    )
    .unwrap();
    c.execute("INSERT OR IGNORE INTO operator_decisions(search_run_id,account_id,operator_id,group_key,state,reason,updated_at)
        SELECT ?1,id,id,id,'pending','Fixture','2020' FROM accounts",[&run]).unwrap();
    c.execute(
        "UPDATE operator_decisions SET state='provisional' WHERE account_id=?1",
        [&ids[28]],
    )
    .unwrap();
    let checks = (0..12)
        .map(|n| claim_rotating(&c, &run, n).unwrap().unwrap())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(checks.len(), 12);
    for i in [0, 25, 26, 27, 28] {
        assert!(checks.contains(&ids[i]), "No progress in category {i}");
    }
    c.execute("UPDATE search_runs SET status='paused'", [])
        .unwrap();
    for n in 0..12 {
        assert!(claim_rotating(&c, &run, n).unwrap().is_none());
    }
}

#[test]
fn source_backoff_keeps_cursor_and_recovers_only_when_enabled() {
    let c = db::open(std::path::Path::new(":memory:")).unwrap();
    let b = db::tests::ranking_brief(4);
    let run = db::create_search_run(&c, &b).unwrap().id;
    let mut provider = Task::new("overture", "Overture Places", "plumber", "US");
    provider.cursor = Some("cursor-2".into());
    provider.wait_for_retry("Source returned HTTP 503 Service Unavailable.");
    assert!(provider.retry_at.is_some());
    let mut blocked = Task::new("wikidata", "Wikidata", "plumber", "US");
    blocked.wait_for_retry("Source returned HTTP 403 Forbidden.");
    assert!(blocked.retry_at.is_none());
    let mut l = Ledger {
        tasks: vec![provider, blocked],
        retryable: true,
        ..Default::default()
    };
    save(&c, &run, &l).unwrap();
    c.execute("INSERT INTO search_schedules(brief_id) VALUES(?1)", [&b.id])
        .unwrap();
    db::finish_search_run(&c, &run, "complete", None).unwrap();
    assert!(claim_retry(&c).unwrap().is_none());
    c.execute("UPDATE search_runs SET status='running'", [])
        .unwrap();
    l.tasks[0].retry_at = Some("2000-01-01".into());
    save(&c, &run, &l).unwrap();
    db::finish_search_run(&c, &run, "complete", None).unwrap();
    c.execute("UPDATE search_schedules SET watch_enabled=0", [])
        .unwrap();
    assert!(claim_retry(&c).unwrap().is_none());
    c.execute("UPDATE search_schedules SET watch_enabled=1", [])
        .unwrap();
    assert_eq!(claim_retry(&c).unwrap(), Some(run.clone()));
    assert!(claim_retry(&c).unwrap().is_none());
    let tasks = initialize(&c, &run, &b, None).unwrap();
    assert_eq!(tasks[0].cursor.as_deref(), Some("cursor-2"));
    assert_eq!(tasks[1].summary.status, "waiting");
    assert!(tasks[1].retry_at.is_none());
}
