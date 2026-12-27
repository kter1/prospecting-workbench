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

