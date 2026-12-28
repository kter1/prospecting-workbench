# How well does Prospector verify a business?

**Development trial, 28 December 2026. Keep outreach under manual review.**
The desktop app found thousands of candidates and kept researching through
two restarts. The 95% goal applies separately to business identities, primary
contacts and every contact offered as usable. No automated count establishes
accuracy. This report distinguishes the observations from the evidence review.

## Latest live US run

After the office, scheduling and evidence corrections, the desktop test
repeated the AI receptionist search from scratch with product code `07fada1`.
It used the same query, threshold and sample rules described below.
It reached 2,000 original candidates in 15.5 active seconds, 2,000 machine
confirmations in 17.0 and three automatic matches in 18.5. Discovery was
still running at both milestones.

### Accuracy against the release criteria

**Keep this build in development.** The machine reached the volume target.
Independent AI-assisted review of the frozen results missed the quality goals.
Unresolved records stayed in every denominator. No human certification or
contact attempts took place.

| Check | Supported | Required |
| --- | ---: | ---: |
| Original identities | 62/100 | 95/100 |
| Exact primary contact usable at the right business and office | 54/60 (90%) | 57/60 |
| All usable contact values, including alternates | 68/80 (85%) | 76/80 |
| Two distinct facts attributable to the intended business | 50/60 | Measured separately |
| Distinct operators with correct primary contact and both facts | 48/60 | 50 |
| Actual shortlist meeting all three criteria | 8/10 | 10/10 |

**Discovery.** The blind review checked 100 original candidates against the
15,534-account pool. Seventeen failed, including six duplicates, five large
employers, three closed or dissolved businesses, two suppliers or rental firms
and a referral network. Of 21 unresolved cases, seven lacked identity evidence,
seven lacked location evidence, four lacked proof of activity, two had disputed
ownership and one lacked trade evidence. Exact employee counts were unavailable
for 98 businesses. Size ranges could still establish an exclusion.
Support was 21/22 Washington, 41/78 Places, 28/37 without sites, 34/63 with
sites, 30/48 plumbing and 32/52 HVAC. No map listings were drawn.

**Qualification.** The second review reread 146 pages across all 60 eligible
results. Every displayed contact value appeared on a live page. Eight routes
were for the wrong offices and four remained unresolved. Twelve of 12 emails
and 56 of 68 phones were supported. Both facts were present on 52 sites and
attributable to the intended business on 50. Forty-nine locations passed
all checks. Two had distinct regional pages but the same legal name, leaving
48 distinct operators. The first 50 yielded 41 passes. The shortlist misses
were a different city's phone and a general advice excerpt.

### Last correction and replay at `55ed114`

One site listed eight numbers followed by parenthesized town names. The
app offered seven wrong lines and omitted the correct Montgomery number.
It had treated a postal box as another office address. The correction matches
each phone to its own town when several appear in a list and keeps mailing
boxes from overriding separate phone evidence.

All 60 previously eligible businesses survived read-only rescoring. Only
the contact set for the 43rd reviewed firm changed. Seven incorrect routes
were held and the independently corroborated local number became primary.
The company's service instructions, contact page and office list all supported
it. Using the original verdicts plus that separate observation yields
**55/60 primary contacts (91.7%)**, **69/74 total contacts (93.2%)** and
**49 distinct operators** meeting the combined criteria. The shortlist
remains 8/10. One wrong-market primary and four unresolved routes remain.

This is a targeted replay on the same evidence that revealed the defect.
It neither reruns live discovery nor provides a new accuracy estimate. No
replacement rows were sampled. The original live results above stand. The
independent Colorado and historical extraction checks retained their scores.

### Breadth and timing

| Milestone | Active seconds | Original | Related | Confirmed | Checked | Eligible | Shortlist |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Comparison | 437.7 | 9,125 | 4,243 | 2,337 | 464 | 50 | 10 |
| Final review | 569.5 | 10,340 | 5,194 | 2,377 | 600 | 60 | 10 |

The review covered 15,682 source records and 15,534 project accounts.
The original audience included 3,846 businesses without a website, 415
provisional locations in 126 groups and 7,548 pending identities. None
of the 10,340 had a recorded employee band. Of 600 completed checks, 60
were eligible, 315 needed review, 74 were rejected and 151 failed.
Another eight checks were in progress. The 60 eligible businesses used
59 domains. The 100-discovery sample included 37 businesses without sites.

