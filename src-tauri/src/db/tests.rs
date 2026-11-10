use super::*;

#[test]
fn normalizes_domains_without_paths_or_www() {
    assert_eq!(
        normalize_domain("HTTPS://WWW.Example.com/about"),
        Some("example.com".into())
    );
    assert_eq!(normalize_domain("example.com."), Some("example.com".into()));
    assert_eq!(
        normalize_domain("https://news.example.co.uk/story"),
        Some("example.co.uk".into())
    );
    assert_eq!(normalize_domain("localhost"), None);
}

#[test]
fn a_private_address_is_never_stored_as_a_company_website() {
    // A `website` tag in OpenStreetMap, a CSV column, and a reference-data
    // record are all untrusted. These used to pass, because only the
    // scheme, credentials, and port were checked.
    for hostile in [
        "http://127.0.0.1/admin",
        "http://192.168.0.5/",
        "http://10.1.2.3/",
        "http://169.254.169.254/latest/meta-data/",
        "http://[::1]/",
        "http://localhost/",
        "http://intranet.local/",
        "https://user:pass@example.com/",
        "https://example.com:8443/",
        "file:///etc/passwd",
    ] {
        assert!(
            normalize_public_url(hostile).is_none(),
            "{hostile} must not be accepted as a public website"
        );
    }
    assert_eq!(
        normalize_public_url("https://example.com/about#team").as_deref(),
        Some("https://example.com/about")
    );
}

#[test]
fn normalizes_contacts_conservatively() {
    assert_eq!(
        normalize_email(" Name@Example.COM "),
        Some("name@example.com".into())
    );
    assert_eq!(normalize_email("not-an-email"), None);
    assert_eq!(
        normalize_us_phone("(212) 555-0100"),
        Some("+12125550100".into())
    );
    assert_eq!(normalize_us_phone("555-0100"), None);
    assert_eq!(
        normalize_public_url("https://www.example.com/news#team"),
        Some("https://www.example.com/news".into())
    );
    assert_eq!(normalize_public_url("file:///tmp/data"), None);
}

#[test]
fn migration_drops_the_unused_full_text_index() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("test.sqlite3");
    let connection = open(&path).unwrap();
    let present: i64 = connection
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name='evidence_fts'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(present, 0, "the write-only FTS index must not be recreated");
    // Reopening an existing database must stay clean and not error.
    drop(connection);
    assert!(open(&path).is_ok());
}

#[test]
fn local_workflow_deduplicates_suppresses_exports_and_deletes() {
    let directory = tempfile::tempdir().unwrap();
    let mut connection = open(&directory.path().join("workflow.sqlite3")).unwrap();
    save_sales_play(
        &connection,
        SalesPlay {
            id: "active".into(),
            name: "Test play".into(),
            offer: "Operational research".into(),
            icp_industries: vec!["Logistics".into()],
            company_sizes: vec!["11-50".into()],
            target_personas: vec!["COO".into()],
            exclusions: vec![],
            proof_points: vec!["A cited proof point".into()],
            tone: "Concise".into(),
            cta: "Compare notes".into(),
            sender_name: "Alex".into(),
            sender_company: "Example".into(),
            postal_address: "1 Main St, New York, NY 10001".into(),
            opt_out_text: "Reply no and I will not contact you again.".into(),
            approved: true,
            updated_at: None,
        },
    )
    .unwrap();
    let seed = AccountSeed {
        company_name: "Acme".into(),
        domain: Some("www.acme.example".into()),
        website_url: None,
        person_name: Some("Dana Lee".into()),
        person_title: Some("COO".into()),
        work_email: Some("Dana@Acme.Example".into()),
        business_phone: Some("212-555-0100".into()),
    };
    import_accounts(&mut connection, vec![seed.clone(), seed]).unwrap();
    let accounts = list_accounts(&connection).unwrap();
    assert_eq!(accounts.len(), 1);
    let package = get_package(&connection, &accounts[0].id).unwrap();
    assert_eq!(package.people.len(), 1);
    assert_eq!(package.contacts.len(), 2);
    assert!(package.contacts.iter().all(|contact| package
        .evidence
        .iter()
        .any(|evidence| evidence.id == contact.evidence_id)));
    set_suppression(&connection, &accounts[0].id, true).unwrap();
    assert!(
        get_package(&connection, &accounts[0].id)
            .unwrap()
            .suppressed
    );
    let export = export_json(&connection).unwrap();
    assert_eq!(export["format"], "prospecting-workbench-export");
    delete_all(&connection).unwrap();
    assert!(list_accounts(&connection).unwrap().is_empty());
    assert!(load_sales_play(&connection).unwrap().is_none());
    restore_json(&mut connection, &export.to_string()).unwrap();
    assert_eq!(list_accounts(&connection).unwrap().len(), 1);
    assert!(load_sales_play(&connection).unwrap().unwrap().approved);
    delete_all(&connection).unwrap();
}

