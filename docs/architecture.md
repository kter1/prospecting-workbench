# Architecture

How Prospecting Workbench is put together, for someone reading the code. The [README](../README.md) covers what it does and why; [SECURITY.md](../SECURITY.md) covers the threat model; [evaluation.md](evaluation.md) covers how well it works on real data.

## Shape

```
React + TypeScript (Vite)          strict TypeScript, no state library
  src/App.tsx                      state and wiring
  src/views/                       one file per screen
  src/components/                  shared pieces
        |  Tauri IPC: typed commands, scoped capabilities
        v
Rust core (src-tauri/src)
  lib.rs                           state, HTTP clients, startup
  commands.rs                      the commands the interface can invoke
  search_run.rs                    a search, from approved plan to ranked results
  jobs.rs                          background research and drafting
  |-- catalog.rs / regions.rs      curated verticals, U.S. bounding boxes
  |-- adapters.rs                  OpenStreetMap, SEC, USAspending, SearXNG
  |-- wikidata.rs                  open-ended organization discovery
  |-- safety.rs                    fetch policy, SSRF defence, sanitisation
  |-- research.rs                  deadline-bounded crawl, page cache, evidence
  |-- signals.rs                   product signal packs, rule sanitizing
  |-- matcher.rs                   shared stemmed, negation-aware matcher
  |-- technology.rs                website technology fingerprints
  |-- qualification.rs             fixed-weight scoring, hard gates
  |-- local_model.rs               Ollama structured output, planning, verification
  |-- db/                          SQLite: versioned migrations, one file per kind of record
        |
        v
SQLite (app data dir)      Ollama @ 127.0.0.1:11434
```

## The path of one search

1. **Plan.** `local_model::interpret_search_brief` compiles the description into segments, signals, geography and discovery lanes. It is deterministic and offline. The local model may add signal suggestions; it never sees a candidate.
2. **Discover.** `search_run::discover_candidates` runs each automatic lane. A lane that fails records a warning with the reason; it never passes a failure off as an empty result.
3. **Research.** Up to twelve candidates are crawled at once through `research.rs`, each within its site's robots.txt and a deadline. Every fetch goes through `safety::fetch_public`.
4. **Qualify.** `qualification::assess_for_search` scores each candidate with fixed weights and hard gates. The same `matcher.rs` decides what the crawler quotes and what scoring credits.
5. **Rank.** `db::finalize_search_ranking` promotes candidates near the best eligible score to Strong Match and keeps the rest as near matches with reasons.
6. **Draft.** On request, `jobs.rs` has the local model write an email and call brief, then a second pass removes any claim that does not cite a stored evidence row.

## Design notes

*Untrusted input.* [`safety.rs`](../src-tauri/src/safety.rs) enforces scheme, port, credential and private-address policy, and revalidates on every redirect hop. Content type and response size are capped. Injection markers are stripped from page text before it reaches the model.

*Source query safety.* Generated text never becomes a source query. Overpass filters are `&'static str` literals in [`catalog.rs`](../src-tauri/src/catalog.rs). The SPARQL in [`wikidata.rs`](../src-tauri/src/wikidata.rs) is a fixed template whose only variable is an entity id validated against `^Q[1-9][0-9]*$`. The local model contributes plain English type names, which are resolved through Wikidata's own search API before anything reaches a query.

*Evidence provenance.* A mapped business with no address tags records its location as the bounded region the query proved it was in, labelled as established by the search area rather than by a published address. Facts that were proven stay distinguishable from facts that were inferred.

*Failure reporting.* A search stopped by its time budget reports how many candidates went unresearched instead of attributing the shortfall to its own scoring band. Rate-limited sources fall back to cache, with the cache age shown.

*Testing.* Parser fixtures cover malformed, duplicate and injection-bearing payloads for every public source. Several tests encode measured behaviour of the live services, so a regression fails by name rather than vaguely.

*Relevance evaluation.* [`eval_fixtures.rs`](../src-tauri/src/eval_fixtures.rs) runs four requests (payroll for restaurants, HIPAA compliance for dentists, a screenwriter seeking an agent, and voice intake for plumbers) against a hand-labelled set of realistic company pages through the real planner, extraction and scoring. A floor test holds precision at 1.00 and recall at 0.66 or better. Each corpus includes near-misses that fooled earlier versions, such as "avocado toast", "we are not hiring" and "homeowners". These pages were written alongside the rules, so they measure the mechanism rather than real-world yield. `scripts/live-search-eval.sh` runs the full pipeline against the live sources and reports yield, rule hit rates and quoted reasons for the top matches.

*Network boundary.* Two HTTP clients exist. The public one resolves hosts through `safety::PublicOnlyResolver`, which refuses any lookup that includes a private address, so the address checked is the address connected to. The local one reaches only Ollama and a loopback SearXNG, and is never given a URL from fetched content.

*Database.* The schema version is stored in SQLite's `user_version`. Each migration in `db/mod.rs` runs once, a first-release database is upgraded to the same columns as a new one (tested), and a database from a newer build is refused rather than misread.

## Checks

CI runs on every pull request: Biome lint and format, the frontend and Rust test suites, a production build, `cargo fmt --check`, `clippy -D warnings`, a macOS build-and-test job, an npm and Cargo dependency audit, and an SPDX SBOM. The live evaluation runs separately, on request, because it depends on public services.