| First source | Original candidates | Machine-confirmed | Eligible |
| --- | ---: | ---: | ---: |
| Washington Labor & Industries | 2,206 | 2,206 | 0 |
| Overture Places | 8,074 | 144 | 50 |
| OpenStreetMap | 60 | 27 | 10 |

**Duplicate sensitivity.** Holding both sides of all 13 flagged pairs leaves
2,351 machine confirmations. Also holding 15 address-only pairs leaves
2,321. Both scenarios still exceed the 2,000 volume goal. Eligible counts
would fall to 57 and 56 respectively. Neither scenario affects the shortlist.
The review retains all 60 eligible results in the denominator. Of the 2,377
confirmed operators, 2,031 were still awaiting deeper research. Washington
provided 93% of confirmations, all from active registrations.

**Retention on comparable inputs.** All 13,416 Places IDs matched the
corresponding first 13,416 baseline IDs as a set. The baseline read eight
additional row groups in the same file and edition, accounting for all 518
remaining baseline Places IDs. The two live map samples shared 48 of 60 IDs.
Twelve differed on each side. Twelve of 15 map requests failed across mirrors.
Original versus related assignments were identical for all 13,464 shared
source IDs. These observations leave map coverage and unvisited areas open.

**Desktop reliability.** Both pinned milestone snapshots matched the UI totals
and exact shortlist order. The app quit at 1.9 seconds during import and 6.1
seconds during research. Two more checks completed between the second quit
signal and that diagnostic copy. It was excluded from scoring. The same search
resumed with zero lost memberships, evidence or jobs. Rank 11 was saved,
filtered and reopened. The last copy had 10,488 original candidates and one
saved result. All five copies passed hash, SQLite integrity and foreign-key
checks. The review copy was 130,392,064 bytes. Its SHA-256 starts with
`7d6a0b04444ae58f`. Private evidence is under `artifacts/verification/pinned`.
The independent local Qwen fixture also passed on the tested build.

## What the seller can rely on

* Discovery keeps identifiable businesses, including listings without websites.
  The shortlist is capped at ten. Other qualified results, original and related
  discoveries, unresolved ownership and Watchlist work remain accessible.
  The app runs checks while open. Returning to a search resumes its saved work.
* The business, location, contact and reasons for fit are separate decisions.
  A business may be confirmed with no usable phone. A published phone alone
  says nothing about missed calls, interest, consent or staffing. A company
  may have a usable general inbox and still prohibit TV pitches.
* A verified company site can supply a work address or phone. Without a site,
  require two credible, independent sources for the same business line, office
  and operator. Copies and untraceable listings cannot cast extra votes.
  The app retains evidence of conflicts and withholds unsupported routes.
* Two distinct cited facts must support fit. Credible outside profiles can
  provide operational evidence. A TV pitch requires a current invitation on
  the producer's own site, the right format and a permitted written route.
  See [TV discovery](tv-discovery.md).
* Uncertain locations stay searchable in provisional groups. Operator
  assignments can change while notes and decisions stay with the project.
  Verify shared numbers, parent companies and franchise boundaries before
  acting. Manual review remains necessary even with a valid citation.

## Test design and earlier national attempts

> I sell an AI receptionist to small businesses like plumbing and HVAC companies

The test submitted the normal desktop form in an empty US project. Original
markets were plumbing and HVAC, threshold 70, quality band 4, shortlist 10.
There were no fixtures, model calls, paid services, messages or form submissions
to prospects. Known employers over 50 were outside scope. Unknown size stayed
in discovery. All 9,125 original account size fields were unknown at the
`21d94be` checkpoint. Being small remains unverified without separate evidence.

| Build and observation | Active seconds | Original | Related | Confirmed original operators | Checked | Eligible | Shortlist |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Starting build `e2de2e9`, comparison | 376 | 8,287 | 5,312 | Unavailable | 593 | 50 | 10 |
| Revised desktop `21d94be`, comparison | 413 | 8,584 | 3,966 | 2,324 | 437 | 50 | 10 |
| Same revised run, review checkpoint | 451 | 9,125 | 4,243 | 2,345 | 492 | 60 | 10 |

