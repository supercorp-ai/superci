#!/usr/bin/env python3
"""The Mutation testing workflow's plan (Supercov's shares, one machine each) and its account of every mutant."""
import collections
import json
import pathlib
import sys

def plan(source, output):
    data = json.loads(source.read_text())
    plan = data["shardPlan"]
    owners = plan["owners"]
    counts = collections.Counter(owners.values())
    if len(owners) != data["summary"]["mutants"]:
        sys.exit("Missing or incomplete Supercov shard plan")
    output.write_text(json.dumps({"shardPlan": plan}))
    matrix = [dict(shard=i) for i in sorted(counts)]
    print(f"Planned {len(owners)} mutations on {len(matrix)} machines", file=sys.stderr)
    print("matrix=" + json.dumps(matrix))
    print("count=" + str(plan["count"]))
    print("run=" + data["run"])

def collect(source, folder, output):
    owners = json.loads(source.read_text())["shardPlan"]["owners"]
    accepted = {item["id"] for item in json.loads(pathlib.Path("supercov.accepted.json").read_text())}
    seen = set()
    totals = collections.Counter()
    output.mkdir(exist_ok=True)
    with (output / "all.jsonl").open("w") as results, (output / "review.jsonl").open("w") as review:
        for path in sorted(folder.glob("records-*.jsonl")):
            shard = int(path.stem.split("-")[-1])
            for line in path.open():
                row = json.loads(line)
                key = row["id"]
                if key in seen or owners.get(key) != shard:
                    sys.exit(f"Duplicate or unexpected result in share {shard}: {key}")
                seen.add(key)
                totals[row["status"]] += 1
                results.write(line)
                if row["status"] not in ("killed", "equivalent") and key not in accepted:
                    review.write(line)
    missing = sorted(owners.keys() - seen)
    (output / "missing.txt").write_text("".join(m + "\n" for m in missing))
    print(f"{len(seen)} of {len(owners)} mutations accounted for. {len(missing)} missing.")
    for status, count in sorted(totals.items()):
        print(f"{status}  {count}")
    if missing or totals["error"]:
        sys.exit("The mutation pass is incomplete. See the mutation report.")

if __name__ == "__main__":
    command, *paths = sys.argv[1:]
    if command == "plan" and len(paths) == 2:
        plan(*map(pathlib.Path, paths))
    elif command == "collect" and len(paths) == 3:
        collect(*map(pathlib.Path, paths))
    else:
        sys.exit(__doc__)
