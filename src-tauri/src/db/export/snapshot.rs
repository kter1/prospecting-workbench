//! A lossless project backup. Version 1–3 exported the UI's projected view:
//! 30 runs, only the latest draft/outcome, and no history of withdrawn sources.
//! Version 4 stores all durable project rows. Version 5 adds streamed rows,
//! audience membership and branch identity. Cache contents and the attached
//! cross-project database are deliberately outside this file.
use super::*;
use rusqlite::types::Value as SqlValue;
use serde_json::json;

pub(super) const VERSION: u64 = 7;
use std::io::{BufRead, Read, Write};

// Only these local tables can be written. No SQL identifiers come from JSON.
const TABLES: &[(&str, &str)] = &[
    ("sales_play", "salesPlay"),
    ("offer_profile", "offerProfile"),
    ("search_briefs", "searchBriefs"),
    ("search_runs", "searchRuns"),
    ("accounts", "accounts"),
    ("people", "people"),
    ("evidence", "evidence"),
    ("contacts", "contacts"),
    ("signals", "signals"),
    ("source_identities", "sourceIdentities"),
    ("search_run_accounts", "searchRunAccounts"),
    ("draft_artifacts", "draftArtifacts"),
    ("packages", "packages"),
    ("outcomes", "outcomes"),
    ("suppressions", "suppressions"),
    ("jobs", "jobs"),
    ("settings", "settings"),
    ("prospect_notes", "prospectNotes"),
    ("search_schedules", "searchSchedules"),
    ("watch_entries", "watchEntries"),
    ("activity", "activity"),
    ("draft_contexts", "draftContexts"),
    ("discovery_locations", "discoveryLocations"),
    ("business_observations", "businessObservations"),
    ("contact_observations", "contactObservations"),
    ("operator_decisions", "operatorDecisions"),
    ("operator_history", "operatorHistory"),
    ("review_changes", "reviewChanges"),
];

fn invalid(section: &str) -> AppError {
    AppError::Message(format!(
        "Backup contains missing or inconsistent {section}. No data was replaced."
    ))
}

// A digest detects a truncated/edited section even if the result is still
// valid JSON. Treat restored data as untrusted regardless of this check.
fn digest(rows: &Value) -> AppResult<String> {
    let mut hash = Sha256::new();
    serde_json::to_writer(&mut hash, rows)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn record_json(row: &Row<'_>, names: &[String], key: &str) -> AppResult<Value> {
    let mut record = serde_json::Map::new();
    for (index, name) in names.iter().enumerate() {
        let value = match row.get::<_, SqlValue>(index)? {
            SqlValue::Integer(n) => Value::from(n),
            SqlValue::Real(n) => Value::from(n),
            SqlValue::Text(s) => Value::from(s),
            SqlValue::Null => Value::Null,
            SqlValue::Blob(_) => return Err(invalid(key)),
        };
        record.insert(name.clone(), value);
    }

    Ok(Value::Object(record))
}

#[cfg(test)]
pub fn export_json(connection: &Connection) -> AppResult<Value> {
    let tx = connection.unchecked_transaction()?;
    let mut doc = json!({
        "format": "prospecting-workbench-export",
        "contractVersion": VERSION,
        "exportedAt": now(),
        "digests": {},
    });
    for &(table, key) in TABLES {
        let mut stmt = tx.prepare(&format!("SELECT * FROM main.{table}"))?;
        let names = stmt.column_names().map(str::to_owned).collect::<Vec<_>>();
        let mut records = Vec::new();
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            records.push(record_json(row, &names, key)?);
        }
        doc[key] = Value::Array(records);
        doc["digests"][key] = Value::String(digest(&doc[key])?);
    }
    tx.commit()?;
    Ok(doc)
}

struct Target<'a> {
    schema: Vec<(String, String, bool)>,
    insert: rusqlite::Statement<'a>,
}
impl<'a> Target<'a> {
    fn new(tx: &'a Connection, table: &str) -> AppResult<Self> {
        let mut info = tx.prepare(&format!("PRAGMA main.table_info({table})"))?;
        let schema = info
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, bool>(5)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let placeholders = vec!["?"; schema.len()].join(",");
        let insert = tx.prepare(&format!("INSERT INTO main.{table} VALUES ({placeholders})"))?;

        Ok(Self { schema, insert })
    }
    fn push_versioned(&mut self, record: &Value, key: &str, old: bool) -> AppResult<()> {
        if old && key == "watchEntries" {
            let mut upgraded = record.clone();
            let row = upgraded.as_object_mut().ok_or_else(|| invalid(key))?;
            for col in ["last_attempt_at", "next_source"] {
                if row.insert(col.into(), Value::Null).is_some() {
                    return Err(invalid(key));
                }
            }
            return self.push(&upgraded, key);
        }
        self.push(record, key)
    }
    fn push(&mut self, record: &Value, key: &str) -> AppResult<()> {
        let row = record
            .as_object()
            .filter(|obj| obj.len() == self.schema.len())
            .ok_or_else(|| invalid(key))?;
        let mut values = Vec::with_capacity(self.schema.len());
        for (column, kind, primary) in &self.schema {
            let value = match row.get(column) {
                Some(Value::Null) if !primary => SqlValue::Null,
                Some(Value::String(s)) if kind == "TEXT" => {
                    if *primary && s.is_empty() {
                        return Err(invalid(key));
                    }
                    if column == "json" || column.ends_with("_json") || column == "quality_flags" {
                        serde_json::from_str::<Value>(s).map_err(|_| invalid(key))?;
                    }
                    SqlValue::Text(s.to_owned())
                }
                Some(Value::Number(n)) if kind == "INTEGER" => {
                    SqlValue::Integer(n.as_i64().ok_or_else(|| invalid(key))?)
                }
                Some(Value::Number(n)) if kind == "REAL" => {
                    SqlValue::Real(n.as_f64().ok_or_else(|| invalid(key))?)
                }
                _ => return Err(invalid(key)),
            };
            values.push(value);
        }
        self.insert.execute(rusqlite::params_from_iter(values))?;

        Ok(())
    }
}

