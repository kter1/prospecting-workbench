# Contributing

Prospecting Workbench accepts changes that preserve its free, local-first, evidence-only boundary.

## Setup

1. Install Node.js 22+, pnpm 11+, Rust 1.97+, and the Tauri prerequisites for macOS.
2. Run `pnpm install`.
3. Run `pnpm check` before opening a change. It lints, runs both test suites and builds. `pnpm format` applies formatting.

## Non-negotiable product rules

- No paid API, hosted inference, telemetry, analytics, login, cloud sync, native sending, or automated dialing.
- No guessed email, inferred phone classification, paywall bypass, authenticated-page access, LinkedIn scraping, or search-result-page scraping.
- Every saved company claim, signal, or contact must cite an existing evidence ID.
- Treat fetched content as untrusted. The model gets no tools, network, or filesystem access.
- Keep authoritative-source and live-adapter tests opt-in. CI must be deterministic.

## Architecture

TypeScript contracts live in `src/types.ts`; their Rust equivalents live in `src-tauri/src/models.rs`. A change to one must change the other.

The interface is split by screen: `src/views/` holds one file per view, `src/components/` the pieces they share, and `src/App.tsx` the state and wiring between them.

The Rust core is split by responsibility:

- `lib.rs`: application state, the HTTP clients and startup.
- `commands.rs`: the commands the interface can invoke.
- `search_run.rs`: a search from approved plan to ranked results.
- `jobs.rs`: background research and drafting jobs.
- `db/`: SQLite. One file per kind of record, all re-exported as `db::name`. Access goes through one serialized writer.
- `safety.rs` and `research.rs`: fetching and crawling. `adapters.rs` and `wikidata.rs`: source-specific discovery. `qualification.rs`, `matcher.rs` and `signals.rs`: scoring. `local_model.rs`: the local model and draft verification.

Schema changes are numbered migrations in `db/mod.rs`. Add a `Migration` with the next version and raise `SCHEMA_VERSION`; never edit a migration that has shipped. The version is stored in SQLite's `user_version`, each migration runs once, and a database from a newer build is refused.

New adapters must fail independently, document rate limits, cap responses, and include recorded fixtures covering malformed, stale, duplicated, rate-limited, and injection-bearing data. A source that fails must say so: an empty result and a failed request are different things and are reported differently.

## Release checklist

- CI is green on `main`: lint, both test suites, the production build, the macOS job and the dependency audit.
- The live evaluation has been run against the release commit and `docs/evaluation.md` updated with what it found, including what got worse.
- `pnpm run eval:golden` reports 100% schema-valid output and zero unsupported prospect-specific claims; keep the raw transcript private and share only the counts. This needs Ollama, so it is run by hand.
- The version is the same in `package.json`, `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json`.
- Run `pnpm run generate:sbom` and `node scripts/generate-sbom.mjs --check`.
  The SPDX inventory includes development and platform-specific packages from
  both lockfiles. The application is the root Cargo package. The inventory
  does not claim every dependency ships in the binary.
- Use `bash scripts/build-macos.sh` locally or add `--universal` with both
  Apple targets installed. Inspect the app with `python3 -B scripts/check_macos.py "path/to/Prospecting Workbench.app"`.
  Manual and labelled builds verify the package without distributing it.
- Restrict release tags to trusted maintainers. Configure GitHub Actions secrets
  `APPLE_CERTIFICATE` (base64 Developer ID Application P12), `APPLE_CERTIFICATE_PASSWORD`,
  `APPLE_SIGNING_IDENTITY` (full certificate name), `APPLE_ID`, `APPLE_PASSWORD`
  (app-specific password) and `APPLE_TEAM_ID`. Keep signing material out of Git.
- A version-matched `vX.Y.Z` tag signs and notarizes the universal bundle.
  The workflow verifies the stapled ticket and Gatekeeper acceptance again
  after extracting the ZIP. A separate job publishes the verified archive,
  SPDX inventory and checksums. Missing credentials or failed checks stop publication.
