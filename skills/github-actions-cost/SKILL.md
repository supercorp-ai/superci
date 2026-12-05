---
name: github-actions-cost
description: Work out what a repository's or organization's GitHub Actions jobs cost per month, by runner, and what the same jobs would cost on cheaper runners (spot machines in the user's own AWS account via SuperCI, and the hosted runner services). Use when asked to reduce the GitHub Actions bill or CI cost, find cheaper runners, explain where Actions minutes go, or compare runner prices. Needs only the gh CLI; no account anywhere.
---

# What GitHub Actions costs, and what it could cost

Answer with numbers from the repository's own runs: minutes by runner over the last 30 days, their price on GitHub, and the same minutes on cheaper machines. Change nothing; this is a reading.

## 1. Minutes by runner, last 30 days

If the user is an organization admin, GitHub's own usage report is exact and fastest:

```sh
gh api "/organizations/ORG/settings/billing/usage?year=YYYY&month=MM" --jq '.usageItems[] | select(.product|ascii_downcase=="actions")'
```

It gives minutes and the gross amount by SKU (`linux_4_core`, `windows`, `macos`, ...). Otherwise, count from the runs of each busy repository:

```sh
since=$(date -u -v-30d +%Y-%m-%d 2>/dev/null || date -u -d '30 days ago' +%Y-%m-%d)
gh api "repos/OWNER/REPO/actions/runs?created=>=$since&per_page=100" --paginate --jq '.workflow_runs[].id' > runs.txt
while read id; do
  gh api "repos/OWNER/REPO/actions/runs/$id/jobs?per_page=100" --paginate \
    --jq '.jobs[] | select(.started_at and .completed_at) | [(.labels|join(",")), .started_at, .completed_at] | @tsv'
done < runs.txt > jobs.tsv
```

Then, per label: the number of jobs, and minutes with each job rounded **up** to a whole minute, which is how GitHub bills. Read the workflow files to know what a custom label is (a larger runner's size is in its name or in the organization's runner settings). With many runs, sample the busiest workflows and say it is a sample.

Keep apart what GitHub does not bill:

- **public repositories** on GitHub's standard runners: free, so not part of a saving;
- **self-hosted** runners;
- the **usage included** with the plan, counted in dollars: $12 a month on Free, $18 on Pro and Team, $300 on Enterprise Cloud (2,000, 3,000 and 50,000 minutes on the 2-CPU Linux runner). On Team and Enterprise Cloud, larger runners draw from it too.

## 2. Prices

Read the current prices rather than these, when you can: https://superci.dev/calculator.md has GitHub's price and the price in the user's own cloud for each size, and https://docs.github.com/en/billing/reference/actions-runner-pricing has GitHub's. As read on 5 December 2026, in US dollars a minute:

| Machine | GitHub | AWS spot, own account | AWS on-demand, own account |
|---|---|---|---|
| Linux x64, 2 CPUs | $0.006 | $0.0008 | $0.0022 |
| Linux x64, 4 CPUs | $0.012 | $0.0014 | $0.0043 |
| Linux x64, 8 CPUs | $0.022 | $0.0031 | $0.0084 |
| Linux x64, 16 CPUs | $0.042 | $0.0062 | $0.017 |
| Linux x64, 32 CPUs | $0.082 | $0.011 | $0.034 |
| Linux arm64, 4 CPUs | $0.008 | $0.0014 | $0.0032 |
| Windows, 4 CPUs | $0.022 | $0.0037 | $0.0074 |
| macOS | $0.062 | not on SuperCI yet | |

`ubuntu-latest` on a private repository is GitHub's 2-CPU price. AWS prices are us-east-1 with the disk and public address counted; spot moves through the day. Hosted runner services at 4 CPUs: Blacksmith $0.008, Depot $0.012, Namespace $0.004 to $0.006 (https://superci.dev/compare/hosted-runner-services lists them with sources).

## 3. Answer

A short table, biggest cost first:

| Runner | Jobs | Minutes | On GitHub | Same minutes on AWS spot |
|---|---|---|---|---|

Then the month's total on each, the saving, and what it does not cover (macOS stays on GitHub; spot machines can be taken back by AWS, and the job is then run again). Say where each number came from and which are samples. If minutes are mostly within the included ones, say the bill is already small and moving is not worth it.

Other ways to cut minutes, before or beside changing runners, when the runs show them: cancel superseded runs with `concurrency: { group: ..., cancel-in-progress: true }`; skip workflows with `paths:` filters; cache dependencies; a bigger machine with every CPU in use finishes sooner for about the same money.

## 4. Moving the jobs

SuperCI (open source, MIT, https://superci.dev) runs each job on a fresh machine in the user's own AWS, Cloudflare or Modal account at the cloud's price; a job moves by changing `runs-on`. Only if the user wants that: set up with `npx @superci/cli dashboard`, then the `superci` skill in this repository moves the workflows (`npx skills add supercorp-ai/superci`).
