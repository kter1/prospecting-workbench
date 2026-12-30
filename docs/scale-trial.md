# Discovery at scale, historical trial

For the current branch, see the [verification trial](verification-trial.md).
The older snapshots and sampling rules below describe the scale branch only.

**Development build · 28 December 2026**. The latest unseeded US desktop run reached thousands of candidate businesses. Public evidence supported 75 of 100 discoveries and 32 of the first 50 machine matches. The release requires 95 and 50 respectively. Both quality checks failed. Keep outreach under manual review.

## Trial protocol

Start at `56823ac`. The test bundle uses a disposable workspace and its own app identity. Keep snapshots and the review sheets private. Never seed the search, send messages or use a model during the live trial.

* First run Denver, CO and a smaller market (Durango CO). Compare Durango with and without a comma. Also check Phoenix, AZ, Portland, ME and a border town (El Paso, TX). Keep the old Denver result of 31 companies, 18 sites, 16 with page evidence and nine wider matches as historical context.
* Run “I sell an AI receptionist to small businesses like plumbing and HVAC companies” in United States with a shortlist of 10, a qualification threshold of 70 and a quality band of 4. Use Overture Places 2026-12-16.0 and a bounded OpenStreetMap sample. Original trades are plumbing and HVAC. Keep related markets separate. Treat a known headcount over 50 as outside scope. Unknown size counts separately. Exclude passed, suppressed, stale or unverified routes from qualification.
* Record the first desktop observation of three qualified organizations, 2,000 original discoveries and 50 qualified organizations. Include initial downloads. Compare after two relaunches. Retain failed trials. Freeze the first checkpoint satisfying both volume targets and observe continued work.
* Use seed 56823 and the run identifier. Sample 100 original organizations across regions, trade, source and site availability, including at least one without a site when present. Check identity, location, trade, closure, size and duplicates against the pool. Require at least 95 valid. Separately inspect all ten shortlisted and then a deterministic shuffle of further qualified firms until 50 pass at the checkpoint. Record two separate facts and a current published contact for each. Selection or a machine score alone cannot establish a pass.
* Compare independent firms from licensing or industry rosters without feeding them to discovery. Include non-storefront, restaurant, mixed, excluded and strict targets. Treat TV producers, policies and verified query routes as three separate measurements. Never apply the trades volume threshold to niche searches.

## Desktop results

The macOS test uses an empty project for each attempt, opens the normal search form, approves once, quits during import and again during research and opens the same search after each quit. The test client cannot reach Ollama. These observations include startup after approval, retries and initial downloads. Each time pair is wall time / active time in seconds, rounded. The active clock includes app startup and shutdown overhead. Each row uses its own run and sample.

| Application commit | Three machine matches | 2,000 original records | 50 machine matches | Original / related at checkpoint | Checked on screen | Shortlist |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `7fbd72f` | 23.24 / 23.18 | 97.32 / 97.26 | 874.43 / 874.37 | 17,808 / 11,129 | 512 | 10 |
| `0f31893` | 12.48 / 12.34 | 43.12 / 42.97 | 369.96 / 369.81 | 7,821 / 4,969 | 340 | 10 |

### Second attempt

* With corrected website checks, identity matching and stricter signal rules, the app reached 2,013 original records with 21 machine matches. Around five minutes, it showed 7,101 original records, 285 checks and 45 machine matches. Both trials stopped at a milestone during discovery, so differences in total records reflect different observation times. Network availability, cache use and machine load varied. No speed threshold was applied.
* The frozen database contained **7,821 original** and **4,969 related** records. The original group included 1,607 without a domain. A post-hoc diagnostic removed every record sharing a normalized name, domain, source identifier or phone with another record, leaving 6,803. Requiring a trade term in the name and a location, excluding rejected matches and filtering obvious non-service names left **4,155 candidates**, 954 without a site. This screen excludes real businesses as well as duplicates. It does not establish active status or prove size. The app did not confirm employee counts for these candidates.
* Of 340 original checks, 50 met the automatic rules, 144 needed review, 47 were rejected and 99 failed. Another 11 were in progress. The 50 qualifying records had 49 distinct domains. No contact was attempted.
* Of 100 randomly selected original businesses, **75 passed**, 19 failed and six lacked enough evidence. Of 21 records without a website, 16 passed. The main risks were duplicate locations, closed or acquired operators, supplier and consumer repair listings, and larger employers. Without reliable headcount evidence, a company can remain a candidate, but its size is unknown.
* Of 50 selected for contact and evidence review, **32 were supported**, five failed and 13 were unresolved. Seven of the top ten were supported. Several listed map numbers could not be matched to the company site. Two locations used the same brand, domain and published inbox. A subsequent safeguard puts a repeat of that combination in review without deleting either location. The new safeguard has a focused regression test. These frozen counts predate it.
* The app read 175,218,957 bytes from Overture and reported 13,105 source rows. OpenStreetMap supplied 60 records despite 12 of 15 requests failing across mirrors. Nine state counters were still empty. The 64,077,824-byte SQLite snapshot excludes the temporary range cache, live journal and failed transfers.
* Both relaunches retained the same search. All previous membership IDs and evidence IDs survived the snapshots. Review of rank 11 passed on the first try. The final snapshot had 7,990 original and 5,104 related entries, 353 completed original checks and one saved company. The additional records are excluded from both reviews.
* The reviewer checked the company’s published channel and two distinct signs of operational fit. Those checks cannot establish missed calls, delivery or interest in the offer. Differences between the two samples are descriptive. Each sample used a different search ID and source mix.

