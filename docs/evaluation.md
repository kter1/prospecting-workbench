# Evaluation

How Prospecting Workbench performs, measured two ways: against a small labelled corpus that runs in CI, and against the real public sources.

The second measurement is the one that matters, and it is reported here as it came out, including the runs that found nothing.

## What is measured

**Offline relevance** (`src-tauri/src/eval_fixtures.rs`, runs in CI). Four requests are run through the real planner, extraction and scoring against hand-labelled company pages. A floor test holds precision at 1.00 and recall at 0.66 or better. The pages were written alongside the rules, so this checks that the mechanism works and catches regressions. It says nothing about yield on real companies.

**Live yield** (`scripts/live-search-eval.sh`, run on request by the `live evaluation` workflow). Eight requests, one per kind of product the app has curated signals for, each in a different part of the country, run end to end against the live sources: discovery, crawling real company websites, scoring and ranking. Each asks for up to 10 strong matches. The report records, per request, how many candidates were found, how many had a website, how many were researched, how many pages yielded evidence, how many qualified, and for every match the quoted sentence and its URL.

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

## What this does and does not show

**Shown.** When the map source answers, the app finds real local businesses and its strong matches are the right ones, with evidence that is mostly sound. It does not present a failed source as an empty result, does not substitute irrelevant organizations when its main source is down, and says which source failed and how.

**Corrected.** Earlier versions of this page guessed that the map failures were caused by the cloud machines the evaluation ran on. Runs 4 and 5 show the public servers fail most requests from a home connection too.

**Not yet shown.** That the changes in 0.2.1 raise the share of requests that return businesses. That needs another run from an ordinary connection, and will be added here as run 6 whatever it shows.

**Also not shown.** The reference-data lane at its best. It relies on the local model to name the kind of organization a description implies, and these runs had no model. The screenwriter request found 48 to 49 organizations and no strong match in either run.

## Running it yourself

From a clone on a machine with Rust installed:

```sh
bash scripts/live-search-eval.sh
```

It takes about five minutes and writes a readable log and a JSON report under `artifacts/`. The report lists every match with the sentence that qualified it and the page it came from, so each can be checked by hand.
