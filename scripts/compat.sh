#!/bin/sh
# The compatibility suite (crates/compat) as CI runs it, nothing skipped: the last release's tag and program fetched,
# this CLI built, every check required. Run from anywhere; extra arguments go to `cargo test` (a test's name, say).
#   ./scripts/compat.sh
#   ./scripts/compat.sh each_cli_reads_each_control_plane_as_its_own
# --stand-in: the programs this CLI carries to the clouds stand empty, where a crate from crates.io has them (for a
# checkout where ./build.sh has not run, as in CI: reading a control plane uses none of them).
set -eu
cd "$(dirname "$0")/.."
if [ "${1:-}" = "--stand-in" ]; then
  shift
  for crate in crates/programs-*; do
    grep -ohE '\("[A-Z0-9_]+", "[^"]+", "[^"]+"\)' "$crate/build.rs" | sed -E 's/.*"([^"]+)"\)$/\1/' |
      while read -r packed; do [ -e "$crate/embedded/$packed" ] || { mkdir -p "$crate/embedded" && : > "$crate/embedded/$packed"; }; done
  done
fi
./scripts/released-cli.sh --tag
SUPERCI_RELEASED_CLI=$(./scripts/released-cli.sh)
cargo build --locked -q -p superci
SUPERCI_THIS_CLI="$PWD/target/debug/superci"
# (The suite's control planes run deep on the test threads' stacks.)
export SUPERCI_RELEASED_CLI SUPERCI_THIS_CLI SUPERCI_COMPAT_REQUIRED=1 SUPERCI_COMPAT_CLIS=1 RUST_MIN_STACK="${RUST_MIN_STACK:-16777216}"
exec cargo test --locked -p superci-compat -- "$@"