These are milestones during discovery. The app first reached 2,000 candidates
in 19.8 active seconds, 2,000 confirmed in 23.8 and three automatic matches in
25.3. It took longer to reach 50 eligible matches than the starting build.
Network responses, machine load and source mix varied. No speed cutoff was
applied. The previous [scale trial](scale-trial.md) used older rules.

The review checkpoint had 13,487 source records across 13,368 project accounts.
Of 9,125 original candidates, 3,610 had no website. Machine decisions were
2,345 confirmed, 350 locations in 110 provisional groups, 6,429 pending and one
excluded. Completed checks comprised 60 eligible, 248 needing review, 63 rejected
and 121 failed. Another ten checks were in progress. The 60 eligible results had
60 distinct domains. A distinct domain does not prove separate ownership.

| First source | Original candidates | Confirmed | Eligible |
| --- | ---: | ---: | ---: |
| Washington Labor & Industries | 2,206 | 2,206 | 0 |
| Overture Places | 6,859 | 106 | 44 |
| OpenStreetMap | 60 | 33 | 16 |

**Coverage is concentrated.** Washington supplied 94% of confirmations.
The official registration covers the business, trade and mailing location.
It cannot establish service territory or eligibility to contact. Twelve of
15 map queries got no answer. The Overture reader was still running after
11,221 source rows and 185,433,228 bytes. The national result cannot measure
all US coverage. Ten possible collisions across confirmed operators were flagged
for review. The machine count precedes final manual duplicate adjudication.

## Earlier evidence review at `21d94be`

**The release criteria were missed.** The following are independent AI-assisted
diagnostics on the frozen results, with no human certification.

| Check | Supported | Required | Finding |
| --- | ---: | ---: | --- |
| Machine-confirmed original operators | 2,345 | 2,000 | Volume reached, duplicate review incomplete |
| Original business identities | 68/100 | 95/100 | 9 failed and 23 unresolved |
| Primary contact at the correct business and office | 49/60 (81.7%) | 57/60 | 3 wrong and 8 unresolved |
| All contacts shown as usable | 62/77 (80.5%) | 74/77 | 7 wrong and 8 unresolved |
| Two separate facts attributable to the operator | 45/60 | Measured separately | 47 sites showed two facts, two had attribution issues |
| Operator, primary contact and two facts together | 43/60 | 50 | 38 of the first 50 passed |
| Actual shortlist passing all checks | 9/10 | 10/10 | A national route lacked local operator evidence |

**Identity.** A separate reviewer checked names and possible duplicates against
the full 13,368-account pool before seeing app verdicts. The nine failures
comprised three larger employers, two dissolved businesses, two suppliers, a
duplicate and an unrelated service. Unresolved evidence concerned trade (7),
current activity (6), identity (4), operator (3) and location (3). Exact size
was unknown for 96. Of 75 Places records 45 were supported, along with 22 of
24 Washington records and the one map listing. Support was 39/60 with sites
and 29/40 without. A current registration and a bond from the same agency
count as one source. Only one public map listing was sampled.

**Contacts.** Independent rereads succeeded for 58 of 60 sites. Robots access
and a verification screen prevented two checks. Exact values appeared on live
pages for 58/60 primaries and 75/77 routes. Matching digits alone would have
reported 96.7% for primaries while missing wrong offices and unrelated
operators. The supported routes comprised 53/68 phones and 9/9 emails.
Two wrong-office primaries had correct alternates. Neither alternate rescued
the original score. A recognizable phone cannot establish delivery, ownership
of a branch or permission to send a pitch.

**Changes after the audit.** The next build checks repeated location conflicts
across company pages and links branch labels to repeated phone numbers.
It excludes recruitment forms, customer stories and repeated speed promises
from customer intake evidence. It also recognizes client scheduling separately
from managing employee shifts. These changes do not revise the audited score.

Two separate replays checked `07fada1`. Neither replay is a fresh random sample.

* Rescoring the original 60 saved evidence packages kept 52 eligible. Seven of
  the eight withheld had failed the combined check. One was a supported match.
  Forty-two of the remaining 52 had passed the original combined check, 43 had
  supported primary routes and 53 of 66 routes were supported. This pass did
  not fetch or re-extract HTML, rerank the shortlist or replace any business.
