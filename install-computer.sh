#!/bin/sh
# Installs superci-computer, the program that makes this computer a runner of a SuperCI CI: the release's file for this
# system, checked against the SHA-256 the release gives beside it. From then on it moves to its control plane's
# version itself.
#
#   curl -fsSL https://superci.dev/install-computer.sh | sh
#
# SUPERCI_VERSION       the version to install (the latest unless set)
# SUPERCI_INSTALL_DIR   where the program goes (~/.local/bin unless set)
#
# Linux (x64 and arm64, with KVM) and Macs with Apple silicon.
set -eu

say() { printf '%s\n' "$*"; }
fail() { printf 'superci-computer: %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" > /dev/null 2>&1; }

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64 | Linux-amd64) file=superci-computer-linux-x64 ;;
  Linux-aarch64 | Linux-arm64) file=superci-computer-linux-arm64 ;;
  Darwin-arm64) file=superci-computer-darwin-arm64 ;;
  *) fail "no superci-computer is built for $(uname -s) on $(uname -m)" ;;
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
save "$at" "$tmp/superci-computer" || fail "SuperCI $version has no $file"
want=$(get "$at.sha256" | cut -d' ' -f1) || fail "SuperCI $version gave no checksum for $file"
if have sha256sum; then got=$(sha256sum "$tmp/superci-computer" | cut -d' ' -f1)
elif have shasum; then got=$(shasum -a 256 "$tmp/superci-computer" | cut -d' ' -f1)
else fail "sha256sum (or shasum) is needed to check the download"; fi
[ -n "$want" ] && [ "$got" = "$want" ] || fail "the download does not match its checksum; nothing was installed"

dir="${SUPERCI_INSTALL_DIR:-$HOME/.local/bin}"
mkdir -p "$dir"
chmod 755 "$tmp/superci-computer"
# Moved into place in one step: a program running is not written over halfway.
mv -f "$tmp/superci-computer" "$dir/.superci-computer.$$"
mv -f "$dir/.superci-computer.$$" "$dir/superci-computer"

say "superci-computer $version is installed: $dir/superci-computer"
case ":$PATH:" in *":$dir:"*) ;; *) say "$dir is not on your PATH: add it (export PATH=\"$dir:\$PATH\")." ;; esac
say "Join your CI with the command its dashboard gives (Providers, Your own computer): superci-computer serve --plane=…"
