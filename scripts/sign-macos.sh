#!/usr/bin/env bash
# Only run on an ephemeral macOS release runner. Never use a login keychain.
set -euo pipefail
umask 077
: "${APPLE_CERTIFICATE:?Missing Developer ID certificate}"
: "${APPLE_CERTIFICATE_PASSWORD:?Missing certificate password}"
: "${APPLE_SIGNING_IDENTITY:?Missing Developer ID identity}"
: "${APPLE_TEAM_ID:?Missing Apple team}"
: "${APPLE_ID:?Missing Apple account}"
: "${APPLE_PASSWORD:?Missing app-specific password}"
[[ "$APPLE_SIGNING_IDENTITY" == "Developer ID Application: "* ]]
[[ "$APPLE_TEAM_ID" =~ ^[A-Z0-9]{10}$ ]]
app="$1"
python3 -B scripts/check_macos.py "$app"
lipo "$app/Contents/MacOS/prospecting-workbench" -verify_arch arm64 x86_64
work="$(mktemp -d)"
keychain="$work/release.keychain-db"
cleanup() {
  security delete-keychain "$keychain" >/dev/null 2>&1 || true
  rm -rf -- "$work"
}
trap cleanup EXIT
password="$(openssl rand -hex 32)"
security create-keychain -p "$password" "$keychain"
security unlock-keychain -p "$password" "$keychain"
printf '%s' "$APPLE_CERTIFICATE" | base64 -D > "$work/cert.p12"
security import "$work/cert.p12" -P "$APPLE_CERTIFICATE_PASSWORD" -T /usr/bin/codesign -k "$keychain" >/dev/null
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$password" "$keychain" >/dev/null
unset APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD password
codesign --force --options runtime --timestamp --keychain "$keychain" --sign "$APPLE_SIGNING_IDENTITY" "$app"
codesign --verify --strict --deep "$app"
codesign -dv --verbose=4 "$app" 2>"$work/identity"
grep -Fqx "TeamIdentifier=$APPLE_TEAM_ID" "$work/identity"
grep -Fqx "Authority=$APPLE_SIGNING_IDENTITY" "$work/identity"
ditto -c -k --keepParent --norsrc --noextattr "$app" "$work/submission.zip"
xcrun notarytool submit "$work/submission.zip" --wait --timeout 30m --output-format json \
  --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" --password "$APPLE_PASSWORD" > "$work/notary.json"
test "$(plutil -extract status raw "$work/notary.json")" = Accepted
xcrun stapler staple "$app"
xcrun stapler validate "$app"
codesign --verify --deep --strict "$app"
spctl --assess --type execute "$app"
python3 -B scripts/check_macos.py "$app"