### What the final safeguards changed

Commit `5c0a579` holds a second branch for review when the brand, domain and a recently cited channel agree. It keeps separate accounts, histories and source links. An independently operated branch can share a host. Host equality alone never triggers this hold. A map number can help research. The business must also publish a current contact before a route can qualify.

Replaying the latest 50 saved packages through the new contact rule retained 31 across 30 domains. This read-only replay checks each package separately and does not apply the additional cross-record branch hold. It also does not update the historical counts. Among the 32 supported by the public-site review, 23 had a qualifying contact citation stored in the app. The other nine require another site check. These nine show a gap in automated extraction. The earlier rank-11 record was one of the records held on replay. The rank-independent review action still requires current evidence.

The private exports have different selection criteria. The 4,155-name diagnostic includes 4,082 unverified candidates, 38 with discovery identity reviewed, 19 with fit evidence reviewed and 16 explicitly held for review. Its name and overlap filters can exclude genuine businesses. The separate set of 32 comes from reviewing the entire machine-selected sample. Do not sum the lists.

### First attempt

* Around five minutes, the UI showed 5,901 original records, 202 checks and 23 machine matches. The first 50-match snapshot captured one extra completed check during the copy. Of 513 checks, 252 failed. A timeout, HTTP denial or unreadable site leaves a gap. The test ended before the one-hour comparison point.
* At the checkpoint, 3,350 original records had no domain. The 14,458 others shared 12,594 distinct domains. A conservative diagnostic removed every repeated normalized name or domain, obvious chains, generic names and weak trade matches. It left 7,630 candidates across 48 states and DC, including 1,745 without sites. No headcount of 1–50 was confirmed by the app. This diagnostic measures plausible scale and does not certify each business.
* Overture reported 361,958,653 downloaded bytes. OpenStreetMap supplied 60 records. Eleven of fifteen map requests failed across mirrors. The data sources and geographic scan were still incomplete.
* Public evidence supported **71 of 100** drawn identities. Twelve apparent duplicate operators, five unsupported trades and four larger employers failed, and eight remained unresolved. Of 19 sampled records without a listed site, 15 were supported. Independent size evidence was missing for 92 of the 100.
* The separate contact and fit review supported **29 of 50**, including four of the top ten. Twelve failed and nine were unresolved. The 50 machine selections held only 48 distinct domains. Problems included duplicated offices, an unrelated website, customer reviews and a response-time promise mistaken for round-the-clock service. No failed records were replaced.
* The first review of rank 11 timed out because the UI expected a citation even for an unknown optional headcount. After the correction at `5ae573f`, reopening the same search showed 19,404 original and 12,168 related records, 608 checks and 55 machine matches. All 31,572 memberships survived the save and reopen check. Rank 11 could be saved, filtered and opened for manual review. This later observation is separate from the first frozen result.
* The site and signal rules at `0f31893` retained 41 of those first 50 from stored evidence, across 40 domains. Replay leaves the original records and duplication decisions unchanged. The 41 still require individual review.

### Cross-industry checks

