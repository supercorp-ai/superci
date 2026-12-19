#!/bin/sh
# The provider registry as one file, for those who read it from a release (the site): every providers/<id>/provider.json,
# its logo in it (a data: address), the currencies and the benchmarks' snapshot, with the version and commit it is of. Each
# release attaches it as providers.json; nothing else keeps a copy.
#   ./scripts/providers-bundle.sh VERSION COMMIT > providers.json
set -eu
version=${1:?the version}
commit=${2:?the commit}
root=$(cd "$(dirname "$0")/.." && pwd)
python3 -I - "$root/providers" "$version" "$commit" <<'PY'
import base64, json, os, sys
folder, version, commit = sys.argv[1:]
providers = []
for name in sorted(os.listdir(folder)):
    f = os.path.join(folder, name, "provider.json")
    if not os.path.isfile(f): continue
    p = json.load(open(f))
    logo = next((l for l in ("logo.svg", "logo.png") if os.path.isfile(os.path.join(folder, name, l))), None)
    if logo:
        kind = "image/svg+xml" if logo.endswith(".svg") else "image/png"
        p["logo"] = f"data:{kind};base64," + base64.b64encode(open(os.path.join(folder, name, logo), "rb").read()).decode()
    p.pop("$schema", None)
    providers.append(p)
read = lambda n: {k: v for k, v in json.load(open(os.path.join(folder, n))).items() if k != "$schema"}
print(json.dumps({"version": version, "commit": commit, "providers": providers, "currencies": read("currencies.json"), "benchmarks": read("benchmarks.json")}, indent=1, ensure_ascii=False))
PY
