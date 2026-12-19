#!/bin/sh
# Fetches the last release's superci program (the one crates/compat compares against: its `released` version) from
# npm, for this machine, into a folder of its own, and prints its path:
#   SUPERCI_RELEASED_CLI=$(./scripts/released-cli.sh) cargo test -p superci --test released_surface
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^released = .*version = "=\([^"]*\)".*/\1/p' crates/compat/Cargo.toml)
[ -n "$version" ] || { echo "no released version in crates/compat/Cargo.toml" >&2; exit 1; }
# --tag: the release's git tag here (what crates/compat compares its programs' sources against), fetched if missing.
# --programs: its Modal programs kept in crates/compat/released (run beside this build's), from that tag.
case "${1:-}" in
  --tag) git rev-parse -q --verify "refs/tags/v$version" >/dev/null || git fetch -q --depth=1 origin "refs/tags/v$version:refs/tags/v$version"; exit 0 ;;
  --programs) for f in modal_launcher.py modal_plane.py modal_runner.py; do git show "v$version:crates/cli/src/$f" > "crates/compat/released/$f"; done; exit 0 ;;
esac
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) platform=darwin-arm64 ;; Darwin-x86_64) platform=darwin-x64 ;;
  Linux-aarch64 | Linux-arm64) platform=linux-arm64 ;; Linux-x86_64) platform=linux-x64 ;;
  *) echo "no released program for $(uname -s) $(uname -m)" >&2; exit 1 ;;
esac
dir="${TMPDIR:-/tmp}/superci-released-$version-$platform"
if [ ! -x "$dir/package/superci" ]; then
  rm -rf "$dir" && mkdir -p "$dir"
  (cd "$dir" && npm pack -q "@superci/cli-$platform@$version" >/dev/null && tar xzf ./*.tgz)
fi
"$dir/package/superci" --version | grep -qx "superci $version" || { echo "$dir/package/superci is not superci $version" >&2; exit 1; }
echo "$dir/package/superci"
