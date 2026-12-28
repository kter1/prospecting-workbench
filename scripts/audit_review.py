"""Validate private independent reviews against regenerated, immutable answers."""
from collections import Counter, defaultdict
import csv
from datetime import date, datetime, timedelta, timezone
import json
import re
from urllib.parse import urlsplit

NOTES = ["independent_source", "review_date", "reviewer", "disputed", "second_reviewer", "verdict", "reason"]
IDENTITY = ["verified_identity", "verified_trade", "verified_us_location", "active", "unique_operator"]
REVIEW = IDENTITY + ["observed_size_or_unknown", "true_operator"] + NOTES
ROUTE = ["exact_value_and_extension", "right_operator", "right_location", "right_purpose",
         "current_publication", "independent_origins_if_required"] + NOTES
COLLISION = NOTES


def require(check, reason):
    if not check:
        raise ValueError(reason)


def sheets(reference, output, name, mutable):
    def read(folder):
        with (folder / name).open(encoding="utf-8-sig", newline="") as file:
            rows = csv.DictReader(file)
            return rows.fieldnames, list(rows)

    fields, frozen = read(reference)
    headers, filled = read(output)
    require(headers == fields and len(filled) == len(frozen), f"{name}: missing or extra reviews")
    for n, (old, new) in enumerate(zip(frozen, filled), 1):
        require(set(new) == set(fields) and all(new[k] is not None for k in fields)
                and all(new[k] == old[k] for k in fields if k not in mutable),
                f"{name} row {n}: substituted, duplicated, reordered or altered record")
    return filled


def public_url(value):
    url = urlsplit(value)
    return url.scheme in ("http", "https") and url.hostname and not url.username


def decision(row, now, collision=False):
    verdict = row["verdict"]
    choices = ("same", "distinct", "unresolved") if collision else ("supported", "fail", "unresolved")
    require(verdict in choices, "Missing or invalid verdict")
    require(row["reason"].strip() and row["reviewer"].strip(), "Reviewer and reason required")
    if verdict != "unresolved":
        require(public_url(row["independent_source"]), "Public source required")
    reviewed = date.fromisoformat(row["review_date"])
    require(now.date() - timedelta(days=30) <= reviewed <= now.date(), "Stale or future review")
    require(row["disputed"] in ("yes", "no"), "Record dispute status")
    if row["disputed"] == "yes":
        require(row["second_reviewer"].strip() and
                row["reviewer"].strip().casefold() != row["second_reviewer"].strip().casefold(),
                "Independent second reviewer required")
    return verdict == "supported"


def identity(row, now):
    supported = decision(row, now)
    require(all(row[k] in ("yes", "no", "unknown") for k in IDENTITY), "Missing identity check")
    size = row["observed_size_or_unknown"]
    require(size == "unknown" or size.isdecimal(), "Use a numeric headcount or unknown")
    if supported:
        require(row["true_operator"].strip() and all(row[k] == "yes" for k in IDENTITY)
                and (size == "unknown" or int(size) <= 50), "Unsupported identity or oversized employer")
    return supported


def fresh(e, when):
    require(e and public_url(e["source_url"]) and e["excerpt"].strip(), "Missing displayed evidence")
    retrieved = datetime.fromisoformat(e["retrieved_at"].replace("Z", "+00:00"))
    for flag in json.loads(e["quality_flags"]):
        if flag.startswith("expires="):
            expiry = datetime.fromisoformat(flag.split("=", 1)[1].replace("Z", "+00:00"))
            require(expiry.tzinfo and expiry > when, "Expired source")
    require(retrieved.tzinfo and not e["retired_at"] and e["freshness"] in ("fresh", "current")
            and not set(json.loads(e["quality_flags"])).intersection({"stale", "contradictory", "retired"})
            and when - timedelta(days=30) <= retrieved <= when, "Stale or withdrawn citation")


