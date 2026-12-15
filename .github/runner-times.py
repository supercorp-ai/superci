#!/usr/bin/env python3
"""Compare original workflow jobs. Read-only. Never add carrier minutes to job minutes.

python3 .github/runner-times.py --workspace=NAME 12345 12346 > timings.csv
Requires gh. With --workspace, SuperCI identifies the provider and reports startup details.
--carriers reads completed carrier logs for the branch and commit, matching the actual
job name and pick-up time. Carrier and job timings overlap. A blank means unknown.
"""
import argparse
import concurrent.futures
import io
import re
import zipfile
import csv
import json
import subprocess
import sys
from datetime import datetime
from urllib.parse import urlencode

def read(*command):
    return json.loads(subprocess.check_output(command, timeout=90))

def timestamp(value):
    # GitHub log timestamps have seven decimal places, REST timestamps whole seconds.
    # Python before 3.11 only accepts three or six decimal places.
    stamp = re.sub(r"(\.\d{6})\d+Z$", r"\1Z", value)
    return datetime.fromisoformat(stamp.replace("Z", "+00:00"))

def seconds(start, end):
    return int((timestamp(end) - timestamp(start)).total_seconds())

def routes(cli, workspace, repo, runs):
    if not workspace:
        return {}
    result = {}
    after = None
    while True:
        page = read(cli, "jobs", "list", f"--workspace={workspace}", "--json", "--limit=100",
                    f"--filter=repo:{repo}", *([f"--after={after}"] if after else []))
        for job in page["jobs"]:
            if job["run"] in runs:
                result.setdefault((job["run"], job["id"]), job)
        if not page["has_more"] or not page["next"] or page["next"] == after:
            break
        if page["jobs"] and all(isinstance(j["run"], int) and j["run"] < min(runs) for j in page["jobs"]):
            break
        after = page["next"]
    return result

def assignment(run):
    # The outer workflow's display title describes a label. Only the listener knows
    # what GitHub assigned. Do not copy any of the shell script or environment out.
    try:
        log = subprocess.check_output(["gh", "api", run["logs_url"]], timeout=30)
        with zipfile.ZipFile(io.BytesIO(log)) as archive:
            for path in archive.namelist():
                if "/" in path or not path.endswith(".txt"): continue
                lines = archive.read(path).decode("utf-8-sig", "replace").splitlines()
                if not lines: continue
                for line in lines:
                    match = re.match(r"^(\S+Z)\s+\d{4}-\d\d-\d\d \d\d:\d\d:\d\dZ: Running job: (.+)$", line)
                    if match:
                        start = lines[0].split()[0]
                        return (match[2], match[1], run["html_url"],
                                seconds(run["created_at"], start), seconds(start, match[1]))
    except (subprocess.SubprocessError, zipfile.BadZipFile, ValueError) as error:
        print(f"Could not read carrier {run['id']} ({type(error).__name__})", file=sys.stderr)
    print(f"No assignment confirmed for {run['html_url']} ({run['conclusion']})", file=sys.stderr)
    return None

def assignments(repo, info):
    query = urlencode(dict(event="workflow_dispatch", branch=info["head_branch"],
                           head_sha=info["head_sha"], per_page=100))
    pages = read("gh", "api", "--paginate", "--slurp",
                 f"repos/{repo}/actions/workflows/superci.yml/runs?{query}")
    carriers = [r for p in pages for r in p["workflow_runs"] if r["status"] == "completed"
                and info["created_at"] <= r["created_at"] <= info["updated_at"]
                and f"SuperCI: {info['name']} ·" in r["display_title"]]
    with concurrent.futures.ThreadPoolExecutor(max_workers=3) as pool:
        return [a for a in pool.map(assignment, carriers) if a]

def plain(text):
    # Treat GitHub job names and externally supplied text as data in a spreadsheet.
    return "'" + text if text.lstrip().startswith(("=", "+", "-", "@")) else text

