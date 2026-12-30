"""Independent release proof for audit-discovery.py. Missing proof is diagnostic.

--release DIR points to private files, never to application inputs. Paths below
are relative to DIR. The root proof.json contains repeat (second checkpoint
path), archive and restored (separate pre-migration copies), panel (the locked
roster directory), reviewer, date (ISO), independentHuman, unresolvedDisputes,
baselineSha256, candidateSha256, baselineSnapshot (frozen SQLite input),
baselineSnapshotSha256, blindReviewBeforeReveal, completeSourceInputs,
noSeedOrOutreach, preChangeCheckoutRestored and hashes. A person must attest
after both blind reviews. hashes covers all the files printed by --proof-hashes.

For both trials finish discovery.csv and confirmed.csv first, then use
--lock-inventory before reviewing the remaining sheets. Files in DIR:
* answers.jsonl, baseline.jsonl, candidate.jsonl use audit_holdout.score_panel.
  Each answer identifies the locked case, recordSha256, region, kind, market,
  inputSha256, expected, operator, reviewer, source, disputed, site and registry.
  Each export adds binarySha256 and blocked. Routes are objects with operator,
  location, purpose, value and (for answers) public source.
* source-before.jsonl and source-after.jsonl use reconcile() below. Include every
  input, even rejected and failed records. Both require binarySha256 and
  account, with provider and record matching business_observations.
* cross.jsonl uses the six named cohorts plus unseen, with human-scored totals.
  Each row names its native snapshot.sqlite3 in snapshot, relative to DIR.
  Keep its manifest.json and snapshot.json alongside the database.
* no-site.jsonl covers the 30 frozen IDs with observed outcome and source URLs.
* gains.jsonl describes ablations in at least two non-Washington jurisdictions.
Do not put these files, review sheets, or answers in source control.
"""
from collections import Counter
from contextlib import closing
from datetime import date, datetime, timedelta, timezone
import json
from pathlib import Path
import re
import shutil
import sqlite3
import tempfile

from audit_holdout import load, score_panel
from audit_review import TRADES_QUERY, public_url, require
from audit_snapshot import describe, digest

BLIND = ("metrics.json", "discovery.csv", "confirmed.csv", "pool.csv")
SHEETS = BLIND + ("inventory.lock", "qualification.csv", "routes.csv", "recovery.csv",
                  "collisions.csv", "citations.jsonl")
EXHIBITS = ("answers", "baseline", "candidate", "source-before", "source-after",
            "cross", "no-site", "gains")


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def lines(path):
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]


def valid_hash(value):
    return isinstance(value, str) and bool(re.fullmatch("[a-f0-9]{64}", value))


def inventory(output, write=False):
    path = output / "inventory.lock"
    hashes = {f: digest(output / f) for f in BLIND}
    if write:
        with path.open("x") as fp:
            json.dump(hashes, fp, sort_keys=True)
        path.chmod(0o400)
    return path.is_file() and read(path) == hashes


def milestones(early, checkpoint):
    return (all(m.get("sameOrder") is True and m.get("sameTotals") is True
                for m in (early, checkpoint))
            and early["run"] == checkpoint["run"]
            and early["counts"]["candidates"] >= 2000 and early["counts"]["qualified"] >= 50
            and checkpoint["counts"]["confirmed"] >= 2000
            and checkpoint["counts"]["qualified"] >= (50 if checkpoint["status"] == "complete" else 60))


def restart_events(events, run):
    """Two separate quits during active work, then successful resume of this run."""
    selected = [(e.get("phase"), e["event"]) for e in events]
    keys = [("import", "approve"), ("import", "opened"), ("import", "quit-import"),
            ("research", "opened"), ("research", "quit-research"), ("resume", "opened"),
            ("resume", "early"), ("resume", "checkpoint"), ("resume", "saved-rank-11"),
            ("resume", "desktop-checkpoint")]
    if (any(selected.count(pair) != 1 for pair in keys)
            or any(e["event"] in ("incomplete", "error", "shortfall")
                   or e.get("run", run) != run for e in events)):
        return False
    order = [selected.index(pair) for pair in keys]
    if order != sorted(order):
        return False
    _, _, importing, opened, research, resumed, _, _, saved, finished = (events[i] for i in order)
    return (importing["result"] == research["result"] == "restart"
            and importing["status"] == research["status"] == "running"
            and importing["importing"] is True and 0 < importing["candidates"] <= opened["candidates"]
            and opened["checked"] < research["checked"] < research["candidates"] <= resumed["candidates"]
            and saved["id"] == finished["id"] and finished["result"] == "pass"
            and finished["diagnostic"] is False)


