#!/usr/bin/env bash
# Explicit online check. Uses an isolated test identity, with no model and no outreach.
# The private test directory is retained outside the repository for the evidence audit.
set -euo pipefail
args=()
build=true
for arg in "$@"; do
  if [[ "$arg" == --run-built ]]; then build=false; else args+=("$arg"); fi
done
if [[ "$build" == true ]]; then
  pnpm tauri build --debug --ci --bundles app --features native-e2e \
    --config src-tauri/tauri.native-test.conf.json -- --locked
fi
app="src-tauri/target/debug/bundle/macos/Prospector Native Test.app"
test "$(plutil -extract CFBundleIdentifier raw "$app/Contents/Info.plist")" = org.prospectingworkbench.nativetest
codesign --force --sign - --timestamp=none "$app"
codesign --verify --deep --strict "$app"
python3 -u scripts/native-live.py "$app/Contents/MacOS/prospecting-workbench" ${args[@]+"${args[@]}"}