#[test]
fn labels_stale_conflicting_and_incomplete_evidence_without_resolving_it() {
    let directory = tempfile::tempdir().unwrap();
    let connection = open(&directory.path().join("quality.sqlite3")).unwrap();
    connection.execute("INSERT INTO accounts(id,name,status,created_at,updated_at) VALUES('a','Acme','new',?1,?1)", params![now()]).unwrap();
    let first = upsert_evidence(
        &connection,
        "a",
        "https://one.example",
        "company_page",
        "One",
        "Acme reports that it has 50 employees in its United States business.",
        "medium",
    )
    .unwrap();
    let second = upsert_evidence(
        &connection,
        "a",
        "https://two.example",
        "company_page",
        "Two",
        "A second public source reports that Acme has 90 employees today.",
        "medium",
    )
    .unwrap();
    let short = upsert_evidence(
        &connection,
        "a",
        "https://three.example",
        "company_page",
        "Three",
        "Too little detail.",
        "low",
    )
    .unwrap();
    // Freshness is derived from `retrieved_at`, so age the row rather than
    // writing the label directly. This exercises the real mechanism.
    connection
        .execute(
            "UPDATE evidence SET retrieved_at=datetime('now','-100 days') WHERE id=?1",
            params![first],
        )
        .unwrap();
    update_quality_flags(&connection, "a").unwrap();
    let package = get_package(&connection, "a").unwrap();
    assert!(package
        .evidence
        .iter()
        .filter(|item| item.id == first || item.id == second)
        .all(|item| item.quality_flags.contains(&"contradictory".into())));
    assert!(package
        .evidence
        .iter()
        .find(|item| item.id == first)
        .unwrap()
        .quality_flags
        .contains(&"stale".into()));
    assert!(package
        .evidence
        .iter()
        .find(|item| item.id == short)
        .unwrap()
        .quality_flags
        .contains(&"incomplete".into()));
}

#[test]
fn interrupted_jobs_are_resumable() {
    let directory = tempfile::tempdir().unwrap();
    let connection = open(&directory.path().join("jobs.sqlite3")).unwrap();
    connection
        .execute(
            "INSERT INTO jobs(id,kind,status,scheduled_at) VALUES('j','daily_scan','running',?1)",
            params![now()],
        )
        .unwrap();
    assert_eq!(recover_interrupted_jobs(&connection).unwrap(), 1);
    assert_eq!(list_jobs(&connection).unwrap()[0].status, "pending");
}

