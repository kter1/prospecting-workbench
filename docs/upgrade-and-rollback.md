# Intelligence workspace rollout

The local baseline is main at 03973663e44f6ba618ec6303a1bb3d204a40881e (0.2.1).
The annotated tag rollback/prospector-before-intelligence-0397366 points to that commit.
The branch codex/prospector-intelligence contains the changes. No release tag is required.

## Roll back the app

Quit the desktop app first. Export each project you want to keep from Setup. Keep an
independent copy of the app data folder, including SQLite sidecars, while the app is
closed. On macOS the folder is under ~/Library/Application Support/org.prospectingworkbench.desktop.
Keep backups private. They can contain personal notes, contacts and drafts.

To inspect or rebuild the old version without moving or discarding current work, run

```sh
git worktree add --detach ../prospector-rollback rollback/prospector-before-intelligence-0397366
cd ../prospector-rollback
pnpm install --frozen-lockfile
pnpm tauri build
```

The new app copies the old prospecting.sqlite3 to projects/default on first launch
and migrates the copy. The original database stays in place for 0.2.1. The older
version sees only pre-upgrade data. Do not import a new backup into an older app,
replace the original with a migrated database or run both versions together.
Changes made during rollback do not merge automatically. Returning to this branch
reopens the new projects. Back up before switching in either direction.

## Acceptance baseline

Under 0.2.1 the live evaluation harness ran with only the list of prompts replaced.
These are diagnostic public-source measurements, without imports, taken on
2026-12-27. They do not represent seller approval or guaranteed coverage.

| Search | Found | Website | Page evidence | Strong | Near |
| --- | ---: | ---: | ---: | ---: | ---: |
| Open TV queries, US production companies | 17 | 17 | 12 | 0 | 8 |
| AI receptionist, Denver plumbers | 31 | 18 | 16 | 1 | 25 |
| AI receptionist, Phoenix HVAC | 50 | 22 | 16 | 2 | 40 |

Keep the full live reports local. The model-free pilot should judge the first
three distinct shortlisted results within five minutes, separately for eligibility
and sales. For each, reserve ten previously unseen viable requests and also record
ten consecutive unfiltered requests. Count empty and failed runs. Target seven
of ten on the viable requests, with no decline and no invalid routes. A reviewer
must make the worth-contacting decision independently of the score.


## Backup and restore on this branch

Setup exports the current project to a JSON file in the sibling folder
`Prospecting Workbench Backups` under Application Support on macOS.
The file includes private notes, contacts, outcomes and drafts. Keep it private.
The restore limit is 256 MiB. The app validates the file before replacing the
active project. Import a backup into a **new project** for a non-destructive
restore check. Restored searches and watchlists start paused. Re-enable them
only after reviewing their public terms and websites.

The version 4 export also preserves the run’s local review data. For a new
search, `searchRuns[].source_versions_json` stores a JSON object with the
first candidate time, first three distinct shortlisted IDs and elapsed seconds.
An explicit Worth contacting decision on one of those matches within five
minutes records `worthId` and `worthAt`. Saved status, copies and drafts never
count. Empty and failed runs belong in the denominator. Keep repeated searches,
re-scoring and imports outside the blind comparison.

## Reproduce the three diagnostic searches

From this branch, with network access and the Rust dependencies installed, run

```sh
mkdir -p artifacts
PROSPECTOR_PILOT=1 LIVE_EVAL_REPORT="$PWD/artifacts/comparison.json" cargo test --locked --manifest-path src-tauri/Cargo.toml live_search_yield_eval -- --ignored --nocapture
```

This contacts public sources, uses a disposable database and skips the optional
model. Keep raw reports local. Results vary with site availability, geographic
coverage, source rotation and machine load. Only a reviewer can validate an
open submission policy or a useful reason to approach a seller.


## Recover a separate checkout from a Git bundle

The local `artifacts/rollback-0397366.bundle` contains the original branch,
annotated rollback tag and complete history. The separate
`artifacts/prospector-intelligence.bundle` also contains the development branch.
Keep a copy on another disk for protection against loss of the working disk.
These bundles contain code only. They do not contain your prospect database.

To recover 0.2.1 in a new directory, use the following commands from the repository.

```sh
git bundle verify artifacts/rollback-0397366.bundle
git clone --branch main artifacts/rollback-0397366.bundle ../prospector-recovered
git -C ../prospector-recovered rev-parse HEAD
```

The last command should print the full 0397366 revision at the top of this guide.
For the development copy, clone `artifacts/prospector-intelligence.bundle` with
`--branch codex/prospector-intelligence` into a different empty directory.


## Results on the implementation branch

The 2026-12-27 diagnostic at 1956b3a used the same three generic prompts
as the earlier run. Strong counts are automated shortlists. No human decisions
were recorded.

| Search | Found | Website | Page evidence | Strong | Near |
| --- | ---: | ---: | ---: | ---: | ---: |
| Open TV queries, US production companies | 0 | 0 | 0 | 0 | 0 |
| AI receptionist, Denver plumbers | 31 | 18 | 14 | 1 | 23 |
| AI receptionist, Phoenix HVAC | 50 | 22 | 8 | 1 | 34 |

Wikidata rate-limited the TV request. Count this as a failed search. An earlier
run with the reviewed mapping found 45 TV production companies, read evidence
from 26 and confirmed zero open routes. A separate run under machine load
retrieved almost no website evidence. Neither source availability nor the
frequency of open routes is established by this sample.

A Denver trial showed that a maintenance article advising readers to “call
today” was being counted as a phone intake process. The updated rule requires
additional support. The regression also checks that the title and body cannot
be joined into a claim that neither makes alone.

The final sales searches found one automated match in each city. Phoenix fell
from two to one. Results are sensitive to timeouts and to the stricter evidence
rules. Keep this branch in evaluation until the held-out and consecutive
seller-reviewed tests pass. The regional Overture comparison in
[overture-evaluation.md](overture-evaluation.md) measured candidate websites
only. Overture remains disabled.

## Local verification

The local implementation was checked with 189 passing Rust tests and 56
passing UI tests. The standard Rust suite skips four opt-in checks. The
three-search diagnostic above was run separately. TypeScript, the frontend
build, Biome, Rust formatting and Git whitespace checks passed. The wrong
company, restore, geography, stale evidence, independent signals and
unsupported draft claim regressions are covered.

The optional real-model test, `real_qwen_golden_release_gate`, exceeded the
180-second local chat request timeout on three attempts. A minimal request
to the same installed Qwen model completed in about a second. A successful
health check does not validate full drafts. Use the reviewable templates
while evaluating performance.

A local arm64 debug copy is in `artifacts/Prospecting Workbench.app`. The
generated debug bundle failed strict signature verification. The separate
test copy uses an ad hoc signature and passed strict verification. It retains
the development manifest version 0.2.1 and the original application ID.
It has not been notarized or exercised end to end in the macOS GUI. Quit
the older app before using it. Do not distribute this build as a release.
