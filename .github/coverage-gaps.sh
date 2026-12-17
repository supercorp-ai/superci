#!/bin/sh
# What the latest measured run reaches, and the files it does not reach whole (gaps/files.txt). With `files`: each
# source file the gate found short (gate-short.txt) has its conditions still to show, by decision, written in gaps/
# (crates/core/src/aws.rs is core-aws.txt), eight at once (kept with the run, to read without measuring again). Every
# source file's, one after another, took ten minutes of each run. For the Coverage workflow.
set -u
mkdir -p gaps
if [ "${1:-}" = files ]; then
  [ -s gate-short.txt ] || exit 0
  # shellcheck disable=SC2016
  xargs -P 8 -I{} sh -c 'n=$(echo "$1" | sed -e "s|^crates/||" -e "s|/src/|-|" -e "s|\.rs$||" -e "s|/|-|g")
    npx -y supercov@${SUPERCOV:-latest} runs latest file "$1" --group decision --sort missing --limit 3000 > "gaps/$n.txt" || true
    npx -y supercov@${SUPERCOV:-latest} runs latest file "$1" --limit 3000 > "gaps/$n-lines.txt" 2>&1 || true' _ {} < gate-short.txt
  exit 0
fi
npx -y supercov@${SUPERCOV:-latest} runs latest
npx -y supercov@${SUPERCOV:-latest} runs latest gaps
npx -y supercov@${SUPERCOV:-latest} runs latest files --limit 0 > gaps/files.txt || true
