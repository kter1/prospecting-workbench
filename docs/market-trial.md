# Can a seller act on the shortlist?

**Development build, 28 December 2026. The 95% target was missed.**
Use the shortlist for research and check the business, office and invitation
before acting. A confirmation is the app's judgment. A listing, a confirmed
operator and a business with a usable contact and two facts are different counts.

## Two clean desktop searches

Both trials used “I sell an AI receptionist to small businesses like plumbing
and HVAC companies” through the US desktop form. The original market included
plumbing and HVAC. Each approved project used threshold 70, band 4 and a
shortlist of up to ten. Free default sources ran without model calls, seed
prospects, outreach or optional files. Both ran the same isolated build
from `b8867bb`. The later change in `4e7df70` rechecked invited TV forms at
action time and included the approved URL in local exports. These measurements
precede that change. The runs shared upstream data, so repeatability does
not establish generalization.

| At the scoring checkpoint | A | B |
| --- | ---: | ---: |
| Original candidates | 8,745 | 8,745 |
| Additional related candidates | 2,966 | 2,966 |
| App-confirmed original operators | 2,322 | 2,326 |
| Original checks that reached a decision or failure | 545 | 544 |
| Failed original checks, included above | 69 | 69 |
| Original eligible operators | 61 | 60 |
| Displayed shortlist | 10 | 10 |
| Potential collisions flagged for review | 11 | 11 |
| Original candidates excluding Washington register acquisitions | 6,539 | 6,539 |
| Confirmed excluding Washington register acquisitions | 116 | 120 |
| Eligible excluding Washington register acquisitions | 60 | 60 |
| Active seconds to 2,000 original candidates | 8.8 | 9.2 |
| Active seconds to 2,000 app confirmations | 12.1 | 13.8 |
| Active seconds to at least three suggestions | 15.4 | 13.8 |
| First snapshot with 2,000 candidates and 50 eligible, seconds | 183.3 | 174.4 |
| First snapshot with 2,000 confirmations and 60 eligible, seconds | 220.6 | 218.2 |
| SQLite page reads, median / p95 across 24 reads | 137 / 278 ms | 131 / 256 ms |
| Highest observed app process RSS, excluding child processes | 318 MiB | 461 MiB |
| Watches across original and related markets / overdue at checkpoint | 570 / 0 | 567 / 0 |

Both searches were still running. The time to three suggestions measures
machine output. The trials did not time a seller's first independently
verified opportunity. In each trial the driver quit during import, quit
again during research, reopened, checked both milestones against the same
SQLite revisions, observed continued work and saved rank 11. Order and counts
matched at both milestones. The final save event carried no screen totals
and was checked for persistence only.

## Independent AI-assisted diagnostics

The original draws used seed 56823 plus run ID, stratified by website,
trade, state and source across every original status. A second draw used
56824 and one location per confirmed operator. Reviewers checked potential
duplicates against 11,711 memberships in each pool. In each trial 95 of
100 sampled confirmations came from the Washington register. The identity
review included unsuccessful and unresolved cases, with no replacements.

The contact review began with the actual shortlist, then a fixed shuffle
of other eligible operators up to 60. Each reviewer saved an independent
contact inventory before examining the offered values. An alternative
contact cannot rescue an incorrect primary. Unknown headcount was allowed.
Disputed or unverifiable facts received no credit within each review.

| Measure | A | B | Required on each run |
| --- | ---: | ---: | ---: |
| Supported original identity | 71/100 | 75/100 | 95/100 |
| Supported confirmed operator | 93/100 | 93/100 | 95/100 |
| Primary at the intended office | 55/60 (91.7%) | 56/60 (93.3%) | 95% |
| All offered contacts | 72/81 (88.9%) | 73/80 (91.3%) | 95% |
| Alternates alone | 17/21 | 17/20 | Included above |
| Distinct operators with correct primary and two facts | 38 | 51 | 50 |
| Shortlist passing all checks | 8/10 | 10/10 | Every entry |
| First 50 with correct primary | 45/50 | 47/50 | Diagnostic |
| All contacts in first 50 | 60/68 | 62/68 | Diagnostic |
| First 50 meeting identity, primary and fit checks | 30/50 | 42/50 | Diagnostic |

The original draws had 11 failures and 18 unresolved in A, 15 and 10 in B.
Five and nine duplicate failures respectively warrant investigation. Even
resolving every unknown in the sellers' favor could not yield 95/100.
The confirmed draws had three failures and four unresolved in A, four
and three in B. The full count after review and duplicate reconciliation
is unknown. Do not extrapolate 2,000 independently confirmed businesses.