#[test]
fn public_record_identity_is_not_saved_as_company_website() {
    let directory = tempfile::tempdir().unwrap();
    let mut connection = open(&directory.path().join("identity.sqlite3")).unwrap();
    let brief = SearchBrief {
        id: "brief".into(),
        query: "Find public companies with workflow needs".into(),
        product_summary: "Workflow system".into(),
        customer_outcome: "Improve intake".into(),
        segments: vec![],
        geography: "United States".into(),
        company_sizes: vec![],
        target_personas: vec![],
        positive_signals: vec![],
        exclusions: vec![],
        discovery_lanes: vec![],
        result_limit: 10,
        qualification_threshold: 55,
        quality_band: 4,
        approved: true,
        assumptions: vec![],
        interpreter: "manual_rules".into(),
        model_tag: None,
        model_digest: None,
        prompt_version: SEARCH_PROMPT_VERSION.into(),
        created_at: now(),
    };
    let run = create_search_run(&connection, &brief).unwrap();
    assert_eq!(run.progress_percent, 0);
    assert_eq!(run.progress_stage, "Queued");
    set_search_run_stage(&connection, &run.id, 37, "Checking sources").unwrap();
    let run = get_search_run(&connection, &run.id).unwrap();
    assert_eq!(run.progress_percent, 37);
    assert_eq!(run.progress_stage, "Checking sources");
    let result = DiscoveryResult {
        source: "SEC EDGAR".into(),
        company_name: "Example Registrant".into(),
        domain: None,
        website_url: Some("https://www.sec.gov/edgar/browse/?CIK=1".into()),
        external_id: Some("0000000001".into()),
        reason: "SEC registrant record".into(),
        source_url: "https://www.sec.gov/edgar/browse/?CIK=1".into(),
        source_external_id: Some("0000000001".into()),
        business_phone: None,
        location: None,
        identity_confidence: Some("high".into()),
    };
    let account_id = import_discovery_result(&mut connection, &run.id, &result).unwrap();
    let account = get_account(&connection, &account_id).unwrap();
    assert!(account.domain.is_none());
    assert!(account.website_url.is_none());
    assert_eq!(list_source_identities(&connection).unwrap().len(), 1);
    assert_eq!(
        get_search_run(&connection, &run.id).unwrap().accounts.len(),
        1
    );
}

fn ranking_brief(quality_band: i64) -> SearchBrief {
    SearchBrief {
        id: Uuid::new_v4().to_string(),
        query: "Find plumbing companies needing better phone intake".into(),
        product_summary: "Voice intake".into(),
        customer_outcome: "Capture calls".into(),
        segments: vec![],
        geography: "United States".into(),
        company_sizes: vec![],
        target_personas: vec![],
        positive_signals: vec![],
        exclusions: vec![],
        discovery_lanes: vec![DiscoveryLane {
            id: "mapped".into(),
            label: "Mapped".into(),
            mode: "automatic".into(),
            source: "overpass".into(),
            reason: "test".into(),
            limitation: "test".into(),
        }],
        result_limit: 10,
        qualification_threshold: 70,
        quality_band,
        approved: true,
        assumptions: vec![],
        interpreter: "manual_rules".into(),
        model_tag: None,
        model_digest: None,
        prompt_version: SEARCH_PROMPT_VERSION.into(),
        created_at: now(),
    }
}

/// Import one discovered candidate already scored and assessed.
fn seed_ranked_candidate(
    connection: &mut Connection,
    run_id: &str,
    index: usize,
    score: i64,
) -> String {
    let result = DiscoveryResult {
        source: "Fixture".into(),
        company_name: format!("Company {index}"),
        domain: Some(format!("company{index}.example")),
        website_url: Some(format!("https://company{index}.example")),
        external_id: None,
        reason: "Fixture discovery".into(),
        source_url: format!("https://source.example/{index}"),
        source_external_id: None,
        business_phone: None,
        location: Some("United States".into()),
        identity_confidence: Some("medium".into()),
    };
    let account_id = import_discovery_result(connection, run_id, &result).unwrap();
    let fit = FitAssessment {
        hard_gates: vec![HardGate {
            label: "Identity".into(),
            status: "pass".into(),
            reason: "Verified".into(),
        }],
        icp_fit: score,
        signal_relevance: score,
        persona_fit: score,
        evidence_contactability: score,
        total: score,
        reasons: vec![CitedReason {
            text: "Direct supported signal".into(),
            evidence_ids: vec!["evidence".into()],
        }],
    };
    update_search_run_account(
        connection,
        run_id,
        &account_id,
        SearchRunAccountUpdate {
            state: if score >= 70 {
                "qualified"
            } else {
                "needs_review"
            },
            score: Some(score),
            confidence: "medium",
            rejection_reasons: &[],
            features: &[],
            assessment: Some(&fit),
            rank: None,
            result_tier: "near_match",
        },
    )
    .unwrap();
    account_id
}

