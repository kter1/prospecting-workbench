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

Each of these is fixed, with a test named for the failure. Later runs are added below as they complete.