Both reviews flagged a San Antonio line for Carrollton and a Michigan
alternate for a South Carolina business. A also found seven unoffered
contacts worth checking, a testimonial used as operational evidence and
a navigation button counted as a booking process. The first ten displayed
13 and 12 correct contacts respectively. Correct numbers alone do not
establish a second sales fact.

**Why the fit scores differ.** The two samples shared 57 business names,
domains and office localities, including 76 identical routes with the same
cited evidence. Reviewers disagreed on four routes, three of them primary,
and 12 combined verdicts. Nine of those 12 had identical app evidence
and readable pages. B passed 11 shared cases that A missed, while A passed
one that B missed. The three remaining points of difference came from
different firms. Keep both scores. Reconcile the same frozen pages against
a common rubric for scheduling prompts, repeated claims, trade and office
attribution. Neither AI-assisted review certifies release.

## What each source contributed

| Original acquisition source | Candidates each | Confirmed A / B | Eligible A / B | Original accounts found only there, each |
| --- | ---: | ---: | ---: | ---: |
| Overture Places | 4,393 | 80 / 82 | 39 / 39 | 4,393 |
| Washington Labor & Industries | 2,206 | 2,206 / 2,206 | 1 / 0 | 2,201 |
| Oregon Construction Contractors Board | 1,319 | 1 / 2 | 0 / 0 | 1,317 |
| NYC Department of Buildings | 767 | 0 / 0 | 0 / 0 | 767 |
| OpenStreetMap | 60 | 35 / 36 | 21 / 21 | 58 |

Removing one provider's observations at a time left nine original accounts
with another source. Five Washington, two Oregon and two map acquisitions
also appeared in Overture. The Washington opportunity in A had another source.
These are saved account links. Counting them does not simulate rerunning
verification without those facts. The new registers added 2,084 single-source
accounts, with zero qualified at either checkpoint. The required gain in two
jurisdictions outside Washington remains open.

Overture was still importing with 128,770,082 recorded bytes in each run.
Oregon recorded 384,786 bytes each. Washington recorded 1,285,869 and
428,623 bytes. NYC and the map adapter recorded zero. Cache reuse and
unmetered transfers make these measurements incomplete. Eleven of fifteen
map queries in A received no answer. Both map observations were partial.
The driver measured elapsed active time for the whole search. Attribution
of active time and reviewed error rates to individual providers is incomplete.

An earlier diagnostic on `5ab8450` reached 7,974 original candidates,
2,326 machine confirmations and 60 eligible. The Oregon register failed on
multiple classifications under one license. Keeping the classes together
restored 1,319 registrations in the saved-edition check and both clean runs.
The earlier run remains separate from the two scored samples.

## Recovery and coverage

The comparison to the [previous verification trial](verification-trial.md)
is limited to saved inputs. Reopening its database after migration retained
15,534 memberships, 15,682 source record links and 15,857 observation payloads.
This protects stored evidence. It cannot prove that new imports recover
every business. Both live trials shared 7,408 exact provider, record key
and payload matches with the archive. Source ranges and run times differed.

**Saved evidence replay.** Rechecking the same 60 previously eligible
locations retained 46 across 45 operators. An AI-assisted review supported
46/46 primaries, 57/57 offered contacts, 45/46 fact pairs attributable to
the target, 44 distinct operators with both contact and fit, and 9/10 of the
reranked shortlist. Holding 14 locations also removed nine previously
supported primary contacts, twelve supported routes and five opportunities
that had both a supported primary and fit. A stricter test can hide useful
businesses. Trace each lost contact to the exact office, permission or
evidence that would restore it. Do not use this replay as a fresh score.