def driver(snapshot, report):
    root = snapshot.parent
    gates = dict(bothMilestones=False, restarts=False, blindInventory=False)
    if snapshot.name != "checkpoint.sqlite3" or not (root / "manifest.json").is_file():
        return gates
    manifest = read(root / "manifest.json")
    if (manifest.get("protocol") != 2 or manifest["phases"] != ["import", "research", "resume"]
            or manifest["seed"] != 56823 or manifest["confirmedSeed"] != 56824
            or not all(valid_hash(manifest.get(k)) for k in ("binarySha256", "driverSha256",
                                                              "browserDriverSha256"))):
        return gates
    events = lines(root / "events.jsonl")
    seen = {}
    previous = (set(), set(), set())
    continuous = True
    for stage in ("import", "research", "early", "checkpoint", "resume"):
        db = root / (stage + ".sqlite3")
        sidecar = db.with_suffix(".json")
        if not (db.is_file() and sidecar.is_file()):
            return gates
        meta = read(sidecar)
        event = meta["ui"]
        observed, *current = describe(db, event, meta["capturedAt"])
        if (observed["run"] != report["run"] or any(meta.get(k) != v for k, v in observed.items())
                or not any(all(e.get(k) == v for k, v in event.items()) for e in events)):
            return gates
        continuous &= all(a <= b for a, b in zip(previous, current))
        previous = current
        if stage in ("early", "checkpoint"):
            ranked = root / f"ranked-{stage}.sqlite3"
            if (not ranked.is_file() or digest(ranked) != observed["snapshotSha256"]
                    or event.get("event") != stage or event.get("run") != observed["run"]
                    or event.get("status") != observed["status"]):
                return gates
        seen[stage] = observed
    gates["bothMilestones"] = milestones(seen["early"], seen["checkpoint"])
    gates["restarts"] = continuous and restart_events(events, report["run"])
    return gates


def restored(archive, copy):
    """Compare independent pre-upgrade copies, opening only disposable SQLite clones."""
    if archive.resolve() == copy.resolve() or not archive.is_dir() or not copy.is_dir():
        return False
    def files(folder):
        return {p.relative_to(folder): p for p in folder.rglob("*") if p.is_file()}
    left, right = files(archive), files(copy)
    if not left or left.keys() != right.keys():
        return False
    for name, source in left.items():
        other = right[name]
        if (source.is_symlink() or other.is_symlink() or source.samefile(other)
                or digest(source) != digest(other)):
            return False
    databases = [name for name in right if name.suffix in (".sqlite3", ".sqlite", ".db")]
    with tempfile.TemporaryDirectory() as temp:
        work = Path(temp) / "restore"
        shutil.copytree(copy, work, symlinks=True)
        for db in databases:
            with closing(sqlite3.connect((work / db).as_uri() + "?mode=ro", uri=True)) as conn:
                conn.execute("PRAGMA trusted_schema=OFF")
                if (conn.execute("PRAGMA integrity_check").fetchall() != [("ok",)]
                        or conn.execute("PRAGMA foreign_key_check").fetchone()
                        or not conn.execute("SELECT 1 FROM sqlite_master WHERE type='table'").fetchone()):
                    return False
    return bool(databases)


def reconcile(before, after):
    """Join by immutable provider/edition/page/record/input hash. Never by display name."""
    def key(r):
        return tuple(r.get(k) for k in ("provider", "edition", "page", "record", "inputSha256"))
    original = {key(r) for r in before}
    if (not before or len(original) != len(before) or len(after) != len(before)
            or original != {key(r) for r in after}):
        return False
    for r in before + after:
        if (r.get("read") is not True or not valid_hash(r["inputSha256"])
                or not all(isinstance(k, str) and k.strip() for k in key(r))):
            return False
    for r in after:
        outcome = r.get("outcome")
        if (outcome not in {"unchanged", "linked", "scope", "pending", "excluded"}
                or not r.get("account") or not r.get("reason")):
            return False
        if outcome == "linked" and not (r.get("operator") and r.get("revision")):
            return False
        if outcome in ("scope", "excluded") and not public_url(r.get("citation", "")):
            return False
    return True


