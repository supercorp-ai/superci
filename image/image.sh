#!/bin/bash
# The step's own part: superci-host of this action's version is fetched and checked, and makes the image (`images here`).
# Not fetched where the machine was started from the image.
set -euo pipefail

case "$RUNNER_OS" in
  Linux) kept=/var/lib/superci/image.json os=linux ;;
  macOS) kept=/var/db/superci/image.json os=darwin ;;
  Windows) kept='C:\ProgramData\SuperCI\image.json' os=windows ;;
  *) echo "::error title=SuperCI image::This runner's system ($RUNNER_OS) is not one SuperCI knows."; exit 1 ;;
esac
# (The image is the last of what the machine is made of.)
name=${IMAGE%/}
if [ -f "$kept" ] && grep -qF "\"name\":\"$name\"" "$kept"; then echo "The image $name is here already."; exit 0; fi

case "$os-$RUNNER_ARCH" in
  linux-X64) file=superci-host-linux-x64 ;;
  linux-ARM64) file=superci-host-linux-arm64 ;;
  darwin-ARM64) file=superci-host-darwin-arm64 ;;
  windows-X64) file=superci-host-windows-x64.exe ;;
  *) echo "::error title=SuperCI image::There is no superci-host for this runner ($RUNNER_OS $RUNNER_ARCH)."; exit 1 ;;
esac

host=${SUPERCI_HOST_PROGRAM:-}
if [ -z "$host" ]; then
  version=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$GITHUB_ACTION_PATH/../Cargo.toml" | head -1)
  at="https://github.com/supercorp-ai/superci/releases/download/v$version/$file"
  host="$RUNNER_TEMP/$file"
  curl -fsSL --retry 5 --retry-all-errors --max-time 300 -o "$host" "$at"
  want=$(curl -fsSL --retry 5 --retry-all-errors --max-time 60 "$at.sha256" | cut -c1-64)
  is=$(if [ "$os" = darwin ]; then shasum -a 256 "$host"; else sha256sum "$host"; fi | tr -d '\\' | cut -c1-64)
  [ "$want" = "$is" ] || { echo "::error title=SuperCI image::$file did not come whole."; exit 1; }
  chmod +x "$host"
fi

# (As root, as SuperCI has an image's lines run: what they copy goes anywhere, and what they run is the runner's user's.
# `sudo` has a PATH of its own: the job's is handed on beside it.)
if [ "$os" = windows ] || [ "$(id -u)" = 0 ]; then "$host" images here "$name"
else export SUPERCI_PATH=$PATH; sudo --preserve-env "$host" images here "$name"; fi
