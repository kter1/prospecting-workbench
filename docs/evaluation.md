# Evaluation

How Prospecting Workbench performs, measured two ways: against a small labelled corpus that runs in CI, and against the real public sources.

The second measurement is the one that matters, and it is reported here as it came out, including the runs that found nothing.

## What is measured

**Offline relevance** (`src-tauri/src/eval_fixtures.rs`, runs in CI). Four requests are run through the real planner, extraction and scoring against hand-labelled company pages. A floor test holds precision at 1.00 and recall at 0.66 or better. The pages were written alongside the rules, so this checks that the mechanism works and catches regressions. It says nothing about yield on real companies.

**Live yield** (`scripts/live-search-eval.sh`, run on request by the `live evaluation` workflow). Eight requests, one per kind of product the app has curated signals for, each in a different part of the country, run end to end against the live sources: discovery, crawling real company websites, scoring and ranking. Each asks for up to 10 strong matches. The private local report records, per request, how many candidates were found, how many had a website, how many were researched, how many pages yielded evidence, how many qualified, and for every match the quoted sentence and its URL.

The live runs execute on a GitHub-hosted runner with no local model. That matters for one lane: reference-data discovery uses the local model to name the kind of organization a description implies ("a screenwriter seeking representation" means literary agencies). Without it the lane falls back to words from the description, so these runs understate that lane.

## Live results

### Run 1: before any fix (10 November 2026, commit `15511d7`)

The first time the live evaluation was ever run. Eight requests, up to 10 strong matches each.

| Request | Found | Researched | Strong | Near |
|---|---|---|---|---|
| Payroll software, restaurants, Austin TX | 46 | 46 | 0 | 8 |
| HIPAA compliance, dental practices, Pennsylvania | 0 | 0 | 0 | 0 |
| Screenwriter seeking representation, United States | 0 | 0 | 0 | 0 |
| After-hours answering, plumbers, Denver CO | 0 | 0 | 0 | 0 |
| Point of sale, coffee shops and bakeries, Seattle WA | 0 | 0 | 0 | 0 |
| Reputation and SEO, HVAC contractors, Phoenix AZ | 1 | 1 | 0 | 0 |
| Managed IT, accounting firms, Ohio | 1 | 1 | 0 | 1 |
| Fleet tracking, moving companies, Florida | 0 | 0 | 0 | 0 |

**No strong matches.** The near matches were mostly wrong: for Austin, the top three were restaurants in Louisiana, New York and Los Angeles.

What went wrong, in order of damage:

1. **The map lane returned nothing for every request and reported nothing.** Any failure other than a rate limit was dropped silently, so a failed source looked like an empty area.
2. **One of three map mirrors holds Switzerland only.** A third of every U.S. search went to it and came back as a successful, empty answer.
3. **The reference-data lane misread audiences.** Entity search matched titles and aliases: "dental practices" resolved to journal articles, "moving companies" to films.
4. **Out-of-area companies were kept.** When that lane fell back to the whole country, companies recorded in other states were listed as near matches.
5. **The plan mixed product and audience.** "IT support for accounting firms" also looked for signs that an accounting firm needs an accountant.

Each of these is fixed, with a test named for the failure.

### Run 2: failures reported, wrong matches still present (commit `9f63dba`)

With failures no longer silent, the cause of the empty map lane became visible. Every request carried a warning like this one:

> 3 of 4 OpenStreetMap requests failed (overpass-api.de: HTTP 502; overpass.kumi.systems: timed out). No mapped businesses could be read, so this is a source failure, not an empty area.

The one request in four that "succeeded" was the Switzerland-only mirror answering with nothing. Reference data was still filling the gap from the wrong source: "coffee shops in Seattle" returned 44 candidates and 8 near matches, led by grocery co-operatives and an inn in other states. That led to fixes 2, 3 and 5 above being tightened.

### Run 3: after all fixes (commit `9f6b5df`)

