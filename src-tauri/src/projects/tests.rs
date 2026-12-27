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
