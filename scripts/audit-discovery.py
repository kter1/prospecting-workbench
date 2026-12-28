#!/usr/bin/env python3
"""Prepare private, reproducible review sheets from a native-live SQLite copy.

Only reads a single-run snapshot. No requests, no contact verification and no
automated accuracy verdict. Use independent sources to complete both sheets.
"""

import argparse
from collections import Counter, defaultdict
from contextlib import closing
import csv
import hashlib
import json
import os
from pathlib import Path
import re
import sqlite3
import unicodedata

SEED = 56823
TARGET = 100
FIT = 50


def normalized(value):
    return "".join(c for c in unicodedata.normalize("NFKD", value or "").lower() if c.isalnum())


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            h.update(block)
    return h.hexdigest()


def rank(run, group, key):
    return hashlib.sha256(f"{SEED}:{run}:{group}:{key}".encode()).digest()


def stratum(row):
    trade = f'{row["industry"] or ""} {row["discovery_reason"]}'.lower()
    tags = [name for name, word in [("plumbing", "plumb"), ("HVAC", "hvac")] if word in trade]
    pieces = [p.strip() for p in (row["location"] or "").split(",")]
    if pieces[-1].lower() in ("us", "usa", "united states"):
        pieces.pop()
    return (bool(row["website_url"]), "+".join(tags) or row["industry"] or "other",
            (pieces and pieces[-1]) or "unknown", row["discovery_source"])