#[test]
fn quality_first_ranking_returns_a_narrow_strong_band() {
    let directory = tempfile::tempdir().unwrap();
    let mut connection = open(&directory.path().join("ranking.sqlite3")).unwrap();
    let brief = SearchBrief {
        id: "quality-brief".into(),
        query: "Find plumbing companies needing better phone intake".into(),
        product_summary: "Voice intake".into(),
        customer_outcome: "Capture calls".into(),
        segments: vec![],
        geography: "United States".into(),
        company_sizes: vec![],
        target_personas: vec![],
        positive_signals: vec![],
        exclusions: vec![],
        discovery_lanes: vec![DiscoveryLane {
            id: "mapped".into(),
            label: "Mapped".into(),
            mode: "automatic".into(),
            source: "overpass".into(),
            reason: "test".into(),
            limitation: "test".into(),
        }],
        result_limit: 10,
        qualification_threshold: 70,
        quality_band: 4,
        approved: true,
        assumptions: vec![],
        interpreter: "manual_rules".into(),
        model_tag: None,
        model_digest: None,
        prompt_version: SEARCH_PROMPT_VERSION.into(),
        created_at: now(),
    };
    let run = create_search_run(&connection, &brief).unwrap();
    let assessment = |score| FitAssessment {
        hard_gates: vec![HardGate {
            label: "Identity".into(),
            status: "pass".into(),
            reason: "Verified".into(),
        }],
        icp_fit: score,
        signal_relevance: score,
        persona_fit: score,
        evidence_contactability: score,
        total: score,
        reasons: vec![CitedReason {
            text: "Direct supported signal".into(),
            evidence_ids: vec!["evidence".into()],
        }],
    };
    for (index, score) in [82_i64, 78, 75, 48].into_iter().enumerate() {
        let result = DiscoveryResult {
            source: "Fixture".into(),
            company_name: format!("Company {index}"),
            domain: Some(format!("company{index}.example")),
            website_url: Some(format!("https://company{index}.example")),
            external_id: None,
            reason: "Fixture discovery".into(),
            source_url: format!("https://source.example/{index}"),
            source_external_id: None,
            business_phone: None,
            location: Some("United States".into()),
            identity_confidence: Some("medium".into()),
        };
        let account_id = import_discovery_result(&mut connection, &run.id, &result).unwrap();
        let fit = assessment(score);
        update_search_run_account(
            &connection,
            &run.id,
            &account_id,
            SearchRunAccountUpdate {
                state: if score >= 70 {
                    "qualified"
                } else {
                    "needs_review"
                },
                score: Some(score),
                confidence: "medium",
                rejection_reasons: &[],
                features: &[],
                assessment: Some(&fit),
                rank: None,
                result_tier: "near_match",
            },
        )
        .unwrap();
    }
    // The band is measured from the best eligible score: 82 is the top, so
    // only scores at or above 78 are strong. 75 is 7 below and demotes.
    assert_eq!(
        finalize_search_ranking(&connection, &run.id, 70, 4, 10).unwrap(),
        (2, 2)
    );
    let ranked = get_search_run(&connection, &run.id).unwrap();
    assert_eq!(
        ranked
            .accounts
            .iter()
            .filter(|item| item.result_tier == "strong")
            .map(|item| item.score.unwrap())
            .collect::<Vec<_>>(),
        vec![82, 78]
    );
    assert_eq!(ranked.strong_count, 2);
}

