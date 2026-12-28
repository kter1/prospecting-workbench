//! A correction holds a route. It never changes the underlying observations,
//! grants permission, or merges evidence across branches or projects.
use crate::{
    db,
    error::{AppError, AppResult},
    models::SearchRunAccount,
    projects::Project,
    workflow,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

fn invalid(msg: &str) -> AppError {
    AppError::Message(msg.into())
}

pub(crate) fn has_holds(c: &Connection) -> rusqlite::Result<bool> {
    c.prepare_cached("SELECT EXISTS(SELECT 1 FROM review_changes WHERE undone_at IS NULL)")?
        .query_row([], |r| r.get(0))
}
pub(crate) fn operator_table(c: &Connection) -> rusqlite::Result<&'static str> {
    Ok(if has_holds(c)? {
        "reviewed_operators"
    } else {
        "operator_decisions"
    })
}

fn explanation(action: &str) -> &'static str {
    match action{
        "same"=>"Group these locations under one business. Verify ownership and the right office separately.",
        "separate"=>"Keep these locations separate while each operator is verified.",
        "wrong_office"=>"The listed contact reaches the wrong office. Check the local number and extension.",
        "wrong_fit"=>"This offer does not fit this business.",
        _=>"Remove this correction and use the current evidence. Existing contact restrictions still apply."
    }
}

