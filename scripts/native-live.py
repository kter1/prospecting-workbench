"""Run only the isolated desktop driver's live phases. Preserve its private audit files."""

import argparse
import json
import os
import pathlib
import sqlite3
import subprocess
import tempfile
import time

args = argparse.ArgumentParser(description=__doc__)
args.add_argument("binary")
args.add_argument("--geography", default="United States")
args.add_argument("--query", default="")
args.add_argument("--snapshot-only", action="store_true", help="End a comparison at search completion.")
args.add_argument("--no-restart", action="store_true", help="Diagnostic only. Skip restart checks.")
args.add_argument("--reopen", type=pathlib.Path, help="Resume an interrupted private native run. Keep earlier attempts intact.")
options = args.parse_args()
if not options.snapshot_only and (options.query or options.geography != "United States"):
    args.error("Use --snapshot-only for comparison queries or a custom geography.")

phases = ("import", "research", "resume")
if options.snapshot_only:
    phases = ("snapshot",)
elif options.no_restart:
    phases = ("diagnostic",)

os.umask(0o077)
prefix = ""
if options.reopen:
    root = options.reopen.resolve()
    if (options.snapshot_only or options.no_restart or not (root / ".native-test").is_file()
            or root.parent != pathlib.Path(tempfile.gettempdir()).resolve()
            or not root.name.startswith("prospector-live-") or (root / "workspace").is_symlink()):
        args.error("Reopening requires an isolated native test directory.")
    phases = ("resume",)
    prefix = f"reopen-{time.time_ns()}-"
else:
    root = pathlib.Path(tempfile.mkdtemp(prefix="prospector-live-")).resolve()
    (root / ".native-test").touch()
print("NATIVE private directory", root)
run_id = None
prior_ids = set()
active = 0.0
started = None


def capture(label):
    # Keep a consistent SQLite copy including changes still in the WAL.
    found = list(root.glob("workspace/**/projects/default/prospecting.sqlite3"))
    if len(found) != 1:
        raise SystemExit("Expected exactly one private default database.")
    output = root / (prefix + label + ".sqlite3")
    source = sqlite3.connect(found[0].as_uri() + "?mode=ro", uri=True, timeout=30)
    db = sqlite3.connect(output)
    try:
        source.backup(db)
        if db.execute("PRAGMA quick_check").fetchone()[0] != "ok":
            raise SystemExit("Private backup failed the SQLite consistency check.")
        if db.execute("SELECT id FROM search_runs").fetchall() != [(run_id,)]:
            raise SystemExit("Expected one unseeded search across restarts.")
        ids = [row[0] for row in db.execute(
            "SELECT account_id FROM search_run_accounts WHERE search_run_id=?", (run_id,)
        )]
        if len(ids) != len(set(ids)) or not prior_ids.issubset(ids):
            raise SystemExit("Lost or repeated account IDs after restart.")
        prior_ids.update(ids)
        print(f"NATIVE {label} verified {len(ids)} memberships in {output}")
    finally:
        db.close()
        source.close()


if options.reopen:
    events = [json.loads(line) for line in (root / "events.jsonl").read_text().splitlines()]
    run_id = next(e["run"] for e in events if e.get("run"))
    started = next(e["at"] for e in events if e["event"] == "approve")
    active = events[-1]["activeSeconds"]
    baseline = root / "checkpoint.sqlite3"
    if baseline.is_file():
        with sqlite3.connect(baseline.as_uri() + "?mode=ro", uri=True) as old:
            prior_ids.update(row[0] for row in old.execute(
                "SELECT account_id FROM search_run_accounts WHERE search_run_id=?", (run_id,)))
with (root / (prefix + "events.jsonl")).open("x", encoding="utf-8") as log:
    for phase in phases:
        status = None
        began = time.monotonic()
        env = {
            **os.environ,
            "PROSPECTOR_NATIVE_LIVE": "1",
            "PROSPECTOR_NATIVE_QWEN": "0",
            "PROSPECTOR_LIVE_PHASE": phase,
            "PROSPECTOR_LIVE_GEOGRAPHY": options.geography,
            "PROSPECTOR_LIVE_QUERY": options.query,
            "PROSPECTOR_TEST_ROOT": str(root),
        }
        app = subprocess.Popen([options.binary], env=env, stdout=subprocess.PIPE,
                               stderr=subprocess.STDOUT, text=True, errors="replace")
        try:
            for line in app.stdout:
                print(line, end="")
                if not line.startswith("NATIVE "):
                    continue
                _, status, body = line.rstrip().split(" ", 2)
                event = json.loads(body)
                if event["phase"] != phase:
                    raise SystemExit("Unexpected test phase.")
                if event["event"] == "approve":
                    began = time.monotonic()
                    started = event["at"]
                if event.get("run"):
                    if run_id and run_id != event["run"]:
                        raise SystemExit("Search was replaced during relaunch.")
                    run_id = event["run"]
                event["activeSeconds"] = active + time.monotonic() - began if started else None
                event["elapsedSeconds"] = (event["at"] - started) / 1000 if started else None
                print(json.dumps(event), file=log, flush=True)
                if event["event"] == "checkpoint":
                    capture("checkpoint")
            code = app.wait()
        finally:
            if app.poll() is None:
                app.terminate()
                app.wait(timeout=15)
        active += time.monotonic() - began
        if code or status != ("pass" if phase == phases[-1] else "restart"):
            raise SystemExit(f"Live desktop phase {phase} incomplete. See {root}")
        capture(phase)
print(f"NATIVE desktop observation complete. Private review pending in {root}")