| Search | What was measured | Remaining limitation |
| --- | --- | --- |
| Denver, CO | The AI receptionist desktop search finished with 779 original and 386 related records, 57 machine matches and 10 shortlisted. | The earlier nine were wider matches for a narrower plumbing-only search. Audience and research budgets differed. |
| Durango, CO | Desktop found 15 original and 9 related, 2 machine matches and 1 shortlisted. Both punctuation variants matched at the connector. | A small pool can miss independently listed local businesses. |
| Restaurants and mixed audiences | [Regional Places tests](overture-evaluation.md) found 8,875 Phoenix restaurant listings, 401 Portland ME and 164 Durango. Three partial El Paso pages produced zero. | Raw listings include branches. No claim of complete border coverage. |
| Book publishers and literary agencies | Initial publisher query was rate limited. A later public reference request returned 100 publishers with 47 sites, and 7 agencies with 5 sites. | A class match does not establish a sales opportunity. |
| Research institutes | ROR returned 17 with sites. Wikidata returned 100 with 43 sites. | These are separate first pages and can overlap. |
| Nonprofits and federal suppliers | The IRS check yielded 2,000 distinct identifiers. USAspending yielded 200 Denver recipients on two pages. SEC returned HTTP 403. | IRS records give a filing address. A federal recipient can be a poor fit. SEC coverage remains unverified. |
| TV | A reference page returned 96 candidates with 56 sites. Separately, the 12-site producer sample returned policy material for 12 and one qualifying query route. | These sets may overlap. [Zero Gravity](https://www.zerogravitymanagement.com/contact-us/) accepts email queries with a logline in the body and no attachments. A pilot, one-pager or bible needs separate permission. |

An independent set chosen from industry and licensing rosters before consulting the snapshots contained ten contractors. The first partial US snapshot contained two. The dedicated Denver search contained two of three and the Durango search zero of two. None of those matches reached qualification. This small check exposes misses and cannot estimate national recall. No test seeded those firms or sent outreach.

The tests cover mixed requests, strict “only” wording, exclusions, unknown types, a six-audience plan, interruption, stale evidence, shared suppression, rank changes, low storage and a 10,000-record replay. Direct matched-budget comparisons to the old build for every industry, a one-slot regional UI run and full nationwide exhaustion remain unverified. Review samples were checked by Codex against public sources and cohort identities. Independent human signoff and inbox delivery remain untested.

## Reproduce locally

The online test may transfer considerable data and contact many public sites. Use the isolated app identity. Keep its temporary directory private. Set `TRIAL` to the path printed by the driver.

```sh
bash scripts/native-live.sh
python3 scripts/audit-discovery.py "$TRIAL/checkpoint.sqlite3"
cargo test --manifest-path src-tauri/Cargo.toml --locked live_tv_policy_sample -- --ignored --nocapture
cargo test --manifest-path src-tauri/Cargo.toml --locked live_non_storefront_samples -- --ignored --nocapture
```

The audit command creates new review sheets and stores the snapshot hash. Never overwrite an earlier draw. To inspect interrupted desktop review after a correction, use `bash scripts/native-live.sh --reopen "$TRIAL"`. Only the original test directory under the system temporary folder is accepted. Reopening creates separately named snapshots. The private sheets do not ship with the app.

For [rollback](upgrade-and-rollback.md), the baseline Git bundle restored at `56823ac`. An isolated upgrade and second open of the private legacy backup preserved 180 account identities, 357 evidence rows and 110 contacts, passed SQLite integrity and foreign-key checks and left the backup digest unchanged. The signed Apple Silicon debug bundle is local and has no Apple notarization. The normal bundle excludes the test driver. The isolated bundle ran the workflows. Real Ollama tests at `5ae573f` and `5c0a579` generated both a cited sales draft and a TV query, with review required. The earlier attempt had timed out waiting for a model slot. Starting a search, import or draft now cancels pending signal suggestions for that project. Timeouts remain possible on a busy machine. The last reload was slow with the 5.7 GB model in memory but completed successfully. The final code passed 241 Rust tests with 14 opt-in cases excluded from the default suite, 92 UI tests, four audit tests, formatting, strict Clippy and frontend lint. The isolated desktop workflows passed both offline and with Qwen. A complete new national trial after the last two safeguards remains outstanding.

These optional checks replay a read-only snapshot and exercise the upgrade on a disposable copy of a standalone legacy backup.

```sh
PROSPECTOR_AUDIT_DB="$TRIAL/checkpoint.sqlite3" cargo test --manifest-path src-tauri/Cargo.toml --locked replay_frozen_qualification -- --ignored --nocapture
PROSPECTOR_LEGACY_BACKUP="$PWD/artifacts/scale-recovery-56823ac/prospecting.sqlite3" cargo test --manifest-path src-tauri/Cargo.toml --locked verify_legacy_snapshot_upgrade_and_reopen -- --ignored
```
