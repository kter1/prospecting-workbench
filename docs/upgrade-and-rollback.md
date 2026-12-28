# Upgrade and rollback

## Verification across markets

Branch `codex/verification-across-markets` starts at `75e1bcd`. The local tag
`rollback/before-markets-75e1bcd` and complete Git bundle preserve that version.
The private copies in `artifacts/markets` are ignored by Git. Keep the entire
folder private and backed up independently of the repository.

Use the tagged starting point for rollback. Some intermediate commits depend
on follow-up changes in other modules. Only the starting point and the
completed branch are intended as restore targets. A Git bundle contains
source history. It does not contain the private database or the macOS app.

The new build stages a complete `workspace-v5` and switches directories after
validation. It prefers `workspace-v4`, then `workspace-v3`, then original
storage. A missing catalog in an existing workspace stops the upgrade.
This machine had a legacy SQLite database with WAL and SHM sidecars and no
project catalog. The original data directory was left in place.

1. Before switching, export each changed project from Settings as a v7
   JSONL backup. Quit the app and save a separate private copy of its entire
   data directory including catalogs, projects and SQLite sidecars.
2. To use the old code in a separate checkout, run the commands below from the
   repository root. The preserved macOS app is in `artifacts/markets/previous.app`.
   Keep each release pointed at its own workspace. Never overwrite newer files
   with an older backup. The earlier release cannot read v7 exports.
3. Reconcile later suppressions, contact history and corrections before
   acting on old results. An older copy has no knowledge of these changes.
4. To return, quit the old release and open this release with its preserved
   `workspace-v5`. The importer accepts previous project backups. Restore into
   a blank project, verify restrictions and explicitly re-enable any schedules.

```sh
git bundle verify artifacts/prospector-before-markets-75e1bcd.bundle
git clone artifacts/prospector-before-markets-75e1bcd.bundle ../prospector-before-markets
git -C ../prospector-before-markets switch --detach rollback/before-markets-75e1bcd
git -C ../prospector-before-markets rev-parse HEAD
```

## Verified prospects

Branch `codex/verified-prospects` starts at `e2de2e9`. The local tag
`rollback/before-verification-e2de2e9` and verified Git bundle
`artifacts/prospector-before-verification-e2de2e9.bundle` preserve the source.
Keep the separate private data copies in `artifacts/verification/backup` and
`artifacts/verification/restore` outside Git. This machine had one legacy
database and its SQLite sidecars. There was no project catalog to restore.
The isolated migration test checked the database before and after reopening.

On first launch the new build stages and validates `workspace-v4` from
`workspace-v3` when present, otherwise from the original storage. It keeps
the previous workspace. Run only one build at a time.

1. Export each changed project from Settings as a v6 JSONL backup. Quit the app. Save a private copy of the entire application data directory including `workspace-v4`, its catalog and all project files.
2. Open the previous app against its own workspace. For a separate source checkout, run the commands below from the repository root. Do not point an older binary at the new database.
3. Reconcile all subsequent blocks, suppression, prior contact and ownership decisions before acting on a restored result. Changes in the newer workspace stay there. Older builds cannot read v6.
4. To return, close the old build and reopen this branch with its saved `workspace-v4`. Import a project backup into a separate blank project if needed. Compare histories, citations and blocked contacts before re-enabling schedules. The new importer also understands earlier backup formats.

```sh
git bundle verify artifacts/prospector-before-verification-e2de2e9.bundle
git clone artifacts/prospector-before-verification-e2de2e9.bundle ../prospector-before-verification
git -C ../prospector-before-verification switch --detach rollback/before-verification-e2de2e9
```

## Historical rollback for discovery at scale

The scale branch `codex/discovery-at-scale` starts at `56823ac`. The local
tag `rollback/before-scale-56823ac` and the verified Git bundle
`artifacts/before-scale-56823ac.bundle` preserve the earlier source.
The local baseline database copy is in `artifacts/scale-recovery-56823ac`.
Keep all backups private. A Git bundle contains code only.

The first launch stages the project databases and shared directory, checks
them, then activates `workspace-v3` in the same data folder. It leaves the
original workspace intact. Start only one version at a time.

1. Pause the work you want to keep paused. In Settings export the active project to a v5 JSONL backup. Repeat for every project that has changed.
2. Quit the app. Copy the full app data directory, including `workspace-v3`, to a private location. This preserves recent notes, drafts, decisions and shared suppression settings for the newer version.
3. Open the saved earlier build using the original workspace. To recover the code separately run `git clone artifacts/before-scale-56823ac.bundle ../prospector-before-scale` and `git -C ../prospector-before-scale switch --detach rollback/before-scale-56823ac`. A separate checkout avoids overwriting work.
4. Before any outreach, reconcile new suppression and prior contact decisions with the earlier copy. The older build cannot read the v5 backup. Return to the new build to reopen `workspace-v3`. If needed, import each backup by absolute path into a separate blank project and verify it before use. Legacy JSON backups remain readable.

The [trial protocol](scale-trial.md) describes coverage, review and testing for this branch.

## Historical intelligence workspace rollout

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
only. The scale branch now enables Overture for supported searches.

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

## Follow-up on TV discovery and local drafting

The annotated tag `rollback/before-discovery-qwen-69178b7` preserves the
intelligence workspace just before this change. The search and draft changes
require no new database migration. Use a separate checkout to inspect or
build the earlier revision without discarding work.

```sh
git worktree add --detach ../prospector-before-discovery rollback/before-discovery-qwen-69178b7
```

