"""Compare two sealed native snapshots without exporting businesses or contacts.

The per-source counterfactual removes membership links only. It cannot reproduce
how a fresh qualification would change if a provider's evidence were unavailable.
"""
import argparse
from collections import Counter, defaultdict
from contextlib import closing
from hashlib import sha256
import json
from pathlib import Path
import sqlite3

from audit_snapshot import digest, groups, read_run


def source_inventory(path):
    expected = json.loads(path.with_suffix(".json").read_text(encoding="utf-8"))["snapshotSha256"]
    if Path(str(path) + "-wal").exists() or digest(path) != expected:
        raise ValueError("Use a sealed native snapshot with a matching checksum and no WAL")
    records = defaultdict(set)
    sources = defaultdict(set)
    uri = path.resolve().as_uri() + "?mode=ro&immutable=1"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        run, plan, rows = read_run(db)
        originals, _, counts = groups(db, rows)
        for account, source, key, data in db.execute(
                "SELECT account_id,source,record_key,details_json FROM business_observations"):
            records[(source, key, sha256(data.encode()).digest())].add(account)
            sources[account].add(source)
        drop_one = {}
        for source in sorted({source for source, _, _ in records}):
            linked = {r["id"] for r in originals if source in sources[r["id"]]}
            only = {k for k in linked if sources[k] == {source}}
            remaining = [r for r in originals if r["id"] not in only]
            _, _, rest = groups(db, remaining)
            drop_one[source] = dict(linked=len(linked), overlap=len(linked - only),
                                    exclusive=len(only), withoutExclusive=rest)
    if digest(path) != expected:
        raise ValueError("Snapshot changed during comparison")
    scope = (run["query"], plan.get("geography"))
    report = dict(snapshotSha256=expected, original=counts, records=len(records),
                  missingSourceLinks=sum(not sources[r["id"]] for r in rows),
                  linkedToMultipleAccounts=sum(len(ids) > 1 for ids in records.values()),
                  sources=drop_one)
    return scope, report, records


def compare_sources(before, after):
    old_scope, baseline, old = source_inventory(before)
    scope, candidate, new = source_inventory(after)
    if old_scope != scope:
        raise ValueError("Comparison requires the same offer and geography")
    common = old.keys() & new.keys()
    return dict(baseline=baseline, candidate=candidate, identicalRecords=len(common),
                identicalBySource=Counter(k[0] for k in common),
                baselineOnly=len(old) - len(common), candidateOnly=len(new) - len(common),
                warning="Different source ranges can cause missing rows. Membership counts "
                        "reuse saved decisions and cannot establish accuracy or net recovery.")


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("baseline", type=Path)
    args.add_argument("candidate", type=Path)
    options = args.parse_args()
    print(json.dumps(compare_sources(options.baseline, options.candidate), indent=2, sort_keys=True))