**Regional checks.** The frozen [SBA 7(a) roster](https://data.sba.gov/dataset/7a-504-foia)
sample included twelve industry-coded positives and three negatives in
each of eight areas. The pairs were Brooklyn and Rockingham, Chicago and
Medina, Dallas and Hill Country towns, and Las Vegas and northern Arizona
towns. Loan records do not establish current operations. A targeted check
found three plausible archived businesses. Two Medina examples appeared in
both trials and in the overlap. The Las Vegas example was outside the
overlap. None qualified. Seven areas lack a demonstrated positive recovery,
and the complete independently checked roster remains outstanding.

**Without a website.** We froze ten listings each in Houston, Walla Walla and
Indianapolis before checking phones. None had a website in the input.
A separate AI-assisted investigation found eight with two credible
publications, ten with one and twelve with none. All eight pairs involved a
business site found later. Seven records raised conflicting numbers and eight
had uncertain scope. These issues can overlap. Withdrawal, duplicate-source
and recovery checks worked on the eight pairs. No real example established
two independent sources for a business that actually lacked a site. Keep
the office-specific two-source rule in place. A failed website lookup alone
cannot classify a business as having no website.

## Other seller searches

Independent AI-assisted checks reviewed all eligible entries and the
actual shortlist at each observation. The denominators cover offered
routes, including alternates. Incomplete controls hit diagnostic time
limits while research continued. Their UI counts were already behind
the captured database, so only the database totals are reported. A
completed desktop workflow can still have gaps at the source level.

| Search | State | Original | Confirmed | Eligible | Supported routes | Shortlist passing |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| US literary representation | Complete | 6 | 4 | 0 | None | Empty |
| US TV pilot queries | Incomplete, 180 s | 739 | 28 | 1 | 1/1 | 1/1 |
| Durango trades | Complete | 15 | 7 | 2 | 3/3 | 2/2 |
| Portland, Maine tattoo appointments | Complete | 29 | 4 | 1 | 1/2 | 0/1 |
| Colorado research institutions | Incomplete, 165 s | 257 | 46 | 7 | 5/11 | 0/3 |
| Denver restaurant reservations | Incomplete, 90 s | 7,434 | 12 | 0 | None | Empty |
| Los Angeles County veterinary reminders, sealed offer | Incomplete, 91 s | 2,336 | 18 | 4 | 3/4 | 0/3 |

The single TV policy covered a written TV query. No unauthorized suggestion
was observed in this limited review. Keep the pilot, one-pager and bible
out of the message unless separately invited. Literary checks missed
potential fiction submission instructions. An empty list cannot demonstrate
accuracy. The positive, restricted and withdrawn policy fixtures remain
necessary.

Investigate the purpose of the tattoo shop's primary address and separate
piercing walk-ins from tattoo appointments. For research institutions,
distinguish a university, its departments and outside contractors, then
require two facts about relevant laboratory operations. For restaurants,
check whether the approved rules actually measure reservations. Review
the family-run examples that had booking evidence but fell below threshold.
The unfamiliar search surfaced veterinary businesses, but generic animal
terms and FAQs did not prove vaccination or reminder workflows. Check
booster schedules and appointment evidence. Across these controls 10/15
primaries and 13/21 offered routes were supported. Three of the 15 eligible
entries passed the combined test. Do not combine the niche results with the
US plumbing and HVAC benchmark.

## What the free sources can establish

| Source and scope | Permitted use in Prospector | Limits and refresh |
| --- | --- | --- |
| [Oregon CCB](https://data.oregon.gov/business/CCB-Active-Licenses/g77e-6bhs) | Find active registrations. A trade in the name needs confirmation. Keep multiple classes under the same registration. | Filtered public edition, six-hour success cache. |
| [NYC DOB](https://data.cityofnewyork.us/Housing-Development/DOB-License-Info/t8hj-ruu2) | Discover listed plumbing businesses. An individual's license cannot establish business ownership. | Same public edition limits as Oregon. |
| [California CSLB](https://www.cslb.ca.gov/OnlineServices/DataPortal/ContractorList) | Optional contractor master CSV. A mailing address alone cannot prove service area. | Set `PROSPECTOR_CSLB_LICENSE_MASTER_CSV` to a local file no larger than 160 MiB modified within 30 days. Excluded from default trials. |
| [Washington register](https://data.wa.gov/Labor/L-I-Contractor-License-Data-General/m8qx-ubtq) | Check a registration within its jurisdiction. Confirm the office and business purpose separately. | Public filtered register. Keep its edition and observe retry delays. |
| Wikidata [production credits](https://www.wikidata.org/wiki/Property:P272) and [association membership](https://www.wikidata.org/wiki/Property:P463) | Discover US producer candidates. Only the producer's current invitation can authorize a pitch. | Pages of 100. Preserve the cursor on interruption and respect provider backoff. |
| Optional public profiles | Supply cited operational facts from supported publications. Copies of another source do not supply an independent phone vote. | Opt in with `PROSPECTOR_PUBLIC_PROFILES`. A failed lookup cannot renew facts. |

Filtered public register downloads request a sentinel row beyond 10,000
and enforce an 8 MiB transfer limit. Truncation, conflict and provider delay
must remain visible. The much larger California file is read locally.
Keep source, record key, edition, scope, date and original observation when
adding a connector. Distinguish the publisher from the upstream origin.
Do not promote a discovery source to proof of ownership or sales fit by volume.

## Release decision and remaining work

Keep manual review on. The tests show that discovery can return thousands
of candidates while research continues. They do not establish 95% accuracy,
broad regional recovery, or independent validation of the full operator count.

1. Compare the disputed branches using the same dated office listings,
   direct line, extension and purpose. Treat donation, advising and consumer
   booking channels separately. Retest the lost legitimate contacts as well
   as the erroneous approvals.
2. Review duplicate and subsidiary decisions across all original statuses.
   Obtain a second independent review of disputed cases. Confirm that removing
   bad rows still leaves the required volume. Preserve unresolved listings.
3. Require two offer-specific operational facts. Use the gaps in scheduling,
   veterinary reminders, laboratory purchases and reservations to test
   whether the planned rules reflect the approved offer.
4. Demonstrate a real site-free phone pair, measurable gains outside Washington
   and positive recovery in every comparison market. Finish interrupted
   controls, then rerun both national trials on the exact proposed release.

## Local verification

The locked Rust suite passed 302 tests with 18 opt-in tests skipped in the
default run. Additional checks covered a 257 MiB backup round-trip, the
legacy workspace upgrade and reopen, a frozen qualification replay, page
latency and the retained Oregon edition. Rust formatting, strict Clippy,
frontend lint, 95 frontend tests, the production frontend build and 29
audit tests passed. The regular macOS package is a locally signed debug
build. It has no native test driver.

The isolated desktop fixture uses fictional businesses for the contact
export, wrong-office hold, undo, follow-up, suppression, project switch
and Qwen draft checks. Earlier attempts stalled around the follow-up step.
One concurrent run saved the date in SQLite but the driver stopped advancing.
The test now waits for the editable date and save control, reports each
transition and disables background throttling only in the native test
window. Keep heavy compilation separate from local model trials.
A stalled driver does not establish a model timeout. The underlying cause
of the intermittent stalls is unresolved.
After these test changes the isolated workflow passed once without a
model and twice in sequence with real local Qwen. Each model run retained
both cited drafts, reopened the due follow-up from Today and kept notes
and restrictions intact across two projects and a reload. No contact
was made. These runs tested fictional businesses only.

## Rerun the checks

Use [upgrade and rollback](upgrade-and-rollback.md) for a separate pre-change
checkout and the corresponding private data. Run the following from the
repository root on macOS. The live driver writes to a temporary private
directory. Retain its printed path and sealed snapshots. Repeat the live
command in a second clean project before evaluating repeatability.

```sh
pnpm lint
pnpm test
pnpm build
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --manifest-path src-tauri/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --locked
python3 -B scripts/test-audit-discovery.py
PROSPECTOR_NATIVE_QWEN=1 bash scripts/native-test.sh
bash scripts/native-live.sh --run-built
```

Set `TRIAL` to a driver directory and `BASE` to an archived native directory.
The source comparison keeps memberships that have another saved origin and
recounts distinct operators. It never promotes saved results to verified gains.

```sh
python3 -B scripts/audit_sources.py "$BASE/checkpoint.sqlite3" "$TRIAL/checkpoint.sqlite3"
python3 -B scripts/audit-discovery.py "$TRIAL/checkpoint.sqlite3"
```

Before exposing decisions, give reviewers only the blind discovery and
confirmed sheets plus the pool. Complete both sheets including contact
inventories, then seal with `--lock-inventory`. Complete the remaining
review, recovery and collision sheets and use `--validate` for each trial.
Keep private evidence outside Git. The final `--validate --release DIR`
step also requires the independent proof files described in
[`audit_protocol.py`](../scripts/audit_protocol.py). These include both
trials on the same build, seven distinct completed desktop controls,
the sealed offer and geography, restoration, source reconciliation, recovery,
a site-free example and independent review. A second reviewer must resolve
disputes. Regenerate the unseen challenge before further tuning.

The controlled queue test stages 10,000 records, an unavailable provider
and a simulated model delay. Both due checks started within 60 active
seconds and pause stopped new claims within two seconds. This does not
measure live provider latency. Watches share twelve research slots while
the app is open. Provider delays take precedence. Other transient retries
use five minutes, one hour and one day before deferring further attempts.