pub(super) fn restore(connection: &mut Connection, doc: &Value) -> AppResult<()> {
    let tx = connection.transaction()?;
    tx.pragma_update(None, "defer_foreign_keys", true)?;
    delete_all(&tx)?;
    let v4 = doc["contractVersion"] == 4;
    for &(table, key) in TABLES {
        if (v4 && table == "discovery_locations")
            || (doc["contractVersion"].as_u64().unwrap_or(0) < 6 && verification_table(table))
            || (doc["contractVersion"] != VERSION && table == "review_changes")
        {
            continue;
        }
        let records = doc[key].as_array().ok_or_else(|| invalid(key))?;
        if doc["digests"][key] != digest(&doc[key])? {
            return Err(invalid(key));
        }
        let mut target = Target::new(&tx, table)?;
        for record in records {
            if v4 && table == "search_run_accounts" {
                if record.get("related").is_some() {
                    return Err(invalid(key));
                }
                let mut upgraded = record.clone();
                upgraded
                    .as_object_mut()
                    .ok_or_else(|| invalid(key))?
                    .insert("related".into(), Value::from(0));
                target.push(&upgraded, key)?;
            } else {
                target.push_versioned(record, key, doc["contractVersion"] != VERSION)?;
            }
        }
    }
    finish_restore(&tx)?;
    tx.commit()?;
    Ok(())
}

pub(super) fn finish_restore(tx: &Connection) -> AppResult<()> {
    tx.execute("INSERT OR IGNORE INTO contact_observations SELECT account_id,value,evidence_id FROM contacts",[])?;
    if tx.prepare("SELECT 1 FROM contact_observations co JOIN evidence e ON e.id=co.evidence_id WHERE e.account_id<>co.account_id
        UNION ALL SELECT 1 FROM operator_decisions d WHERE NOT EXISTS (SELECT 1 FROM search_run_accounts ra WHERE ra.account_id=d.account_id AND ra.search_run_id=d.search_run_id)
        OR EXISTS(SELECT 1 FROM json_each(d.usable_json) k JOIN json_each(k.value) j WHERE NOT EXISTS (SELECT 1 FROM evidence e WHERE e.account_id=d.account_id AND e.id=j.value))")?.exists([])?{
       return Err(invalid("operator or contact references"));
    }
    if tx.prepare("PRAGMA main.foreign_key_check")?.exists([])? ||
       tx.prepare("SELECT 1 FROM contacts c JOIN evidence e ON c.evidence_id=e.id LEFT JOIN people p ON c.person_id=p.id
          WHERE c.account_id<>e.account_id OR c.account_id<>p.account_id
          UNION ALL SELECT 1 FROM signals s JOIN evidence e ON s.evidence_id=e.id WHERE s.account_id<>e.account_id")?.exists([])? {
        return Err(invalid("evidence or account references"));
    }
    // A valid row reference is insufficient if the cited evidence belongs to
    // another business. Check historical drafts too, including retired facts.
    let mut drafts=tx.prepare("SELECT account_id,json FROM draft_artifacts UNION ALL SELECT account_id,draft_json FROM packages WHERE draft_json IS NOT NULL")?;
    let mut exists = tx.prepare("SELECT 1 FROM evidence WHERE account_id=?1 AND id=?2")?;
    let mut rows = drafts.query([])?;
    while let Some(row) = rows.next()? {
        let account: String = row.get(0)?;
        let draft: DraftArtifact = serde_json::from_str(&row.get::<_, String>(1)?)?;
        for claim in draft.claim_evidence {
            if claim.evidence_ids.is_empty() {
                return Err(invalid("draft citations"));
            }
            for id in claim.evidence_ids {
                if !exists.exists(params![account, id])? {
                    return Err(invalid("draft citations"));
                }
            }
        }
    }
    let mut sites = tx.prepare("SELECT website_url FROM accounts WHERE website_url IS NOT NULL")?;
    for site in sites.query_map([], |r| r.get::<_, String>(0))? {
        if normalize_public_url(&site?).is_none() {
            return Err(invalid("account websites"));
        }
    }
    if tx.prepare("SELECT 1 FROM source_identities WHERE trim(source_name)='' OR trim(source_record_url)=''
       UNION ALL SELECT 1 FROM discovery_locations d WHERE NOT EXISTS(SELECT 1 FROM source_identities i
         WHERE i.account_id=d.account_id AND i.source_name=d.source_name AND i.source_record_url=d.source_url)")?.exists([])? {
        return Err(invalid("source identities"));
    }
    load_sales_play(tx)?;
    load_offer_profile(tx)?;
    list_search_briefs(tx)?;
    // Restoring a file must not replay network requests or regenerate drafts.
    tx.execute(
        "UPDATE search_schedules SET watch_enabled=0,interval_hours=0,next_run_at=NULL",
        [],
    )?;
    let restored_at = now();
    tx.execute("UPDATE jobs SET status='cancelled',progress_stage='Cancelled during restore',completed_at=?1 WHERE status IN ('pending','running')",[&restored_at])?;
    tx.execute("UPDATE search_runs SET status='paused',progress_stage='Paused during restore',completed_at=NULL WHERE status IN ('pending','running')",[])?;
    tx.execute("UPDATE search_run_accounts SET state='discovered' WHERE state IN ('researching','screening') AND search_run_id IN (SELECT id FROM search_runs WHERE status='paused')",[])?;
    Ok(())
}