* Re-extracting 20 saved pages from seven operators and checking the evidence
  across pages held all seven known wrong routes, including both wrong-office
  primaries. Seven of eight valid routes survived. A valid line also published
  by three other offices stayed on hold. This targeted regression set was
  selected because of known errors. Never extrapolate it to national precision.

The seed was 56823 plus the run ID. The first draw included pending, provisional
and excluded records in the original population. The 100 selected included
40 without websites. The second draw included the actual ten shortlisted
businesses and 50 other eligible results. No replacements. Unresolved cases
count against the respective thresholds. The Washington display reason did
not name the trade in plain text during this run, so its license codes fell
in the generic trade stratum. The sample stayed fixed. Future rows include
the trade label. Automated review and source rereads are diagnostics.
Independent human adjudication and exhaustive missed-route checks remain open.

## Other attempts and recovery

* A development pass before direct Washington discovery reached 50 automatic
  matches at 78 seconds with 3,985 original records and only 67 confirmed. The
  retained 436-second snapshot included all 13,994 baseline provider IDs
  (13,934 Places and 60 map) without changing original versus related assignment.
  Splitting 150 earlier account groups into 399 provisional locations explains
  the additional accounts on those inputs. This comparison tests retention
  on overlapping inputs. It does not measure nationwide recall.
* The first Washington trial reached 9,984 original candidates, 2,298 machine
  confirmations and 60 eligible at 543 seconds. One check finished between
  screen and database capture. Order matched, checked counts were 1,015 and
  1,016. Its diagnostic supported 71/100 discoveries with seven failures and
  22 unresolved. It supported 52/60 primary contacts, 81/100 displayed contacts,
  43/60 pairs of facts, 38/60 combined and 9/10 shortlisted. The revised code
  holds ambiguous branch numbers, restricted lines and employee inboxes with
  unclear roles. It also stops generic calls to action and repeated emergency
  service descriptions from earning independent credit.
* In the revised run, both comparison and review snapshots matched the UI
  totals and exact shortlist order. The driver pinned each SQLite copy
  while the displayed page held the project lock. It quit during import and
  again during research. No membership, job or evidence IDs disappeared.
  The test saved rank 11, found it through the filter and reopened its evidence.
  At close there were 62 automatic matches. The two later matches are outside
  the sample. The terminal save event has no page totals to compare. All five
  saved SQLite copies passed integrity and foreign-key checks.
* The isolated fixture passed project isolation, reload, notes and suppression.
  A separate Ollama test persisted a real Qwen draft with citations and footer
  for a fictional sender. No communication was sent. The legacy workspace
  migration and reopen test passed on a standalone copy. See the
  [rollback guide](upgrade-and-rollback.md).

### Contact recovery on identical inputs

| Input | Earlier extractor | Revised extractor |
| --- | ---: | ---: |
| Nine known misses in original cleaned text | 0/9 | 3/9 |
| Same misses, both extractors given identical refreshed HTML | 0/9 | 8/9 |
| Eligible contacts on readable Colorado roster sites | 1/6 | 4/6 |

Refreshed HTML can recover link and structured details lost in earlier text.
Those results cannot reconstruct the original pages. One historic route was
still missed and one business had an additional number to check. The revised
extractor accepted eight of eight positive synthetic cases and rejected all
eleven negatives. Those controls do not contribute to live precision.

Colorado was set aside in advance. Ten specific roster businesses were chosen
after development, before inspecting coverage. Eight sites were readable and
six yielded eligible comparison contacts. Both builds found one of five roster
businesses in Denver and four of five in Durango. Two eligible routes remained
missing. The in-progress national snapshots covered one of ten in this separate
comparison. Roster entries were never fed into discovery.

### Businesses without a site

The [connector notes](overture-evaluation.md) describe 30 listings across
Seattle, Portland in Oregon and New York City. Twenty-nine had a phone and
two matched an Oregon registry phone. Neither established the required
independence and trade. The sample lacked a small market. No live case
demonstrated the entire two-source path. The fictional regression checks a
single source, a copy, genuine corroboration, withdrawal, recovery, conflict and
reopening. A registration alone never unlocked a business phone in this test.

## Other searches

These diagnostics are separate from the national sample. Original candidate,
confirmation and qualification counts use the database at each observation.
Completed snapshots agreed with screen counts and shortlist order. For
the time-limited controls the UI and database could advance between reads.
The incomplete observations support no release or coverage claim.

