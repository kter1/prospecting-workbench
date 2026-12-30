# Prospecting Workbench

[![ci](https://github.com/kter1/prospecting-workbench/actions/workflows/ci.yml/badge.svg)](https://github.com/kter1/prospecting-workbench/actions/workflows/ci.yml)
[![release](https://img.shields.io/github/v/release/kter1/prospecting-workbench)](https://github.com/kter1/prospecting-workbench/releases/latest)

A free desktop prospecting app for founders and independent sellers. Describe
who you want to reach, review the search criteria and check the published
evidence behind each match. This development branch supports both selling a
service and looking for organizations that explicitly welcome inquiries.

The shortlist shows up to ten matches for review. Open all discoveries to
see pending businesses, related markets and locations still being checked.
Each usable contact needs a published source. A business without a website
needs two independent sources for the same business phone and location.
The [cross-market trial](docs/market-trial.md) missed the 95% accuracy
target. Review the office, purpose and supporting quotes before using
a contact, including one marked verified.

Use **Wrong office** or **Wrong fit** in the evidence panel to hold a
recommendation. Select two or more locations to preview **Same business**
or **Separate operators**. The preview lists every affected office. The
correction applies to this search in this project. Open **Excluded** to
undo it. Undo uses current evidence and keeps contact blocks in place.
**Export verified contact** saves permitted routes and citations locally.
The full project backup includes private records and is unsuitable for outreach.

For a TV pitch, start with [how producer policies are checked](docs/tv-discovery.md)
and the [official source review](docs/tv-source-review.md). A verified query
route only covers the type of inquiry the producer explicitly invites.

**Before testing this branch**, read the [upgrade and rollback guide](docs/upgrade-and-rollback.md).
The first launch migrates a copy of your original database. Older releases keep
using the original. The screenshots and historical evaluations below cover the
previous release.

Search and verification use public services and company websites. The app stores
project records locally. Optional local drafting uses Ollama. You can review and
edit outreach without a model. You decide what to send.

![Describing an offer, reviewing the search plan, running the search, and opening a qualified prospect](docs/screenshots/demo.gif)

_The recording uses the bundled evaluation companies, which are fictional. The plan, quotes, scores and ranking are the app's real output for their pages._

## The problem

Sales teams buy contact databases and point an automated writing tool at them. The result is outreach built on guesses: a contact who left two years ago, a "reason to reach out" the model invented, an email address inferred from a pattern. That wastes the seller's time, annoys the buyer, and in regulated industries creates real compliance exposure. Nobody can check the work, because nothing says where a claim came from.

This project takes the opposite position: **the app may only state what it can cite, and must say so plainly when it finds nothing.**

## Using the workspace

1. **Choose a project.** Keep the TV pilot and the receptionist offer in separate projects. Previously verified public pages can be reused for a matching company and branch. A prior contact in another project triggers a warning. Do not contact applies across projects on the same domain.
2. **Review a search.** Try “Find television production companies that accept open queries for TV shows” or “I sell an AI receptionist to plumbers” with a supported area. Review the target, public terms, required evidence and exclusions before starting. Keep scripts and attachments private.
3. **Review the shortlist.** Inspect the quote, date and source behind a recommendation. Compare two companies. Checking shows work in progress. Watchlist separates qualified companies outside the shortlist from companies missing evidence. Use **Review wider shortlist** to preview how many more could qualify before approving a re-score. For TV, **Review policies** surfaces leads that still need verification. A query invitation does not authorize sending a pilot, one-pager or series bible. See the [live comparison and recovery instructions](docs/upgrade-and-rollback.md#shortlist-first-discovery).
4. **Choose the next action.** Mark a prospect worth contacting or pass with a reason. Save private notes, prepare a message or call brief and review the destination. Record actual contact manually before scheduling a follow-up. Copying text never records contact.
5. **Return to Today.** Review new matches, changes and due follow-ups. Recurring searches are optional. You can pause watchlist checks independently. The app must be open for checks to run. Restoring a backup pauses schedules until you opt in again.

**Search at scale.** The shortlist limit controls display. The full pool stays searchable under Discovered, Checked and Qualified. Original and related markets have separate counts. Coverage shows data gaps and bytes read by source. A US pass may download several gigabytes. Pause to keep your place. Closing the app stops all work. Reopening it resumes searches that were still running.

See [regional source coverage](docs/overture-evaluation.md) and the [desktop results and limits](docs/scale-trial.md). Discovery uses free sources without a purchased key. Companies without a site remain visible. Qualified matches beyond the shortlist can enter manual outreach review. A map number alone cannot establish a current company contact. Review repeated branch contacts and missing evidence before preparing a message.

## Results on the previous releases

It is measured two ways, and both are published in [docs/evaluation.md](docs/evaluation.md), including the runs that went badly.

- **On a labelled test set** that runs with every change, it qualifies the right companies and none of the wrong ones (precision 1.00) for four different products.
- **On real companies, from a home connection**, two runs of eight requests named four strong matches, and all four were the right kind of business in the right state (an HVAC contractor, two movers, a dentist). Of the nine quotes behind them, eight support the claim they were cited for; the ninth was a cookie banner, and that fault is fixed.
- **The weak point was the free map data servers.** In those runs 69 of 80 requests to them timed out or failed, so only two or three of seven map-based requests returned businesses at all. The app reported every failure with its cause rather than showing an empty list.
- **Version 0.2.1 fixed most of that.** It retries across servers, reads the same data by a second route when they are all down, and asks first for businesses that have a website. In the environment where the previous version found nothing, five of seven map-based requests now return businesses, with 13 strong matches, all the right kind of business in the right place. Two requests still return nothing: kinds of business the free map data covers thinly.
- **The first run found nothing right, and that is published too.** It exposed five faults in how candidates were discovered; the live runs since then exposed eleven more. Each is fixed and pinned by a test.

## Product decisions

**Scores come from rules, not from the model.** A model asked for a number can be talked into any number. Fit is scored in code with fixed weights (35% fit to the target customer, 30% signs of need, 20% the right contact, 15% evidence quality), so the same company always gets the same score and anyone can audit why.

**Review every draft.** The app checks generated claims against stored evidence. Manual edits still need your review.

**Missing means missing.** No email address is guessed from a pattern. A company with no published contact stays a "near match" and says why.

**A source that fails says so.** When a public data source is down or rate-limited, the app reports that, with the reason, instead of presenting an empty list as if nobody matched.

**Free and rule-abiding sources only.** OpenStreetMap and Wikidata publish usage policies, and the app follows them. It never scrapes search results or LinkedIn.

**Websites are treated as untrusted.** A page can contain text written to manipulate the drafting model. Pages are stripped of hidden content, scanned for such instructions, and only ever quoted as data.

## Try it

Use a signed, notarized build from [Releases](https://github.com/kter1/prospecting-workbench/releases/latest)
when available. Earlier builds may be unsigned. Keep macOS security checks enabled.
You can build this branch locally using the instructions below.

Drafting needs [Ollama](https://ollama.com/) with one model:

```sh
ollama pull qwen3.5:9b
```

Searching and qualifying work without it.

To build from source you need macOS 13 or later, Node 22+ and Rust 1.97+:

```sh
corepack enable
pnpm install
pnpm tauri dev
```

For a local release build, use `bash scripts/build-macos.sh`. Only tagged builds that
pass [the signing and package checks](CONTRIBUTING.md#release-checklist) are for distribution.
Keep local builds, databases and raw exports private. See the [data boundary](SECURITY.md#data-boundary)
for file permissions and retention.

## Limits and what comes next

The app does not send email, place calls, guess addresses, use paid databases or collect telemetry. Coverage is bounded by what free public sources publish: it is strongest for businesses with a physical location, and weak for mid-sized companies that are neither on a map nor well known. The [roadmap](docs/plans/discovery-sources.md) addresses that with a local index built from public registries. Outreach is prepared for a person to review and send, and that person remains responsible for complying with the law.

## More detail

- [Evaluation](docs/evaluation.md): how it performs on real data, including where it fails.
- [Architecture](docs/architecture.md): how the code is organized. Rust core, React interface, SQLite, local model through Ollama.
- [Security](SECURITY.md): the threat model.
- [Contributing](CONTRIBUTING.md): development conventions.
