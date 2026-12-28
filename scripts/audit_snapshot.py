"""Read-only snapshot support for the isolated native trial and offline audit."""
from collections import Counter
from contextlib import closing
from datetime import datetime, timezone
import hashlib
import json
import sqlite3


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            h.update(block)
    return h.hexdigest()


def has_decisions(db):
    return bool(db.execute("PRAGMA table_info(operator_decisions)").fetchone())


def population(db, run, threshold):
    # Match db/search_runs/pages.rs. The benchmark workspace has no second
    # project or shared suppressions. Never drop pending accounts from the draw.
    decision = "NULL operator_id,NULL operator_state,NULL primary_contact_id,'{}' usable_json"
    join = ""
    if has_decisions(db):
        join = """LEFT JOIN operator_decisions d
                  ON d.search_run_id=ra.search_run_id AND d.account_id=a.id"""
        decision = "d.operator_id,d.state operator_state,d.primary_contact_id,d.usable_json"
    holds = ""
    if db.execute("PRAGMA table_info(review_holds)").fetchone():
        holds = """AND NOT EXISTS(SELECT 1 FROM review_holds h
                                   WHERE h.account_id=a.id AND h.search_run_id=ra.search_run_id)"""
        if has_decisions(db) and db.execute("PRAGMA table_info(reviewed_operators)").fetchone():
            join += """ LEFT JOIN reviewed_operators r
                        ON r.search_run_id=ra.search_run_id AND r.account_id=a.id"""
            decision = "r.operator_id,r.state operator_state,d.primary_contact_id,d.usable_json"
    sql = f"""
        SELECT a.id,a.name,a.domain,a.website_url,a.location,a.employee_band,a.industry,
               ra.discovery_source,ra.discovery_reason,ra.related,ra.score,ra.result_tier,
               ra.state,ra.created_at,ra.matched_features_json,{decision},
               (ra.state='qualified' AND ra.assessment_ok=1
                AND ra.evidence_confidence IN ('medium','high') AND ra.score>=?
                AND a.trashed_at IS NULL AND a.status!='suppressed'
                AND NOT EXISTS(SELECT 1 FROM suppressions WHERE account_id=a.id)
                AND NOT EXISTS(SELECT 1 FROM prospect_notes WHERE account_id=a.id AND decision='pass')
                {holds}
               ) AS eligible
        FROM search_run_accounts ra JOIN accounts a ON ra.account_id=a.id {join}
        WHERE ra.search_run_id=?
        ORDER BY CASE WHEN ra.result_tier='strong' THEN 0 ELSE 1 END,
                 ra.score DESC,ra.created_at,a.id
    """
    return [dict(r) for r in db.execute(sql, (threshold, run))]


def read_run(db):
    db.row_factory = sqlite3.Row
    db.execute("PRAGMA trusted_schema=OFF")
    runs = db.execute("""SELECT r.id,r.query,r.status,r.result_limit,b.json,r.source_versions_json
                         FROM search_runs r JOIN search_briefs b ON b.id=r.brief_id
                         AND b.approved=1""").fetchall()
    if len(runs) != 1 or db.execute("SELECT count(*) FROM search_runs").fetchone()[0] != 1:
        raise SystemExit("Expected one approved search in an isolated snapshot.")
    run = dict(runs[0])
    plan = json.loads(run["json"])
    rows = population(db, run["id"], plan.get("qualificationThreshold", 70))
    if len({r["id"] for r in rows}) != len(rows):
        raise SystemExit("Repeated account IDs in the frozen run.")
    return run, plan, rows


def groups(db, rows):
    original = [r for r in rows if not r["related"]]
    verified = has_decisions(db)
    confirmed = {r["operator_id"] for r in original
                 if r["operator_state"] == "confirmed" and r["operator_id"]}
    eligible, seen = [], set()
    for r in original:
        if not r["eligible"]:
            continue
        if verified:
            if r["operator_state"] != "confirmed" or not r["operator_id"] or r["operator_id"] in seen:
                continue
            seen.add(r["operator_id"])
        eligible.append(r)
    counts = {
        "candidates": len(original),
        "confirmed": len(confirmed) if verified else None,
        "qualified": len(eligible),
        "shortlist": sum(r["result_tier"] == "strong" for r in eligible),
        "checked": sum(r["state"] not in {"discovered", "researching", "screening"} for r in original),
    }
    return original, eligible, counts


def matching(event, counts):
    return all(k in event and type(event[k]) is type(v) and event[k] == v
               for k, v in counts.items()) and event.get("discovered", counts["candidates"]) == counts["candidates"]


def freeze(source, output, on_pinned=None):
    """A competing commit during backup cannot change the pinned read."""
    if output.exists():
        raise FileExistsError(output)
    source.execute("BEGIN")
    try:
        source.execute("SELECT count(*) FROM search_runs").fetchone()
        at = datetime.now(timezone.utc).isoformat()
        if on_pinned:
            on_pinned()
        with closing(sqlite3.connect(output)) as db:
            source.backup(db)
            db.execute("PRAGMA journal_mode=DELETE")
    finally:
        source.rollback()
    return at


def describe(output, event, at):
    with closing(sqlite3.connect(output.resolve().as_uri() + "?mode=ro&immutable=1", uri=True)) as db:
        if db.execute("PRAGMA quick_check").fetchone()[0] != "ok":
            raise SystemExit("Failed the SQLite consistency check.")
        run, plan, rows = read_run(db)
        _, eligible, counts = groups(db, rows)
        meta = {
            "snapshotSha256": digest(output), "capturedAt": at, "run": run["id"],
            "counts": counts, "ui": event, "sameTotals": matching(event, counts),
            "status": run["status"], "sourceVersions": json.loads(run["source_versions_json"]),
            "queue": dict(Counter(r["state"] for r in rows)),
            "shortlist": [r["id"] for r in eligible if r["result_tier"] == "strong"],
            "settings": {"limit": run["result_limit"], "threshold": plan.get("qualificationThreshold", 70),
                         "band": plan.get("qualityBand", 4), "geography": plan.get("geography")},
        }
        meta["sameOrder"] = event.get("shortlistIds") == meta["shortlist"]
        for table in ("jobs", "evidence", "discovery_locations", "suppressions"):
            meta[table] = db.execute(f"SELECT count(*) FROM {table}").fetchone()[0]
        meta["jobStatus"] = dict(db.execute("SELECT status,count(*) FROM jobs GROUP BY status"))
        ids = set(r["id"] for r in rows)
        proof = set(r[0] for r in db.execute("SELECT id FROM evidence"))
        jobs = set(r[0] for r in db.execute("SELECT id FROM jobs"))
        return meta, ids, proof, jobs