def all_inputs(snapshot, expected_hash, before):
    """A paired export cannot drop the same records from both sides to hide misses."""
    if (digest(snapshot) != expected_hash or Path(str(snapshot) + "-wal").exists()):
        return False
    uri = snapshot.resolve().as_uri() + "?mode=ro&immutable=1"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        db.execute("PRAGMA trusted_schema=OFF")
        if (db.execute("PRAGMA quick_check").fetchone()[0] != "ok"
                or db.execute("SELECT count(*) FROM search_runs").fetchone()[0] != 1):
            return False
        saved = set(db.execute("""
            SELECT a.account_id,b.source,b.record_key FROM search_run_accounts a
            LEFT JOIN business_observations b ON b.account_id=a.account_id"""))
    listed = {(row["account"], row["provider"], row["record"]) for row in before}
    return bool(saved) and saved <= listed


def control_snapshot(folder, row, locked):
    """Bind each control to its actual UI, eligible pool, build and approved search."""
    path = folder / row["snapshot"]
    if (path.name != "snapshot.sqlite3" or not path.is_file()
            or Path(str(path) + "-wal").exists() or digest(path) != row["snapshotSha256"]):
        return False
    manifest = read(path.parent / "manifest.json")
    settings = manifest["settings"]
    # With no custom query native-live.js selects the built-in trades example.
    query = settings["query"]
    if row["cohort"] == "trades" and query == "":
        query = TRADES_QUERY
    if (manifest["phases"] != ["snapshot"] or manifest["binarySha256"] != row["binarySha256"]
            or (row["cohort"] == "unseen" and any(
                settings[k] != locked[k] for k in ("query", "geography")))):
        return False
    meta = read(path.with_suffix(".json"))
    event = meta["ui"]
    observed = describe(path, event, meta["capturedAt"])[0]
    if (any(meta.get(k) != v for k, v in observed.items())
            or event.get("run") != observed["run"] or event.get("event") != "snapshot"
            or event.get("result") != "pass" or event.get("status") != "complete"
            or observed["status"] != "complete" or not observed["sameOrder"]
            or not observed["sameTotals"] or observed["counts"]["qualified"] != row["eligible"]
            or len(observed["shortlist"]) != row["shortlist"]
            or observed["settings"]["geography"] != settings["geography"]):
        return False
    with closing(sqlite3.connect(path.resolve().as_uri() + "?mode=ro&immutable=1", uri=True)) as db:
        db.execute("PRAGMA trusted_schema=OFF")
        return bool(query) and db.execute("SELECT query FROM search_runs").fetchone()[0] == query


def cross_checks(rows, build):
    """Check denominators for manually reviewed niche trials without national volume targets."""
    required = {"tv", "literary", "restaurant", "research", "trades", "scheduling", "unseen"}
    if (Counter(r["cohort"] for r in rows) != Counter(required)
            or len({r["snapshotSha256"] for r in rows}) != len(required)):
        return False
    for row in rows:
        if (row["binarySha256"] != build or not valid_hash(row["snapshotSha256"])
                or not row["reviewer"].strip() or row["disputed"] is not False):
            return False
        fields = ("eligible", "reviewed", "shortlist", "supportedShortlist", "missed",
                  "contacts", "correctContacts", "unauthorized")
        if any(type(row[k]) is not int or row[k] < 0 for k in fields):
            return False
        if (row["reviewed"] != min(row["eligible"], 60)
                or row["shortlist"] > min(10, row["reviewed"])
                or row["supportedShortlist"] != row["shortlist"]
                or row["contacts"] < row["reviewed"] or row["correctContacts"] > row["contacts"]
                or 100 * row["correctContacts"] < 95 * row["contacts"] or row["unauthorized"]):
            return False
        if row["cohort"] in ("tv", "literary"):
            if row.get("knownEligibleFixture") is not True:
                return False
        elif not row["shortlist"]:
            return False
    return True


def proof_hashes(output, repeat, folder):
    result = {prefix + "/" + name: digest(path / name)
              for prefix, path in (("trial", output), ("repeat", repeat))
              for name in SHEETS}
    result.update({name + ".jsonl": digest(folder / (name + ".jsonl")) for name in EXHIBITS})
    return result


def verify_panel(path, manifest, folder):
    panel = read(path / "manifest.json")
    require(digest(path / "manifest.json") == manifest["panelSha256"]
            and datetime.fromisoformat(panel["frozenAt"]) < datetime.fromisoformat(manifest["created"]),
            "Panel was not frozen before this trial")
    for file in ("cases.jsonl", "unseen.json", "no-site.jsonl", "no-site.lock.json"):
        require(digest(path / file) == panel["files"][file], "Locked panel changed")
    cases = lines(path / "cases.jsonl")
    roster = {r["case"]: r for r in cases}
    require(len(roster) == len(cases), "Repeated case in panel")
    return score_panel(roster, load(folder / "answers.jsonl"), load(folder / "baseline.jsonl"),
                       load(folder / "candidate.jsonl"), manifest["binarySha256"])