#[test]
fn the_band_never_chains_from_one_candidate_to_the_next() {
    // Regression guard. Comparing each candidate against its predecessor
    // instead of the best score lets a gentle slope masquerade as a tight
    // cluster: 95 -> 84 -> 73 are 11 apart in sequence but span 22 points,
    // so promoting all three would make "Strong Match" meaningless.
    let directory = tempfile::tempdir().unwrap();
    let mut connection = open(&directory.path().join("chain.sqlite3")).unwrap();
    let brief = ranking_brief(12);
    let run = create_search_run(&connection, &brief).unwrap();
    for (index, score) in [95_i64, 84, 73].into_iter().enumerate() {
        seed_ranked_candidate(&mut connection, &run.id, index, score);
    }
    // Each step is 11, so the chaining bug promoted all three. Measured
    // from the best, 73 is 22 below and drops out.
    let (strong, near) = finalize_search_ranking(&connection, &run.id, 70, 12, 10).unwrap();
    assert_eq!(strong, 2, "73 is 22 below the top score, not 11");
    assert_eq!(near, 1);
    let ranked = get_search_run(&connection, &run.id).unwrap();
    assert_eq!(
        ranked
            .accounts
            .iter()
            .filter(|item| item.result_tier == "strong")
            .map(|item| item.score.unwrap())
            .collect::<Vec<_>>(),
        vec![95, 84]
    );

    // At the shipped four-point default the same chain yields only the top.
    let (strong, _) = finalize_search_ranking(&connection, &run.id, 70, 4, 10).unwrap();
    assert_eq!(strong, 1, "only 95 is within four points of the best");
}

#[test]
fn the_strong_tier_stays_within_four_points_of_the_best() {
    let directory = tempfile::tempdir().unwrap();
    let mut connection = open(&directory.path().join("cliff.sqlite3")).unwrap();
    let brief = ranking_brief(4);
    let run = create_search_run(&connection, &brief).unwrap();
    for (index, score) in [95_i64, 93, 91, 74, 72].into_iter().enumerate() {
        seed_ranked_candidate(&mut connection, &run.id, index, score);
    }
    assert_eq!(
        finalize_search_ranking(&connection, &run.id, 70, 4, 10).unwrap(),
        (3, 2)
    );
    let ranked = get_search_run(&connection, &run.id).unwrap();
    assert_eq!(
        ranked
            .accounts
            .iter()
            .filter(|item| item.result_tier == "strong")
            .map(|item| item.score.unwrap())
            .collect::<Vec<_>>(),
        vec![95, 93, 91]
    );
}

#[test]
fn ranking_never_returns_more_than_the_requested_limit() {
    let directory = tempfile::tempdir().unwrap();
    let mut connection = open(&directory.path().join("limit.sqlite3")).unwrap();
    let brief = ranking_brief(4);
    let run = create_search_run(&connection, &brief).unwrap();
    for (index, score) in [90_i64, 89, 88, 87, 86, 85].into_iter().enumerate() {
        seed_ranked_candidate(&mut connection, &run.id, index, score);
    }
    // 90..=86 are within four of the top; the limit of 3 caps them anyway.
    let (strong, near) = finalize_search_ranking(&connection, &run.id, 70, 4, 3).unwrap();
    assert_eq!(strong, 3, "the requested limit caps the strong tier");
    assert_eq!(near, 3, "the rest stay visible as near matches");
}

#[test]
fn library_actions_are_idempotent_and_monitor_only_saved_accounts() {
    let directory = tempfile::tempdir().unwrap();
    let mut connection = open(&directory.path().join("library.sqlite3")).unwrap();
    import_accounts(
        &mut connection,
        vec![AccountSeed {
            company_name: "Acme".into(),
            domain: Some("acme.example".into()),
            website_url: None,
            person_name: None,
            person_title: None,
            work_email: None,
            business_phone: None,
        }],
    )
    .unwrap();
    let id = list_accounts(&connection).unwrap()[0].id.clone();
    apply_library_action(&mut connection, std::slice::from_ref(&id), "favorite").unwrap();
    let account = get_account(&connection, &id).unwrap();
    assert!(account.saved_at.is_some() && account.favorited_at.is_some());
    apply_library_action(&mut connection, std::slice::from_ref(&id), "unsave").unwrap();
    let account = get_account(&connection, &id).unwrap();
    assert!(account.saved_at.is_none() && account.favorited_at.is_none());
    assert_eq!(queue_daily_scan(&connection).unwrap(), 0);
    apply_library_action(&mut connection, std::slice::from_ref(&id), "save").unwrap();
    assert_eq!(queue_daily_scan(&connection).unwrap(), 1);
    apply_library_action(&mut connection, std::slice::from_ref(&id), "trash").unwrap();
    assert!(get_account(&connection, &id).unwrap().trashed_at.is_some());
    apply_library_action(&mut connection, std::slice::from_ref(&id), "restore").unwrap();
    assert!(get_account(&connection, &id).unwrap().saved_at.is_some());
}

