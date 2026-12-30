#!/usr/bin/env bash
# Run from the repo root on macOS. Never drive or write to the user's app.
set -euo pipefail
if [[ ${1:-} != --run-built ]]; then
  pnpm tauri build --debug --ci --bundles app --features native-e2e \
    --config src-tauri/tauri.native-test.conf.json -- --locked
fi
app="src-tauri/target/debug/bundle/macos/Prospector Native Test.app"
test "$(plutil -extract CFBundleIdentifier raw "$app/Contents/Info.plist")" = org.prospectingworkbench.nativetest
codesign --force --sign - --timestamp=none "$app"
codesign --verify --deep --strict "$app"
python3 - "$app/Contents/MacOS/prospecting-workbench" <<'PYTHON'
import os, subprocess, sys, tempfile, threading
# Rust's application exit may skip TempDir destructors. Own the outer
# directory here so a failed test or timeout also discards its SQLite files.
with tempfile.TemporaryDirectory(prefix="prospector-run-") as root:
    with subprocess.Popen([sys.argv[1]], stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                          env={**os.environ, "PROSPECTOR_TEST_ROOT": root},
                          text=True, errors="replace") as app:
        timer = threading.Timer(400, app.kill)
        timer.start()
        passed = False
        try:
            for line in app.stdout:
                print(line, end="", flush=True)
                passed |= line.startswith("NATIVE pass ")
            result = app.wait()
        finally:
            timer.cancel()
        if result or not passed:
            sys.exit("The desktop workflow did not pass.")
PYTHON
