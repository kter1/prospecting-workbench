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

## What this does and does not show

**Shown.** The app no longer presents a failed source as an empty result, no longer substitutes irrelevant organizations when its main source is down, and no longer keeps out-of-state companies. Those were real faults, found only by running against real data.

**Not shown.** That the map lane finds real businesses. Across three runs, four independent public OpenStreetMap mirrors all timed out or returned gateway errors to GitHub's runners, while Wikidata answered normally from the same machine. Public Overpass servers are known to throttle traffic from cloud providers, so this is most likely the test environment, not the app. But that is an inference, and until the evaluation is run from an ordinary home or office connection, the map lane's real yield is **unmeasured**.

**Also not shown.** The reference-data lane at its best. It relies on the local model to name the kind of organization a description implies, and these runs had no model.

## Running it yourself

From a clone on a machine with Rust installed:

```sh
bash scripts/live-search-eval.sh
```

It takes about five minutes and writes a readable log and a JSON report under `artifacts/`. The report lists every match with the sentence that qualified it and the page it came from, so each can be checked by hand.
