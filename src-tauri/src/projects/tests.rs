use super::*;
use crate::safety::FetchResult;
use url::Url;

fn new_project(root: &Path) -> String {
    let id = Uuid::new_v4().to_string();
    catalog(root)
        .unwrap()
        .execute("INSERT INTO projects(id,name) VALUES(?1,?1)", [&id])
        .unwrap();
    id
}

const SITE: &str = "https://coast.example/";
fn branch(c: &Connection, id: &str, location: &str) {
    c.execute(
        "INSERT INTO accounts(id,name,domain,location,website_url,created_at,updated_at)
        VALUES(?1,'Coast','coast.example',?2,?3,?4,?4)",
        params![id, location, SITE, db::now()],
    )
    .unwrap();
}

#[test]
fn migrates_the_old_database_and_its_wal_once_without_writing_the_original() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("prospecting.sqlite3");
    let old = Connection::open(&path).unwrap();
    // Recreate the 0.2.1 schema without calling today's open() or migrations.
    old.execute_batch(include_str!("../../migrations/001_init.sql"))
        .unwrap();
    old.execute_batch(include_str!("../../migrations/002_prompt_first.sql"))
        .unwrap();
    old.execute_batch(include_str!("../../migrations/003_page_cache.sql"))
        .unwrap();
    db::migrate_search_progress_schema(&old).unwrap();
    db::migrate_quality_first_schema(&old).unwrap();
    old.execute_batch(
        "ALTER TABLE search_runs ADD COLUMN reuse_from TEXT;
        PRAGMA user_version=1;
        PRAGMA wal_autocheckpoint=0;
        PRAGMA wal_checkpoint(TRUNCATE);",
    )
    .unwrap();
    branch(&old, "legacy", "Portland, ME");
    old.execute_batch("INSERT INTO evidence(id,account_id,source_url,source_kind,title,excerpt,retrieved_at,content_hash,confidence,freshness)
        VALUES('original','legacy','https://coast.example/','company_page','Coast','A public fact','2025-11-01','hash','medium','fresh');
        INSERT INTO outcomes(id,account_id,outcome,created_at) VALUES('o','legacy','contacted','2025-11-01');
        INSERT INTO search_runs(id,query,status,started_at,result_limit) VALUES('r','Example search','complete','2025-11-01',5);
        INSERT INTO search_run_accounts(search_run_id,account_id,discovery_source,discovery_reason,evidence_confidence,created_at,updated_at)
          VALUES('r','legacy','source','public','medium','2025-11-01','2025-11-01');").unwrap();
    let wal_path = root.join("prospecting.sqlite3-wal");
    let main_bytes = fs::read(&path).unwrap();
    let wal_bytes = fs::read(&wal_path).unwrap();
    assert!(!wal_bytes.is_empty());
    drop(catalog(root).unwrap());
    {
        let project = open_project(root, "default").unwrap();
        let package = db::get_package(&project, "legacy").unwrap();
        assert_eq!(package.account.domain.as_deref(), Some("coast.example"));
        assert_eq!(package.latest_outcome.as_deref(), Some("contacted"));
        assert_eq!(package.discovery_context.unwrap().search_run_id, "r");
        assert_eq!(package.evidence[0].id, "original");
        assert_eq!(
            project
                .query_row("SELECT first_seen_at FROM evidence", [], |r| r
                    .get::<_, String>(0))
                .unwrap(),
            "2025-11-01"
        );
        db::set_outcome(&project, "legacy", "replied").unwrap();
    }
    let reopened = open_project(root, "default").unwrap();
    assert_eq!(
        db::get_package(&reopened, "legacy")
            .unwrap()
            .latest_outcome
            .as_deref(),
        Some("replied")
    );
    assert_eq!(fs::read(&path).unwrap(), main_bytes);
    assert_eq!(fs::read(&wal_path).unwrap(), wal_bytes);
    assert_eq!(
        old.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        old.query_row("SELECT count(*) FROM outcomes", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn only_public_pages_for_the_same_branch_can_cross_projects() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let project_id = new_project(root);
    let a = open_project(root, "default").unwrap();
    let b = open_project(root, &project_id).unwrap();
    branch(&a, "a", "Portland, ME");
    branch(&b, "b", "Portland, ME");
    branch(&b, "other", "Portland, OR");
    let private = "private-brief-example";
    a.execute("INSERT INTO prospect_notes(account_id,note,decision,updated_at) VALUES('a',?1,'approve',?2)",params![private,db::now()]).unwrap();
    db::upsert_evidence(
        &a,
        "a",
        "urn:user-import:a",
        "user_import",
        "User supplied",
        private,
        "medium",
    )
    .unwrap();
    a.execute("UPDATE accounts SET score=99 WHERE id='a'", [])
        .unwrap();
    let page = FetchResult {
        final_url: Url::parse(SITE).unwrap(),
        title: "Coast".into(),
        text: "We welcome TV pilot queries.".into(),
        links: vec![],
        etag: Some("original".into()),
        modified_at: None,
        contact_blocks: None,
        technologies: vec![],
        tv_form: Some("Submit a pilot".into()),
        cached_at: None,
    };
    db::store_page(&a, "a", SITE, &page).unwrap();
    let confirmed = db::cached_page(&a, "a", SITE).unwrap().unwrap().cached_at;
    share_page(&a, "a", SITE).unwrap();
    reuse_page(&b, "b", SITE).unwrap();
    let reused = db::cached_page(&b, "b", SITE).unwrap().unwrap();
    assert_eq!(reused.text, page.text);
    assert_eq!(reused.tv_form, page.tv_form);
    assert_eq!(
        reused.cached_at, confirmed,
        "reuse must not reset freshness"
    );
    reuse_page(&b, "other", SITE).unwrap();
    assert!(db::cached_page(&b, "other", SITE).unwrap().is_none());
    let own = db::get_package(&b, "b").unwrap();
    assert!(own.evidence.is_empty() && own.draft.is_none() && own.account.score.is_none());
    let backup = db::export_json(&b).unwrap();
    assert!(!backup.to_string().contains(private));
    assert!(!backup.to_string().contains(&page.text));
    a.execute(
        "UPDATE shared.pages SET confirmed=datetime('now','-2 days')",
        [],
    )
    .unwrap();
    b.execute("DELETE FROM page_cache", []).unwrap();
    reuse_page(&b, "b", SITE).unwrap();
    assert!(db::cached_page(&b, "b", SITE).unwrap().is_none());
}

#[test]
fn cross_project_contact_warning_and_block_do_not_copy_private_outcomes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let project_id = new_project(root);
    let a = open_project(root, "default").unwrap();
    let b = open_project(root, &project_id).unwrap();
    branch(&a, "a", "Portland, ME");
    branch(&b, "b", "Portland, ME");
    branch(&b, "other", "Portland, OR");
    assert!(!previous_contact(&b, "b").unwrap());
    db::set_outcome(&a, "a", "contacted").unwrap();
    sync_flags(&a).unwrap();
    assert!(previous_contact(&b, "b").unwrap());
    assert!(!blocked_elsewhere(&b, "b").unwrap());
    db::set_outcome(&a, "a", "do_not_contact").unwrap();
    sync_flags(&a).unwrap();
    assert!(blocked_elsewhere(&b, "b").unwrap());
    assert!(previous_contact(&b, "b").unwrap());
    let own = db::get_package(&b, "b").unwrap();
    assert!(own.suppressed && own.latest_outcome.is_none());
    // The platform blocks by domain even when branches do not share research.
    assert!(blocked_elsewhere(&b, "other").unwrap());
    let exported = db::export_json(&b).unwrap();
    assert_eq!(exported["outcomes"], serde_json::json!([]));
    assert_eq!(exported["suppressions"], serde_json::json!([]));
    db::set_suppression(&a, "a", false).unwrap();
    sync_flags(&a).unwrap();
    assert!(!blocked_elsewhere(&b, "b").unwrap());
    assert!(previous_contact(&b, "b").unwrap());
}

#[test]
fn workspace_moves_all_projects_together_and_keeps_wal_rollback_data() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let id = new_project(base);
    let old = open_project(base, "default").unwrap();
    let sibling = open_project(base, &id).unwrap();
    // Place schema-2 edits in the write-ahead log.
    for c in [&old, &sibling] {
        c.execute_batch(
            "DROP VIEW reviewed_operators; DROP VIEW review_holds; DROP TABLE review_changes;
            DROP INDEX watch_by_run; ALTER TABLE watch_entries DROP COLUMN next_source; ALTER TABLE watch_entries DROP COLUMN last_attempt_at;
            DROP TABLE operator_decisions; DROP TABLE operator_history; DROP TABLE contact_observations; DROP TABLE business_observations;
            DROP TABLE discovery_locations;
            DROP INDEX run_stage_totals; DROP INDEX hidden_accounts; DROP INDEX passed_accounts;
            DROP INDEX run_tier; DROP INDEX run_ranking; DROP INDEX worker_queue;
            DROP INDEX account_runs; DROP INDEX company_phone; DROP INDEX company_name;
            ALTER TABLE search_run_accounts DROP COLUMN related;
            PRAGMA user_version=2; PRAGMA wal_autocheckpoint=0; PRAGMA wal_checkpoint(TRUNCATE);",
        )
        .unwrap();
    }
    branch(&old, "old", "Austin, TX");
    branch(&sibling, "other", "Austin, TX");
    db::set_suppression(&old, "old", true).unwrap();
    sync_flags(&old).unwrap();
    let saved = base.join("projects/default/prospecting.sqlite3");
    let old_bytes = fs::read(&saved).unwrap();
    let wal = base.join("projects/default/prospecting.sqlite3-wal");
    let wal_bytes = fs::read(&wal).unwrap();
    assert!(!wal_bytes.is_empty());
    let (upgraded, lock) = upgrade::activate(base).unwrap();
    assert!(
        upgrade::activate(base).is_err(),
        "only one owner may run the scheduler"
    );
    let a = open_project(&upgraded, "default").unwrap();
    let b = open_project(&upgraded, &id).unwrap();
    assert!(blocked_elsewhere(&b, "other").unwrap());
    assert_eq!(
        a.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        5
    );
    assert_eq!(fs::read(saved).unwrap(), old_bytes);
    assert_eq!(fs::read(wal).unwrap(), wal_bytes);
    db::set_outcome(&a, "old", "replied").unwrap();
    assert_eq!(
        old.query_row("SELECT count(*) FROM outcomes", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    drop((lock, a, b));
    let (again, _lease) = upgrade::activate(base).unwrap();
    assert_eq!(again, upgraded);
    assert_eq!(
        db::get_package(&open_project(&again, "default").unwrap(), "old")
            .unwrap()
            .latest_outcome
            .as_deref(),
        Some("replied")
    );
}

#[test]
fn incomplete_workspace_and_interrupted_stage_never_replace_a_project() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let staging = base.join("upgrade-interrupted");
    fs::create_dir(&staging).unwrap();
    assert!(upgrade::stage(base, &staging, Some(0)).is_err());
    let id = new_project(base);
    let c = open_project(base, "default").unwrap();
    branch(&c, "kept", "Denver, CO");
    assert!(
        upgrade::activate(base).is_err(),
        "refuse to initialize a missing catalog member"
    );
    assert!(!base.join("workspace-v5").exists());
    assert_eq!(db::list_accounts(&c).unwrap().len(), 1);
    let other = open_project(base, &id).unwrap();
    other.pragma_update(None, "user_version", 99).unwrap();
    assert!(
        upgrade::activate(base).is_err(),
        "a newer project blocks activation of every copy"
    );
    assert!(!base.join("workspace-v5").exists());
    other.pragma_update(None, "user_version", 5).unwrap();
    let (new, _lease) = upgrade::activate(base).unwrap();
    assert_eq!(
        db::list_accounts(&open_project(&new, "default").unwrap())
            .unwrap()
            .len(),
        1
    );
}

/// Exercise the actual staging and reopen code on a private, self-contained
/// pre-project backup. Never open the user's app directory as a workspace.
#[test]
#[ignore = "set PROSPECTOR_LEGACY_BACKUP to a standalone SQLite backup"]
fn verify_legacy_snapshot_upgrade_and_reopen() {
    let path = PathBuf::from(std::env::var_os("PROSPECTOR_LEGACY_BACKUP").unwrap());
    assert!(!Path::new(&format!("{}-wal", path.display())).exists());
    let tmp = tempfile::tempdir().unwrap();
    let legacy = tmp.path().join("prospecting.sqlite3");
    fs::copy(&path, &legacy).unwrap();
    let digest = Sha256::digest(fs::read(&legacy).unwrap());
    let (new, lease) = upgrade::activate(tmp.path()).unwrap();
    let check = |db: &Connection| {
        assert_eq!(
            db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "ok"
        );
        assert!(!db
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap());
    };
    let old =
        Connection::open_with_flags(&legacy, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    check(&old);
    let compare = |db: &Connection| {
        check(db);
        for table in [
            "accounts",
            "evidence",
            "contacts",
            "search_briefs",
            "search_runs",
            "search_run_accounts",
            "suppressions",
            "outcomes",
            "source_identities",
        ] {
            let sql = format!("SELECT count(*) FROM {table}");
            let count = |c: &Connection| c.query_row(&sql, [], |r| r.get::<_, i64>(0)).unwrap();
            assert_eq!(count(db), count(&old), "{table}");
        }
        for table in ["accounts", "evidence", "search_runs", "suppressions"] {
            let key = if table == "suppressions" {
                "account_id"
            } else {
                "id"
            };
            let sql = format!("SELECT {key} FROM {table} ORDER BY {key}");
            let ids = |db: &Connection| {
                db.prepare(&sql)
                    .unwrap()
                    .query_map([], |r| r.get::<_, String>(0))
                    .unwrap()
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap()
            };
            assert!(ids(db) == ids(&old), "identity mismatch for {table}");
        }
    };
    compare(&open_project(&new, "default").unwrap());
    drop(lease);
    let (again, _lease) = upgrade::activate(tmp.path()).unwrap();
    assert_eq!(new, again);
    compare(&open_project(&again, "default").unwrap());
    check(&old);
    assert_eq!(digest, Sha256::digest(fs::read(legacy).unwrap()));
    assert_eq!(digest, Sha256::digest(fs::read(path).unwrap()));
}

fn without_site(c: &Connection, id: &str, operator: &str) {
    c.execute(
        "INSERT INTO accounts(id,name,location,created_at,updated_at)
        VALUES(?1,'Coast','Denver, CO',?2,?2)",
        params![id, db::now()],
    )
    .unwrap();
    c.execute(
        "INSERT OR IGNORE INTO search_runs(id,query,status,started_at,result_limit)
        VALUES('run','test','complete',?1,10)",
        [db::now()],
    )
    .unwrap();
    c.execute("INSERT INTO search_run_accounts(search_run_id,account_id,state,discovery_source,discovery_reason,
        evidence_confidence,score,result_tier,assessment_ok,created_at,updated_at)
        VALUES('run',?1,'qualified','source','public','high',80,'strong',1,?2,?2)",params![id,db::now()]).unwrap();
    c.execute("INSERT INTO operator_decisions(search_run_id,account_id,operator_id,group_key,state,reason,updated_at)
        VALUES('run',?1,?2,'brand:coast','confirmed','operator confirmed',?3)",params![id,operator,db::now()]).unwrap();
}

fn public_line(c: &Connection, id: &str, raw: &str, kind: &str) -> String {
    let phone = db::normalize_us_phone(raw).unwrap();
    let eid = db::upsert_evidence(
        c,
        id,
        "https://board.example/records/44",
        kind,
        "Public business number",
        &format!("Business phone: {raw}"),
        "high",
    )
    .unwrap();
    let flags = serde_json::json!([
        "origin=state board",
        format!("operator={id}"),
        "location=denver",
        format!("phone={phone}")
    ]);
    c.execute(
        "UPDATE evidence SET quality_flags=?1 WHERE id=?2",
        params![flags.to_string(), eid],
    )
    .unwrap();
    db::add_contact(c, id, "company_main", raw, &eid, "medium").unwrap();
    eid
}

#[test]
fn operator_and_contact_restrictions_survive_retraction_regrouping_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let project_id = new_project(root);
    let a = open_project(root, "default").unwrap();
    let b = open_project(root, &project_id).unwrap();
    let operator = "org:state-board:licensed-45";
    without_site(&a, "origin", operator);
    without_site(&b, "by-owner", operator);
    without_site(&b, "by-phone", "org:state-board:other");
    without_site(&b, "by-brand", "brand:coast");
    without_site(&b, "other-state", "org:neighbor-board:licensed-45");
    without_site(&b, "untrusted", "org:state-board:unrelated");
    let citation = public_line(&a, "origin", "(303) 555-0108", "verified_phone_record");
    public_line(&b, "by-phone", "+13035550108", "verified_phone_record");
    public_line(&b, "untrusted", "303-555-0108", "user_import");
    db::set_outcome(&a, "origin", "contacted").unwrap();
    db::set_suppression(&a, "origin", true).unwrap();
    sync_flags(&a).unwrap();
    for id in ["by-owner", "by-phone"] {
        assert!(blocked_elsewhere(&b, id).unwrap());
        assert!(previous_contact(&b, id).unwrap());
        assert!(!db::is_search_eligible(&b, "run", id).unwrap());
        let own = db::get_package(&b, id).unwrap();
        assert!(own.suppressed && own.latest_outcome.is_none());
    }
    for id in ["by-brand", "other-state", "untrusted"] {
        assert!(!blocked_elsewhere(&b, id).unwrap());
        assert!(!previous_contact(&b, id).unwrap());
        assert!(db::is_search_eligible(&b, "run", id).unwrap());
    }
    let hashes: Vec<String> = a
        .prepare("SELECT identity FROM shared.contact_flags")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(hashes.len(), 2);
    assert!(hashes
        .iter()
        .all(|key| key.len() == 64 && key.chars().all(|c| c.is_ascii_hexdigit())));
    a.execute(
        "UPDATE evidence SET retired_at=?1 WHERE id=?2",
        params![db::now(), citation],
    )
    .unwrap();
    a.execute("DELETE FROM contacts WHERE account_id='origin'", [])
        .unwrap();
    for c in [&a, &b] {
        c.execute("UPDATE operator_decisions SET operator_id=account_id,state='provisional',revision=revision+1
            WHERE operator_id=?1",[operator]).unwrap();
    }
    // Rebuild from the durable historical observations, even if shared
    // indexes were lost and both accounts have been provisionally regrouped.
    a.execute("DELETE FROM shared.contact_flags", []).unwrap();
    drop((a, b));
    let a = open_project(root, "default").unwrap();
    let b = open_project(root, &project_id).unwrap();
    for id in ["by-owner", "by-phone"] {
        assert!(blocked_elsewhere(&b, id).unwrap());
        assert!(!db::is_search_eligible(&b, "run", id).unwrap());
    }
    db::set_suppression(&a, "origin", false).unwrap();
    sync_flags(&a).unwrap();
    for id in ["by-owner", "by-phone"] {
        assert!(!blocked_elsewhere(&b, id).unwrap());
        assert!(previous_contact(&b, id).unwrap());
        assert!(db::is_search_eligible(&b, "run", id).unwrap());
    }
}

#[test]
fn same_site_contact_can_match_a_verified_phone_without_sharing_private_imports() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let project_id = new_project(root);
    let a = open_project(root, "default").unwrap();
    let b = open_project(root, &project_id).unwrap();
    branch(&a, "web", "Denver, CO");
    without_site(&b, "listed", "org:test:licensed");
    let phone = "+13035550108";
    let row = db::upsert_evidence(
        &a,
        "web",
        SITE,
        "contact_record",
        "Public business number",
        "Office: (303) 555-0108",
        "high",
    )
    .unwrap();
    db::add_contact(&a, "web", "company_main", phone, &row, "high").unwrap();
    public_line(&b, "listed", phone, "verified_phone_record");
    db::set_suppression(&a, "web", true).unwrap();
    sync_flags(&a).unwrap();
    assert!(blocked_elsewhere(&b, "listed").unwrap());
    assert!(!previous_contact(&b, "listed").unwrap());
    assert!(!db::is_search_eligible(&b, "run", "listed").unwrap());
    let page = db::get_search_overview(&b, "run").unwrap();
    assert_eq!(page.strong_count, 0);
    let page = db::get_search_page(
        &b,
        "run",
        &crate::models::SearchPageRequest {
            limit: 25,
            offset: 0,
            audience: "original".into(),
            view: "shortlist".into(),
            filter: String::new(),
            focus: "all".into(),
            order: "rank".into(),
        },
    )
    .unwrap();
    let counts = page.page.unwrap().original;
    assert_eq!(
        (counts.qualified, counts.shortlist, counts.excluded),
        (0, 0, 1)
    );
    assert!(page.accounts.is_empty());
    db::set_suppression(&a, "web", false).unwrap();
    sync_flags(&a).unwrap();
    assert!(db::is_search_eligible(&b, "run", "listed").unwrap());
}

#[test]
fn upgrading_a_domain_only_catalog_preserves_existing_flags_and_column_order() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let old = Connection::open(root.join("directory.sqlite3")).unwrap();
    old.execute_batch("CREATE TABLE contact_flags(identity TEXT NOT NULL,project TEXT NOT NULL,account TEXT NOT NULL,
        blocked INTEGER NOT NULL,contacted INTEGER NOT NULL,PRIMARY KEY(project,account));").unwrap();
    old.execute(
        "INSERT INTO contact_flags VALUES(?1,'prior-project','row',1,1)",
        [digest("coast.example")],
    )
    .unwrap();
    drop(old);
    let index = catalog(root).unwrap();
    index
        .execute(
            "INSERT INTO contact_flags VALUES(?1,'prior-project','row',1,1)",
            [digest("route:example")],
        )
        .unwrap();
    drop(index);
    let current = open_project(root, "default").unwrap();
    branch(&current, "here", "Denver, CO");
    assert!(blocked_elsewhere(&current, "here").unwrap());
    assert!(previous_contact(&current, "here").unwrap());
}