def facts(row, record, when):
    chosen = [row[k].strip() for k in ("fact_one", "fact_two")]
    labels = {re.sub(r"\W+", "", value.casefold()) for value in chosen}
    require(len(labels) == 2 and "" not in labels, "Missing or repeated fit fact")
    signals = {f["label"]: f for f in record["features"]
               if f["component"] == "signal" and f["pointsAwarded"] > 0}
    rules = set()
    for label in chosen:
        feature = signals.get(label)
        require(feature and feature["evidenceIds"], "Fact was not cited in the app")
        rules.add(feature["ruleId"])
        for key in feature["evidenceIds"]:
            fresh(record["evidence"].get(key), when)
    require(len(rules) == 2, "Repeated fit rule")


def route_result(row, record, when, now):
    ok = decision(row, now)
    checks = ROUTE[:-len(NOTES)]
    require(all(row[k] in ("yes", "no", "unknown") for k in checks), "Missing route check")
    if not ok:
        return False
    ids = json.loads(row["evidence_ids"])
    require(row["route_id"] and row["value"] and ids and all(row[k] == "yes" for k in checks),
            "Unverified primary or alternate")
    origins, offices = set(), set()
    for key in ids:
        item = record["evidence"].get(key)
        fresh(item, when)
        if not record["identity"]["website"]:
            flags = dict(flag.split("=", 1) for flag in json.loads(item["quality_flags"]) if "=" in flag)
            require(item["source_kind"] == "verified_phone_record" and flags.get("origin")
                    and flags.get("operator") == row["company_id"] and flags.get("location")
                    and route_key(flags.get("phone", "")) == route_key(row["value"]),
                    "Wrong operator, office or phone in site-less citation")
            origins.add(flags["origin"].casefold())
            offices.add(flags["location"])
    if not record["identity"]["website"]:
        require(len(origins) >= 2 and len(offices) == 1, "Two independent phone sources required")
    return True


def route_key(raw):
    if "@" in raw:
        return ("email", raw.strip())
    digits = re.sub(r"\D", "", raw)
    require(len(digits) >= 10, "Invalid phone in blind route inventory")
    return ("phone", digits[1:] if len(digits) >= 11 and digits[0] == "1" else digits)


def recovery(rows, records):
    # Each reviewer lists eligible public routes before seeing the app's choices.
    counts = defaultdict(Counter)
    all_keys = set()
    served = set()
    for row in rows:
        record = records[row["company_id"]]
        bucket = "site" if row["website"] else "noSite"
        firms = counts[bucket]
        firms["reviewed"] += 1
        if row["published_routes"] == "blocked":
            firms["blocked"] += 1
            continue
        inventory = json.loads(row["published_routes"])
        require(isinstance(inventory, list), "Blind public route list required")
        extracted = {route_key(c["value"]) for c in record["contacts"] + record["observations"]}
        usable = {route_key(c["value"]) for c in record["routes"] if c["value"] and c["citations"]}
        for item in inventory:
            require(isinstance(item, dict) and all(isinstance(item.get(k), str) and item[k].strip()
                    for k in ("value", "location", "purpose", "source")) and public_url(item["source"]),
                    "Public route inventory lacks source, location or purpose")
            key = route_key(item["value"])
            operator = row["true_operator"].strip().casefold()
            require(operator, "Public routes require an operator key")
            unique = (operator, key, item["location"].casefold(), item["purpose"].casefold())
            if unique in all_keys:
                continue
            all_keys.add(unique)
            group = counts[bucket + "." + key[0]]
            group["eligible"] += 1
            group["extracted"] += int(key in extracted)
            group["confirmed"] += int(key in usable)
            group["missed"] += int(key not in usable)
            if key in usable and operator not in served:
                firms["operatorsWithCorrectRoute"] += 1
                served.add(operator)
    for site in ("site", "noSite"):
        for kind in ("phone", "email"):
            group = counts[site + "." + kind]
            group["recovery"] = group["confirmed"] / group["eligible"] if group["eligible"] else None
    return dict(counts)