def draw(rows, run):
    """Proportional systematic sampling, preserving small no-site strata.

    Allocate between site and no-site populations first. Within each, order
    strata by trade, state and primary source, shuffle identities by seeded
    hash, then take a uniformly offset, equally spaced draw without replacement.
    """
    by_site = defaultdict(list)
    for row in rows:
        by_site[bool(row["website_url"])].append(row)
    total = min(len(rows), TARGET)
    sample = []
    no_site = round(total * len(by_site[False]) / max(1, len(rows)))
    if by_site[False] and by_site[True]:
        no_site = max(1, min(total - 1, no_site))
    for site, n in [(False, no_site), (True, total - no_site)]:
        if not n:
            continue
        group = sorted(by_site[site], key=lambda r: (stratum(r), rank(run, "within", r["id"])))
        offset = int.from_bytes(rank(run, "offset", int(site)), "big") % len(group)
        for i in range(n):
            sample.append(group[(offset + i * len(group)) // n])
    return sorted(sample, key=lambda r: rank(run, "review", r["id"]))


def population(db, run, threshold):
    # Mirrors db/search_runs/pages.rs for an isolated empty project. The
    # benchmark has no other projects or shared suppressions.
    rows = db.execute("""
        SELECT a.id,a.name,a.domain,a.website_url,a.location,a.employee_band,a.industry,
               ra.discovery_source,ra.discovery_reason,ra.related,ra.score,ra.result_tier,
               ra.state,ra.created_at,ra.matched_features_json,
               (ra.state='qualified' AND ra.assessment_ok=1
                AND ra.evidence_confidence IN ('medium','high') AND ra.score>=?
                AND a.trashed_at IS NULL AND a.status!='suppressed'
                AND NOT EXISTS(SELECT 1 FROM suppressions WHERE account_id=a.id)
                AND NOT EXISTS(SELECT 1 FROM prospect_notes WHERE account_id=a.id AND decision='pass')
               ) AS eligible
        FROM search_run_accounts ra JOIN accounts a ON ra.account_id=a.id
        WHERE ra.search_run_id=?
        ORDER BY CASE WHEN ra.result_tier='strong' THEN 0 ELSE 1 END,
                 ra.score DESC,ra.created_at,a.id
    """, (threshold, run))
    return [dict(r) for r in rows]


def index_duplicates(db, cohort):
    """Flag possible duplicate records for human reconciliation. Never merge."""
    keys = defaultdict(set)
    for item in cohort:
        identity = item["id"]
        name = re.sub(r"\b(?:inc|corp|company|llc|co|ltd)\b", "", item["name"], flags=re.I)
        keys[identity].add(("name", normalized(name)))
        if item["domain"]:
            keys[identity].add(("domain", item["domain"].lower().removeprefix("www.")))
    for row in db.execute("SELECT account_id,source_name,external_id,phone FROM discovery_locations"):
        if row[0] not in keys:
            continue
        if row[2]:
            keys[row[0]].add(("record", (row[1], row[2])))
        if row[3]:
            keys[row[0]].add(("phone", normalized(row[3])[-10:]))
    for account_id, value in db.execute(
            "SELECT account_id,value FROM contacts WHERE kind IN ('company_main','work_direct')"):
        if account_id in keys:
            keys[account_id].add(("phone", normalized(value)[-10:]))
    candidates = defaultdict(set)
    for identity, values in keys.items():
        for key in values:
            if key[1]:
                candidates[key].add(identity)

    def conflicts(identity):
        overlaps = defaultdict(set)
        for key in keys[identity]:
            for other in candidates[key] - {identity}:
                overlaps[other].add(key[0])
        return {other: sorted(reason) for other, reason in sorted(overlaps.items())}
    return conflicts


def name_screen(original, conflicts):
    """Two-trade diagnostic. Exclude all colliding records without altering the sample."""
    trade = re.compile(r"\b(?:plumb(?:er|ers|ing)?|heating|air conditioning|cooling|hvac)\b", re.I)
    other = re.compile(
        r"\b(?:supply|supplies|distributors?|manufacturing|wholesale|showroom|appliance|"
        r"warehouses?|remodeling|rental|school|association|marketing|duct cleaning|industries)\b",
        re.I)
    unique = [row for row in original if not conflicts(row["id"])]
    named = [row for row in unique if row["location"] and row["state"] != "rejected"
             and trade.search(row["name"]) and not other.search(row["name"])]
    return {"noSharedKeys": len(unique), "tradeNames": len(named),
            "tradeNamesWithoutDomain": sum(not row["domain"] for row in named)}


def cell(value):
    # Public site excerpts, names and phones may start with formulas.
    if isinstance(value, str) and value.lstrip().startswith(("=", "+", "-", "@")):
        return "'" + value
    return value


def write_csv(path, fields, rows):
    with path.open("x", encoding="utf-8-sig", newline="") as out:
        table = csv.DictWriter(out, fieldnames=fields)
        table.writeheader()
        for row in rows:
            table.writerow({k: cell(v) for k, v in row.items()})


def review(db, row, conflicts, companies):
    account = row["id"]
    sources = [dict(s) for s in db.execute("""
        SELECT source_name,source_url,external_id,location FROM discovery_locations
        WHERE account_id=? ORDER BY source_name,source_url""", (account,))]
    evidence = {r["id"]: dict(r) for r in db.execute("""
        SELECT id,excerpt,source_url,retrieved_at,quality_flags,retired_at,source_kind
        FROM evidence WHERE account_id=? ORDER BY retrieved_at DESC,id""", (account,))}
    features = json.loads(row["matched_features_json"])
    size = next((f for f in features if f["ruleId"] == "company_size"), {})
    contacts = [dict(c) for c in db.execute("""
        SELECT kind,value,evidence_id FROM contacts WHERE account_id=? ORDER BY kind,value""", (account,))]

    def cite(key):
        item = evidence.get(key)
        if not item:
            return f"Missing citation [{key}]"
        retired = "[WITHDRAWN] " if item["retired_at"] else ""
        flags = item["quality_flags"] if item["quality_flags"] != "[]" else ""
        return f'{retired}{item["excerpt"]} {item["source_url"]} ({item["retrieved_at"]}) {flags}'.strip()

    def signal(feature):
        quotes = " | ".join(cite(key) for key in feature["evidenceIds"])
        return f'{feature["label"]} — {quotes or "Missing citation"}'

    signs = [signal(f) for f in features if f["component"] == "signal" and f["pointsAwarded"] > 0]
    routes = [f'{c["kind"]} {c["value"]} — {cite(c["evidence_id"])}' for c in contacts]
    duplicate = {
        other: {"matches": matches, "name": companies[other]["name"],
                "location": companies[other]["location"], "domain": companies[other]["domain"]}
        for other, matches in conflicts(account).items()
    }
    identity = {
        "company_id": account, "company": row["name"], "trade_to_check": stratum(row)[1],
        "location": row["location"], "website": row["website_url"],
        "size_to_check": size.get("value") or row["employee_band"] or "unknown",
        "size_evidence": signal(size) if size.get("evidenceIds") else "",
        "source": row["discovery_source"], "discovery_record": row["discovery_reason"],
        "source_links": "\n".join(s["source_url"] for s in sources),
        "possible_duplicates": "\n".join(
            f'{item["name"]} ({item["location"]}) [{other}] {", ".join(item["matches"])}'
            for other,item in duplicate.items())
    }
    fit = {"contact_and_source": "\n".join(routes), "first_signal": signs[0] if signs else "",
           "second_signal": signs[1] if len(signs)>1 else "",
           "other_signals": "\n".join(signs[2:])}
    details = {"identity": identity, "sources": sources, "contacts": contacts,
               "features": features, "evidence": evidence, "possible_duplicates": duplicate}
    return identity, fit, details


def distribution(rows):
    table = Counter(stratum(r) for r in rows)
    return [{"website": site, "trade": trade, "region": area, "source": source, "n": count}
            for (site, trade, area, source), count in sorted(table.items())]


def audit(snapshot, output):
    if not snapshot.is_file() or Path(str(snapshot)+"-wal").exists():
        raise SystemExit("Use a closed SQLite backup from the isolated native-live driver.")
    before = digest(snapshot)
    uri = snapshot.resolve().as_uri() + "?mode=ro&immutable=1"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        report = collect(db, output)
    if digest(snapshot) != before:
        raise SystemExit("Snapshot changed. Discard these sheets and use an immutable copy.")
    report["snapshotSha256"] = before
    with (output / "metrics.json").open("x", encoding="utf-8") as out:
        json.dump(report, out, indent=2, ensure_ascii=False)
    return report


def collect(db, output):
    db.row_factory = sqlite3.Row
    db.execute("PRAGMA trusted_schema=OFF")
    runs = db.execute("""SELECT r.id,r.query,r.status,r.result_limit,b.json FROM search_runs r
                        JOIN search_briefs b ON b.id=r.brief_id AND b.approved=1""").fetchall()
    if len(runs) != 1 or db.execute("SELECT count(*) FROM search_runs").fetchone()[0] != 1:
        raise SystemExit("Expected one approved search in an isolated snapshot.")
    run = runs[0]["id"]
    plan = json.loads(runs[0]["json"])
    threshold = plan.get("qualificationThreshold", 70)
    cohort = population(db, run, threshold)
    companies = {r["id"]: r for r in cohort}
    if len(companies) != len(cohort):
        raise SystemExit("Repeated account IDs. Inspect the snapshot before drawing a sample.")
    original = [r for r in cohort if not r["related"]]
    eligible = [r for r in original if r["eligible"]]
    sample = draw(original, run)
    # Keep the first ten in the desktop Qualified view before sampling the rest.
    lead = eligible[:10]
    remaining = sorted(eligible[10:], key=lambda r: rank(run, "fit", r["id"]))
    qualified = lead + remaining[:FIT-len(lead)]
    conflicts = index_duplicates(db, cohort)
    output.mkdir(mode=0o700, parents=True, exist_ok=False)
    rows = {}
    with (output / "citations.jsonl").open("x", encoding="utf-8") as out:
        for item in sample + qualified:
            if item["id"] not in rows:
                identity, fit, details = review(db, item, conflicts, companies)
                rows[item["id"]] = (identity, fit)
                print(json.dumps(details, ensure_ascii=False), file=out)
    identity_fields = ["company_id","company","trade_to_check","location","website","size_to_check",
                       "size_evidence","source","discovery_record","source_links","possible_duplicates"]
    verdict = ["verified_identity","verified_trade","verified_us_location","active","unique_operator",
               "observed_size_or_unknown","independent_source","review_date","reviewer","verdict","reason"]
    write_csv(output/"discovery.csv", identity_fields + verdict, [rows[r["id"]][0] for r in sample])
    write_csv(output/"qualification.csv", identity_fields +
              ["contact_and_source","first_signal","second_signal","other_signals",
               "current_verified_route","two_independent_facts"] + verdict,
              [{**rows[r["id"]][0], **rows[r["id"]][1]} for r in qualified])
    report = {
        "review": "Pending independent human review. Counts alone cannot establish an audit result.",
        "instructions": [
            "Audit discovery.csv first, without rank. Keep the original draw and mark unverifiable records as failures.",
            "Check operator identity, current trade, US location, closures and all flagged duplicates against independent sources.",
            "Unknown headcount is allowed as a preference only. Flag confirmed oversized businesses.",
            "For qualification.csv verify each public route and two distinct, current facts tied to the offer.",
            "Repeated wording or two descriptions of one booking action count once. A signal does not establish buying intent.",
            "Do not contact companies. Record the source and reason for each decision."
        ],
        "seed": SEED, "run": run, "query": runs[0]["query"], "geography": plan.get("geography"),
        "threshold":threshold, "status":runs[0]["status"],
        "discovered":len(original), "withWebsite":sum(bool(r["website_url"]) for r in original),
        "checked":sum(r["state"] not in {"discovered","researching","screening"} for r in original),
        "related":len(cohort)-len(original), "qualified":len(eligible),
        "shortlisted":sum(r["result_tier"]=="strong" for r in eligible),
        "sampleMethod":"SHA-256 seed:run:group:identity, proportional systematic draw across trade, state and primary source within website groups. Reserve one row per nonempty website group.",
        "cohortByStratum":distribution(original), "sampleByStratum":distribution(sample),
        "sampleSize":len(sample), "withoutWebsiteInSample":sum(not r["website_url"] for r in sample),
        "discoveryIds":[r["id"] for r in sample], "topTenIds":[r["id"] for r in lead],
        "qualificationIds":[r["id"] for r in qualified],
        "qualifiedReviewOrder":[r["id"] for r in lead+remaining],
        "duplicateFlagsInSample":sum(bool(rows[r["id"]][0]["possible_duplicates"]) for r in sample),
        "targets":{"discovered":2000,"qualified":50,"accuracyDraw":100,"requiredVerified":95}
    }
    if runs[0]["query"] == "I sell an AI receptionist to small businesses like plumbing and HVAC companies":
        report["tradeNameDiagnostic"] = name_screen(original, conflicts)
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("snapshot", type=Path)
    parser.add_argument("--out", type=Path, help="A new private directory alongside the frozen database.")
    args = parser.parse_args()
    os.umask(0o077)
    folder = args.out or args.snapshot.with_suffix(".audit")
    metrics = audit(args.snapshot, folder)
    print(f'Original {metrics["discovered"]}, eligible {metrics["qualified"]}, related {metrics["related"]}.')
    print(f'Independent review pending for {metrics["sampleSize"]} discoveries and {len(metrics["qualificationIds"])} qualified companies in {folder}.')
