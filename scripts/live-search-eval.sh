#!/usr/bin/env bash
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."
if [[ -n "${CI:-}${GITHUB_ACTIONS:-}" || "${1:-}" == --aggregate ]]; then
  exec python3 -B scripts/live_summary.py
fi
# Raw research stays in a new, private directory on this computer.
mkdir -p artifacts
out="$(mktemp -d "$PWD/artifacts/live-search-eval-XXXXXXXX")"
export LIVE_EVAL_REPORT="$out/report.json"
cargo test --locked --manifest-path src-tauri/Cargo.toml live_search_yield_eval -- --ignored --nocapture 2>&1 | tee "$out/transcript.txt"
