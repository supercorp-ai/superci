#!/bin/sh
# Copies the benchmarks' routing data (superci-benchmarks' data/routing.json, at the checkout's commit) to
# providers/benchmarks.json, which Core's build script builds into the program. Run before a release:
#   ./scripts/benchmarks-sync.sh ../superci-benchmarks
set -eu
from=${1:?the superci-benchmarks checkout}
root=$(cd "$(dirname "$0")/.." && pwd)
[ -z "$(git -C "$from" status --porcelain -- data/routing.json)" ] || { echo "$from/data/routing.json has changes not committed" >&2; exit 1; }
commit=$(git -C "$from" rev-parse HEAD)
python3 -I - "$from/data/routing.json" "$commit" "$root/providers/benchmarks.json" <<'PY'
import json, sys
src, commit, dest = sys.argv[1:]
r = json.load(open(src))
out = {k: r[k] for k in ("schema", "at", "baseline", "recent")}
out["commit"] = commit
out["profiles"] = r["profiles"]
open(dest, "w").write(json.dumps(out, indent=2) + "\n")
PY
echo "providers/benchmarks.json: superci-benchmarks at $commit"
