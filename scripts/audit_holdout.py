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
from audit_review import require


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
        references = set(truth["routes"])
        eligible.update(references)
        extracted.update(references.intersection(app["extracted"]))
        usable.update(references.intersection(app["usable"]))
        wrong_routes += len(set(app["usable"]) - references)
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
            "coveragePassed": original <= recovered and not any(after[k] for k in
                ("falseAcceptances", "wrongRoutes", "falseMerges", "falseSplits")),
            "contactPassed": (old <= new and (len(new) > len(old) or len(old) == before["eligibleRoutes"]))
                             if before["eligibleRoutes"] else None
        }
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("answers", "baseline", "candidate"):
        parser.add_argument(name, type=Path)
    files = vars(parser.parse_args())
    result = compare(**{k: load(path) for k, path in files.items()})
    print(json.dumps({"hashes": {k: digest(path) for k, path in files.items()},
                      "markets": result}, indent=2))
