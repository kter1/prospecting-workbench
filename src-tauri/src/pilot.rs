//! Local review metrics travel with their run in project backups. Preserve
//! the first three distinct matches, even when later evidence changes rank.
use crate::{db, error::AppResult};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

pub fn capture(c: &Connection, run: &str) -> AppResult<()> {
    let (state, source, started): (String, String, String) = c.query_row(
        "SELECT status,source_versions_json,started_at FROM search_runs WHERE id=?1",
        [run],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    if state != "running" {
        return Ok(());
    }
    let mut record: Value = serde_json::from_str(&source)?;
    if !record.is_object() {
        return Ok(());
    }
    let mut first = record["firstThree"].as_array().cloned().unwrap_or_default();
    if first.len() >= 3 {
        return Ok(());
    }
    let elapsed = c.query_row(
        "SELECT MAX(0,CAST((julianday('now')-julianday(?1))*86400 AS INTEGER))",
        [started],
        |r| r.get::<_, i64>(0),
    )?;
    let mut rows=c.prepare("SELECT account_id FROM search_run_accounts WHERE search_run_id=?1 AND related=0 AND state='qualified' AND assessment_ok=1 AND evidence_confidence IN ('medium','high') AND result_tier<>'excluded' ORDER BY COALESCE(rank,9999), updated_at,account_id LIMIT 3")?;
    for id in rows.query_map([run], |r| r.get::<_, String>(0))? {
        let id = id?;
        if !first.iter().any(|entry| entry["id"] == id) {
            first.push(json!({"id":id,"atSeconds":elapsed}));
        }
        if first.len() == 3 {
            break;
        }
    }
    record["firstThree"] = Value::Array(first);
    if record["firstCandidateSeconds"].is_null()
        && c.query_row(
            "SELECT EXISTS(SELECT 1 FROM search_run_accounts WHERE search_run_id=?1 AND related=0)",
            [run],
            |row| row.get::<_, bool>(0),
        )?
    {
        record["firstCandidateSeconds"] = elapsed.into();
    }
    c.execute(
        "UPDATE search_runs SET source_versions_json=?2 WHERE id=?1",
        params![run, record.to_string()],
    )?;
    Ok(())
}

pub fn mark_worth(c: &Connection, run: &str, id: &str) -> AppResult<()> {
    // Only explicit decisions within the original five-minute window count.
    c.execute("UPDATE search_runs SET source_versions_json=json_set(source_versions_json,'$.worthAt',?3,'$.worthId',?2)
        WHERE id=?1 AND json_extract(source_versions_json,'$.worthAt') IS NULL
        AND (julianday(?3)-julianday(started_at))*86400 BETWEEN 0 AND 300
        AND EXISTS(SELECT 1 FROM json_each(source_versions_json,'$.firstThree') WHERE json_extract(value,'$.id')=?2)
        AND EXISTS(SELECT 1 FROM search_run_accounts WHERE search_run_id=?1 AND related=0 AND account_id=?2 AND state='qualified' AND assessment_ok=1)",params![run,id,db::now()])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::{ranking_brief, seed_ranked_candidate};
    #[test]
    fn late_reordering_cannot_change_the_first_three() {
        let mut c = db::open(std::path::Path::new(":memory:")).unwrap();
        let run = db::create_search_run(&c, &ranking_brief(10)).unwrap();
        let ids = (0..4)
            .map(|i| {
                let id = seed_ranked_candidate(&mut c, &run.id, i, 90 + i as i64);
                db::finalize_search_ranking(&c, &run.id, 70, 10, 10).unwrap();
                id
            })
            .collect::<Vec<_>>();
        let read = || -> Value {
            serde_json::from_str(
                &c.query_row("SELECT source_versions_json FROM search_runs", [], |r| {
                    r.get::<_, String>(0)
                })
                .unwrap(),
            )
            .unwrap()
        };
        mark_worth(&c, &run.id, &ids[3]).unwrap();
        assert_eq!(read()["firstThree"][0]["id"], ids[0]);
        assert!(read()["worthId"].is_null());
        mark_worth(&c, &run.id, &ids[1]).unwrap();
        assert_eq!(read()["worthId"], ids[1]);
    }
}