pub(crate) fn annotate(
    c: &Connection,
    run: &str,
    item: &mut SearchRunAccount,
) -> rusqlite::Result<()> {
    let account = &item.account.id;
    let held=c.prepare_cached("SELECT id,action,created_at FROM review_holds WHERE search_run_id=?1 AND account_id=?2")?
        .query_row(params![run,account],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?))).optional()?;
    let Some((id, action, date)) = held else {
        return Ok(());
    };
    let why = explanation(&action);
    let v = item.verification.get_or_insert_with(
        || json!({"state":"pending","operatorId":account,"locations":[],"revision":0}),
    );
    if matches!(action.as_str(), "same" | "separate") {
        v["state"] = json!("provisional");
        v["operatorId"] = if action == "same" {
            json!(format!("review:{id}"))
        } else {
            json!(account)
        };
        let places=c.prepare_cached("SELECT a.id,a.name,a.location FROM review_changes h JOIN accounts a ON a.id=h.account_id
          JOIN search_run_accounts ra ON ra.account_id=a.id WHERE ra.search_run_id=?1 AND h.id=?2 AND h.undone_at IS NULL ORDER BY a.name,a.id")?
            .query_map(params![run,id],|r|Ok(json!({"id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,"location":r.get::<_,Option<String>>(2)?})))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        v["locations"] = if action == "same" {
            json!(places)
        } else {
            json!([])
        };
    }
    v["correction"] = json!({"id":id,"action":action});
    v["updatedAt"] = json!(date);
    v["primaryContactId"] = Value::Null;
    v["reason"] = json!(why);
    item.result_tier = "excluded".into();
    item.rank = None;
    if item.state == "qualified" {
        item.state = "needs_review".into();
    }
    item.rejection_reasons.insert(0, why.to_string());
    Ok(())
}

#[tauri::command]
pub(crate) fn review_prospects(
    state: Project,
    run_id: String,
    account_ids: Vec<String>,
    action: String,
    token: Option<String>,
) -> AppResult<Value> {
    review(
        &*state.connection()?,
        &run_id,
        account_ids,
        &action,
        token.as_deref(),
    )
}

fn review(
    c: &Connection,
    run: &str,
    mut ids: Vec<String>,
    action: &str,
    token: Option<&str>,
) -> AppResult<Value> {
    let tx = c.unchecked_transaction()?;
    ids.sort();
    ids.dedup();
    let group = matches!(action, "same" | "separate");
    if !(if group {
        (2..=50).contains(&ids.len())
    } else {
        ids.len() == 1 && matches!(action, "wrong_office" | "wrong_fit" | "undo")
    }) {
        return Err(invalid(
            "Select one business to correct, or two to fifty locations to compare.",
        ));
    }
    let brief_id: String =
        tx.query_row("SELECT brief_id FROM search_runs WHERE id=?1", [run], |r| {
            r.get(0)
        })?;
    let brief = db::get_search_brief(&tx, &brief_id)?;
    let mut undo = None;
    if action == "undo" {
        let event: String = tx.query_row(
            "SELECT id FROM review_holds WHERE search_run_id=?1 AND account_id=?2",
            params![run, ids[0]],
            |r| r.get(0),
        )?;
        ids=tx.prepare("SELECT account_id FROM review_changes WHERE brief_id=?1 AND id=?2 AND undone_at IS NULL ORDER BY account_id")?
            .query_map(params![brief_id,event],|r|r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
        undo = Some(event);
    }
    let mut before = vec![];
    for id in &ids {
        // Undo is for the entire original edit, even if a later run omitted one office.
        let row=tx.query_row("SELECT a.name,a.location,a.updated_at,ra.state,ra.updated_at,d.revision,d.operator_id,h.id,
             (SELECT count(*) FROM review_changes x WHERE x.account_id=a.id AND x.brief_id=?3)
             FROM accounts a LEFT JOIN search_run_accounts ra ON ra.account_id=a.id AND ra.search_run_id=?1
             LEFT JOIN operator_decisions d USING(search_run_id,account_id)
             LEFT JOIN review_holds h USING(search_run_id,account_id) WHERE a.id=?2",
             params![run,id,brief_id],|r|Ok(json!({"id":id,"name":r.get::<_,String>(0)?,"location":r.get::<_,Option<String>>(1)?,
             "updated":r.get::<_,String>(2)?,"state":r.get::<_,Option<String>>(3)?,"checked":r.get::<_,Option<String>>(4)?,
             "revision":r.get::<_,Option<i64>>(5)?,"operator":r.get::<_,Option<String>>(6)?,"hold":r.get::<_,Option<String>>(7)?,"edits":r.get::<_,i64>(8)?})))?;
        if undo.is_none() && (row["state"].is_null() || !row["hold"].is_null()) {
            return Err(invalid(
                "Select locations in this search and undo any previous correction first.",
            ));
        }
        before.push(row);
    }
    let digest = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(run, &brief, action, &undo, &before))?)
    );
    let Some(token) = token else {
        return Ok(json!({"token":digest,"effect":explanation(action),"locations":before}));
    };
    if digest != token {
        return Err(invalid(
            "The search or evidence changed. Review the updated locations first.",
        ));
    }
    let date = db::now();
    if let Some(event) = undo {
        tx.execute("UPDATE review_changes SET undone_at=?1 WHERE id=?2 AND brief_id=?3 AND undone_at IS NULL",params![date,event,brief_id])?;
    } else {
        let event = Uuid::new_v4().to_string();
        for (id, row) in ids.iter().zip(before) {
            tx.execute("INSERT INTO review_changes(id,brief_id,account_id,action,before_json,created_at) VALUES (?1,?2,?3,?4,?5,?6)",
                params![event,brief_id,id,action,row.to_string(),date])?;
        }
    }
    let runs = tx
        .prepare("SELECT id,result_limit FROM search_runs WHERE brief_id=?1")?
        .query_map([&brief_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, limit) in runs {
        db::finalize_search_ranking(
            &tx,
            &id,
            brief.qualification_threshold,
            brief.quality_band,
            limit,
        )?;
    }
    let mut changed = vec![];
    for id in ids {
        if tx.query_row("SELECT EXISTS(SELECT 1 FROM search_run_accounts WHERE search_run_id=?1 AND account_id=?2)",params![run,id],|r|r.get(0))?{
            changed.push(db::get_search_row(&tx,run,&id)?);
        }
    }
    tx.commit()?;
    Ok(json!({"changed":changed}))
}

// A contact export is separate from a private, lossless project backup.
pub(crate) fn export_row(c: &Connection, run: &str, id: &str, token: &str) -> AppResult<Value> {
    let pkg = db::get_package_for_run(c, id, Some(run))?;
    workflow::check_route(c, &pkg, Some(run))?;
    if token != workflow::fingerprint(&pkg, db::load_sales_play(c)?.as_ref())? {
        return Err(invalid(
            "The evidence changed. Review the new decision before exporting.",
        ));
    }
    let (primary, usable) = db::verification::permitted_routes(c, &pkg)?;
    let mut routes = vec![];
    if let Some(form) = workflow::saved_query_form(&pkg).filter(|_| primary.is_none()) {
        routes.push(
            json!({"primary":true,"kind":"query_form","value":form.source_url,
            "sources":[{"url":form.source_url,"checked":form.retrieved_at}]}),
        );
    }
    for contact in &pkg.contacts {
        let Some(ids) = usable.get(&contact.id) else {
            continue;
        };
        let citations = pkg
            .evidence
            .iter()
            .filter(|e| ids.contains(&e.id))
            .map(|e| json!({"url":e.source_url,"checked":e.retrieved_at}))
            .collect::<Vec<_>>();
        if citations.is_empty() || citations.len() != ids.len() {
            return Err(invalid("A contact citation changed."));
        }
        routes.push(json!({"primary":primary.as_ref()==Some(&contact.id),"kind":contact.kind,"value":contact.value,"sources":citations}));
    }
    if !routes.iter().any(|r| r["primary"] == true) {
        return Err(invalid("Contact no longer available."));
    }
    let context = pkg
        .discovery_context
        .ok_or_else(|| invalid("Choose an approved search."))?;
    let instructions = context
        .matched_features
        .iter()
        .filter(|f| {
            f.component == "policy"
                || matches!(
                    f.rule_id.as_str(),
                    "tv_route" | "tv_body_guidance" | "tv_queries" | "tv_format"
                )
        })
        .map(|f| &f.label)
        .collect::<Vec<_>>();
    Ok(
        json!({"company":pkg.account.name,"office":pkg.account.location,"purpose":context.query,"instructions":instructions,"checkedAt":db::now(),"routes":routes}),
    )
}

#[tauri::command]
pub(crate) fn export_usable(
    state: Project,
    run_id: String,
    account_id: String,
    token: String,
) -> AppResult<String> {
    use std::io::Write;
    let c = state.connection()?;
    let tx = c.unchecked_transaction()?;
    let row = export_row(&tx, &run_id, &account_id, &token)?;
    let dir = state.app_data_dir.join("exports");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("contact-{}.json", Uuid::new_v4()));
    let mut opts = std::fs::OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&path)?;
    file.write_all(&serde_json::to_vec_pretty(&row)?)?;
    file.sync_all()?;
    tx.commit()?;
    Ok(path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::{ranking_brief, seed_ranked_candidate};

    fn apply(c: &Connection, run: &str, ids: &[String], action: &str) {
        let p = review(c, run, ids.to_vec(), action, None).unwrap();
        review(c, run, ids.to_vec(), action, p["token"].as_str()).unwrap();
    }

    #[test]
    fn reversible_corrections_survive_backup_and_preserve_suppression() {
        let dir = tempfile::tempdir().unwrap();
        let mut c = db::open(&dir.path().join("a")).unwrap();
        let brief = ranking_brief(4);
        let run = db::create_search_run(&c, &brief).unwrap().id;
        let ids = (0..5)
            .map(|i| seed_ranked_candidate(&mut c, &run, i, 92))
            .collect::<Vec<_>>();
        db::finalize_search_ranking(&c, &run, 70, 4, 10).unwrap();
        assert!(db::is_search_eligible(&c, &run, &ids[0]).unwrap());
        let preview = review(&c, &run, ids[..3].to_vec(), "same", None).unwrap();
        assert_eq!(preview["locations"].as_array().unwrap().len(), 3);
        assert!(db::is_search_eligible(&c, &run, &ids[0]).unwrap());
        apply(&c, &run, &ids[..3], "same");
        assert!(review(
            &c,
            &run,
            ids[..3].to_vec(),
            "same",
            preview["token"].as_str()
        )
        .is_err());
        let row = db::get_search_row(&c, &run, &ids[0]).unwrap();
        assert_eq!(
            row.verification.unwrap()["locations"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        let count = "SELECT count(DISTINCT operator_id) FROM reviewed_operators";
        assert_eq!(c.query_row(count, [], |r| r.get::<_, i64>(0)).unwrap(), 3);
        assert!(!db::is_search_eligible(&c, &run, &ids[0]).unwrap());
        assert!(export_row(&c, &run, &ids[0], "stale").is_err());
        let mut data = vec![];
        db::export_stream(&c, &mut data).unwrap();
        let mut copy = db::open(&dir.path().join("copy")).unwrap();
        db::restore_stream(&mut copy, data.as_slice()).unwrap();
        db::set_suppression(&copy, &ids[1], true).unwrap();
        apply(&copy, &run, &ids[..1], "undo");
        assert!(db::is_search_eligible(&copy, &run, &ids[0]).unwrap());
        assert!(!db::is_search_eligible(&copy, &run, &ids[1]).unwrap());
        assert!(has_holds(&c).unwrap());
        apply(&copy, &run, &ids[..2], "separate");
        assert_eq!(
            copy.query_row(count, [], |r| r.get::<_, i64>(0)).unwrap(),
            5
        );
        apply(&copy, &run, &ids[..1], "undo");
        for action in ["wrong_office", "wrong_fit"] {
            apply(&copy, &run, &ids[..1], action);
            assert!(!db::is_search_eligible(&copy, &run, &ids[0]).unwrap());
            apply(&copy, &run, &ids[..1], "undo");
        }
        assert!(review(
            &copy,
            &run,
            ids[..3].to_vec(),
            "same",
            preview["token"].as_str()
        )
        .is_err());
    }
}
