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
import tempfile

from audit_snapshot import digest, groups, has_decisions, read_run
from audit_review import REVIEW, ROUTE, COLLISION, identity, require, sheets, validate_reviews
from audit_protocol import attest, driver, inventory, proof_hashes, read
from datetime import datetime, timezone

SEED = 56823
CONFIRMED_SEED = 56824
TARGET = 100
FIT = 60


def normalized(value):
    return "".join(c for c in unicodedata.normalize("NFKD", value or "").lower() if c.isalnum())


def rank(run, group, key, seed=SEED):
    return hashlib.sha256(f"{seed}:{run}:{group}:{key}".encode()).digest()


def stratum(row):
    trade = f'{row["industry"] or ""} {row["discovery_reason"]}'.lower()
    tags = [name for name, word in [("plumbing", "plumb"), ("HVAC", "hvac")] if word in trade]
    pieces = [p.strip() for p in (row["location"] or "").split(",")]
    if pieces[-1].lower() in ("us", "usa", "united states"):
        pieces.pop()
    return (bool(row["website_url"]), "+".join(tags) or row["industry"] or "other",
            (pieces and pieces[-1]) or "unknown", row["discovery_source"])


def draw(rows, run, seed=SEED):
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
        group = sorted(by_site[site], key=lambda r: (stratum(r), rank(run, "within", r["id"], seed)))
        offset = int.from_bytes(rank(run, "offset", int(site), seed), "big") % len(group)
        for i in range(n):
            sample.append(group[(offset + i * len(group)) // n])
    return sorted(sample, key=lambda r: rank(run, "review", r["id"], seed))


def operator_draw(original, run):
    """One seeded location per distinct operator, independent of rank and contactability."""
    operators = defaultdict(list)
    for row in original:
        if row["operator_state"] == "confirmed" and row["operator_id"]:
            operators[row["operator_id"]].append(row)
    choices = [min(rows, key=lambda r: rank(run, "office", r["id"], CONFIRMED_SEED))
               for rows in operators.values()]
    return draw(choices, run, CONFIRMED_SEED)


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
        SELECT id,excerpt,source_url,retrieved_at,quality_flags,retired_at,source_kind,freshness
        FROM evidence WHERE account_id=? ORDER BY retrieved_at DESC,id""", (account,))}
    features = json.loads(row["matched_features_json"])
    size = next((f for f in features if f["ruleId"] == "company_size"), {})
    contacts = [dict(c) for c in db.execute("""
        SELECT id,kind,value,evidence_id FROM contacts WHERE account_id=? ORDER BY kind,value,id""", (account,))]

    observations = []
    if has_decisions(db):
        observations = [dict(o) for o in db.execute("""
            SELECT o.value,o.evidence_id,c.id contact_id,c.kind FROM contact_observations o
              JOIN evidence e ON e.id=o.evidence_id AND e.account_id=o.account_id
              LEFT JOIN contacts c ON c.account_id=o.account_id AND c.value=o.value
            WHERE o.account_id=? AND e.retired_at IS NULL ORDER BY o.value,o.evidence_id""", (account,))]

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
    usable = json.loads(row["usable_json"] or "{}")
    primary = row["primary_contact_id"]
    route_rows = []
    for key in [primary] + sorted(k for k in usable if k != primary):
        contact = next((c for c in contacts if c["id"] == key), {})
        proofs = usable.get(key, [])
        route_rows.append({
            "company_id": account, "operator_id": row["operator_id"],
            "route_id": key, "role": "primary" if key == primary else "alternate",
            "kind": contact.get("kind"), "value": contact.get("value"),
            "location": row["location"], "evidence_ids": json.dumps(proofs),
            "citations": "\n".join(cite(e) for e in proofs)
        })
    routes = [f'{r["role"]} {r["kind"]} {r["value"]} — {r["citations"]}' for r in route_rows]
    if not has_decisions(db):
        routes = [f'unranked {c["kind"]} {c["value"]} — {cite(c["evidence_id"])}' for c in contacts]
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
    fit = {"operator_id": row["operator_id"], "primary_contact_id": primary,
           "contact_and_source": "\n".join(routes), "first_signal": signs[0] if signs else "",
           "second_signal": signs[1] if len(signs)>1 else "",
           "other_signals": "\n".join(signs[2:])}
    details = {"identity": identity, "routes": route_rows, "sources": sources, "contacts": contacts,
               "features": features, "evidence": evidence, "observations": observations, "possible_duplicates": duplicate}
    return identity, fit, details


def distribution(rows):
    table = Counter(stratum(r) for r in rows)
    return [{"website": site, "trade": trade, "region": area, "source": source, "n": count}
            for (site, trade, area, source), count in sorted(table.items())]


def source_counts(original, eligible, confirmed):
    """Concentration of acquisition channels, distinct from a same-input ablation."""
    counts = defaultdict(Counter)
    sources = Counter(row["discovery_source"] for row in original)
    for row in original:
        counts[row["discovery_source"]]["discoveries"] += 1
    for row in eligible:
        counts[row["discovery_source"]]["eligible"] += 1
    operators = defaultdict(set)
    for row in original:
        if row["id"] in confirmed:
            operators[row["discovery_source"]].add(confirmed[row["id"]])
    for source in sources:
        counts[source]["confirmed"] = len(operators[source])
    dominant = max(sources, key=lambda s: (len(operators[s]), sources[s], s), default=None)
    return {"byAcquisitionSource": dict(counts), "largestByConfirmed": dominant,
            "withoutLargest": {
                "discovered": sum(n for source, n in sources.items() if source != dominant),
                "confirmed": len(set().union(*(v for k, v in operators.items() if k != dominant))),
                "eligible": sum(r["discovery_source"] != dominant for r in eligible)}}


def audit(snapshot, output):
    if not snapshot.is_file() or Path(str(snapshot)+"-wal").exists():
        raise SystemExit("Use a closed SQLite backup from the isolated native-live driver.")
    before = digest(snapshot)
    sidecar = snapshot.with_suffix(".json")
    meta = json.loads(sidecar.read_text()) if sidecar.is_file() else {}
    if meta and meta.get("snapshotSha256") != before:
        raise SystemExit("Snapshot hash mismatch against the driver record.")
    milestone = "early" if snapshot.stem.endswith("early") else (
        "release" if snapshot.stem.endswith("checkpoint") else "diagnostic")
    uri = snapshot.resolve().as_uri() + "?mode=ro&immutable=1"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        # The baseline driver called the 2,000 / 50 milestone checkpoint.
        if milestone == "release" and not has_decisions(db):
            milestone = "early"
        report = collect(db, output, milestone)
    if digest(snapshot) != before:
        raise SystemExit("Snapshot changed during review preparation.")
    report.update(snapshotSha256=before, capturedAt=meta.get("capturedAt"),
                  sameTotals=meta.get("sameTotals"), sameOrder=meta.get("sameOrder"), milestone=milestone,
                  driverSha256=digest(sidecar) if meta else None)
    with (output / "metrics.json").open("x", encoding="utf-8") as out:
        json.dump(report, out, indent=2, ensure_ascii=False)
    return report


def collect(db, output, milestone):
    record, plan, cohort = read_run(db)
    run = record["id"]
    original, eligible, counts = groups(db, cohort)
    companies = {r["id"]: r for r in cohort}
    sample = draw(original, run)
    operator_sample = operator_draw(original, run)
    lead = [r for r in eligible if r["result_tier"] == "strong"]
    if len(lead) > min(10, record["result_limit"]):
        raise SystemExit("Shortlist exceeds its approved capacity.")
    rest = sorted((r for r in eligible if r["result_tier"] != "strong"),
                  key=lambda r: rank(run, "fit", r["id"]))
    qualified = (lead + rest)[:50 if milestone == "early" else FIT]
    conflicts = index_duplicates(db, cohort)
    output.mkdir(mode=0o700, parents=True, exist_ok=False)
    rows = {}
    with (output / "citations.jsonl").open("x", encoding="utf-8") as out:
        for item in sample + operator_sample + qualified:
            if item["id"] not in rows:
                rows[item["id"]] = review(db, item, conflicts, companies)
                print(json.dumps(rows[item["id"]][2], ensure_ascii=False), file=out)
    identity = ["company_id", "company", "trade_to_check", "location", "website", "source",
                "discovery_record", "source_links", "possible_duplicates"]
    # Only distribute the blind sheets and pool.csv to the initial reviewer. Size
    # cues, app verdicts, grouping, usable contacts and fit citations stay hidden.
    write_csv(output/"pool.csv", ["id", "name", "domain", "location"],
              [{k: r[k] for k in ("id", "name", "domain", "location")}
               for r in sorted(cohort, key=lambda r: r["id"])])
    write_csv(output/"discovery.csv", identity + ["published_routes"] + REVIEW,
              [{k: rows[r["id"]][0][k] for k in identity} for r in sample])
    write_csv(output/"confirmed.csv", identity + REVIEW,
              [{k: rows[r["id"]][0][k] for k in identity} for r in operator_sample])
    write_csv(output/"qualification.csv", identity + ["size_to_check", "size_evidence",
              "operator_id", "primary_contact_id", "contact_and_source", "first_signal",
              "second_signal", "other_signals", "fact_one", "fact_two"] + REVIEW,
              [{**rows[r["id"]][0], **rows[r["id"]][1]} for r in qualified])
    route_fields = ["company_id", "operator_id", "route_id", "role", "kind",
                    "value", "location", "evidence_ids", "citations"] + ROUTE
    write_csv(output/"routes.csv", route_fields,
              [route for r in qualified for route in rows[r["id"]][2]["routes"]])
    scored = {r["id"] for r in qualified}
    write_csv(output/"recovery.csv", route_fields,
              [route for r in sample if r["id"] not in scored
               for route in rows[r["id"]][2]["routes"] if route["route_id"]])
    confirmed = {r["id"]: r["operator_id"] for r in original if r["operator_state"] == "confirmed"
                 and r["operator_id"]}
    collisions = []
    for a in sorted(confirmed):
        for b, reasons in conflicts(a).items():
            if b in confirmed and a < b and confirmed[a] != confirmed[b]:
                collisions.append({"left": a, "right": b, "reason_flags": ",".join(reasons)})
    write_csv(output/"collisions.csv", ["left", "right", "reason_flags"] + COLLISION, collisions)
    report = {
        "review": "Pending independent human review. Counts alone cannot establish an audit result.",
        "instructions": [
            "Distribute discovery.csv and confirmed.csv separately with neutral names and pool.csv for blind review. Keep every row in order.",
            "Enter yes, no or unknown for checks. Use headcount, range (11-50), lower bound (51+) or unknown. Record a stable true_operator key.",
            "Enter supported, fail or unresolved, an ISO date, reviewer, URL and reason. Use another reviewer for disputes.",
            "published_routes: JSON list of {value,location,purpose,source} for each eligible route. Keep phone extensions. Match office and contact kind exactly. Use [] or blocked if none or inaccessible.",
            "Lock blind sheets with --lock-inventory before revealing qualification.csv, routes.csv, recovery.csv and collisions.csv. Copy two distinct shown fact labels into fact_one and fact_two.",
            "On routes use yes/no/unknown for all checks. Missing primaries and unsupported alternates fail.",
            "For cross-operator collisions enter same, distinct or unresolved. Never call, email or submit forms."
        ],
        "seed": SEED, "run": run, "query": record["query"], "geography": plan.get("geography"),
        "confirmedSeed": CONFIRMED_SEED, "confirmedIds": [r["id"] for r in operator_sample],
        "confirmedByStratum": distribution(operator_sample),
        "sourceConcentration": source_counts(original, eligible, confirmed) if has_decisions(db) else None,
        "threshold": plan.get("qualificationThreshold", 70), "band": plan.get("qualityBand", 4),
        "limit": record["result_limit"], "status": record["status"],
        "discovered": len(original), "withWebsite": sum(bool(r["website_url"]) for r in original),
        "checked": counts["checked"], "confirmed": counts["confirmed"],
        "related": len(cohort)-len(original), "qualified": len(eligible), "shortlisted": len(lead),
        "sampleMethod": "Seeded proportional systematic draw by site, trade, state and source.",
        "cohortByStratum": distribution(original), "sampleByStratum": distribution(sample),
        "sampleSize": len(sample), "withoutWebsiteInSample": sum(not r["website_url"] for r in sample),
        "discoveryIds": [r["id"] for r in sample], "topTenIds": [r["id"] for r in lead],
        "qualificationIds": [r["id"] for r in qualified],
        "qualifiedReviewOrder": [r["id"] for r in lead+rest],
        "qualifiedDisplayOrder": [r["id"] for r in eligible],
        "qualifiedOperators": [r["operator_id"] for r in lead+rest],
        "collisionCount": len(collisions), "confirmedByAccount": confirmed,
        "duplicateFlagsInSample": sum(bool(rows[r["id"]][0]["possible_duplicates"]) for r in sample),
        "targets": {"confirmed": 2000, "fit": 50, "accuracyDraw": 100, "requiredVerified": 95,
                    "primaryPercent": 95, "allUsablePercent": 95, "minimumObservations": 50}
    }
    if record["query"] == "I sell an AI receptionist to small businesses like plumbing and HVAC companies":
        report["tradeNameDiagnostic"] = name_screen(original, conflicts)
    return report


def validate(snapshot, output, release=None, lock=False):
    # Reconstruct every immutable field from the database. Never trust the
    # mutable answer sheets or an order copied from somebody else's run.
    with tempfile.TemporaryDirectory() as folder:
        reference = Path(folder)/"reference"
        expected = audit(snapshot, reference)
        if json.loads((output/"metrics.json").read_text()) != expected:
            raise ValueError("Snapshot hash, protocol or frozen IDs changed")
        if lock:
            now = datetime.now(timezone.utc)
            for filename in ("discovery.csv", "confirmed.csv"):
                for row in sheets(reference, output, filename, REVIEW + ["published_routes"]):
                    identity(row, now)
                    if filename == "discovery.csv":
                        require(row["published_routes"] == "blocked" or
                                isinstance(json.loads(row["published_routes"]), list), "Inventory required")
            return {"inventoryLocked": inventory(output, write=True)}
        result = validate_reviews(reference, output, expected)
        result["gates"].update(driver(snapshot, expected))
        result["gates"]["blindInventory"] = inventory(output)
        if release:
            attest(snapshot, output, result, release, validate)
        result["auditPassed"] = all(result["gates"].values())
        return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("snapshot", type=Path)
    parser.add_argument("--out", type=Path, help="Private directory alongside the frozen database.")
    actions = parser.add_mutually_exclusive_group()
    actions.add_argument("--validate", action="store_true", help="Validate completed independent sheets.")
    actions.add_argument("--lock-inventory", action="store_true", help="Seal both blind sheets before unblinding.")
    actions.add_argument("--proof-hashes", type=Path, help="Print digests of both reviews and private release exhibits.")
    parser.add_argument("--release", type=Path, help="With --validate, check the proof directory described by audit_protocol.py.")
    args = parser.parse_args()
    os.umask(0o077)
    folder = args.out or args.snapshot.with_suffix(".audit")
    if args.release and not args.validate:
        parser.error("--release requires --validate")
    if args.validate or args.lock_inventory or args.proof_hashes:
        try:
            if args.proof_hashes:
                proof = read(args.proof_hashes / "proof.json")
                repeat_output = (args.proof_hashes / proof["repeat"]).with_suffix(".audit")
                result = proof_hashes(folder, repeat_output, args.proof_hashes)
            else:
                result = validate(args.snapshot, folder, args.release, args.lock_inventory)
            print(json.dumps(result, indent=2))
            if args.release and not result["auditPassed"]:
                raise SystemExit(1)
        except (ValueError, TypeError, KeyError, OSError, sqlite3.Error) as exc:
            raise SystemExit(str(exc))
    else:
        metrics = audit(args.snapshot, folder)
        print(f'Original {metrics["discovered"]}, confirmed {metrics["confirmed"]}, eligible {metrics["qualified"]}, related {metrics["related"]}.')
        print(f'Independent review pending for {metrics["sampleSize"]} discoveries, {len(metrics["confirmedIds"])} confirmed and {len(metrics["qualificationIds"])} qualified companies in {folder}.')
