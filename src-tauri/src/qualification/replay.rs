//! Additional diagnostics for the opt-in private evidence replay. Never log
//! a contact value, page text, URL, review note or user-supplied search text.
use super::{contacts, place_site_matches};
use crate::{
    db,
    models::{ProspectPackage, SearchPageRequest, SearchRunAccount},
    workflow,
};
use rusqlite::{params, Connection};
use serde_json::json;
use std::collections::BTreeSet;

/// Use the exact page order served to the desktop, including the score band.
fn page_ids(c: &Connection, run: &str, view: &str) -> Vec<String> {
    let mut ids = Vec::new();
    loop {
        let page = db::get_search_page(
            c,
            run,
            &SearchPageRequest {
                audience: "original".into(),
                view: view.into(),
                order: "rank".into(),
                focus: "all".into(),
                offset: ids.len() as i64,
                limit: 100,
                ..Default::default()
            },
        )
        .unwrap();
        let total = page.page.unwrap().total as usize;
        let before = ids.len();
        ids.extend(page.accounts.into_iter().map(|r| r.account.id));
        if ids.len() == total {
            return ids;
        }
        assert!(
            ids.len() > before && ids.len() < total,
            "Inconsistent replay pagination"
        );
    }
}

fn reasons(
    row: &SearchRunAccount,
    pkg: &ProspectPackage,
    eligible: bool,
) -> BTreeSet<&'static str> {
    let mut codes = BTreeSet::new();
    if eligible {
        codes.insert("eligible");
        return codes;
    }
    if !place_site_matches(pkg) {
        codes.insert("identity.name");
    }
    if let Some(issue) = contacts::site_issue(pkg) {
        codes.insert(if issue.contains("office") {
            "identity.office"
        } else {
            "identity.activity"
        });
    }
    if let Some(assessment) = &row.assessment {
        for gate in assessment.hard_gates.iter().filter(|g| g.status != "pass") {
            codes.insert(match gate.label.as_str() {
                "Stable public identity" => "identity.unverified",
                "Two independent signals" => "fit.two_signals",
                "Published business contact" => "contact.unverified",
                "Approved exclusions" => "scope.excluded",
                "Official query route" | "Literary query permission" => "policy.route",
                label if label.starts_with("Geography") => "scope.geography",
                label if label.starts_with("Required signal") => "fit.required_signal",
                label if label.to_ascii_lowercase().contains("size") => "scope.size",
                _ => "other_gate",
            });
        }
    }
    for reason in &row.rejection_reasons {
        if reason.starts_with("Another qualified location") {
            codes.insert("duplicate.shared_contact");
        } else if reason.starts_with("Another location represents") {
            codes.insert("duplicate.operator");
        } else if reason.contains("below the approved threshold") {
            codes.insert("fit.threshold");
        }
    }
    if row.evidence_confidence == "low" {
        codes.insert("evidence.low");
    }
    if codes.is_empty() {
        codes.insert("held.other");
    }
    codes
}

pub(super) fn audit(source: &Connection, run: &str, original_count: usize) {
    // VACUUM INTO includes committed WAL data. All assessment and ranking
    // writes use a disposable, private copy of the single-run database.
    let scratch = tempfile::NamedTempFile::new().unwrap();
    source
        .execute("VACUUM INTO ?1", [scratch.path().to_str().unwrap()])
        .unwrap();
    let c = Connection::open(scratch.path()).unwrap();
    let cohort = page_ids(&c, run, "qualified");
    assert_eq!(cohort.len(), original_count);
    let old_shortlist = page_ids(&c, run, "shortlist");
    // Prevent old qualification states from blocking both members of a pair.
    // Process the frozen cohort in its prior UI order, consistently giving
    // the earlier member first consideration for a duplicate operator.
    c.execute("UPDATE search_run_accounts SET state='screening',result_tier='excluded',rank=NULL,assessment_ok=0
        WHERE search_run_id=?1 AND related=0 AND state='qualified'",[run]).unwrap();
    for id in &cohort {
        workflow::reassess(&c, run, id).unwrap();
    }
    let qualified = page_ids(&c, run, "qualified");
    let shortlist = page_ids(&c, run, "shortlist");
    assert!(qualified.iter().all(|id| cohort.contains(id)));
    assert!(qualified.starts_with(&shortlist));
    for id in &cohort {
        let row = db::get_search_row(&c, run, id).unwrap();
        let pkg = db::get_package_for_run(&c, id, Some(run)).unwrap();
        let position = qualified.iter().position(|key| key == id).map(|n| n + 1);
        let eligible = position.is_some();
        let allowed = eligible && workflow::check_route(&c, &pkg, Some(run)).is_ok();
        let (primary, usable) = if allowed {
            db::verification::permitted_routes(&c, &pkg).unwrap()
        } else {
            Default::default()
        };
        let signals = row
            .matched_features
            .iter()
            .filter(|f| f.component == "signal" && f.points_awarded > 0)
            .map(|f| json!({"rule":f.rule_id,"citations":f.evidence_ids}))
            .collect::<Vec<_>>();
        // A shared domain calls for review. It does not prove ownership.
        let peers=c.prepare_cached("SELECT a.id FROM accounts a JOIN search_run_accounts ra ON a.id=ra.account_id
            WHERE ra.search_run_id=?1 AND ra.related=0 AND ra.state='qualified' AND a.domain=?2 AND a.id<>?3 ORDER BY a.id")
            .unwrap().query_map(params![run,pkg.account.domain,id],|r|r.get::<_,String>(0)).unwrap().collect::<Result<Vec<_>,_>>().unwrap();
        let mut codes = reasons(&row, &pkg, eligible);
        if eligible && !allowed {
            codes.insert("action.blocked");
        }
        eprintln!(
            "ReplayDecision {}",
            json!({
                "id":id,"state":row.state,"eligible":eligible,"codes":codes,"score":row.score,
                "operatorState":row.verification.as_ref().and_then(|d|d.get("state")),
                "sharedSiteQualifiedIds":peers,"signals":signals,"primary":primary,
                "routes":usable.keys().collect::<Vec<_>>(),"routeCitations":usable,
                "qualifiedOrder":position,"shortlistRank":row.rank
            })
        );
    }
    eprintln!(
        "ReplayOrder {}",
        json!({
            "scope":"previously_eligible_originals","duplicateProcessingOrder":"prior_ui_order",
            "originalCount":original_count,"priorShortlist":old_shortlist,
            "qualified":qualified,"shortlist":shortlist
        })
    );
}
