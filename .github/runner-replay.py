#!/usr/bin/env python3
"""Replay two completed fast Test runs offline, from runner-times.py CSV.

Pass a SuperCI run and its matched GitHub-hosted comparison. The GitHub-only
run is a benchmark, never a suggestion to bypass a configured provider. For
simultaneously ready jobs, exchange only identical machine requests in the
same queue. Keep computer-first order, capacity and hosted minutes fixed or
lower. The result is a break-even time, not an invented Mac measurement.
"""
import argparse
import csv
from datetime import datetime
import math
import re
import subprocess
import sys

ARM = "superci/arch=arm64/image=ubuntu26"
HOSTED = "ubuntu-26.04-arm"


def check(ok, message):
    if not ok:
        sys.exit(message)


def time(row, key):
    return int(datetime.fromisoformat(row[key].replace("Z", "+00:00")).timestamp())


def read(rows, run):
    selected = [r for r in rows if r["run"] == run]
    jobs = {r["job"]: r for r in selected}
    check(jobs and len(jobs) == len(selected), f"Missing run or ambiguous job names in {run}")
    check(all(r["result"] == "success" and r["workflow"] == "Test"
              and r["repo"] == "supercorp-ai/superci" for r in selected), "Only completed public SuperCI Test jobs")
    # These are the two supported fast Test graphs. A release check on its own
    # follows build. In the newer graph it is included in build.
    check({"changes", "build", "layers"} <= jobs.keys()
          and all(n in {"changes", "build", "layers", "release-checks"} or n.startswith("layers-docker (")
                  for n in jobs), "Unexpected Test graph")
    return jobs


def duration(jobs):
    return max(time(r, "completed_at") for r in jobs.values()) - min(time(r, "created_at") for r in jobs.values())


def replay(mixed, direct):
    check(mixed.keys() == direct.keys(), "Different job sets")
    for run in (mixed, direct):
        check(len({r["sha"] for r in run.values()}) == 1, "Multiple revisions in one run")
    a, b = (r["build"]["sha"] for r in (mixed, direct))
    check(all(re.fullmatch("[a-f0-9]{40}", sha) for sha in (a, b)), "Expected commit IDs")
    check(subprocess.run(["git", "diff", "--quiet", a, b, "--", ".", ":(exclude).github/workflows/test.yml"]).returncode == 0,
          "The source differs or the commits are unavailable")
    check(all(r["provider"] == "GitHub direct" and r["label"] == HOSTED for r in direct.values()),
          "The comparison requires direct Ubuntu 26.04 ARM64 jobs")
    print(f"Observed from first job queued to last completion: SuperCI {duration(mixed)}s, GitHub {duration(direct)}s.")
    print("Queue plus execution, in seconds")
    for name in sorted(mixed):
        print(name, *(f"{r['queue_to_start_s']}+{r['job_s']}" for r in (mixed[name], direct[name])))
    if "release-checks" in mixed:
        print("Separate dependent release check. Comparing observed runs only.")
        return
    # One computer already accepted a job, and its peers fell through to
    # GitHub. Keep startup times with their slots. The hosted comparison gives
    # a sample for the displaced job. No claim about identical cache contents.
    slots = [r for r in mixed.values() if r["provider"] == "computers"]
    check(len(slots) == 1, "Need one observed computer slot")
    local = slots[0]
    check(local["queue"] and local["label"] == ARM, "Unknown queue or computer shape")
    end = max(time(r, "completed_at") for r in mixed.values())
    for name, hosted in mixed.items():
        if (hosted["provider"] != "github" or hosted["label"] != ARM or hosted["queue"] != local["queue"]
                or hosted["created_at"] != local["created_at"] or hosted["cost_usd"] or local["cost_usd"]
                or not hosted["reason"].startswith("No computer in ")):
            continue
        moved = int(direct[local["job"]]["job_s"])
        if math.ceil(moved / 60) > math.ceil(int(hosted["job_s"]) / 60):
            print(f"{name}: skip, could add hosted minutes")
            continue
        floor = max(time(hosted, "created_at") + int(hosted["queue_to_start_s"]) + moved,
                    *(time(r, "completed_at") for r in mixed.values() if r not in (hosted, local)))
        if floor >= end:
            print(f"{name}: no possible workflow gain with these samples")
            continue
        goal = end - time(local, "created_at") - int(local["queue_to_start_s"])
        print(f"{name} in place of {local['job']}: must finish on the computer in under {goal}s, "
              f"at most {end - floor}s saved. Needs a matching computer observation.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("csv")
    parser.add_argument("mixed")
    parser.add_argument("direct")
    args = parser.parse_args()
    with open(args.csv, newline="") as file:
        rows = list(csv.DictReader(file))
    replay(read(rows, args.mixed), read(rows, args.direct))