#[test]
fn sequential_runs_are_allowed_but_overlapping_runs_are_blocked() {
    let directory = tempfile::tempdir().unwrap();
    let connection = open(&directory.path().join("sequential.sqlite3")).unwrap();
    let brief = SearchBrief {
        id: "one".into(),
        query: "Find suitable public business prospects".into(),
        product_summary: "Product".into(),
        customer_outcome: "Outcome".into(),
        segments: vec![],
        geography: "United States".into(),
        company_sizes: vec![],
        target_personas: vec![],
        positive_signals: vec![],
        exclusions: vec![],
        discovery_lanes: vec![],
        result_limit: 10,
        qualification_threshold: 70,
        quality_band: 4,
        approved: true,
        assumptions: vec![],
        interpreter: "manual_rules".into(),
        model_tag: None,
        model_digest: None,
        prompt_version: SEARCH_PROMPT_VERSION.into(),
        created_at: now(),
    };
    let first = create_search_run(&connection, &brief).unwrap();
    assert!(create_search_run(
        &connection,
        &SearchBrief {
            id: "blocked".into(),
            ..brief.clone()
        }
    )
    .unwrap_err()
    .to_string()
    .starts_with("SEARCH_CONFLICT:"));
    finish_search_run(&connection, &first.id, "complete", None).unwrap();
    assert!(create_search_run(
        &connection,
        &SearchBrief {
            id: "two".into(),
            ..brief
        }
    )
    .is_ok());
}

#[test]
fn normalized_discovery_cache_round_trips_without_raw_pages() {
    let directory = tempfile::tempdir().unwrap();
    let connection = open(&directory.path().join("cache.sqlite3")).unwrap();
    let result = DiscoveryResult {
        source: "OpenStreetMap".into(),
        company_name: "Acme".into(),
        domain: Some("acme.example".into()),
        website_url: Some("https://acme.example/".into()),
        external_id: Some("node/1".into()),
        reason: "Mapped plumber".into(),
        source_url: "https://openstreetmap.org/node/1".into(),
        source_external_id: Some("node/1".into()),
        business_phone: None,
        location: Some("Philadelphia, PA, United States".into()),
        identity_confidence: Some("medium".into()),
    };
    cache_discoveries(
        &connection,
        "overpass:us:plumber",
        "overpass",
        std::slice::from_ref(&result),
    )
    .unwrap();
    let (cached, age) = cached_discoveries(&connection, "overpass:us:plumber")
        .unwrap()
        .unwrap();
    assert_eq!(cached[0].company_name, "Acme");
    assert_eq!(age, 0);
    assert!(!connection
        .query_row(
            "SELECT payload_json LIKE '%<html%' FROM discovery_cache",
            [],
            |row| row.get::<_, bool>(0)
        )
        .unwrap());
}

#[test]
fn version_one_exports_remain_importable() {
    let directory = tempfile::tempdir().unwrap();
    let mut connection = open(&directory.path().join("v1.sqlite3")).unwrap();
    let mut export = export_json(&connection).unwrap();
    export["contractVersion"] = serde_json::json!(1);
    export.as_object_mut().unwrap().remove("offerProfile");
    export.as_object_mut().unwrap().remove("searchBriefs");
    export.as_object_mut().unwrap().remove("searchRuns");
    export.as_object_mut().unwrap().remove("sourceIdentities");
    restore_json(&mut connection, &export.to_string()).unwrap();
    assert!(list_accounts(&connection).unwrap().is_empty());
    assert_eq!(CONTRACT_VERSION, 3);
}

