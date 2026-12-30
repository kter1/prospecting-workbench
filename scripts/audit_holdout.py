"""Compare two private exports on an independently frozen roster.

Each JSON line needs case, market and inputSha256. The answer key adds
expected (bool), operator (identity key) and routes (list of route keys).
Each build export adds found, excluded, group, extracted and usable. Include
an explicit negative row for a missing record. Scope route keys by operator,
office, purpose and exact address or normalized phone with extension.
No roster, business names or routes are printed or passed to the app.
"""
import argparse
from collections import defaultdict
import json
from pathlib import Path
import re

from audit_snapshot import digest
from audit_review import public_url, require, scoped_key


def load(path):
    cases = {}
    for row in map(json.loads, path.read_text().splitlines()):
        key = row["case"]
        require(key and key not in cases and re.fullmatch("[a-fA-F0-9]{64}", row["inputSha256"]),
                "Missing, repeated or unhashed case")
        cases[key] = row
    require(cases, "No held-out records")
    return cases


def tally(keys, answers, observations):
    eligible, recovered, extracted, usable = set(), set(), set(), set()
    grouped, split = defaultdict(set), defaultdict(set)
    expected = excluded = false_positives = wrong_routes = 0
    for key in keys:
        truth, app = answers[key], observations[key]
        require((truth["inputSha256"], truth["market"]) == (app["inputSha256"], app["market"]),
                "Held-out input changed")
        require(all(type(x) is bool for x in (truth["expected"], app["found"], app["excluded"]))
                and all(isinstance(ls, list) and all(isinstance(v, str) and v for v in ls)
                        for ls in (truth["routes"], app["extracted"], app["usable"])),
                "Invalid held-out answers")
        accepted = app["found"] and not app["excluded"]
        require(not app["usable"] or (accepted and set(app["usable"]) <= set(app["extracted"])),
                "Usable contact without extraction or eligible listing")
        operator = truth["operator"]
        if truth["expected"]:
            expected += 1
            excluded += int(app["excluded"])
            if accepted:
                require(app["group"] and operator, "Missing operator or grouping key")
                recovered.add(key)
                grouped[app["group"]].add(operator)
                split[operator].add(app["group"])
        else:
            false_positives += int(accepted)
        require(truth["expected"] or not truth["routes"], "Negative control cannot grant routes")
        references = {(key, route) for route in truth["routes"]}
        eligible.update(references)
        extracted.update(references.intersection((key, route) for route in app["extracted"]))
        usable.update(references.intersection((key, route) for route in app["usable"]))
        wrong_routes += len(set(app["usable"]) - set(truth["routes"]))
    return {
        "expected": expected, "recovered": len(recovered), "wronglyExcluded": excluded,
        "falseAcceptances": false_positives, "wrongRoutes": wrong_routes,
        "falseMerges": sum(len(v) > 1 for v in grouped.values()),
        "falseSplits": sum(len(v) > 1 for v in split.values()),
        "eligibleRoutes": len(eligible), "extracted": len(extracted), "usable": len(usable),
        "recovery": len(usable) / len(eligible) if eligible else None
    }, recovered, usable


def compare(answers, baseline, candidate):
    require(answers.keys() == baseline.keys() == candidate.keys(), "Missing or substituted cases")
    markets = defaultdict(set)
    for key, truth in answers.items():
        markets[truth["market"]].add(key)
    result = {}
    for market, keys in markets.items():
        before, original, old = tally(keys, answers, baseline)
        after, recovered, new = tally(keys, answers, candidate)
        result[market] = {
            "before": before, "after": after, "lostListings": len(original - recovered),
            "lostRoutes": len(old - new),
            "blocked": sum(candidate[k].get("blocked") is True for k in keys),
            "coveragePassed": bool(recovered) and original <= recovered and not any(after[k] for k in
                ("falseAcceptances", "wrongRoutes", "falseMerges", "falseSplits")),
            "contactPassed": (old <= new and (len(new) > len(old) or len(old) == before["eligibleRoutes"]))
                             if before["eligibleRoutes"] else None
        }
    return result


def complete_panel(answers, result):
    """Every region and both market sizes must contribute independent operators."""
    required = {(region, kind) for region in ("Northeast", "Midwest", "South", "West")
                for kind in ("urban", "small")} | {("sealed", "offer")}
    markets = defaultdict(list)
    for row in answers.values():
        markets[row["market"]].append(row)
    if len(markets) != len(required) or markets.keys() != result.keys():
        return False
    seen = set()
    no_registry = no_site = False
    for market, cases in markets.items():
        strata = {(r["region"], r["kind"]) for r in cases}
        if len(strata) != 1 or not strata <= required or strata & seen:
            return False
        seen |= strata
        positives = {r["operator"] for r in cases if r["expected"]}
        negatives = {r["operator"] for r in cases if not r["expected"]}
        score = result[market]
        if (len(positives) < 10 or not negatives or positives & negatives
                or score["coveragePassed"] is not True or score["contactPassed"] is not True):
            return False
        if ("sealed", "offer") not in strata:
            no_registry |= all(r.get("registry") is False for r in cases)
            no_site |= any(r.get("site") is False and r["expected"] for r in cases)
    return seen == required and no_registry and no_site


def score_panel(cases, answers, baseline, candidate, build):
    """Release comparisons use structured contacts. Bare string keys are diagnostic only."""
    require(cases.keys() == answers.keys() == baseline.keys() == candidate.keys(),
            "Incomplete panel or changed roster")
    for key, truth in answers.items():
        case = cases[key]
        require(all(case[k] == truth[k] for k in ("market", "region", "kind", "recordSha256", "expected")),
                "Substituted market or control")
        require(type(truth["site"]) is bool and type(truth["registry"]) is bool
                and truth["operator"].strip() and public_url(truth["source"])
                and truth["reviewer"].strip() and truth["disputed"] is False,
                "Unreviewed holdout")
        require(candidate[key]["binarySha256"] == build and baseline[key]["binarySha256"] != build,
                "Comparison used the wrong build")
        for item, fields in ((truth, ["routes"]), (baseline[key], ["extracted", "usable"]),
                             (candidate[key], ["extracted", "usable"])):
            if item is not truth:
                require(type(item["blocked"]) is bool, "Missing blocked-page status")
            for field in fields:
                encoded = []
                for route in item[field]:
                    require(isinstance(route, dict), "Use structured routes for release")
                    if item is truth:
                        require(route["operator"] == truth["operator"] and public_url(route["source"]),
                                "Wrong operator or missing route citation")
                    encoded.append(json.dumps(scoped_key(route["operator"], route["location"],
                                                         route["purpose"], route["value"],
                                                         route.get("extension", ""))))
                item[field] = encoded
    scores = compare(answers, baseline, candidate)
    pooled, _, _ = tally(answers, answers, candidate)
    passed = complete_panel(answers, scores) and not (pooled["falseMerges"] or pooled["falseSplits"])
    return scores, passed


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("answers", "baseline", "candidate"):
        parser.add_argument(name, type=Path)
    files = vars(parser.parse_args())
    result = compare(**{k: load(path) for k, path in files.items()})
    print(json.dumps({"hashes": {k: digest(path) for k, path in files.items()},
                      "markets": result}, indent=2))
