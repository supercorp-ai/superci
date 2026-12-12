#!/usr/bin/env python3
"""Arrange Supercov's shared plan and account for every selected mutant."""
import collections
import json
import pathlib
import sys

# An exact allowlist. A mutation in core may also be reached by Chrome or by a VM.
CORE = {"crates/core/src/lib.rs", "crates/core/tests/plane.rs", "crates/core/tests/io.rs"}

def portable(mutant, tests):
    return (mutant["file"].startswith("crates/core/src/") and mutant["candidates"]
            and all(tests[c["test"]]["runner"] == "rust-libtest"
                    and tests[c["test"]]["file"] in CORE for c in mutant["candidates"]))

def plan(source, output, allow_arm):
    data = json.loads(source.read_text())
    plan = data["shardPlan"]
    owners = plan["owners"]
    counts = collections.Counter(owners.values())
    if len(owners) != data["summary"]["mutants"]:
        sys.exit("Missing or incomplete Supercov shard plan")
    arm = None
    # Keep equivalent changes with their representatives. If the run contains any,
    # leave the original plan intact. Small diffs can have fewer owners than shards.
    if allow_arm and owners and not data["sameCode"]["duplicates"]:
        eligible = {m["id"] for m in data["mutants"] if portable(m, data["tests"])}
        # Swap one-for-one. Start with the smallest share and spread displaced work
        # across the shares donating core tests. Never drop or duplicate an ID.
        slot = min(counts, key=lambda i: (counts[i], i))
        if len(eligible) >= counts[slot]:
            arm = slot
            displaced = [m for m in owners if owners[m] == arm and m not in eligible]
            donors = collections.defaultdict(list)
            for m in sorted(eligible):
                if owners[m] != arm:
                    donors[owners[m]].append(m)
            ordered = sorted((i, shard, m) for shard, ids in donors.items() for i, m in enumerate(ids))
            for old, (_, shard, new) in zip(displaced, ordered):
                owners[old], owners[new] = shard, arm
            if counts != collections.Counter(owners.values()) or any(
                    m not in eligible for m, i in owners.items() if i == arm):
                sys.exit("Invalid assignment to ARM")
    output.write_text(json.dumps({"shardPlan": plan}))
    matrix = [dict(shard=i, arch="arm64" if i == arm else "x64") for i in sorted(counts)]
    print(f"Planned {len(owners)} mutations on {len(matrix)} machines, ARM share {arm}", file=sys.stderr)
    print("matrix=" + json.dumps(matrix))
    print("count=" + str(plan["count"]))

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
    (output / "missing.txt").write_text("".join(m + "\\n" for m in missing))
    print(f"{len(seen)} of {len(owners)} mutations accounted for. {len(missing)} missing.")
    for status, count in sorted(totals.items()):
        print(f"{status}  {count}")
    if missing or totals["error"]:
        sys.exit("The mutation pass is incomplete. See the mutation report.")

if __name__ == "__main__":
    command, source, folder, last = sys.argv[1:]
    if command == "plan":
        plan(pathlib.Path(source), pathlib.Path(folder), last == "arm64")
    elif command == "collect":
        collect(*map(pathlib.Path, (source, folder, last)))
    else:
        sys.exit(__doc__)