// No document-size limit for the native path. Bound untrusted lines before
// parsing. A successful export always respects the same limit as import.
pub(super) const HEADER: &str =
    r#"{"format":"prospecting-workbench-export","contractVersion":7,"stream":true}"#;
pub(super) const V6: &str =
    r#"{"format":"prospecting-workbench-export","contractVersion":6,"stream":true}"#;
fn verification_table(name: &str) -> bool {
    matches!(
        name,
        "business_observations"
            | "contact_observations"
            | "operator_decisions"
            | "operator_history"
    )
}
pub(super) const PREVIOUS: &str =
    r#"{"format":"prospecting-workbench-export","contractVersion":5,"stream":true}"#;
const MAX_LINE: usize = 64 * 1024 * 1024;

pub fn export_stream(c: &Connection, mut output: impl Write) -> AppResult<()> {
    let tx = c.unchecked_transaction()?;
    writeln!(output, "{HEADER}")?;
    for &(table, key) in TABLES {
        let mut stmt = tx.prepare(&format!("SELECT * FROM main.{table}"))?;
        let names = stmt.column_names().map(str::to_owned).collect::<Vec<_>>();
        let mut hash = Sha256::new();
        let mut count = 0_u64;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let mut line = serde_json::to_vec(&record_json(row, &names, key)?)?;
            line.push(b'\n');
            if line.len() > MAX_LINE {
                return Err(invalid(key));
            }
            output.write_all(&line)?;
            hash.update(line);
            count += 1;
        }
        let footer = json!({"section":key,"rows":count,"digest":format!("{:x}",hash.finalize())});
        writeln!(output, "{footer}")?;
    }
    output.flush()?;
    tx.commit()?;
    Ok(())
}

fn read_line(input: &mut impl BufRead, line: &mut Vec<u8>) -> AppResult<()> {
    line.clear();
    let len = input.take(MAX_LINE as u64 + 1).read_until(b'\n', line)?;
    if len > MAX_LINE || line.last() != Some(&b'\n') {
        return Err(invalid("stream line or length"));
    }
    Ok(())
}

pub fn restore_stream(c: &mut Connection, mut input: impl BufRead) -> AppResult<()> {
    let mut line = Vec::new();
    read_line(&mut input, &mut line)?;
    let legacy = line.strip_suffix(b"\n") == Some(PREVIOUS.as_bytes());
    let old = legacy || line.strip_suffix(b"\n") == Some(V6.as_bytes());
    if !old && line.strip_suffix(b"\n") != Some(HEADER.as_bytes()) {
        return Err(invalid("backup header"));
    }
    let tx = c.transaction()?;
    tx.pragma_update(None, "defer_foreign_keys", true)?;
    delete_all(&tx)?;
    for &(table, key) in TABLES {
        if (legacy && verification_table(table)) || (old && table == "review_changes") {
            continue;
        }
        let mut target = Target::new(&tx, table)?;
        let mut hash = Sha256::new();
        let mut count = 0_u64;
        loop {
            read_line(&mut input, &mut line)?;
            let record: Value = serde_json::from_slice(&line)?;
            if record.get("section").is_some() {
                if record
                    != json!({"section":key,"rows":count,"digest":format!("{:x}",hash.finalize())})
                {
                    return Err(invalid(key));
                }
                break;
            }
            hash.update(&line);
            target.push_versioned(&record, key, old)?;
            count += 1;
        }
    }
    if !input.fill_buf()?.is_empty() {
        return Err(invalid("trailing data"));
    }
    finish_restore(&tx)?;
    tx.commit()?;
    Ok(())
}
