#!/usr/bin/env bash
# Runs the full search pipeline against the live public sources and records
# what it found. Writes a readable log and a JSON report under artifacts/.
set -euo pipefail

cd "$(dirname "$0")/.."
mkdir -p artifacts
stamp="$(date +%Y%m%d-%H%M%S)"
export LIVE_EVAL_REPORT="$PWD/artifacts/live-search-eval-$stamp.json"
cargo test --locked --manifest-path src-tauri/Cargo.toml live_search_yield_eval -- --ignored --nocapture 2>&1 | tee "artifacts/live-search-eval-$stamp.txt"