| Request | Found | Strong | Near | What the app reported |
|---|---|---|---|---|
| Payroll software, restaurants, Austin TX | 0 | 0 | 0 | 2 of 2 map requests failed (timeouts) |
| HIPAA compliance, dental practices, Pennsylvania | 0 | 0 | 0 | 8 of 10 map requests failed (timeouts, HTTP 502) |
| Screenwriter seeking representation, United States | 0 | 0 | 0 | No matching kind of organization found |
| After-hours answering, plumbers, Denver CO | 0 | 0 | 0 | 2 of 2 map requests failed (timeouts) |
| Point of sale, coffee shops and bakeries, Seattle WA | 0 | 0 | 0 | 4 of 4 map requests failed (timeouts) |
| Reputation and SEO, HVAC contractors, Phoenix AZ | 0 | 0 | 0 | 4 of 4 map requests failed (timeouts, HTTP 504) |
| Managed IT, accounting firms, Ohio | 0 | 0 | 0 | 8 of 8 map requests failed (timeouts, HTTP 504) |
| Fleet tracking, moving companies, Florida | 0 | 0 | 0 | 9 of 10 map requests failed (timeouts, HTTP 502, 504) |

**Still no strong matches, and now no wrong ones either.** Run 1 listed 9 near matches, almost all the wrong kind of company or in the wrong state. Run 3 lists none, and tells the user exactly which source failed and how.

### Runs 4 and 5: from a home connection (release 0.2.0)

The first three runs were on GitHub's machines, where every map request failed. These two were run a few minutes apart from a home internet connection on a Mac, on the released 0.2.0 code.

| Request | Run 4: found / strong / near | Run 5: found / strong / near |
|---|---|---|
| Payroll software, restaurants, Austin TX | 0 (2 of 2 map requests failed) | 0 (2 of 2 failed) |
| HIPAA compliance, dental practices, Pennsylvania | 0 (11 of 12 failed) | 45 / 1 / 33 (9 of 11 failed) |
| Screenwriter seeking representation, United States | 49 / 0 / 10 | 48 / 0 / 13 |
| After-hours answering, plumbers, Denver CO | 0 (2 of 2 failed) | 0 (2 of 2 failed) |
| Point of sale, coffee shops and bakeries, Seattle WA | 0 (4 of 4 failed) | 0 (4 of 4 failed) |
| Reputation and SEO, HVAC contractors, Phoenix AZ | 49 / 1 / 40 (2 of 4 failed) | 49 / 1 / 40 (2 of 4 failed) |
| Managed IT, accounting firms, Ohio | 0 (8 of 8 failed) | 3 / 0 / 3 (6 of 7 failed) |
| Fleet tracking, moving companies, Florida | 4 / 2 / 1 (6 of 8 failed) | 0 (9 of 10 failed) |

**The strong matches are right.** Across both runs the app named four distinct strong matches. Judged from the evidence it quoted, all four are the kind of business asked for, in the state asked for:

| Strong match | Request | Quoted evidence | Verdict |
|---|---|---|---|
| Hicken Air, Gilbert AZ | Reputation and SEO for HVAC contractors | "Reach out to schedule service, request a quote, or discuss your HVAC needs today." / "Priority service, annual maintenance, exclusive discounts" / a testimonials page | Right business. Two quotes sound; the third is menu text from a real testimonials page. |
| Good Greek Moving & Storage, Tampa FL | Fleet tracking for moving companies | "Climate-controlled trucks with air-ride suspension protect sensitive media in transit." / "Car Shipping & Auto Transport Specialists" | Right business, sound evidence. |
| Your Hometown Mover, Tampa FL | Fleet tracking for moving companies | "Moving truck equipped with all tools and equipment" / "often same-day load and delivery when inventory and access allow" | Right business, sound evidence. |
| Smile Culture Dental, Glen Mills PA | HIPAA compliance for dental practices | "We accept all PPO insurances, so give us a call." / "Close GDPR Cookie Settings Privacy Overview" | Right business. **The second quote is wrong**: it is a cookie banner, not a compliance obligation. Without it this is a near match. |

So: 4 of 4 strong matches were the right kind of business in the right place, and 8 of the 9 quotes behind them support the claim they were cited for.

**The map source is unreliable, and not only from the cloud.** 69 of 80 map requests failed (86%), by timeout or gateway error, across four independent public servers. Which requests got through was chance: Pennsylvania returned nothing in run 4 and 45 dentists in run 5; Florida did the opposite. Three single-city requests failed both times, because a single-city search planned only one or two requests and stopped after one retry.