def validate_reviews(reference, output, report):
    now = datetime.now(timezone.utc)
    at = datetime.fromisoformat(report["capturedAt"]) if report["capturedAt"] else now
    for name in ("citations.jsonl", "pool.csv"):
        require((reference/name).read_bytes() == (output/name).read_bytes(), "Frozen evidence changed")
    records = {r["identity"]["company_id"]: r for r in
               map(json.loads, (reference/"citations.jsonl").read_text().splitlines())}
    discovery = sheets(reference, output, "discovery.csv", REVIEW + ["published_routes"])
    qualified = sheets(reference, output, "qualification.csv", REVIEW + ["fact_one", "fact_two"])
    routes = sheets(reference, output, "routes.csv", ROUTE)
    collisions = sheets(reference, output, "collisions.csv", COLLISION)
    primary = {}
    usable = []
    for row in routes:
        key = row["company_id"]
        valid = route_result(row, records[key], at, now)
        if row["role"] == "primary":
            primary[key] = valid
        if row["route_id"]:
            usable.append(valid)

    verdicts = {}
    errors = Counter()
    breakdown = defaultdict(Counter)
    for name, rows in (("discovery", discovery), ("fit", qualified)):
        seen = set()
        outcomes = []
        for row in rows:
            valid = identity(row, now)
            key = row["company_id"]
            operator = row["true_operator"].strip().casefold()
            if valid and name == "fit":
                require(primary[key], "Another route cannot rescue the primary")
                facts(row, records[key], at)
            if valid:
                require(operator not in seen, "Duplicate supported operator")
                seen.add(operator)
            else:
                errors[name + "." + row["verdict"]] += 1
            outcomes.append(valid)
            if name == "discovery":
                for label in ("site" if row["website"] else "noSite", row["trade_to_check"]):
                    breakdown[label]["draw"] += 1
                    breakdown[label]["supported"] += int(valid)
                for k in IDENTITY:
                    errors[k] += int(row[k] != "yes")
        verdicts[name] = outcomes

    confirmed = report["confirmedByAccount"]
    parents = {k: k for k in confirmed.values()}

    def root(k):
        while parents[k] != k:
            k = parents[k]
        return k

    unresolved = 0
    for r in collisions:
        decision(r, now, collision=True)
        if r["verdict"] == "same":
            parents[root(confirmed[r["left"]])] = root(confirmed[r["right"]])
        unresolved += int(r["verdict"] == "unresolved")
    excluded = {root(confirmed[r["company_id"]]) for r in discovery + qualified
                if r["company_id"] in confirmed and
                (any(r[k] == "no" for k in IDENTITY[:-1]) or
                 (r["observed_size_or_unknown"].isdigit() and int(r["observed_size_or_unknown"]) > 50))}
    corrected = len({root(k) for k in parents} - excluded) if report["confirmed"] is not None else None
    good = sum(verdicts["discovery"])
    fit = verdicts["fit"]
    lead = fit[:report["shortlisted"]]
    gates = {
        "protocol": (report["threshold"] == 70 and report["limit"] == 10 and report["band"] == 4
                     and report["geography"] == "United States" and report["query"] ==
                     "I sell an AI receptionist to small businesses like plumbing and HVAC companies"),
        "releaseSnapshot": report["milestone"] == "release" and report["sameTotals"] is True
                           and report["sameOrder"] is not False
                           and (report["status"] == "complete" or
                                ((report["confirmed"] or 0) >= 2000 and report["qualified"] >= 60)),
        "volume": (corrected or 0) >= 2000 and not unresolved,
        "accuracy": good >= 95 and len(discovery) == 100,
        "fit": sum(fit) >= 50,
        "shortlist": bool(lead) and all(lead),
        "primary": len(primary) >= 50 and sum(primary.values())*100 >= 95*len(primary),
        "allUsable": len(usable) >= 50 and sum(usable)*100 >= 95*len(usable)
    }
    return {
        "gates": gates, "auditPassed": all(gates.values()), "correctedAppCount": corrected,
        "unresolvedCollisions": unresolved, "discovery": [good, len(discovery)],
        "fit": [sum(fit), len(fit)], "first50": [sum(fit[:50]), len(fit[:50])],
        "shortlistSupported": [sum(lead), len(lead)], "filled": [len(lead), 10],
        "primary": [sum(primary.values()), len(primary)] if report["confirmed"] is not None else None,
        "allUsable": [sum(usable), len(usable)] if report["confirmed"] is not None else None,
        "errors": errors, "breakdown": dict(breakdown),
        "unknownHeadcount": sum(r["observed_size_or_unknown"] == "unknown" for r in discovery),
        "contactRecovery": recovery(discovery, records)
    }
