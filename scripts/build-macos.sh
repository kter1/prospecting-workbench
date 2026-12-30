#!/usr/bin/env bash
# Build the distribution profile only. Never include native test features.
set -euo pipefail
cd "$(dirname "$0")/.."
target=()
case "${1:-}" in
  --universal) target=(--target universal-apple-darwin) ;;
  "") ;;
  *) echo "Usage: bash scripts/build-macos.sh [--universal]" >&2; exit 2 ;;
esac
# Use the Cargo separator so spaces in the checkout stay in a single flag.
# The last matching prefix wins.
export CARGO_ENCODED_RUSTFLAGS
CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/build/home"
CARGO_ENCODED_RUSTFLAGS+=$'\x1f'"--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/build/cargo"
CARGO_ENCODED_RUSTFLAGS+=$'\x1f'"--remap-path-prefix=${TMPDIR:-/tmp}=/build/tmp/"
CARGO_ENCODED_RUSTFLAGS+=$'\x1f'"--remap-path-prefix=$PWD=/build/source"
export CFLAGS="-ffile-prefix-map=$HOME=/build/home"
export CXXFLAGS="$CFLAGS"
pnpm tauri build --ci --bundles app ${target[@]+"${target[@]}"} -- --locked