| Search | Observation | Original | Confirmed | Eligible |
| --- | --- | ---: | ---: | ---: |
| Denver trades | 75 s, incomplete | 753 | 50 | 29 |
| Phoenix trades | 75 s, incomplete | 1,179 | 18 | 13 |
| El Paso trades | 76 s, incomplete | 138 | 26 | 12 |
| Durango trades | Completed | 15 | 7 | 2 |
| Portland, Maine trades | Completed | 11 | 6 | 2 |
| Denver restaurants | 75 s, incomplete | 7,288 | 21 | 1 |
| Colorado research institutions | 75 s, incomplete | 246 | 31 | 7 |
| New York publishing and literary agencies | 75 s, incomplete | 121 | 21 | 5 |
| TV submissions | 75 s, incomplete | 398 | 72 | 1 |
| Literary representation | Completed | 6 | 4 | 1 |
| Portland bicycle repair | Completed after mapping | 5 | 4 | 0 |
| Portland tattoo shops | Completed before scheduling fix | 27 | 2 | 0 |

The original Durango capture raced the last update. After waiting for settled
counts, Durango and Portland agreed with the database. Durango without the
comma also returned 15, seven and two. A saved-page spot check found
emergency and booking evidence and a business already advertising live
answering. A service workflow does not establish unmet demand.

The bicycle offer initially returned zero twice. Buyer parsing and a category
mapping recovered five. This is now a regression case. Commuter-specific fit
remained uncertain. A new unmapped appointment scheduling search found
27 tattoo businesses. The two confirmed shops had appointment and walk-in
language, but the plan had selected workforce scheduling. The follow-up fix
separates client booking from employee shifts for newly approved searches.
Repeating the same offer returned 27 candidates, three confirmed and one
qualified with separate appointment and walk-in statements. Repeating
the AI receptionist offer in Durango returned 15 original candidates, seven
confirmed and two qualified. Both had emergency service and appointment facts.
Both runs finished with matching UI totals and order. A subsequent change
checks office-specific phone evidence across pages.

Literary representation had one eligible agency. The saved evidence mixed an
agent's instructions with a different agent's genre. Confirm the exact agent,
submission requirements and restrictions before use. One automatic TV match
does not mean the other 397 producers accept unsolicited pilots. The short
regional and specialist controls lack independent, exhaustive quality audits.

## How to reproduce

From the repository root on macOS, use the isolated test bundle. The driver
refuses a normal application bundle. The live command contacts public sources.
Keep the private path it prints. Use a fresh location for each audit.

```sh
bash scripts/native-live.sh
python3 scripts/audit-discovery.py "$TRIAL/checkpoint.sqlite3"
python3 scripts/audit-discovery.py "$TRIAL/checkpoint.sqlite3" --validate
```

Set `TRIAL` to the printed directory before running the Python commands.
Run validation only after independent reviewers complete the generated sheets.
Start with the blind discovery and pool sheets. Then check the primary and
every displayed alternate, two distinct citations, duplicates and exact
shortlist membership. Keep the raw database, citations and sheets private.
The earlier local copy is under `artifacts/verification/frozen`. Its review
checkpoint SHA-256 starts with `0f14f2a54badb745`.

The optional `PROSPECTOR_CSLB_LICENSE_MASTER_CSV` path accepts an official
California License Master CSV under 160 MiB modified within 30 days.
`PROSPECTOR_PUBLIC_PROFILES` can point to a local JSON array of records with
`kind`, `name`, `location`, `phone` and `url`. Supported kinds are
`association`, `chamber`, `booking` and `registry`. The app checks the live
page and its scope. The file itself supplies no proof or independent phone vote.

The earlier checkpoint also predates changes preserving the age of cached
registry evidence, checking direct Washington registrations by license and
operator, and keeping research institution relationships separate. These have
focused tests. The latest national run used those changes.

## Release decision

Keep this build in development. The next test should prioritize independent
trade and activity evidence outside Washington, operator and branch resolution,
and legitimate shared switchboards. Keep the original-market denominator
fixed, rerun from a blank project and independently review a fresh sample
before claiming 95%. Report website availability, reachability, fit and
identity separately.
