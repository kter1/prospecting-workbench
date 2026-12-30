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
        related_segments: vec![],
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
        provenance: None,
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

pub(crate) fn ranking_brief(quality_band: i64) -> SearchBrief {
    SearchBrief {
        id: Uuid::new_v4().to_string(),
        query: "Find plumbing companies needing better phone intake".into(),
        product_summary: "Voice intake".into(),
        customer_outcome: "Capture calls".into(),
        related_segments: vec![],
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
pub(crate) fn seed_ranked_candidate(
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
        provenance: None,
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
        related_segments: vec![],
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
            provenance: None,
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
        related_segments: vec![],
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
        provenance: None,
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
    let (cached, age, _) = cached_discoveries(&connection, "overpass:us:plumber")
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
    // The v1 format predated offer profiles, briefs and source identities.
    let export = serde_json::json!({
        "format":"prospecting-workbench-export","contractVersion":1,
        "salesPlay":null,"packages":[],"accounts":[],"jobs":[]
    });
    restore_json(&mut connection, &export.to_string()).unwrap();
    assert!(list_accounts(&connection).unwrap().is_empty());
    assert_eq!(export_json(&connection).unwrap()["contractVersion"], 7);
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
        cached_at: None,
        tv_form: None,
        contact_blocks: None,
        technologies: vec![],
    };
    store_page(&connection, "a", "https://acme.example/", &page).unwrap();
    let cached = cached_page(&connection, "a", "https://acme.example/")
        .unwrap()
        .expect("fresh page is reused");
    assert_eq!(cached.text, page.text);
    assert_eq!(cached.links, page.links);

    let stale = crate::dates::stamp(time::OffsetDateTime::now_utc() - Duration::hours(30));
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
        verification: None,
        related: false,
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

#[test]
fn review_probe_backup_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let conn = open(&dir.path().join("history.sqlite3")).unwrap();
    for _ in 0..31 {
        let run = create_search_run(&conn, &ranking_brief(4)).unwrap();
        finish_search_run(&conn, &run.id, "complete", None).unwrap();
    }
    let doc = export_json(&conn).unwrap();
    let mut target = open(&dir.path().join("restored.sqlite3")).unwrap();
    restore_json(&mut target, &doc.to_string()).unwrap();
    let count = |c: &Connection| {
        c.query_row("SELECT COUNT(*) FROM search_runs", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
    };
    println!(
        "Backup: {} runs before, {} in JSON, {} restored",
        count(&conn),
        doc["searchRuns"].as_array().unwrap().len(),
        count(&target)
    );
    assert_eq!(count(&conn), count(&target));
}

#[test]
fn review_probe_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = open(&dir.path().join("fresh.sqlite3")).unwrap();
    let run = create_search_run(&conn, &ranking_brief(4)).unwrap();
    let id = seed_ranked_candidate(&mut conn, &run.id, 1, 74);
    let add = || {
        upsert_evidence(
            &conn,
            &id,
            "https://company1.example/jobs",
            "rule_excerpt",
            "Hiring",
            "Now hiring experienced cooks for our kitchen.",
            "high",
        )
        .unwrap()
    };
    let old = add();
    conn.execute(
        "UPDATE evidence SET first_seen_at='2024-01-01',retrieved_at=datetime('now','-100 day') WHERE id=?1",
        params![old],
    )
    .unwrap();
    let cached = observe_evidence(
        &conn,
        &id,
        ("https://company1.example/jobs", "rule_excerpt"),
        "Hiring",
        "Now hiring experienced cooks for our kitchen.",
        "high",
        Some(&now()),
    )
    .unwrap()
    .unwrap();
    assert_eq!(old, cached);
    assert!(get_package(&conn, &id)
        .unwrap()
        .evidence
        .iter()
        .any(|e| e.id == old && e.freshness == "stale"));
    let new = add();
    assert_eq!(new, old);
    assert_eq!(
        conn.query_row(
            "SELECT first_seen_at FROM evidence WHERE id=?1",
            [&old],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        "2024-01-01"
    );
    update_quality_flags(&conn, &id).unwrap();
    let item = get_package(&conn, &id)
        .unwrap()
        .evidence
        .into_iter()
        .find(|e| e.id == new)
        .unwrap();
    println!(
        "Repeat observation: same ID {}, freshness {}",
        old == new,
        item.freshness
    );
    assert_eq!(item.freshness, "fresh");
}

#[test]
fn backup_preserves_drafts_outcomes_schedules_and_watchlist() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = open(&dir.path().join("state.sqlite3")).unwrap();
    let brief = ranking_brief(4);
    let run = create_search_run(&conn, &brief).unwrap();
    let id = seed_ranked_candidate(&mut conn, &run.id, 1, 74);
    finish_search_run(&conn, &run.id, "complete", None).unwrap();
    let evidence_id = get_package(&conn, &id).unwrap().evidence[0].id.clone();
    for kind in ["initial", "follow_up"] {
        let draft = serde_json::json!({
            "id":kind,"kind":kind,"subject":"Hello","body":"Example",
            "claimEvidence":[{"claim":"Example","evidenceIds":[evidence_id]}],
            "modelTag":"local","modelDigest":"test","promptVersion":"1","verified":true,"createdAt":now()
        });
        conn.execute(
            "INSERT INTO draft_artifacts(id,account_id,json,created_at) VALUES(?1,?2,?3,?4)",
            params![kind, id, draft.to_string(), now()],
        )
        .unwrap();
    }
    for outcome in ["contacted", "replied", "do_not_contact"] {
        set_outcome(&conn, &id, outcome).unwrap();
    }
    conn.execute(
        "INSERT INTO prospect_notes(account_id,note,updated_at) VALUES(?1,'Private',?2)",
        params![id, now()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO search_schedules(brief_id,interval_hours,next_run_at) VALUES(?1,24,?2)",
        params![brief.id, now()],
    )
    .unwrap();
    conn.execute("INSERT INTO watch_entries(brief_id,account_id,run_id,tier,gap) VALUES(?1,?2,?3,'near_match','policy')",params![brief.id,id,run.id]).unwrap();
    conn.execute("INSERT INTO activity(id,account_id,run_id,detail,created_at) VALUES('event',?1,?2,'new',?3)",params![id,run.id,now()]).unwrap();
    conn.execute("INSERT INTO jobs(id,account_id,kind,status,scheduled_at) VALUES('job',?1,'generate','pending',?2)",params![id,now()]).unwrap();
    conn.execute("INSERT INTO draft_contexts(job_id,account_id,run_id,play_json,fingerprint) VALUES('job',?1,?2,'{}','v1')",params![id,run.id]).unwrap();
    let doc = export_json(&conn).unwrap();
    let mut other = open(&dir.path().join("restore.sqlite3")).unwrap();
    restore_json(&mut other, &doc.to_string()).unwrap();
    let copy = export_json(&other).unwrap();
    assert_eq!(copy["outcomes"].as_array().unwrap().len(), 3);
    assert_eq!(copy["draftArtifacts"].as_array().unwrap().len(), 2);
    assert_eq!(copy["jobs"][0]["status"], "cancelled");
    // The backup includes cadence. Restoring cannot grant permission to
    // restart public-web searches on the receiving machine.
    assert_eq!(doc["searchSchedules"][0]["interval_hours"], 24);
    assert_eq!(copy["searchSchedules"][0]["brief_id"], brief.id);
    assert_eq!(copy["searchSchedules"][0]["watch_enabled"], 0);
    assert_eq!(copy["searchSchedules"][0]["interval_hours"], 0);
    assert!(copy["searchSchedules"][0]["next_run_at"].is_null());
    for key in [
        "prospectNotes",
        "watchEntries",
        "outcomes",
        "activity",
        "draftArtifacts",
        "draftContexts",
        "searchRunAccounts",
        "suppressions",
        "sourceIdentities",
        "evidence",
    ] {
        assert_eq!(doc[key], copy[key], "{key}");
    }
    assert!(get_package(&other, &id).unwrap().suppressed);
    // A modified snapshot must roll back even after earlier sections were processed.
    let mut damaged = doc.clone();
    damaged["suppressions"] = serde_json::json!([]);
    assert!(restore_json(&mut other, &damaged.to_string()).is_err());
    assert_eq!(export_json(&other).unwrap()["digests"], copy["digests"]);
    assert!(get_package(&other, &id).unwrap().suppressed);
}

#[test]
fn a_backup_above_the_old_25_mib_limit_can_be_restored() {
    let dir = tempfile::tempdir().unwrap();
    let mut source = open(&dir.path().join("large.sqlite3")).unwrap();
    let run = create_search_run(&source, &ranking_brief(4)).unwrap();
    let id = seed_ranked_candidate(&mut source, &run.id, 2, 70);
    let n = 25 * 1024 * 1024 + 1;
    source
        .execute(
            "INSERT INTO prospect_notes(account_id,note,updated_at) VALUES(?1,?2,?3)",
            params![id, "x".repeat(n), now()],
        )
        .unwrap();
    let payload = export_json(&source).unwrap().to_string();
    assert!(payload.len() > n && payload.len() < BACKUP_MAX_BYTES);
    let mut restored = open(&dir.path().join("restored.sqlite3")).unwrap();
    restore_json(&mut restored, &payload).unwrap();
    assert_eq!(
        restored
            .query_row("SELECT length(note) FROM prospect_notes", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        n as i64
    );
}
#[test]
fn confirmed_withdrawal_retires_only_the_rechecked_page_and_keeps_history() {
    use crate::research::{CrawlReport, ResearchFact};
    let dir = tempfile::tempdir().unwrap();
    let mut conn = open(&dir.path().join("withdrawn.sqlite3")).unwrap();
    let run = create_search_run(&conn, &ranking_brief(4)).unwrap();
    let id = seed_ranked_candidate(&mut conn, &run.id, 1, 74);
    let page = "https://company1.example/submissions";
    let fact = ResearchFact {
        source_url: page.into(),
        source_kind: "tv_policy".into(),
        title: "Queries".into(),
        excerpt: "We accept TV series queries at queries@company1.example.".into(),
        confidence: "high".into(),
        etag: None,
        modified_at: None,
        contacts: vec![(
            "work_email".into(),
            "queries@company1.example".into(),
            "high".into(),
        )],
        signals: vec![(
            "submissions".into(),
            "Open to queries".into(),
            "high".into(),
        )],
    };
    let checked = |entry: ResearchFact| CrawlReport {
        facts: vec![entry],
        checked: [page.to_owned()].into(),
        ..Default::default()
    };
    apply_crawl(&conn, &id, checked(fact.clone())).unwrap();
    let original = get_package(&conn, &id).unwrap();
    let citation = &original.contacts[0].evidence_id;
    assert_eq!(original.signals.len(), 1);
    apply_crawl(&conn, &id, CrawlReport::default()).unwrap();
    assert_eq!(
        get_package(&conn, &id).unwrap().contacts.len(),
        1,
        "a timeout cannot withdraw a contact"
    );
    let changed = ResearchFact {
        excerpt: "Queries are closed.".into(),
        contacts: vec![],
        signals: vec![],
        ..fact.clone()
    };
    apply_crawl(&conn, &id, checked(changed)).unwrap();
    apply_crawl(
        &conn,
        &id,
        CrawlReport {
            facts: vec![fact],
            cached: [(page.to_owned(), original.evidence[0].retrieved_at.clone())].into(),
            ..Default::default()
        },
    )
    .unwrap();
    let package = get_package(&conn, &id).unwrap();
    assert!(package.contacts.is_empty() && package.signals.is_empty());
    assert!(!package.evidence.iter().any(|item| item.id == *citation));
    assert!(package
        .evidence
        .iter()
        .any(|item| item.source_kind == "fixture_record"));
    assert!(conn
        .query_row(
            "SELECT retired_at IS NOT NULL FROM evidence WHERE id=?1",
            [citation],
            |r| r.get::<_, bool>(0)
        )
        .unwrap());
}

#[test]
fn branches_with_the_same_domain_remain_separate_and_each_resolves_on_rerun() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = open(&dir.path().join("branches.sqlite3")).unwrap();
    let run = create_search_run(&conn, &ranking_brief(4)).unwrap();
    let branch = |record: &str, city: &str| DiscoveryResult {
        source: "OpenStreetMap".into(),
        company_name: "Acme".into(),
        domain: Some("acme.example".into()),
        website_url: Some("https://acme.example/".into()),
        external_id: Some(record.to_owned()),
        reason: "Mapped".into(),
        source_url: format!("https://www.openstreetmap.org/node/{record}"),
        source_external_id: Some(record.into()),
        provenance: None,
        business_phone: None,
        location: Some(city.into()),
        identity_confidence: Some("medium".into()),
    };
    let mut import =
        |record, city| import_discovery_result(&mut conn, &run.id, &branch(record, city)).unwrap();
    let one = import("1", "Portland, OR");
    let two = import("2", "Portland, ME");
    let three = import("3", "Portland, ME");
    assert_ne!(one, two);
    assert_ne!(two, three);
    assert_eq!(one, import("1", "Portland, OR"));
    assert_eq!(two, import("2", "Portland, ME"));
    assert_eq!(list_accounts(&conn).unwrap().len(), 3);
    // Bulk ingestion must honor different branch IDs even in the same city.
    let more = [
        (branch("3", "Portland, ME"), true),
        (branch("4", "Portland, ME"), false),
    ];
    let ids = import_discovery_batch(&mut conn, &run.id, &more, |_| Ok(())).unwrap();
    assert_eq!(ids.len(), 2);
    assert_eq!(ids[0], three);
    assert_eq!(
        ids,
        import_discovery_batch(&mut conn, &run.id, &more, |_| Ok(())).unwrap()
    );
    assert_eq!(list_accounts(&conn).unwrap().len(), 4);
}

fn directory_fixture(i: usize) -> DiscoveryResult {
    DiscoveryResult {
        source: "Overture Places".into(),
        company_name: format!("Acme Plumbing {i}"),
        external_id: Some(i.to_string()),
        source_external_id: Some(i.to_string()),
        source_url: format!("https://directory.example/{i}"),
        website_url: Some(format!("https://acme{i}.example/")),
        domain: Some(format!("acme{i}.example")),
        provenance: None,
        business_phone: None,
        reason: "Plumbing services".into(),
        location: Some("Denver, Colorado".into()),
        identity_confidence: Some("high".into()),
    }
}

#[test]
fn places_group_company_sites_but_keep_branch_and_tenant_evidence() {
    let mut c = open(Path::new(":memory:")).unwrap();
    let run = create_search_run(&c, &ranking_brief(4)).unwrap().id;
    let record = |i, site: &str| {
        let mut row = directory_fixture(i);
        row.company_name = if i == 1 {
            "Goodman Distribution Inc."
        } else {
            "GOODMAN DISTRIBUTION"
        }
        .into();
        row.website_url = Some(site.into());
        row.domain = normalize_domain(site);
        row.location = Some(format!("City {i}, Colorado, United States"));
        (row, i == 1)
    };
    let rows = [
        record(1, "https://www.goodman.example/"),
        record(2, "http://goodman.example/?utm_source=map"),
        record(3, "https://goodman.example/locations/north"),
        record(4, "https://goodman.example/locations/south"),
        record(5, "https://tenant.wixsite.com/"),
        record(6, "https://tenant.wixsite.com/"),
        record(7, "https://goodman.example/locations/north/"),
        record(8, "https://south.goodman.example/"),
    ];
    let ids = import_discovery_batch(&mut c, &run, &rows, |_| Ok(())).unwrap();
    assert_eq!(ids.len(), 8);
    assert_eq!(
        ids,
        import_discovery_batch(&mut c, &run, &rows, |_| Ok(())).unwrap()
    );
    assert_eq!(list_source_identities(&c).unwrap().len(), 8);
    assert_eq!(get_package(&c, &ids[0]).unwrap().evidence.len(), 1);
    assert!(get_search_row(&c, &run, &ids[0]).unwrap().related);
}

#[test]
fn cross_map_identity_uses_city_state_and_company_site_in_either_order() {
    for reverse in [true, false] {
        let mut c = open(Path::new(":memory:")).unwrap();
        let run = create_search_run(&c, &ranking_brief(4)).unwrap().id;
        let mut osm = directory_fixture(8);
        osm.source = "OpenStreetMap".into();
        osm.source_url = "https://www.openstreetmap.org/node/8".into();
        osm.location = Some("Mt. Pleasant, SC, United States".into());
        osm.company_name = "Anchor Heating & Air Co., Inc.".into();
        let mut place = directory_fixture(8);
        place.company_name = "Anchor Heating and Air LLC".into();
        place.location = Some("Mount Pleasant, South Carolina, United States".into());
        place.website_url = Some("http://www.acme8.example/?utm_source=local".into());
        let mut rows = [(osm, true), (place, false)];
        if reverse {
            rows.reverse();
        }
        let original = import_discovery_batch(&mut c, &run, &rows[..1], |_| Ok(())).unwrap();
        set_suppression(&c, &original[0], true).unwrap();
        // Replaying the same record matches the domain, ID and URL. It must
        // not look like three different choices, or bypass a local block.
        for _ in 0..2 {
            assert_eq!(
                import_discovery_batch(&mut c, &run, &rows, |_| Ok(())).unwrap(),
                original
            );
        }
        assert_eq!(list_source_identities(&c).unwrap().len(), 2);
        assert!(get_package(&c, &original[0]).unwrap().suppressed);
        assert!(!get_search_row(&c, &run, &original[0]).unwrap().related);
    }
}

#[test]
fn cross_map_matching_preserves_different_cities_states_and_branch_paths() {
    for (city, site) in [
        ("Sugar Land, TX", "https://acme1.example/"),
        ("Houston, MO", "https://acme1.example/"),
        ("Houston, TX", "https://acme1.example/north"),
    ] {
        let mut c = open(Path::new(":memory:")).unwrap();
        let run = create_search_run(&c, &ranking_brief(4)).unwrap().id;
        let mut osm = directory_fixture(1);
        osm.source = "OpenStreetMap".into();
        osm.source_url = "https://www.openstreetmap.org/node/1".into();
        osm.location = Some(city.into());
        osm.website_url = Some(site.into());
        let mut place = directory_fixture(1);
        place.location = Some("Houston, Texas, United States".into());
        assert_eq!(
            import_discovery_batch(&mut c, &run, &[(osm, false), (place, false)], |_| Ok(()))
                .unwrap()
                .len(),
            2
        );
    }
}

#[test]
fn atomic_import_restores_cursor_and_deduplicates_original_related_and_site_less() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mixed.sqlite3");
    let mut c = open(&path).unwrap();
    let id = create_search_run(&c, &ranking_brief(4)).unwrap().id;
    let mut other = directory_fixture(1);
    other.website_url = None;
    other.domain = None;
    other.business_phone = Some("303-555-0152".into());
    let mut row = directory_fixture(1);
    row.source = "OpenStreetMap".into();
    row.business_phone = Some("+13035550152".into());
    row.source_url = "https://www.openstreetmap.org/node/42".into();
    let page = vec![(other, true), (row, false)];
    let failed = import_discovery_batch(&mut c, &id, &page, |tx| {
        tx.execute("UPDATE search_runs SET source_versions_json='{}'", [])?;
        Err(AppError::Message("simulated I/O failure".into()))
    });
    assert!(failed.is_err());
    assert!(list_accounts(&c).unwrap().is_empty());
    assert_eq!(
        c.query_row(
            "SELECT json_extract(source_versions_json,'$.contracts') FROM search_runs",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        3
    );
    let ids = import_discovery_batch(&mut c, &id, &page[..1], |_| Ok(())).unwrap();
    assert!(
        get_package(&c, &ids[0]).unwrap().contacts.is_empty(),
        "unverified directory phone"
    );
    c.execute(
        "UPDATE search_run_accounts SET state='needs_review',result_tier='near_match'",
        [],
    )
    .unwrap();
    let resumed = import_discovery_batch(&mut c, &id, &page, |tx| {
        tx.execute(
            "UPDATE search_runs SET source_versions_json=json_set(source_versions_json,'$.next',2)",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(resumed, ids);
    drop(c);
    let mut c = open(&path).unwrap();
    assert_eq!(
        c.query_row(
            "SELECT json_extract(source_versions_json,'$.next') FROM search_runs",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2
    );
    assert_eq!(
        import_discovery_batch(&mut c, &id, &page, |_| Ok(())).unwrap(),
        ids
    );
    let account = get_search_row(&c, &id, &ids[0]).unwrap();
    assert!(!account.related);
    assert_eq!(account.state, "discovered");
    assert!(account.account.website_url.is_some());
    assert_eq!(list_source_identities(&c).unwrap().len(), 2);
    assert_eq!(get_package(&c, &ids[0]).unwrap().contacts.len(), 1);
    // A fresh publication on the official website supersedes the directory
    // citation, including after the next directory page is replayed.
    let evidence = upsert_evidence(
        &c,
        &ids[0],
        "https://acme1.example/contact",
        "contact_record",
        "Contact",
        "Call our office at 303-555-0152.",
        "high",
    )
    .unwrap();
    add_contact(&c, &ids[0], "company_main", "3035550152", &evidence, "high").unwrap();
    import_discovery_batch(&mut c, &id, &page, |_| Ok(())).unwrap();
    let contacts = get_package(&c, &ids[0]).unwrap().contacts;
    assert_eq!(contacts.len(), 1);
    assert_eq!(contacts[0].evidence_id, evidence);
    c.execute("UPDATE search_runs SET status='paused'", [])
        .unwrap();
    assert!(import_discovery_batch(&mut c, &id, &page, |_| Ok(())).is_err());
    assert!(search_run_is_cancelled(&c, &id).unwrap());
    assert_eq!(cancel_search_run(&c, &id).unwrap().status, "cancelled");
    finish_search_run(&c, &id, "complete", None).unwrap();
    assert_eq!(get_search_run(&c, &id).unwrap().status, "cancelled");
}

#[test]
fn separate_ranking_and_page_filters_keep_qualified_companies_beyond_ten() {
    let mut c = open(Path::new(":memory:")).unwrap();
    let run = create_search_run(&c, &ranking_brief(4)).unwrap().id;
    let ids = (0..80)
        .map(|i| seed_ranked_candidate(&mut c, &run, i, if i < 64 { 78 } else { 98 }))
        .collect::<Vec<_>>();
    for id in &ids[64..] {
        c.execute(
            "UPDATE search_run_accounts SET related=1 WHERE account_id=?1",
            [id],
        )
        .unwrap();
    }
    set_suppression(&c, &ids[18], true).unwrap();
    assert_eq!(
        finalize_search_ranking(&c, &run, 70, 4, 10).unwrap(),
        (10, 53)
    );
    let first = get_search_overview(&c, &run).unwrap();
    assert_eq!(first.accounts.len(), 10);
    let counts = first.page.unwrap();
    assert_eq!(counts.original.qualified, 63);
    assert_eq!(counts.original.excluded, 1);
    assert_eq!(counts.related.qualified, 16);
    assert_eq!(counts.related.shortlist, 10);
    let recent = list_search_runs(&c).unwrap();
    assert_eq!(recent[0].qualified_count, counts.original.qualified);
    assert!(first
        .accounts
        .iter()
        .all(|a| !a.related && a.score == Some(78)));
    let mut req = SearchPageRequest {
        limit: 10,
        offset: 10,
        view: "qualified".into(),
        audience: "original".into(),
        order: "rank".into(),
        focus: "all".into(),
        filter: String::new(),
    };
    let second = get_search_page(&c, &run, &req).unwrap();
    for row in second.accounts {
        assert!(is_search_eligible(&c, &run, &row.account.id).unwrap());
        assert_eq!(row.result_tier, "near_match");
        assert!(first
            .accounts
            .iter()
            .all(|r| r.account.id != row.account.id));
    }
    assert!(!is_search_eligible(&c, &run, &ids[18]).unwrap());
    req.filter = "company56.example United".into();
    let one = get_search_page(&c, &run, &req).unwrap();
    assert_eq!(one.page.unwrap().total, 1);
    assert_eq!(one.accounts[0].account.id, ids[56]);
    req.filter = String::new();
    req.audience = "related".into();
    req.focus = "qualified".into();
    req.view = "watchlist".into();
    assert_eq!(
        get_search_page(&c, &run, &req).unwrap().page.unwrap().total,
        6
    );
    req.focus = "gaps".into();
    assert_eq!(
        get_search_page(&c, &run, &req).unwrap().page.unwrap().total,
        0
    );
}

#[test]
fn backup_accepts_v4_and_v5_and_corrupt_stream_cannot_replace_existing_rows() {
    let mut c = open(Path::new(":memory:")).unwrap();
    let run = create_search_run(&c, &ranking_brief(4)).unwrap().id;
    let id = seed_ranked_candidate(&mut c, &run, 2, 78);
    let mut v4 = export_json(&c).unwrap();
    v4["contractVersion"] = 4.into();
    v4.as_object_mut().unwrap().remove("discoveryLocations");
    v4["digests"]
        .as_object_mut()
        .unwrap()
        .remove("discoveryLocations");
    v4["searchRunAccounts"][0]
        .as_object_mut()
        .unwrap()
        .remove("related");
    v4["digests"]["searchRunAccounts"] = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&v4["searchRunAccounts"]).unwrap())
    )
    .into();
    let mut restored = open(Path::new(":memory:")).unwrap();
    restore_json(&mut restored, &v4.to_string()).unwrap();
    assert!(!get_search_row(&restored, &run, &id).unwrap().related);
    c.execute(
        "UPDATE search_run_accounts SET related=1,state='researching'",
        [],
    )
    .unwrap();
    c.execute(
        "UPDATE search_runs SET source_versions_json=json_set(source_versions_json,'$.next',4)",
        [],
    )
    .unwrap();
    let mut data = Vec::new();
    export_stream(&c, &mut data).unwrap();
    restore_stream(&mut restored, &data[..]).unwrap();
    let parsed = get_search_row(&restored, &run, &id).unwrap();
    assert!(parsed.related);
    assert_eq!(parsed.state, "discovered");
    assert_eq!(get_search_run(&restored, &run).unwrap().status, "paused");
    assert_eq!(
        restored
            .query_row(
                "SELECT json_extract(source_versions_json,'$.next') FROM search_runs",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        4
    );
    restore_json(&mut restored, std::str::from_utf8(&data).unwrap()).unwrap();
    set_suppression(&restored, &id, true).unwrap();
    let before = export_json(&restored).unwrap()["digests"].clone();
    for damaged in [&data[..data.len() - 5], &[&data[..], b"trailing"].concat()] {
        assert!(restore_stream(&mut restored, damaged).is_err());
        assert_eq!(export_json(&restored).unwrap()["digests"], before);
    }
    let tampered = String::from_utf8(data)
        .unwrap()
        .replace("Company 2", "Company 3");
    assert!(restore_stream(&mut restored, tampered.as_bytes()).is_err());
    assert!(get_package(&restored, &id).unwrap().suppressed);
}

#[test]
#[ignore = "writes a 257 MiB temporary stream and two disposable databases"]
fn native_backup_roundtrips_above_256_mib() {
    use std::io::{BufReader, BufWriter, Seek, Write};
    let dir = tempfile::tempdir().unwrap();
    let mut source = open(&dir.path().join("source.sqlite3")).unwrap();
    let tx = source.transaction().unwrap();
    for n in 0..257 {
        tx.execute(
            "INSERT INTO settings VALUES(?1,printf('%.*c',1048576,'0'))",
            [n.to_string()],
        )
        .unwrap();
    }
    tx.commit().unwrap();
    let mut file = tempfile::tempfile().unwrap();
    let mut writer = BufWriter::new(&mut file);
    export_stream(&source, &mut writer).unwrap();
    writer.flush().unwrap();
    drop(writer);
    drop(source);
    let size = file.metadata().unwrap().len();
    assert!(size > BACKUP_MAX_BYTES as u64);
    file.rewind().unwrap();
    let mut target = open(&dir.path().join("target.sqlite3")).unwrap();
    restore_stream(&mut target, BufReader::new(file)).unwrap();
    let length: i64 = target
        .query_row("SELECT sum(length(value)) FROM settings", [], |r| r.get(0))
        .unwrap();
    assert_eq!(length, 257 * 1024 * 1024);
    println!("Restored {size} bytes from a private stream.");
}

#[test]
fn ten_thousand_candidates_are_queryable_and_resume_without_reimport() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("national.sqlite3");
    let mut c = open(&file).unwrap();
    let run = create_search_run(&c, &ranking_brief(4)).unwrap().id;
    let start = std::time::Instant::now();
    let batch = |c: &mut Connection, n: usize| {
        let rows = (n * 250..(n + 1) * 250)
            .map(|i| (directory_fixture(i), false))
            .collect::<Vec<_>>();
        import_discovery_batch(c,&run,&rows,|tx|{
            tx.execute("UPDATE search_runs SET source_versions_json=json_set(source_versions_json,'$.next',?1)",[(n+1) as i64])?;
            Ok(())
        }).unwrap()
    };
    for page in 0..20 {
        batch(&mut c, page);
    }
    let prior = batch(&mut c, 19);
    drop(c);
    let mut c = open(&file).unwrap();
    assert_eq!(prior, batch(&mut c, 19));
    let next: i64 = c
        .query_row(
            "SELECT json_extract(source_versions_json,'$.next') FROM search_runs",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(next, 20);
    for page in next as usize..40 {
        batch(&mut c, page);
    }
    let loaded = start.elapsed();
    let mut req = SearchPageRequest {
        limit: 50,
        offset: 9950,
        view: "checking".into(),
        audience: "original".into(),
        order: "name".into(),
        focus: "all".into(),
        filter: String::new(),
    };
    let tail = get_search_page(&c, &run, &req).unwrap();
    assert_eq!(tail.page.unwrap().original.discovered, 10_000);
    assert_eq!(tail.accounts.len(), 50);
    req.filter = "Plumbing acme7834.example Colorado".into();
    let found = get_search_page(&c, &run, &req).unwrap();
    assert_eq!(found.page.unwrap().total, 1);
    assert_eq!(found.accounts[0].account.name, "Acme Plumbing 7834");
    println!(
        "Intake and restart {loaded:?}, last page and filtered page {:?}",
        start.elapsed() - loaded
    );
}

#[test]
fn branch_requires_corroboration_before_sharing_a_qualified_route() {
    let mut c = open(Path::new(":memory:")).unwrap();
    let run = create_search_run(&c, &ranking_brief(4)).unwrap().id;
    let base = seed_ranked_candidate(&mut c, &run, 1, 90);
    let branch = seed_ranked_candidate(&mut c, &run, 2, 90);
    let unrelated = seed_ranked_candidate(&mut c, &run, 3, 90);
    for (id, name) in [
        (&base, "Coast Heat and Air LLC"),
        (&branch, "Coast Heat & Air - North"),
        (&unrelated, "Bay Cooling"),
    ] {
        c.execute(
            "UPDATE accounts SET domain='coast.example',name=?2 WHERE id=?1",
            params![id, name],
        )
        .unwrap();
    }
    let refresh = |id: &str| {
        let row = get_search_row(&c, &run, id).unwrap();
        update_search_run_account(
            &c,
            &run,
            id,
            SearchRunAccountUpdate {
                state: "qualified",
                score: Some(90),
                confidence: "high",
                rejection_reasons: &[],
                features: &[],
                assessment: row.assessment.as_ref(),
                rank: None,
                result_tier: "near_match",
            },
        )
        .unwrap();
        get_search_row(&c, &run, id).unwrap()
    };
    assert_eq!(refresh(&branch).state, "qualified");
    let mut last = String::new();
    for id in [&base, &unrelated, &branch] {
        last = upsert_evidence(
            &c,
            id,
            "https://coast.example/contact",
            "contact_record",
            "Email",
            "team@coast.example",
            "high",
        )
        .unwrap();
        add_contact(&c, id, "role_email", "team@coast.example", &last, "high").unwrap();
    }
    let held = refresh(&branch);
    assert_eq!(held.state, "needs_review");
    assert!(held
        .rejection_reasons
        .iter()
        .any(|r| r.contains("independent operator")));
    assert!(!is_search_eligible(&c, &run, &branch).unwrap());
    assert_eq!(refresh(&unrelated).state, "qualified");
    assert_eq!(refresh(&base).state, "qualified");
    assert_eq!(list_accounts(&c).unwrap().len(), 3);
    c.execute(
        "UPDATE evidence SET retired_at=?2 WHERE id=?1",
        params![last, now()],
    )
    .unwrap();
    assert_eq!(refresh(&branch).state, "qualified");
}

#[test]
fn sixty_to_sixty_one_preserves_the_cutover_row_and_shortlist() {
    let mut c = open(Path::new(":memory:")).unwrap();
    let run = create_search_run(&c, &ranking_brief(4)).unwrap().id;
    let mut ids = (0..60)
        .map(|i| seed_ranked_candidate(&mut c, &run, i, 92))
        .collect::<Vec<_>>();
    finalize_search_ranking(&c, &run, 70, 4, 10).unwrap();
    let old = get_search_overview(&c, &run).unwrap();
    assert_eq!(old.accounts.len(), 60);
    assert!(old.page.is_none());
    ids.push(seed_ranked_candidate(&mut c, &run, 60, 90));
    finalize_search_ranking(&c, &run, 70, 4, 10).unwrap();
    let now = get_search_overview(&c, &run).unwrap();
    assert_eq!(now.page.unwrap().original.qualified, 61);
    assert_eq!(
        now.accounts
            .iter()
            .map(|a| &a.account.id)
            .collect::<Vec<_>>(),
        old.accounts
            .iter()
            .take(10)
            .map(|a| &a.account.id)
            .collect::<Vec<_>>()
    );
    let mut seen = std::collections::HashSet::new();
    for offset in [0, 60] {
        let p = get_search_page(
            &c,
            &run,
            &SearchPageRequest {
                limit: 60,
                offset,
                view: "qualified".into(),
                audience: "original".into(),
                order: "rank".into(),
                focus: "all".into(),
                filter: String::new(),
            },
        )
        .unwrap();
        assert_eq!(p.accounts.len(), if offset == 0 { 60 } else { 1 });
        for item in p.accounts {
            assert!(seen.insert(item.account.id));
        }
    }
    assert_eq!(seen, ids.into_iter().collect());
}

#[test]
#[ignore = "Read a migrated, frozen private snapshot and measure actual page reads"]
fn measure_snapshot_page_latency() {
    let path = std::env::var_os("PROSPECTOR_AUDIT_DB").unwrap();
    let c = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let run: String = c
        .query_row(
            "SELECT id FROM search_runs WHERE (SELECT count(*) FROM search_runs)=1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let mut timings = Vec::new();
    for i in 0..24 {
        let start = std::time::Instant::now();
        let p = get_search_page(
            &c,
            &run,
            &SearchPageRequest {
                limit: 50,
                offset: (i % 3) * 50,
                view: ["all", "qualified", "checking", "watchlist"][i as usize % 4].into(),
                audience: "original".into(),
                order: "rank".into(),
                focus: "all".into(),
                filter: String::new(),
            },
        )
        .unwrap();
        assert!(p.page.is_some());
        timings.push(start.elapsed().as_millis());
    }
    timings.sort_unstable();
    eprintln!(
        "SQLite 24 page reads p50 {} ms, p95 {} ms, max {} ms",
        timings[11], timings[22], timings[23]
    );
}
