"""Run only the isolated desktop driver's live phases. Preserve its private audit files."""

import argparse
import json
import os
import pathlib
import plistlib
import queue
import shutil
import threading
from contextlib import closing
from datetime import datetime, timezone
from audit_snapshot import describe, digest, freeze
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
args.add_argument("--active-seconds", type=int, help="Diagnostic stop after this many active seconds. Retains incomplete snapshots.")
options = args.parse_args()
if options.active_seconds is not None and options.active_seconds < 1:
    args.error("Active duration must be positive.")
if not options.snapshot_only and (options.query or options.geography != "United States"):
    args.error("Use --snapshot-only for comparison queries or a custom geography.")

binary = pathlib.Path(options.binary).resolve()
info = binary.parent.parent / "Info.plist"
if not binary.is_file() or not info.is_file() or binary.parent.name != "MacOS":
    args.error("Use scripts/native-live.sh with the native-test bundle.")
with info.open("rb") as stream:
    bundle = plistlib.load(stream)
if bundle.get("CFBundleIdentifier") != "org.prospectingworkbench.nativetest" or (
        bundle.get("CFBundleExecutable") != binary.name):
    args.error("Refusing to launch a non-test app.")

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
prior_proof = set()
prior_jobs = set()
milestones = set()
panel = pathlib.Path(__file__).resolve().parent.parent / "artifacts/markets/panel/manifest.json"
with (root / (prefix + "manifest.json")).open("x") as manifest:
    json.dump({"created": datetime.now(timezone.utc).isoformat(), "seed": 56823,
               "confirmedSeed": 56824, "protocol": 2,
               "panelSha256": digest(panel) if panel.is_file() else None,
               "browserDriverSha256": digest(pathlib.Path(__file__).with_suffix(".js")),
               "binarySha256": digest(binary), "phases": phases,
               "settings": vars(options), "early": [2000, 50], "release": [2000, 60],
               "driverSha256": digest(pathlib.Path(__file__))}, manifest, default=str, indent=2)
active = 0.0
started = None


def capture(label, event):
    if label in milestones:
        return
    found = list(root.glob("workspace/**/projects/default/prospecting.sqlite3"))
    if len(found) != 1 or not found[0].resolve().is_relative_to(root / "workspace"):
        raise SystemExit("Expected one private default database.")
    output = root / (prefix + label + ".sqlite3")
    early = root / (prefix + "early.sqlite3")
    ranked = root / ("ranked-" + label + ".sqlite3")
    if label in {"early", "checkpoint"} and ranked.is_file() and not ranked.is_symlink():
        at = datetime.fromtimestamp(ranked.stat().st_mtime, timezone.utc).isoformat()
        with ranked.open("rb") as source, output.open("xb") as target:
            shutil.copyfileobj(source, target)
    elif (label == "checkpoint" and early.exists() and
            json.loads(early.with_suffix(".json").read_text())["ui"].get("releaseReady")):
        # Both thresholds crossed together. Preserve byte-identical copies.
        at = json.loads(early.with_suffix(".json").read_text())["capturedAt"]
        with early.open("rb") as source, output.open("xb") as target:
            shutil.copyfileobj(source, target)
    else:
        with closing(sqlite3.connect(found[0].as_uri() + "?mode=ro", uri=True, timeout=30)) as source:
            at = freeze(source, output)
    meta, ids, proof, jobs = describe(output, event, at)
    meta["lostEvidence"] = len(prior_proof - proof)
    meta["removedJobs"] = len(prior_jobs - jobs)
    meta["lostMemberships"] = len(prior_ids - ids)
    with output.with_suffix(".json").open("x") as record:
        json.dump(meta, record, indent=2)
    if meta["run"] != run_id or not prior_ids.issubset(ids):
        raise SystemExit("Search changed or lost account IDs on restart.")
    prior_ids.update(ids)
    prior_proof.clear()
    prior_proof.update(proof)
    prior_jobs.clear()
    prior_jobs.update(jobs)
    milestones.add(label)
    print(f"NATIVE {label} verified {len(ids)} memberships in {output}, UI totals match={meta['sameTotals']}")
    if label == "snapshot" and (not meta["sameTotals"] or meta["sameOrder"] is not True):
        raise SystemExit(f"Completed results differed from the saved database. See {output}")
    if label in ("early", "checkpoint") and (not meta["sameTotals"] or meta["sameOrder"] is not True):
        print("NATIVE competing update, retaining unverified snapshot for diagnosis only.")