#[test]
fn cached_pages_are_reused_for_a_day_and_purged_with_their_account() {
    let directory = tempfile::tempdir().unwrap();
    let connection = open(&directory.path().join("cache.sqlite3")).unwrap();
    connection
        .execute(
            "INSERT INTO accounts(id,name,status,created_at,updated_at) VALUES('a','Acme','new',?1,?1)",
            params![now()],
        )
        .unwrap();
    let page = FetchResult {
        final_url: Url::parse("https://acme.example/").unwrap(),
        title: "Acme".into(),
        text: "Acme provides plumbing.".into(),
        links: vec![Url::parse("https://acme.example/about").unwrap()],
        etag: None,
        modified_at: None,
        technologies: vec![],
    };
    store_page(&connection, "a", "https://acme.example/", &page).unwrap();
    let cached = cached_page(&connection, "a", "https://acme.example/")
        .unwrap()
        .expect("fresh page is reused");
    assert_eq!(cached.text, page.text);
    assert_eq!(cached.links, page.links);

    let stale = (Utc::now() - Duration::hours(30)).to_rfc3339();
    connection
        .execute("UPDATE page_cache SET fetched_at=?1", params![stale])
        .unwrap();
    assert!(cached_page(&connection, "a", "https://acme.example/")
        .unwrap()
        .is_none());

    connection.execute("DELETE FROM accounts", []).unwrap();
    let remaining: i64 = connection
        .query_row("SELECT count(*) FROM page_cache", [], |row| row.get(0))
        .unwrap();
    assert_eq!(remaining, 0);
}

#[test]
fn rule_health_flags_rules_that_do_not_separate_candidates() {
    let rule = |id: &str| QualificationRule {
        id: id.into(),
        label: id.into(),
        component: "signal".into(),
        keywords: vec!["x".into()],
        points: 45,
        hard_gate: false,
        origin: "pack".into(),
    };
    let candidate = |matched: &[&str]| SearchRunAccount {
        account: Account {
            id: "a".into(),
            name: "A".into(),
            domain: None,
            website_url: None,
            industry: None,
            employee_band: None,
            location: None,
            status: "new".into(),
            score: None,
            score_label: None,
            researched_at: None,
            created_at: "now".into(),
            saved_at: None,
            favorited_at: None,
            trashed_at: None,
        },
        state: "needs_review".into(),
        discovery_source: "s".into(),
        discovery_reason: "r".into(),
        score: None,
        evidence_confidence: "medium".into(),
        rejection_reasons: vec![],
        matched_features: matched
            .iter()
            .map(|id| FitFeature {
                rule_id: (*id).into(),
                label: (*id).into(),
                component: "signal".into(),
                value: "present".into(),
                points_awarded: 45,
                evidence_ids: vec!["e".into()],
                confidence: "high".into(),
            })
            .collect(),
        assessment: None,
        rank: None,
        result_tier: "near_match".into(),
    };
    // "everywhere" fires on all ten candidates, "some" on one.
    let accounts = (0..10)
        .map(|index| {
            candidate(if index == 0 {
                &["everywhere", "some"][..]
            } else {
                &["everywhere"][..]
            })
        })
        .collect::<Vec<_>>();
    let rates = rule_hit_rates(
        &[rule("everywhere"), rule("some"), rule("nowhere")],
        &accounts,
    );
    let verdict = |id: &str| {
        rates
            .iter()
            .find(|rate| rate.rule_id == id)
            .unwrap()
            .verdict
            .clone()
    };
    assert_eq!(verdict("everywhere"), "not_discriminating");
    assert_eq!(verdict("some"), "ok");
    assert_eq!(verdict("nowhere"), "never_found");
    assert_eq!(
        rule_hit_rates(&[rule("some")], &accounts[..3])[0].verdict,
        "too_few"
    );
}

