#!/bin/bash
# GitHub Actions only. Install in an isolated folder and roll back using notarized releases.
set -euo pipefail
export SUPERCI_SIGNED_APP_FIXTURES="$RUNNER_TEMP/fixtures"
mkdir -p "$SUPERCI_SIGNED_APP_FIXTURES"
for pair in old:0.22.0 new:0.23.5 latest:0.23.6; do
  d="$SUPERCI_SIGNED_APP_FIXTURES/${pair%:*}"
  gh release download "v${pair#*:}" --pattern 'SuperCI-mac.zip' -D "$d"
  ditto -x -k "$d/SuperCI-mac.zip" "$d"
  codesign -dv --verbose=4 "$d/SuperCI.app"
  spctl --assess --type execute --verbose=4 "$d/SuperCI.app"
done
ditto "$SUPERCI_SIGNED_APP_FIXTURES/new/SuperCI.app" "$SUPERCI_SIGNED_APP_FIXTURES/tampered/SuperCI.app"
echo damaged >> "$SUPERCI_SIGNED_APP_FIXTURES/tampered/SuperCI.app/Contents/MacOS/SuperCI"
unset GH_TOKEN
# A disposable release key for the host's debug build. Never use the real signing key here.
root="$SUPERCI_SIGNED_APP_FIXTURES"
openssl ecparam -name prime256v1 -genkey -noout -out "$RUNNER_TEMP/fixture.pem"
export SUPERCI_HOST_SIGNED_BY=$(openssl ec -in "$RUNNER_TEMP/fixture.pem" -pubout -outform DER | tail -c 65 | od -An -tx1 | tr -d ' \n')
for pair in new:0.23.5 latest:0.23.6; do
  archive="$root/v${pair#*:}/SuperCI-mac.zip"
  mkdir "$root/v${pair#*:}"
  cp "$root/${pair%:*}/SuperCI-mac.zip" "$archive"
  openssl dgst -sha256 -sign "$RUNNER_TEMP/fixture.pem" "$archive" | base64 > "$archive.sig"
done
rm "$RUNNER_TEMP/fixture.pem"
python3 -m http.server 18743 --bind 127.0.0.1 --directory "$root" &
server=$!
trap 'kill "$server" 2>/dev/null || true' EXIT
export SUPERCI_HOST_RELEASES=http://127.0.0.1:18743
cargo test --locked -p superci-host --bin superci-host -- signed_mac_upgrade_and_rollback --nocapture