def no_site(panel, reviewed):
    frozen = lines(panel / "no-site.jsonl")
    if (Counter(r["stratum"] for r in frozen) != Counter(large=10, small=10, separate=10)
            or len({r["company_id"] for r in frozen}) != 30
            or [r["company_id"] for r in reviewed] != [r["company_id"] for r in frozen]):
        return False
    proven = False
    for row in reviewed:
        fields = ("operator", "address", "phone", "independent")
        if (not row["reviewer"].strip() or row["disputed"] is not False
                or any(row[k] not in ("yes", "no", "unknown") for k in fields)):
            return False
        if (all(row[k] == "yes" for k in fields) and row["websiteAbsent"] is True
                and len({url for url in row["sources"] if public_url(url)}) >= 2
                and len(set(row["origins"])) >= 2 and len(set(row["facts"])) >= 2
                and row["withdrawalReplay"] is True):
            proven = True
    return proven


def attest(snapshot, output, result, folder, validate):
    """A diagnostic cannot sign itself off or supply a second run as the same trial."""
    proof = read(folder / "proof.json")
    manifest = read(snapshot.parent / "manifest.json")
    build = manifest["binarySha256"]
    baseline = proof["baselineSha256"]
    require(proof["candidateSha256"] == build and valid_hash(baseline) and baseline != build,
            "Invalid candidate or baseline build")
    repeat = (folder / proof["repeat"]).resolve()
    other = read(repeat.parent / "manifest.json")
    require(other["binarySha256"] == build and other["panelSha256"] == manifest["panelSha256"]
            and digest(repeat) != digest(snapshot)
            and read(repeat.with_suffix(".json"))["run"] != read(snapshot.with_suffix(".json"))["run"],
            "Repeat requires an independent project with the same build")
    repeat_output = repeat.with_suffix(".audit")
    second = validate(repeat, repeat_output)
    gates = result["gates"]
    shared = {"repeat", "restore", "holdouts", "reconciliation", "humanReview"}
    gates["repeat"] = all(value for key, value in second["gates"].items() if key not in shared)
    result["repeatResults"] = {key: second[key] for key in
                               ("discovery", "confirmedAccuracy", "primary", "allUsable",
                                "fit", "shortlistSupported", "correctedAppCount")}
    gates["restore"] = (proof["preChangeCheckoutRestored"] is True
                        and restored(folder / proof["archive"], folder / proof["restored"]))
    before, after = (lines(folder / f"source-{stage}.jsonl") for stage in ("before", "after"))
    gates["reconciliation"] = (proof["completeSourceInputs"] is True and reconcile(before, after)
                               and all_inputs(folder / proof["baselineSnapshot"],
                                              proof["baselineSnapshotSha256"], before)
                               and all(r["binarySha256"] == baseline for r in before)
                               and all(r["binarySha256"] == build for r in after))
    result["reconciledInputs"] = len(before) if gates["reconciliation"] else 0
    panel = folder / proof["panel"]
    markets, passed = verify_panel(panel, manifest, folder)
    require(all(r["binarySha256"] == baseline for r in lines(folder / "baseline.jsonl")),
            "Mixed baseline builds")
    result["markets"] = markets
    gates["holdouts"] = passed
    controls = lines(folder / "cross.jsonl")
    locked = read(panel / "unseen.json")
    gates["crossMarket"] = (cross_checks(controls, build)
                            and all(control_snapshot(folder, row, locked) for row in controls))
    gates["noSite"] = no_site(panel, lines(folder / "no-site.jsonl"))
    gains = lines(folder / "gains.jsonl")
    gates["sourceGains"] = len({r["state"] for r in gains
        if r["binarySha256"] == build and r["state"] != "WA" and re.fullmatch("[A-Z]{2}", r["state"])
        and valid_hash(r["inputSha256"]) and r["addedSupported"] >= 1 and r["addedQualified"] >= 1
        and r["lostSupported"] == 0 and r["reviewer"].strip() and r["disputed"] is False}) >= 2
    today = datetime.now(timezone.utc).date()
    gates["humanReview"] = (proof["independentHuman"] is True and bool(proof["reviewer"].strip())
                             and proof["blindReviewBeforeReveal"] is True
                             and proof["noSeedOrOutreach"] is True
                             and proof["unresolvedDisputes"] == 0
                             and today - timedelta(days=30) <= date.fromisoformat(proof["date"]) <= today
                             and proof["hashes"] == proof_hashes(output, repeat_output, folder))