#[test]
fn a_signal_repeated_inside_another_is_stored_once() {
    let directory = tempfile::tempdir().unwrap();
    let connection = open(&directory.path().join("signals.sqlite3")).unwrap();
    connection
        .execute(
            "INSERT INTO accounts(id,name,status,created_at,updated_at) VALUES('a','Acme','new',?1,?1)",
            params![now()],
        )
        .unwrap();
    for (id, excerpt) in [("e1", "page"), ("e2", "line")] {
        connection
            .execute(
                "INSERT INTO evidence(id,account_id,source_url,source_kind,title,excerpt,retrieved_at,content_hash,confidence,freshness)
                 VALUES(?1,'a','https://acme.example/careers','careers_page','Careers',?2,?3,?1,'high','fresh')",
                params![id, excerpt, now()],
            )
            .unwrap();
    }
    let page = "We're hiring servers and line cooks. Flexible shifts and weekly pay.";
    add_signal(&connection, "a", "hiring", page, "e1", "medium").unwrap();
    add_signal(
        &connection,
        "a",
        "hiring",
        "We're hiring servers and line cooks.",
        "e2",
        "high",
    )
    .unwrap();
    add_signal(
        &connection,
        "a",
        "funding",
        "We're hiring servers and line cooks.",
        "e2",
        "high",
    )
    .unwrap();
    let count = |category: &str| -> i64 {
        connection
            .query_row(
                "SELECT count(*) FROM signals WHERE category=?1",
                params![category],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(count("hiring"), 1);
    assert_eq!(count("funding"), 1, "other categories are independent");
}

fn columns(connection: &Connection, table: &str) -> Vec<String> {
    let mut statement = connection
        .prepare(&format!("PRAGMA table_info({table})"))
        .unwrap();
    let mut names = statement
        .query_map([], |row| row.get::<_, String>(1))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    names.sort();
    names
}

#[test]
fn a_new_database_is_at_the_current_schema_version_with_foreign_keys_on() {
    let directory = tempfile::tempdir().unwrap();
    let connection = open(&directory.path().join("new.sqlite3")).unwrap();
    assert_eq!(schema_version(&connection).unwrap(), SCHEMA_VERSION);
    let foreign_keys: i64 = connection
        .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
        .unwrap();
    assert_eq!(foreign_keys, 1);
}

/// A database written by the first release has only the first script's
/// tables. Opening it must add everything later builds added, keep its rows,
/// and leave it with the same columns as a database created today.
#[test]
fn a_database_from_the_first_release_is_brought_to_the_current_schema() {
    let directory = tempfile::tempdir().unwrap();
    let old_path = directory.path().join("old.sqlite3");
    {
        let old = Connection::open(&old_path).unwrap();
        old.execute_batch(include_str!("../../migrations/001_init.sql"))
            .unwrap();
        old.execute(
            "INSERT INTO accounts(id,name,created_at,updated_at) VALUES('a1','Acme','t','t')",
            [],
        )
        .unwrap();
        assert_eq!(schema_version(&old).unwrap(), 0);
    }
    let upgraded = open(&old_path).unwrap();
    let fresh = open(&directory.path().join("fresh.sqlite3")).unwrap();
    assert_eq!(schema_version(&upgraded).unwrap(), SCHEMA_VERSION);
    for table in [
        "accounts",
        "evidence",
        "search_runs",
        "search_run_accounts",
        "page_cache",
    ] {
        assert_eq!(columns(&upgraded, table), columns(&fresh, table), "{table}");
    }
    assert_eq!(get_account(&upgraded, "a1").unwrap().name, "Acme");
}

/// The unversioned code re-ran its data migration on every start, so clearing
/// search history and restarting brought back a placeholder "imported before
/// prompt-first search" run. A migration runs once.
#[test]
fn reopening_does_not_run_migrations_again() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("reopen.sqlite3");
    {
        let connection = open(&path).unwrap();
        connection
            .execute(
                "INSERT INTO accounts(id,name,created_at,updated_at) VALUES('a1','Acme','t','t')",
                [],
            )
            .unwrap();
    }
    let connection = open(&path).unwrap();
    assert!(list_search_runs(&connection).unwrap().is_empty());
}

#[test]
fn a_database_from_a_newer_build_is_refused_rather_than_misread() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("newer.sqlite3");
    {
        let connection = open(&path).unwrap();
        connection
            .pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
    }
    let error = open(&path).unwrap_err().to_string();
    assert!(error.contains("newer version of the app"), "{error}");
}
