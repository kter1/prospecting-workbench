# Prospecting Workbench

[![ci](https://github.com/kter1/prospecting-workbench/actions/workflows/ci.yml/badge.svg)](https://github.com/kter1/prospecting-workbench/actions/workflows/ci.yml)
[![release](https://img.shields.io/github/v/release/kter1/prospecting-workbench)](https://github.com/kter1/prospecting-workbench/releases/latest)
[![license](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)

A desktop app that finds companies likely to need what you sell, and shows the evidence for every claim it makes about them. You describe your product in a sentence. It finds U.S. businesses that match, reads their public websites, and tells you which ones show real signs of need, with the exact line from their site that says so.

It runs entirely on your own computer. There is no account, no subscription, no paid data vendor, and nothing is sent to a hosted service.

![Describing an offer, reviewing the search plan, running the search, and opening a qualified prospect](docs/screenshots/demo.gif)

_The recording uses the bundled evaluation companies, which are fictional. The plan, quotes, scores and ranking are the app's real output for their pages._

## The problem

Sales teams buy contact databases and point an automated writing tool at them. The result is outreach built on guesses: a contact who left two years ago, a "reason to reach out" the model invented, an email address inferred from a pattern. That wastes the seller's time, annoys the buyer, and in regulated industries creates real compliance exposure. Nobody can check the work, because nothing says where a claim came from.

This project takes the opposite position: **the app may only state what it can cite, and must say so plainly when it finds nothing.**

## How it works

1. **Describe.** "I sell payroll software to restaurants with hourly staff." The app turns that into a search plan: who to look for, where, and which signs of need to check for on their websites (for payroll: "now hiring servers", "weekly pay", several locations).
2. **Review.** You see and edit the whole plan before anything touches the network. Every assumption the app made is listed.
3. **Search.** It discovers candidates from free public sources, then reads each company's own website, within the limits the site sets for automated readers.
4. **Qualify.** Each company is scored by fixed rules, not by a model. A company qualifies only on independent evidence: by default, two separate signs of need plus a way to contact the business. Each sign links to the sentence that supports it.
5. **Draft.** If you ask, a model running on your machine drafts an email and call notes. A second pass deletes any sentence that does not cite stored evidence. The app never sends anything.

## Does it work?

It is measured two ways, and both are published in [docs/evaluation.md](docs/evaluation.md), including the runs that went badly.

- **On a labelled test set** that runs with every change, it qualifies the right companies and none of the wrong ones (precision 1.00) for four different products.
- **On real companies, from a home connection**, two runs of eight requests named four strong matches, and all four were the right kind of business in the right state (an HVAC contractor, two movers, a dentist). Of the nine quotes behind them, eight support the claim they were cited for; the ninth was a cookie banner, and that fault is fixed.
- **The weak point was the free map data servers.** In those runs 69 of 80 requests to them timed out or failed, so only two or three of seven map-based requests returned businesses at all. The app reported every failure with its cause rather than showing an empty list.
- **Version 0.2.1 fixed most of that.** It retries across servers, reads the same data by a second route when they are all down, and asks first for businesses that have a website. In the environment where the previous version found nothing, five of seven map-based requests now return businesses, with 13 strong matches, all the right kind of business in the right place. Two requests still return nothing: kinds of business the free map data covers thinly.
- **The first run found nothing right, and that is published too.** It exposed five faults in how candidates were discovered; the live runs since then exposed eleven more. Each is fixed and pinned by a test.

## Product decisions

**Scores come from rules, not from the model.** A model asked for a number can be talked into any number. Fit is scored in code with fixed weights (35% fit to the target customer, 30% signs of need, 20% the right contact, 15% evidence quality), so the same company always gets the same score and anyone can audit why.

**The model writes; it does not assert.** It only ever sees evidence the app already stored, and anything it writes that the evidence does not support is removed before you see it.

**Missing means missing.** No email address is guessed from a pattern. A company with no published contact stays a "near match" and says why.

**A source that fails says so.** When a public data source is down or rate-limited, the app reports that, with the reason, instead of presenting an empty list as if nobody matched.

**Free and rule-abiding sources only.** OpenStreetMap and Wikidata publish usage policies, and the app follows them. It never scrapes search results or LinkedIn.

**Websites are treated as untrusted.** A page can contain text written to manipulate the drafting model. Pages are stripped of hidden content, scanned for such instructions, and only ever quoted as data.

## Try it

Download the latest macOS build from [Releases](https://github.com/kter1/prospecting-workbench/releases/latest) and unzip it. The app is not signed with an Apple developer certificate, so the first time, right-click it and choose **Open**.

Drafting needs [Ollama](https://ollama.com/) with one model:

```sh
ollama pull qwen3.5:9b
```

Searching and qualifying work without it.

To build from source you need macOS 13 or later, Node 22+ and Rust 1.80+:

```sh
corepack enable
pnpm install
pnpm tauri dev
```

Keep the repository outside `~/Documents`, `~/Desktop` and `~/Downloads`; macOS restrictions on those folders break the build.

## Limits and what comes next

The app does not send email, place calls, guess addresses, use paid databases or collect telemetry. Coverage is bounded by what free public sources publish: it is strongest for businesses with a physical location, and weak for mid-sized companies that are neither on a map nor well known. The [roadmap](docs/plans/discovery-sources.md) addresses that with a local index built from public registries. Outreach is prepared for a person to review and send, and that person remains responsible for complying with the law.

## More detail

- [Evaluation](docs/evaluation.md): how it performs on real data, including where it fails.
- [Architecture](docs/architecture.md): how the code is organized. Rust core, React interface, SQLite, local model through Ollama.
- [Security](SECURITY.md): the threat model.
- [Contributing](CONTRIBUTING.md): development conventions.

Licensed under Apache-2.0.
