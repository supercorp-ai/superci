#!/bin/sh
# Installs superci-host, the program that makes this computer a runner of a SuperCI CI: the release's file for this
# system, checked against the SHA-256 the release gives beside it. From then on it moves to its control plane's
# version itself.
#
#   curl -fsSL https://superci.dev/install-host.sh | sh
#
# SUPERCI_VERSION       the version to install (the latest unless set)
# SUPERCI_INSTALL_DIR   where the program goes (~/.local/bin unless set)
# SUPERCI_APP_DIR       on a Mac, where SuperCI.app goes (/Applications, else ~/Applications)
#
# On a Mac it also installs SuperCI for Mac, the menu bar app that joins this Mac to a CI and runs superci-host, and
# opens it.
# Linux (x64 and arm64, with KVM) and Macs with Apple silicon.
set -eu

say() { printf '%s\n' "$*"; }
fail() { printf 'superci-host: %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" > /dev/null 2>&1; }

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64 | Linux-amd64) file=superci-host-linux-x64 ;;
  Linux-aarch64 | Linux-arm64) file=superci-host-linux-arm64 ;;
  Darwin-arm64) file=superci-host-darwin-arm64 ;;
  *) fail "no superci-host is built for $(uname -s) on $(uname -m)" ;;
esac

if have curl; then
  get() { curl -fsSL "$1"; }
  save() { curl -fsSL -o "$2" "$1"; }
elif have wget; then
  get() { wget -qO- "$1"; }
  save() { wget -qO "$2" "$1"; }
else
  fail "curl or wget is needed"
fi

version="${SUPERCI_VERSION:-}"
if [ -z "$version" ]; then
  version=$(get https://registry.npmjs.org/@superci/cli/latest | sed -n 's/.*"version":"\([^"]*\)".*/\1/p' | head -1) || true
  [ -n "$version" ] || fail "npm's registry did not say which version is the latest"
fi
case "$version" in *[!0-9A-Za-z.+-]* | "") fail "$version is not a version" ;; esac

at="https://github.com/supercorp-ai/superci/releases/download/v$version/$file"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
save "$at" "$tmp/superci-host" || fail "SuperCI $version has no $file"
want=$(get "$at.sha256" | cut -d' ' -f1) || fail "SuperCI $version gave no checksum for $file"
sum() {
  if have sha256sum; then sha256sum "$1" | cut -d' ' -f1
  elif have shasum; then shasum -a 256 "$1" | cut -d' ' -f1
  else fail "sha256sum (or shasum) is needed to check the download"; fi
}
got=$(sum "$tmp/superci-host")
[ -n "$want" ] && [ "$got" = "$want" ] || fail "the download does not match its checksum; nothing was installed"

dir="${SUPERCI_INSTALL_DIR:-$HOME/.local/bin}"
mkdir -p "$dir"
chmod 755 "$tmp/superci-host"
# Moved into place in one step: a program running is not written over halfway.
mv -f "$tmp/superci-host" "$dir/.superci-host.$$"
mv -f "$dir/.superci-host.$$" "$dir/superci-host"

say "superci-host $version is installed: $dir/superci-host"
case ":$PATH:" in *":$dir:"*) ;; *) say "$dir is not on your PATH: add it (export PATH=\"$dir:\$PATH\")." ;; esac

if [ "$file" = superci-host-darwin-arm64 ]; then
  zip="https://github.com/supercorp-ai/superci/releases/download/v$version/SuperCI-mac.zip"
  save "$zip" "$tmp/SuperCI-mac.zip" || fail "SuperCI $version has no SuperCI for Mac"
  want=$(get "$zip.sha256" | cut -d' ' -f1) || fail "SuperCI $version gave no checksum for SuperCI for Mac"
  [ -n "$want" ] && [ "$(sum "$tmp/SuperCI-mac.zip")" = "$want" ] || fail "SuperCI for Mac does not match its checksum; it was not installed"
  ditto -x -k "$tmp/SuperCI-mac.zip" "$tmp/app"
  apps="${SUPERCI_APP_DIR:-}"
  if [ -z "$apps" ]; then if [ -w /Applications ]; then apps=/Applications; else apps="$HOME/Applications"; fi; fi
  mkdir -p "$apps"
  pkill -x SuperCI 2> /dev/null || true
  rm -rf "$apps/SuperCI.app"
  mv "$tmp/app/SuperCI.app" "$apps/SuperCI.app"
  say "SuperCI for Mac $version is installed: $apps/SuperCI.app (in the menu bar; its menu adds this Mac to your CI)."
  [ -n "${SUPERCI_APP_DIR:-}" ] || open "$apps/SuperCI.app"
else
  say "Join your CI with the command its dashboard gives (Providers, Your own computer): superci-host serve --plane=…"
fi