def lines_for(process):
    messages = queue.Queue()

    def reader():
        try:
            for line in process.stdout:
                messages.put(line)
        finally:
            messages.put(None)

    threading.Thread(target=reader, daemon=True).start()
    while True:
        try:
            line = messages.get(timeout=0.5)
        except queue.Empty:
            line = ""
        if line is None:
            return
        yield line


if options.reopen:
    events = [json.loads(line) for line in (root / "events.jsonl").read_text().splitlines()]
    run_id = next((e["run"] for e in events if e.get("run")), None)
    started = next(e["at"] for e in events if e["event"] == "approve")
    for attempt in sorted(root.glob("reopen-*-events.jsonl")):
        events.extend(json.loads(line) for line in attempt.read_text().splitlines())
    active = max(e["activeSeconds"] or 0 for e in events)
    original_manifest = root / "manifest.json"
    if original_manifest.is_file() and json.loads(original_manifest.read_text())["binarySha256"] != digest(binary):
        args.error("Reopen the interrupted trial with the same build. Keep different builds separate.")
    for marker in ("early", "checkpoint", "hour"):
        if list(root.glob("*" + marker + ".sqlite3")):
            milestones.add(marker)
    baseline = max((p for p in root.glob("*.sqlite3") if not p.name.startswith("ranked-")), key=lambda path: path.stat().st_mtime, default=root / "missing")
    if baseline.is_file():
        with closing(sqlite3.connect(baseline.as_uri() + "?mode=ro&immutable=1", uri=True)) as old:
            if not run_id:
                run_id = old.execute("SELECT id FROM search_runs").fetchone()[0]
            prior_jobs.update(row[0] for row in old.execute("SELECT id FROM jobs"))
            prior_proof.update(row[0] for row in old.execute("SELECT id FROM evidence"))
            prior_ids.update(row[0] for row in old.execute(
                "SELECT account_id FROM search_run_accounts WHERE search_run_id=?", (run_id,)))
limit = active + options.active_seconds if options.active_seconds else None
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
        app = subprocess.Popen([str(binary)], env=env, stdout=subprocess.PIPE,
                               stderr=subprocess.STDOUT, text=True, errors="replace")
        event = {}
        timed_out = False
        try:
            for line in lines_for(app):
                elapsed = active + time.monotonic() - began
                if started and run_id and elapsed >= 3600 and "hour" not in milestones:
                    capture("hour", {**event, "activeSeconds": elapsed})
                if limit and started and elapsed >= limit:
                    timed_out = True
                    break
                if not started and elapsed > 180:
                    raise SystemExit("No search approval within 180 seconds.")
                if not line:
                    continue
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
                event["result"] = status
                event["activeSeconds"] = active + time.monotonic() - began if started else None
                event["elapsedSeconds"] = (event["at"] - started) / 1000 if started else None
                if event["event"] in {"early", "checkpoint"}:
                    # Pin the DB before sampling memory or flushing other logs.
                    capture(event["event"], event)
                if event["event"] in {"progress", "early", "checkpoint"}:
                    memory = subprocess.run(["ps", "-o", "rss=", "-p", str(app.pid)],
                                            text=True, capture_output=True).stdout.strip()
                    event["rssKiB"] = int(memory) if memory.isdigit() else None
                print(json.dumps(event), file=log, flush=True)
            code = None if timed_out else app.wait(timeout=15)
        except KeyboardInterrupt:
            timed_out = True
        finally:
            if app.poll() is None:
                app.terminate()
                try:
                    app.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    app.kill()
                    app.wait(timeout=15)
        active += time.monotonic() - began
        if timed_out:
            event = {**event, "event": "incomplete", "activeSeconds": active}
            print(json.dumps(event), file=log, flush=True)
            if run_id:
                capture("incomplete", event)
            print(f"NATIVE diagnostic duration reached. Incomplete, preserved for --reopen {root}")
            raise SystemExit(0 if options.no_restart or options.snapshot_only else 2)
        if code or status != ("pass" if phase == phases[-1] else "restart"):
            if run_id:
                capture("incomplete", event)
            raise SystemExit(f"Live desktop phase {phase} incomplete. See {root}")
        capture(phase, event)
print(f"NATIVE desktop observation complete. Private review pending in {root}")