The 2026-12-27 follow-up used the same live diagnostic searches in a
disposable workspace. These were single runs, with no outreach or seller
decisions.

| Search | Found | Website | Page evidence | Strong | Near | Time |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Open TV queries, US production companies | 9 | 9 | 9 | 1 | 3 | 32 s |
| AI receptionist, Denver plumbers | 31 | 18 | 15 | 1 | 24 | 10 s |
| AI receptionist, Phoenix HVAC | 50 | 22 | 15 | 2 | 39 | 10 s |

Wikidata was unavailable. The [reviewed producer sites](tv-discovery.md)
provided all nine TV candidates. [Zero Gravity Management](https://www.zerogravitymanagement.com/contact-us/)
was the single verified query route. Its writer instructions called for a
logline in the message body and no attachments. Recheck the policy before
writing. The reviewed list is small and US-focused. Its yield cannot be
extrapolated to the broader market.

The local model now selects a source and writes short fields. The app
inserts the citation and approved sender details. A separate review checks
for unsupported assumptions. An early version missed invented location
and revenue figures in the notes. The app now checks numeric tokens in
generated suggestions against the source before model review. If either
check fails, it withholds the draft. A human still needs to check the facts.

The real `qwen3.5:9b` check passed three drafts on the same operations
scenario. Writing and review took 18.2, 21.2 and 28.0 seconds respectively.
The app rejected invented figures and the model rejected an invented event
inside a question. The full check took 73 seconds including that extra
review. These are measurements on this computer, with the local model
already loaded. Cold starts and slower hardware may take longer.

### Desktop test and recovery files

At `28cab9e`, 201 Rust tests passed with four opt-in tests skipped by
default, and all 58 frontend tests passed. The live searches and real-model
checks ran separately. Biome, Clippy, formatting and the normal desktop
build passed. The native test configuration omits the public network
fetcher, so Rust warns about unused network code in that build.

The isolated macOS app completed both project workflows with and without
the local model. It used fictional websites in a temporary workspace and
the normal React controls, Tauri commands and SQLite storage. The TV project
required a separate logline and kept it in the body with a single question.
The sales project preserved the notes and contact block after switching
projects. No outreach was sent. See [the test commands](evaluation.md#local-macos-workflow-checks).

The separate local build at `artifacts/Prospector Tested.app` uses the normal
app identity and existing project storage. Quit the older app and export your
projects before opening it. The arm64 debug build passed strict local signature
verification with an ad hoc signature. It has no Apple notarization. The driver and fictional sites are restricted to the test bundle.

The local `artifacts/prospector-tested.bundle` contains the development
branch, main and both rollback tags. Verify and recover a separate code
checkout with the following commands. Keep a separate backup of project data.

```sh
git bundle verify artifacts/prospector-tested.bundle
git clone --branch codex/prospector-intelligence artifacts/prospector-tested.bundle ../prospector-tested-recovery
git -C ../prospector-tested-recovery switch --detach rollback/before-discovery-qwen-69178b7
```

## Shortlist-first Discovery

The search plan lets you keep matches within 4 points (Tight, the default),
10 points (Balanced) or 20 points (Wide) of the leading score. Each match
must still pass the evidence and contact checks and clear the qualification
threshold, which defaults to 70. The result limit still applies.

On the Watchlist, choose **See qualified** to separate matches outside the
shortlist from companies missing evidence. **Review wider shortlist** estimates
the count using the last assessment. Check the range and result limit before
approving. Re-scoring uses the same companies. Updated policies and rule edits
can change the result. **Review & run again** starts from the approved criteria
and looks for new companies after you confirm.

### One live comparison

These are three public searches on December 27, 2026. Each row uses the same
pages and a limit of ten for both settings. The test re-ranked the saved
assessments in a temporary transaction, then rolled it back.

| Search | Candidates | With page evidence | Tight | Wide |
| --- | ---: | ---: | ---: | ---: |
| Denver plumbers | 31 | 16 | 1 | 9 |
| Phoenix HVAC | 50 | 15 | 2 | 10 |
| US producers open to TV queries | 50 | 30 | 1 | 1 |

Only [Zero Gravity Management](https://www.zerogravitymanagement.com/contact-us/)
had a verified TV query route. Five additional producers had relevant policy
evidence on the Watchlist. Check current instructions before reaching out.
Public sites and map services can be unavailable. Counts measure rule matches,
and cannot predict replies or sales.

To reproduce the comparison with current public data, run

```sh
PROSPECTOR_PILOT=1 cargo test --locked --manifest-path src-tauri/Cargo.toml live_search_yield_eval -- --ignored --nocapture
```

### Desktop verification

At `4ddcfe6`, 207 Rust tests and 72 frontend tests passed. Four optional
Rust tests were skipped by default. The live comparison above ran separately.
The isolated macOS app completed both project workflows with and without
the local model. Qwen saved cited drafts for both fictional companies. The
test verified that each draft required review and that notes, suppression
and project separation survived a reload. No outreach was sent.

### Restore the previous Discovery version

This update adds no database migration. The local Apple Silicon debug build
at `artifacts/Prospector Discovery.app` uses the normal app identity. Quit
older copies and back up project data as described above before switching
builds. The ad hoc signature is local and the app has no Apple notarization.

The local bundle contains source history only. Restore the previous code
in a separate directory with these commands.

```sh
git bundle verify artifacts/prospector-discovery.bundle
git clone --branch codex/prospector-intelligence artifacts/prospector-discovery.bundle ../prospector-discovery-recovery
git -C ../prospector-discovery-recovery switch --detach rollback/before-shortlist-78bdef1
```