def rows(repo, run, routes, carriers):
    base = f"repos/{repo}/actions/runs/{run}"
    info = read("gh", "api", base)
    if info["path"] == ".github/workflows/superci.yml":
        sys.exit(f"{run} is a carrier. Supply the original workflow run.")
    pages = read("gh", "api", "--paginate", "--slurp", base + "/jobs?per_page=100")
    jobs = [j for p in pages for j in p["jobs"] if j["started_at"] and j["completed_at"]
            and j["conclusion"] not in ("skipped", "cancelled")]
    assigned = assignments(repo, info) if carriers else []
    def matches(job, a):
        return job["name"] == a[0] and abs((timestamp(job["started_at"]) - timestamp(a[1])).total_seconds()) < 10
    for job in jobs:
        found = [a for a in assigned if matches(job, a)]
        linked = found[0][2:] if len(found) == 1 and sum(matches(j, found[0]) for j in jobs) == 1 else ("", "", "")
        # GitHub can assign a different job from the one that prompted a dispatch.
        # Runner names and labels alone do not identify the provider.
        record = routes.get((run, job["id"]), {})
        if record and (record["job"] != job["name"] or record["attempt"] not in (None, info["run_attempt"])):
            record = {}
        hosted = (job.get("runner_name") or "").startswith("GitHub Actions ")
        provider = record.get("runner") or ("GitHub direct" if hosted else "unknown")
        if linked[0] and record.get("computer"):
            # A paginated response from an older control plane may show the machine
            # originally requested for this ID. Never attribute a carrier to the Mac.
            record, provider = {}, "carrier"
        reason = record.get("choice")
        if not reason:
            if provider == "GitHub direct":
                reason = "The workflow requested a GitHub runner directly"
            elif record.get("computer"):
                reason = "A compatible computer accepted this job"
            else:
                reason = "No routing reason recorded"
        start = record.get("start") or {}
        steps = start.get("steps") or []
        # A composite action's internal steps are not broken out by the Actions API.
        def duration(*prefixes):
            elapsed = [seconds(s["started_at"], s["completed_at"]) for s in job["steps"]
                       if s["conclusion"] == "success" and s["name"].startswith(prefixes)]
            return sum(elapsed) if elapsed else None
        cache = duration("Run Swatinem/rust-cache@", "Run actions/cache/restore@")
        suite = duration("Run ./.github/actions/suite")
        measure = duration("Measure part ", "Part ")
        elapsed = seconds(job["started_at"], job["completed_at"])
        yield [run, job["id"], plain(job["name"]), plain(provider), seconds(job["created_at"], job["started_at"]),
               start.get("ms"), json.dumps({s["what"]: s["ms"] for s in steps}, ensure_ascii=False),
               cache, suite, measure, elapsed - (cache or 0) - (suite or 0) - (measure or 0),
               elapsed, job["html_url"], *linked,
               plain(reason), plain(record.get("machine_words") or ""), plain(",".join(job["labels"])),
               plain(record.get("queue") or ""), job["created_at"], job["completed_at"],
               job["conclusion"], info["head_sha"], plain(info["name"]), repo, record.get("cost_usd")]

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runs", type=int, nargs="+")
    parser.add_argument("--repo", default="supercorp-ai/superci")
    parser.add_argument("--workspace")
    parser.add_argument("--carriers", action="store_true")
    parser.add_argument("--cli", default="superci")
    args = parser.parse_args()
    runs = set(args.runs)
    routing = routes(args.cli, args.workspace, args.repo, runs)
    writer = csv.writer(sys.stdout)
    writer.writerow(["run", "job_id", "job", "provider", "queue_to_start_s", "superci_start_ms",
                     "superci_start_detail_ms", "explicit_cache_restore_s", "suite_setup_including_cache_s",
                     "measurement_s", "other_steps_and_overhead_s", "job_s", "log", "carrier",
                     "carrier_wait_s", "carrier_setup_to_pickup_s", "reason", "machine", "label", "queue",
                     "created_at", "completed_at", "result", "sha", "workflow", "repo", "cost_usd"])
    for run in sorted(runs):
        writer.writerows(rows(args.repo, run, routing, args.carriers))
