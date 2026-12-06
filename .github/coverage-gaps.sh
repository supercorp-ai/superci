#!/bin/sh
# What the latest measured run reaches, and each source file's conditions still to show, by decision, in gaps/ (kept
# with the run, to read without measuring again). For the Coverage workflow.
set -u
npx -y supercov@4.31.0 runs latest
npx -y supercov@4.31.0 runs latest gaps
npx -y supercov@4.31.0 runs latest file crates/cli/src/dashboard.rs --group decision --sort missing --limit 80
mkdir -p gaps
# (Every source file's, named by its path: crates/core/src/aws.rs is core-aws.txt by decision, core-aws.lines.txt
# with its branches and lines.)
for f in crates/*/src/*.rs crates/*/src/*/*.rs; do
  n=$(echo "$f" | sed -e 's|^crates/||' -e 's|/src/|-|' -e 's|\.rs$||')
  npx -y supercov@4.31.0 runs latest file "$f" --group decision --sort missing --limit 3000 > "gaps/$n.txt" || true
  npx -y supercov@4.31.0 runs latest file "$f" --limit 3000 > "gaps/$n.lines.txt" || true
done
npx -y supercov@4.31.0 runs latest files --limit 0 > gaps/files.txt || true