**What these runs exposed, and what was changed in 0.2.1:**

1. **The map source gave up too early.** A failed search is now retried on other servers until the time budget ends, small searches go to two servers at once, and the budget is longer while nothing has been found.
2. **One outage emptied a search.** When every map request fails, the same records are now read through a second route (Photon and the OpenStreetMap API).
3. **Most businesses found had no website** (39 of 49 HVAC firms, 25 of 45 dentists, 3 of 3 accountants), and a business without one cannot be researched. Businesses that publish a website are now asked for first.
4. **Site furniture counted as evidence.** The cookie banner above; consent banners are now never evidence.
5. **A job title counted as hiring.** "Office Manager Patty brings over 20 years of practice management experience" was credited as hiring office staff. A hiring rule now needs a hiring word and the role in the same sentence.
6. **Refusals counted as invitations.** "Hybrid, LLC is not accepting unsolicited submissions" was credited as accepting submissions, through a keyword loose enough to match any mention. The loose keywords are gone, here and in two other rules.
7. **Out-of-state businesses were listed.** Dentists in Cherry Hill NJ and Wilmington DE appeared as near matches in the Pennsylvania search, because an address written "Cherry Hill, NJ, United States" was not understood. It is now, and those fail the geography check.
8. **A near match gave no reason.** A dentist scoring 74 against a threshold of 70 was listed as a near match with nothing said. It had qualified, but scored further below the best match than the ranking allows. Every near match now states why.
9. **A business named "." was listed.** Placeholder names are rejected.

Each of these is pinned by a test built from the exact quote or address in the run reports.

### Run 6: the 0.2.1 changes, on GitHub's machines

Same eight requests, same machines as run 3, where every map request failed and nothing was found. This is the hardest environment available: the map servers answer it least often.

| Request | Run 3 | Run 6: found / with website / strong / near | How the businesses were read |
|---|---|---|---|
| Payroll software, restaurants, Austin TX | 0 | 45 / 26 / 0 / 22 | Second route (map servers: 8 of 9 requests failed) |
| HIPAA compliance, dental practices, Pennsylvania | 0 | 46 / 27 / 3 / 28 | Second route (12 of 12 failed) |
| Screenwriter seeking representation, United States | 0 | 0 | No local model on these machines to name the kind of organization |
| After-hours answering, plumbers, Denver CO | 0 | 0 | Both routes returned nothing (11 of 12 failed) |
| Point of sale, coffee shops and bakeries, Seattle WA | 0 | 42 / 26 / 5 / 24 | Second route (12 of 12 failed) |
| Reputation and SEO, HVAC contractors, Phoenix AZ | 0 | 18 / 18 / 2 / 8 | Map servers, on the seventh attempt |
| Managed IT, accounting firms, Ohio | 0 | 36 / 36 / 3 / 12 | Map servers, on the seventh attempt |
| Fleet tracking, moving companies, Florida | 0 | 0 | Both routes returned nothing (12 of 12 failed) |

**Five of the seven map-based requests now return businesses, against none in run 3, and the run named 13 strong matches.** Each change did visible work:

- **Retrying.** Phoenix and Ohio were answered on the seventh attempt. The earlier code stopped after the second.
- **The second route.** Austin, Pennsylvania and Seattle got no answer from any map server and were read through Photon and the OpenStreetMap API instead.
- **Websites first.** Every business the map servers returned had a website (18 of 18, 36 of 36), against 10 of 49 and 0 of 3 for the same requests in runs 4 and 5.

**What the per-request log showed.** Of the 77 requests to the four map servers that the log recorded, 2 were answered. Both answers came from the same server and took 14.5 and 15.4 seconds, just inside the 18-second limit. The other three servers never answered once. Requests that failed fast (HTTP 502 or 504 in about a second) cost little; the ones that ran to the limit cost the search its time. The limit is now 30 seconds, since the evidence is that answers arrive late rather than never.

**Strong matches, judged from their quotes.** All 13 are the kind of business asked for, in the place asked for: 5 bakeries in the Seattle area, 3 dentists near Philadelphia, 2 HVAC contractors in the Phoenix area, 3 accounting firms in Ohio. Their evidence is uneven:

- Sound: "Explore our Google reviews below to see what local customers have shared" (reputation, HVAC); "Track and manage your order online. Order Delivery" (online ordering, bakery); "Most employer-sponsored dental insurance plans..." (bills insurance, dentist).
- Thin: the three accounting firms each qualify on one line of menu text, "Client Portal Sign into your account" or similar. It is true evidence that they run a client portal, and it is all there is.
- Weak: one bakery's "in-person sales" quote is an allergy notice that happens to mention menu items.

**New faults this run exposed, fixed in the same change:**

1. Customer reviews were credited as evidence of a shift-based workforce: "our drinks were full all the time" matched *full time*, and "Quick Tips for Cafe Sua" matched *tips*. Exact phrases now have to be adjacent, and *tips* is gone.
2. The request limit abandoned answers that were seconds away, as above.

## What this does and does not show

**Shown.** The app finds real local businesses and its strong matches are the right kind of business in the right place: 4 of 4 from a home connection on 0.2.0, 13 of 13 on 0.2.1 from the environment where 0.2.0 found nothing. It does not present a failed source as an empty result, and says which source failed and how.

**Shown, with a caveat.** The evidence behind a strong match is always a real line from the company's own site, but not always a strong one. Menu text and single-line matches still qualify companies. Tightening that would cost yield, and the trade has not been measured.

**Corrected.** Earlier versions of this page guessed that the map failures were caused by the cloud machines the evaluation ran on. Runs 4 and 5 show the public servers fail most requests from a home connection too.

**Not yet shown.** A before-and-after from the same home connection as runs 4 and 5. Run 6 compares against run 3, on different machines from runs 4 and 5.

**Still failing.** Two of seven map-based requests (plumbers in Denver, movers in Florida) returned nothing by either route. Both are kinds of business that OpenStreetMap maps thinly. This is the limit of free map data, and the [roadmap](plans/discovery-sources.md) describes the registry-based source meant to address it.

**Also not shown.** The reference-data lane at its best. It relies on the local model to name the kind of organization a description implies, and the cloud runs had no model. From a home connection the screenwriter request found 48 to 49 organizations and no strong match.

## Running it yourself

From a clone on a machine with Rust installed:

```sh
bash scripts/live-search-eval.sh
```

A local run writes a readable log and JSON report under a new private directory in `artifacts/`. The report lists every match with the sentence that qualified it and the page it came from, so each can be checked by hand.

Raw results can contain names, contact details and excerpts. Keep them local.
Use `bash scripts/live-search-eval.sh --aggregate` for the same output policy as
CI. This writes only per-request counts and elapsed seconds to
`artifacts/live-eval-summary.json`. CI uploads that file for seven days on
success. It discards raw output even on failure.

## Local macOS workflow checks

Run these from the repository root on macOS with pnpm, Rust, Xcode command
line tools, Python 3 and the project dependencies installed.

```sh
pnpm test:native
PROSPECTOR_NATIVE_QWEN=1 pnpm test:native
pnpm eval:golden
```

The first two commands build a debug-only Tauri app with a distinct identifier.
They run the bundled React UI in a macOS webview with a temporary SQLite
workspace. The runner checks the identifier and applies a local ad hoc signature
before launch. The test feature and reporting command are absent from normal
builds. To repeat a run without rebuilding unchanged code, use
`bash scripts/native-test.sh --run-built`.

The first run uses only fictional company websites. The second enables the
local Ollama endpoint and requires the installed `qwen3.5:9b` model.
Both follow approved website imports through real extraction, ranking,
citation review, notes, a recorded contact, a due follow-up and suppression.
They switch to a separate TV project, verify the written query restriction
and return to the original project. The model run additionally checks draft
sources, sender details and review controls. Neither run sends a message.

The golden test independently checks three local draft generations, a
fabricated revenue claim and a false premise in a question. Timing logs
contain token counts and stage durations. A rejected model response leaves
the manual starter available.

For a live check of automatic discovery, use the
[diagnostic searches](upgrade-and-rollback.md#reproduce-the-three-diagnostic-searches).
Set `PROSPECTOR_TV_ONLY=1` to limit the check to TV producers. These searches
use real public sources separately from the desktop fixtures.
