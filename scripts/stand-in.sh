#!/bin/sh
# The programs this CLI carries to the clouds stand empty, where a crate from crates.io has them: for a checkout where
# ./build.sh has not run, and what uses none of them.
set -eu
cd "$(dirname "$0")/.."
for crate in crates/programs-*; do
  grep -ohE '\("[A-Z0-9_]+", "[^"]+", "[^"]+"\)' "$crate/build.rs" | sed -E 's/.*"([^"]+)"\)$/\1/' |
    while read -r packed; do [ -e "$crate/embedded/$packed" ] || { mkdir -p "$crate/embedded" && : > "$crate/embedded/$packed"; }; done
done
