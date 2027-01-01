//! Label rows at the control plane: runner services' machines (Blacksmith, GitHub's own, …), reached by their labels.
//! A job on SuperCI's label whose first row with room for it is a runner service's is carried there: the repository's
//! carrier (`superci.yml`, see `CARRIER_YML`) is started on the service's label and runs the job's own runner.
//! Each vendor's free minutes, or its credit where it would charge past it, are counted from GitHub's own job events,
//! per organization (each has its own free amount), and a vendor is given jobs only while what is left covers the jobs
//! it runs now.
//! (A submodule of `plane`: it uses the control plane's own.)

use super::*;
use crate::vendors::{self, Machine, Vendor};

/// What 0.22.0 kept of each repository's `SUPERCI` variable it wrote (`label-map:<owner/name>`), how many jobs one could
/// not hold, and the repositories seen: the variables are deleted (see `forget_label_maps`), then these.
pub(super) const LABEL_MAP: &str = "label-map:";
const LABEL_FULL: &str = "label-full:";
const LABEL_REPO: &str = "label-repo:";
/// The variable 0.22.0 wrote.
const VARIABLE: &str = "SUPERCI";
/// A vendor's job that ended, in the month it ended (`vendor-used:<owner>:<vendor>:<YYYY-MM>:<job id>`): the vendor's
/// free minutes it used, by its rule. One per job, however often GitHub tells of it.
const VENDOR_USED: &str = "vendor-used:";
/// What a vendor's job that ended cost, in dollars (`vendor-usd:<owner>:<vendor>:<YYYY-MM>:<job id>`): its whole
/// minutes times its machine's price, whether or not its free amount covered it.
const VENDOR_USD: &str = "vendor-usd:";
/// What a vendor's jobs used of its minutes and cost in dollars in all the months before one
/// (`vendor-before:<owner>:<vendor>:<YYYY-MM>`), added up once in it: for what is given free once (see
/// `vendors::given_once`).
const VENDOR_BEFORE: &str = "vendor-before:";
/// A vendor's job queued or running (`vendor-live:<owner>:<vendor>:<job id>`): when queued, when begun, its factor, and
/// how long its last runs took.
const VENDOR_LIVE: &str = "vendor-live:";
/// GitHub's own minutes this month as its billing said (`vendor-billed:<owner>:<YYYY-MM>`), read at most hourly.
const VENDOR_BILLED: &str = "vendor-billed:";
/// What a job running there is taken to use, in its minutes (times its factor), while nothing better is known of it
/// (see `Live::holds`): no vendor is given a job while what is left would not cover that for every job it runs.
pub const MARGIN_MIN: f64 = 60.0;
/// A vendor whose job waited this long without beginning is out of room (its trial or credit ended, a waitlist): it
/// is passed over until its jobs begin again.
pub const STALL_MS: u64 = 10 * 60_000;
/// An owner's plan as GitHub last said it (`vendor-plan:<owner>`).
const VENDOR_PLAN: &str = "vendor-plan:";
/// When an organization's own was last read, and by which version (`vendor-read:<owner>`).
const VENDOR_READ: &str = "vendor-read:";
/// The Apps installed on an organization as GitHub last said (`vendor-apps:<owner>`), read at most hourly; sooner while
/// a runner service in an order is not among them (`vendor-apps-read:<owner>`: when it was last asked for that).
const VENDOR_APPS: &str = "vendor-apps:";
const VENDOR_APPS_READ: &str = "vendor-apps-read:";
/// Those of them on chosen repositories only, each with the page they are chosen on (`vendor-chosen:<owner>`).
const VENDOR_CHOSEN: &str = "vendor-chosen:";
const APPS_AGAIN_MS: u64 = 20_000;
/// A runner service that ran a job of an owner's (`vendor-ran:<owner>:<vendor>`): it is there, whether or not GitHub lets
/// the App read which Apps an organization has.
const VENDOR_RAN: &str = "vendor-ran:";
/// How long a live record is kept without news (a job GitHub never told the end of).
const LIVE_KEPT_MS: u64 = 2 * 86_400_000;

/// The carrier workflow on each participating branch.
pub const CARRIER_FILE: &str = "superci.yml";
/// A carrier's runner configuration, kept for it (`carrier:<nonce>`) until it asks with GitHub's token, half an hour.
const CARRIER: &str = "carrier:";
pub(super) const CARRIER_KEPT_MS: u64 = 30 * 60_000;

/// The carrier: a job of the repository's own on a vendor's label, started by the control plane (`workflow_dispatch`),
/// that runs one of SuperCI's jobs there (one of the repository's own, or a run from a computer's). It asks the control plane for that job's runner configuration with
/// GitHub's token for itself (bound to this file on this branch), then starts the vendor's own GitHub runner with it,
/// without its own tokens (the carried job cannot reach them), and ends with the job. In a queue with rules, the
/// runner checks the job GitHub gives it first, as SuperCI's own machines' do (`aws::check_hook`). A runner GitHub
/// gives no job within 10 minutes (another runner took it) ends.
pub const CARRIER_YML: &str = r#"# SuperCI's carrier runs one job on a provider's machine (superci.dev/docs/runner-services).
# Commit this file on the default branch and each branch that uses the carrier. SuperCI's control plane sends the
# script that runs the job, so the file stays the same across SuperCI's releases.
name: SuperCI
run-name: Carrier · ${{ inputs.workflow || 'SuperCI' }} · ${{ inputs.job }}
on:
  workflow_dispatch:
    inputs:
      runner: { required: true }
      plane: { required: true }
      nonce: { required: true }
      workflow: { required: false, default: "" }
      job: { required: false, default: "carried" }
permissions:
  id-token: write
jobs:
  carry:
    name: ${{ inputs.job }}
    runs-on: ${{ inputs.runner }}
    timeout-minutes: 360
    steps:
      - name: Run the assigned job on this machine
        if: runner.os != 'Windows'
        shell: bash
        env:
          PLANE: ${{ inputs.plane }}
          NONCE: ${{ inputs.nonce }}
        run: |
          set -euo pipefail
          echo "Requesting a GitHub identity token for this carrier."
          id=$(curl -fsS -H "Authorization: bearer $ACTIONS_ID_TOKEN_REQUEST_TOKEN" "$ACTIONS_ID_TOKEN_REQUEST_URL&audience=superci" | sed -n 's/.*"value":"\([^"]*\)".*/\1/p')
          echo "Requesting a one-job runner from SuperCI."
          script="$RUNNER_TEMP/superci-carrier.sh"
          curl -fsS -X POST -H 'content-type: application/json' -o "$script" "$PLANE/carrier" -d "{\"token\":\"$id\",\"nonce\":\"$NONCE\",\"carrier\":2}"
          # (A control plane from before 0.23.7 answers the configuration's parts, not a script.)
          if [ "$(head -c 1 "$script")" = "{" ]; then echo "Update SuperCI's control plane (superci planes update): it sent no carrier script."; exit 1; fi
          # (Run without this job's own tokens: no process of the carried job keeps them.)
          exec env -u ACTIONS_ID_TOKEN_REQUEST_TOKEN -u ACTIONS_ID_TOKEN_REQUEST_URL -u ACTIONS_RUNTIME_TOKEN -u GITHUB_TOKEN bash -e "$script"
      - name: Run the assigned job on this machine (Windows)
        if: runner.os == 'Windows'
        shell: pwsh
        env:
          PLANE: ${{ inputs.plane }}
          NONCE: ${{ inputs.nonce }}
        run: |
          Write-Host "Requesting a GitHub identity token for this carrier."
          $id = (Invoke-RestMethod -Headers @{ Authorization = "bearer $env:ACTIONS_ID_TOKEN_REQUEST_TOKEN" } "$($env:ACTIONS_ID_TOKEN_REQUEST_URL)&audience=superci").value
          Write-Host "Requesting a one-job runner from SuperCI."
          $script = Join-Path $env:RUNNER_TEMP 'superci-carrier.ps1'
          Invoke-WebRequest -UseBasicParsing -Method Post -ContentType 'application/json' -Body (@{ token = $id; nonce = $env:NONCE; carrier = 2 } | ConvertTo-Json) "$env:PLANE/carrier" -OutFile $script
          if ((Get-Content -Raw $script).StartsWith('{')) { Write-Host "Update SuperCI's control plane (superci planes update): it sent no carrier script."; exit 1 }
          # (Run without this job's own tokens: no process of the carried job keeps them.)
          foreach ($n in 'ACTIONS_ID_TOKEN_REQUEST_TOKEN','ACTIONS_ID_TOKEN_REQUEST_URL','ACTIONS_RUNTIME_TOKEN','GITHUB_TOKEN') { Remove-Item "Env:$n" -ErrorAction SilentlyContinue }
          & $script
          exit 0
"#;

/// What a carrier's runner configuration is run with on Linux and macOS (`bash -e`, `JIT` and `CHECK` set before it),
/// sent by the control plane with the configuration (`carrier_config`), so that a fix to it needs no new `superci.yml`.
/// The carried job's runner copied from the machine's own (or GitHub's release fetched), its check of the job GitHub
/// gives it hooked in, a runner GitHub gives no job within 10 minutes (another runner took it) ended.
pub const CARRIER_SH: &str = r#"echo "Preparing the runner on this machine."
exe=$(ps -axo args= | grep -o -m1 '/[^ ]*/bin/Runner.Listener' | head -1 || true)
[ -z "$exe" ] && exe=$(ls -d /home/runner/actions-runner/cached/bin/Runner.Listener /home/runner/actions-runner/bin/Runner.Listener 2>/dev/null | head -1 || true)
root=$([ -n "$exe" ] && dirname "$(dirname "$exe")" || true)
# (Outside the work folder: the carried job's runner works in /home/runner/work and empties its _temp, this
# job's $RUNNER_TEMP on GitHub's image, as it starts.)
dest="$HOME/.superci-carried/$GITHUB_RUN_ID"; log="$dest.log"
mkdir -p "$dest"
# (That work folder, made where the machine's own user may not: Celesto's.)
mkdir -p /home/runner/work 2>/dev/null || { sudo -n mkdir -p /home/runner/work && sudo -n chown "$(id -u):$(id -g)" /home/runner/work; }
# (A runner without its own .NET, one that leans on the machine's, cannot run a job on its own: the release's
# whole runner is fetched instead.)
# The whole runner, as it lies (GitHub's own machines keep its parts in versioned folders beside `bin`; its
# .env keeps the vendor's hooks and cache), without its registration, logs or work, nor this copy (Blacksmith's
# runner may be the home folder itself, where the copy goes). (Read-only folders in it,
# as Blacksmith's may have: GNU tar sets a folder's mode once what is in it is written. A copy that still
# fails: the release's runner instead.)
late=$(tar --version 2>/dev/null | grep -q GNU && echo --delay-directory-restore || true)
if [ -n "$root" ] && [ -x "$root/run.sh" ] && [ -e "$root/bin/System.IO.FileSystem.DriveInfo.dll" ] \
  && (cd "$root" && tar -cf - --exclude=./_work --exclude=./_diag --exclude=./.runner --exclude='./.credentials*' --exclude=./.superci-carried --exclude='./.superci-carried.*' .) | tar -xf - $late -C "$dest"; then
  :
else
  chmod -R u+w "$dest" 2>/dev/null || true; rm -rf "$dest"; mkdir -p "$dest"
  v=$(curl -fsSI https://github.com/actions/runner/releases/latest | tr -d '\r' | sed -n 's|^[Ll]ocation: .*/tag/v||p')
  os=$([ "$RUNNER_OS" = macOS ] && echo osx || echo linux); arch=$([ "$RUNNER_ARCH" = ARM64 ] && echo arm64 || echo x64)
  curl -fsSL "https://github.com/actions/runner/releases/download/v$v/actions-runner-$os-$arch-$v.tar.gz" | tar -xz -C "$dest"
fi
cd "$dest"
# (In a queue with rules: the job GitHub gives the runner is checked before its steps, then the service's
# own hook, if it has one.)
if [ -n "$CHECK" ]; then
  printf %s "$CHECK" | base64 -d > "$dest/superci-check.sh"
  was=$(sed -n 's/^ACTIONS_RUNNER_HOOK_JOB_STARTED=//p' .env 2>/dev/null | tail -1)
  printf '#!/bin/bash\n"%s" || exit 1\n%s\n' "$dest/superci-check.sh" "${was:+exec \"$was\"}" > "$dest/superci-started.sh"
  chmod 755 "$dest/superci-check.sh" "$dest/superci-started.sh"
  { grep -v '^ACTIONS_RUNNER_HOOK_JOB_STARTED=' .env 2>/dev/null || true; echo "ACTIONS_RUNNER_HOOK_JOB_STARTED=$dest/superci-started.sh"; } > .env.new && mv .env.new .env
fi
# (Given no job in 10 minutes, another runner took it: this one ends.)
( for i in $(seq 120); do sleep 5; grep -qs "Running job" "$log" && exit 0; done; echo "No job came in 10 minutes" >> "$log"; pkill -f "$dest/bin/Runner" ) >/dev/null 2>&1 &
echo "Waiting for GitHub to assign one job to this machine. Provider time includes this wait."
echo "Follow the job named after 'Running job' in the original workflow at $GITHUB_SERVER_URL/$GITHUB_REPOSITORY/actions"
echo "This carrier runs the assigned job on the same machine. Its steps and result appear in the original workflow." >> "$GITHUB_STEP_SUMMARY" || true
SECONDS=0
(
  while sleep 60 >/dev/null 2>&1; do
    if grep -qs "Running job:" "$log"; then
      echo "Runner active for ${SECONDS}s. Follow the original workflow for step logs."
    else
      echo "Still waiting for GitHub to assign a job after ${SECONDS}s."
    fi
  done
) &
progress=$!
trap 'kill "$progress" 2>/dev/null || true' EXIT
# (A runner whose job GitHub gave to another one is taken back by SuperCI and stops: not a failure.)
./run.sh --jitconfig "$JIT" 2>&1 | tee "$log" | sed -u 's/^/  /' || true
echo "Runner active for ${SECONDS}s including assignment and execution." >> "$GITHUB_STEP_SUMMARY" || true
# GitHub can assign any waiting job with the requested label.
sed -n 's/^.*Running job: /    /p' "$log" | head -1 >> "$GITHUB_STEP_SUMMARY" || true
grep -qs "Listening for Jobs" "$log" || { echo "The carried job's runner never connected to the control plane"; exit 1; }
grep -qs "Running job:" "$log" || { echo "No job came: GitHub gave it to another runner, so this carrier ended." | tee -a "$GITHUB_STEP_SUMMARY"; exit 0; }
"#;

/// The same on Windows (PowerShell, `$jit` and `$check` set before it).
pub const CARRIER_PS1: &str = r#"Write-Host "Preparing the runner on this machine."
$exe = (Get-Process Runner.Listener -ErrorAction SilentlyContinue | Select-Object -First 1).Path
$root = if ($exe) { Split-Path (Split-Path $exe) } else { $null }
$dest = Join-Path $env:RUNNER_TEMP 'carried'
if ($root -and (Test-Path (Join-Path $root 'run.cmd'))) {
  New-Item -ItemType Directory -Force $dest | Out-Null
  Copy-Item -Recurse -Force (Join-Path $root '*') $dest
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue (Join-Path $dest '.runner'),(Join-Path $dest '.credentials*'),(Join-Path $dest '_diag'),(Join-Path $dest '_work')
} else {
  $v = (Invoke-RestMethod https://api.github.com/repos/actions/runner/releases/latest).tag_name.Substring(1)
  $zip = Join-Path $env:RUNNER_TEMP 'runner.zip'
  Invoke-WebRequest "https://github.com/actions/runner/releases/download/v$v/actions-runner-win-x64-$v.zip" -OutFile $zip
  Expand-Archive $zip $dest
}
if ($check) {
  $check = Join-Path $dest 'superci-check.ps1'
  [IO.File]::WriteAllText($check, [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($check)))
  $env:ACTIONS_RUNNER_HOOK_JOB_STARTED = $check
}
Write-Host "Waiting for GitHub to assign one job to this machine. Provider time includes this wait."
Write-Host "Follow the job named after 'Running job' at $env:GITHUB_SERVER_URL/$env:GITHUB_REPOSITORY/actions"
Add-Content -Path $env:GITHUB_STEP_SUMMARY -Value "This carrier runs the assigned job on the same machine. Its steps and result appear in the original workflow." -ErrorAction SilentlyContinue
$elapsed = [Diagnostics.Stopwatch]::StartNew()
Set-Location $dest
& .\run.cmd --jitconfig $jit 2>&1 | ForEach-Object {
  Write-Host "  $_"
  if ($_ -match 'Running job: (.+)') {
    Write-Host "GitHub assigned this job after $([int]$elapsed.Elapsed.TotalSeconds)s."
    Add-Content -Path $env:GITHUB_STEP_SUMMARY -Value "    $($Matches[1])" -ErrorAction SilentlyContinue
  }
}
# (A runner whose job GitHub gave to another one is taken back by SuperCI and stops: not a failure.)
exit 0
"#;

/// The repository name is case-insensitive. The workflow path and Git branch must match exactly.
pub fn carrier_claims(c: &serde_json::Value, repo: &str, branch: &str) -> bool {
    let suffix = format!("/.github/workflows/{CARRIER_FILE}@refs/heads/{branch}");
    c["iss"] == "https://token.actions.githubusercontent.com" && c["aud"] == AUDIENCE
        && c["workflow_ref"].as_str().and_then(|w| w.strip_suffix(&suffix)).is_some_and(|r| r.eq_ignore_ascii_case(repo))
}

/// Each of these awaited in turn, their outputs in order.
async fn in_turn<T, F: std::future::Future<Output = T>>(each: impl IntoIterator<Item = F>) -> Vec<T> {
    let mut out = vec![];
    for f in each { out.push(f.await) }
    out
}

/// The month a time is in (UTC), as `YYYY-MM`.
pub fn month_of(ms: u64) -> String { let (y, m, _) = civil((ms / 86_400_000) as i64); format!("{y}-{m:02}") }

#[derive(Serialize, Deserialize, Default)]
struct Live { queued_ms: u64, #[serde(default)] started_ms: Option<u64>, factor: f64, #[serde(default)] usd_min: f64, #[serde(default, skip_serializing_if = "Option::is_none")] longest_ms: Option<u64> }

impl Live {
    /// How many minutes are kept for it: half as long again as the longest of its last runs, and five minutes (of 2,505
    /// jobs looked at, four in a thousand ran past that, by eight minutes on average); `MARGIN_MIN` where none is known,
    /// and once it has run past that. Never more for running on: a job GitHub never told the end of is among these for
    /// two days.
    fn holds(&self, now: u64) -> f64 {
        let known = self.longest_ms.map(|ms| ms as f64 / 60_000.0 * 1.5 + 5.0);
        let ran = self.started_ms.map_or(0.0, |at| now.saturating_sub(at) as f64 / 60_000.0);
        match known { Some(m) if ran <= m => m, m => MARGIN_MIN.max(m.unwrap_or_default()) }
    }
}

/// What a vendor has used this month for an owner (its minutes, and what its jobs cost in dollars), and what its
/// running jobs could still use (minutes, dollars). Where what is free is given once, what every month before used too
/// (`before`: its minutes, which `used` has in it, and dollars, which `usd` has not).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Usage { pub used: f64, pub running: f64, pub stalled: bool, pub usd: f64, pub running_usd: f64, pub before: (f64, f64) }

impl Usage {
    /// What this month's jobs cost past the vendor's free amount, in dollars (of a credit given once: past what the
    /// earlier months left of it).
    fn past_free_usd(&self, v: &'static Vendor, plan: &str, at_ms: u64) -> f64 {
        let (minutes, usd) = self.before;
        vendors::past_free_usd(v, plan, self.used, usd + self.usd, at_ms) - vendors::past_free_usd(v, plan, minutes, usd, at_ms)
    }
}

impl<'a> ControlPlane<'a> {
    /// A `workflow_job` event on a vendor's label (one of GitHub's own on a private repository: public ones are free):
    /// counted as the vendor counts it. The month it ended takes its minutes, rounded up per job, if a machine took it:
    /// one cancelled while it waited used none, though GitHub gives it a start and an end.
    pub(super) async fn count_vendor_job(&self, payload: &serde_json::Value) {
        if !self.label_rows_on() { return }
        let job = &payload["workflow_job"];
        let labels: Vec<&str> = job["labels"].as_array().into_iter().flatten().filter_map(|l| l.as_str()).collect();
        let Some((v, m)) = labels.iter().find_map(|l| vendors::of_label(l)) else { return };
        if v.word == "github" && payload["repository"]["private"] != true { return }
        // (GitHub says both of every job.)
        let id = job["id"].as_u64().unwrap_or_default();
        let said = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
        let repo = said(&payload["repository"]["full_name"]);
        let owner = repo.split('/').next().unwrap_or_default().to_ascii_lowercase();
        let now = self.clock.now_ms();
        let live = format!("{VENDOR_LIVE}{owner}:{}:{id}", v.word);
        let at = |k: &str| job[k].as_str().and_then(crate::aws::parse_iso_ms);
        // (Not read: as one never run before.)
        let going = |queued_ms: u64, started_ms: Option<u64>| {
            let (repo, workflow, name) = (repo.clone(), said(&job["workflow_name"]), said(&job["name"]));
            async move {
                let longest_ms = crate::history::longest(self.store, &repo, &workflow, &name).await.unwrap_or_default();
                crate::io::json(&Live { queued_ms, started_ms, factor: m.units_per_minute(m.cpu), usd_min: v.usd_min(m, now), longest_ms })
            }
        };
        let _ = match payload["action"].as_str().unwrap_or_default() {
            "queued" => self.store.put_until(&live, going(now, None).await, now + LIVE_KEPT_MS).await,
            "in_progress" => {
                let ran = format!("{VENDOR_RAN}{owner}:{}", v.word);
                if let Ok(None) = self.store.get(&ran).await { let _ = put_json(self.store, &ran, &now).await; }
                self.store.put_until(&live, going(at("created_at").unwrap_or(now), Some(at("started_at").unwrap_or(now))).await, now + LIVE_KEPT_MS).await
            }
            "completed" => {
                let _ = self.store.delete(&live).await;
                let (start, end) = (at("started_at").unwrap_or(now), at("completed_at").unwrap_or(now));
                let minutes = v.minutes(m, end.saturating_sub(start), end);
                if minutes > 0.0 && !said(&job["runner_name"]).is_empty() {
                    let _ = put_json(self.store, &format!("{VENDOR_USED}{owner}:{}:{}:{id}", v.word, month_of(end)), &minutes).await;
                    let _ = put_json(self.store, &format!("{VENDOR_USD}{owner}:{}:{}:{id}", v.word, month_of(end)), &v.usd(m, end.saturating_sub(start), end)).await;
                }
                Ok(())
            }
            _ => Ok(()),
        };
    }

    /// A job a route sent to a runner service, kept among the jobs from GitHub's events of it: listed, counted and shown
    /// as one on a machine SuperCI started. Its machine is the service's (`Job::there`): nothing here starts, stops or
    /// looks after it, so it is never among the live jobs. Only what a route sent: other jobs on the services' labels
    /// are not SuperCI's. (After `count_vendor_job`: what it cost is what it added past the free amount.)
    pub(super) async fn keep_there(&self, payload: &serde_json::Value, app: &App) -> Result<()> {
        let labels: Vec<&str> = payload["workflow_job"]["labels"].as_array().into_iter().flatten().filter_map(|l| l.as_str()).collect();
        let Some((label, (v, m))) = labels.iter().find_map(|l| Some((*l, vendors::of_label(l)?))) else { return Ok(()) };
        let Some(ev) = github::our_job_among(payload, &[label.to_string()], &app.owner) else { return Ok(()) };
        // (The listed job it is, by its key where its name says it; else any given that label: the same machine.)
        let sent = self.store.list(&format!("{}{}:{}:", super::route_jobs::SENT, ev.run_id, crate::estimate::key_part(label))).await?;
        let named = |k: &String| k.rsplit(':').next().is_some_and(|key| ev.name.split(" (").next() == Some(key));
        let Some((_, asked)) = sent.iter().find(|(k, _)| named(k)).or(sent.first()) else { return Ok(()) };
        // (With what kept it from your own computers, where something did: see `route_placed`.)
        let (asked, past) = asked.split_once('\n').map_or((asked.as_str(), None), |(asked, past)| (asked, serde_json::from_str::<crate::archs::Lack>(past).ok()));
        let key = format!("job:{}", ev.job_id);
        let (kept, now) = (get_json::<Job>(self.store, &key).await?, self.clock.now_ms());
        // (GitHub sends its events in no set order: what ended has ended.)
        if kept.as_ref().is_some_and(|j| !j.there || over(j)) { return Ok(()) }
        let owner = ev.repo.split('/').next().unwrap_or_default().to_ascii_lowercase();
        let plan = self.store.get(&format!("{VENDOR_PLAN}{owner}")).await?.unwrap_or_else(|| "free".into());
        // (GitHub's own machines in a public repository: free, and of another size.)
        let free = v.word == "github" && ev.public;
        let mut j = match kept {
            Some(j) => j,
            None => {
                let queue = self.config.parse(asked).and_then(|s| s.ok()).and_then(|s| self.config.queue_for(self.config.machine_for(&s).queue.as_deref()).ok());
                let u = self.vendor_usage(&owner, v).await?;
                let covered = free || vendors::minutes_left(v, &plan, u.used, now).is_some_and(|left| left > 0.0);
                Job { job_id: ev.job_id, run_id: ev.run_id, repo: ev.repo.clone(), state: "launched".into(), at_ms: now, installation_id: ev.installation_id, app_id: Some(app.id), there: true,
                    cloud: v.word.into(), machine_type: Some(m.label.into()), cpu: Some(if ev.public { m.public.map_or(m.cpu, |p| p.0) } else { m.cpu }), label: asked.to_string(), queue: queue.map(|q| q.name).unwrap_or_default(), computer_note: past.as_ref().map(crate::archs::Lack::said), no_arch: past,
                    usd_per_hour: Some(if covered { 0.0 } else { v.usd_min(m, now) * 60.0 }), queued_ms: ev.created_ms, name: ev.name.clone(), workflow: ev.workflow.clone(), attempt: Some(ev.attempt), public: ev.public,
                    repo_id: ev.repo_id, branch: ev.branch.clone(), default_branch: ev.default_branch.clone(), ..Default::default() }
            }
        };
        let ran = ev.runner_name.as_deref().is_some_and(|r| !r.is_empty());
        match ev.action.as_str() {
            "queued" => {}
            "in_progress" => (j.state, j.runner, j.started_ms, j.seen_in_progress, j.began) = ("running".into(), ev.runner_name.clone(), ev.started_ms.or(Some(now)), true, true),
            // (Skipped, with none ever queued: no job of anyone's.)
            "completed" if !ran && j.rev.get() == 0 => return Ok(()),
            "completed" => {
                let ended = payload["workflow_job"]["completed_at"].as_str().and_then(crate::aws::parse_iso_ms).unwrap_or(now);
                (j.state, j.began, j.conclusion, j.ended_ms) = ("done".into(), true, ev.conclusion.clone(), Some(ended));
                if ran { (j.runner, j.started_ms) = (ev.runner_name.clone(), j.started_ms.or(ev.started_ms)) }
                let took = j.started_ms.map_or(0, |s| ended.saturating_sub(s));
                j.cost_usd = Some(if free || took == 0 { 0.0 } else {
                    let (u, usd, minutes) = (self.vendor_usage(&owner, v).await?, v.usd(m, took, ended), v.minutes(m, took, ended));
                    let past = |used: f64, usd: f64| vendors::past_free_usd(v, &plan, used.max(0.0), usd.max(0.0), now);
                    (past(u.used, u.usd) - past(u.used - minutes, u.usd - usd)).clamp(0.0, usd)
                });
            }
            _ => return Ok(()),
        }
        self.keep_job(&j).await
    }

    /// A vendor's use this month for an owner: its jobs counted here, GitHub's own as its billing said when that is
    /// more (jobs from before label rows, ones not told of), and what its jobs now could still use.
    pub(super) async fn vendor_usage(&self, owner: &str, v: &'static Vendor) -> Result<Usage> {
        let now = self.clock.now_ms();
        let month = month_of(now);
        let owner = owner.to_ascii_lowercase();
        let counted: f64 = self.store.list(&format!("{VENDOR_USED}{owner}:{}:{month}:", v.word)).await?.iter().filter_map(|(_, m)| m.parse::<f64>().ok()).sum();
        let billed = if v.word == "github" { get_json::<f64>(self.store, &format!("{VENDOR_BILLED}{owner}:{month}")).await?.unwrap_or(0.0) } else { 0.0 };
        let live: Vec<Live> = self.store.list(&format!("{VENDOR_LIVE}{owner}:{}:", v.word)).await?.iter().filter_map(|(_, l)| serde_json::from_str(l).ok()).collect();
        let usd: f64 = self.store.list(&format!("{VENDOR_USD}{owner}:{}:{month}:", v.word)).await?.iter().filter_map(|(_, u)| u.parse::<f64>().ok()).sum();
        let before = if vendors::given_once(v, now) { self.vendor_before(&owner, v, &month).await? } else { (0.0, 0.0) };
        Ok(Usage {
            before,
            used: before.0 + counted.max(billed),
            running: live.iter().map(|l| l.factor * l.holds(now)).sum(),
            stalled: live.iter().any(|l| l.started_ms.is_none() && now.saturating_sub(l.queued_ms) > STALL_MS),
            usd,
            running_usd: live.iter().map(|l| l.usd_min * l.holds(now)).sum(),
        })
    }

    /// What a vendor's jobs used of its minutes and cost in dollars for an owner in all the months before this one.
    async fn vendor_before(&self, owner: &str, v: &'static Vendor, month: &str) -> Result<(f64, f64)> {
        let kept = format!("{VENDOR_BEFORE}{owner}:{}:{month}", v.word);
        if let Some(before) = get_json(self.store, &kept).await? { return Ok(before) }
        let mut before = (0.0, 0.0);
        for (what, sum) in [(VENDOR_USED, &mut before.0), (VENDOR_USD, &mut before.1)] {
            let all = format!("{what}{owner}:{}:", v.word);
            *sum += self.store.list(&all).await?.iter().filter(|(k, _)| &k[all.len()..] < month).filter_map(|(_, n)| n.parse::<f64>().ok()).sum::<f64>();
        }
        put_json(self.store, &kept, &before).await?;
        Ok(before)
    }

    /// What the CI's jobs on a vendor cost past its free amount this month, every organization's together.
    pub(super) async fn vendor_past_free(&self, v: &'static Vendor) -> Result<f64> {
        in_turn(self.config.apps().map(|app| async move {
            let owner = app.owner.to_ascii_lowercase();
            let plan = self.store.get(&format!("{VENDOR_PLAN}{owner}")).await?;
            let u = self.vendor_usage(&owner, v).await?;
            Ok(u.past_free_usd(v, plan.as_deref().unwrap_or("free"), self.clock.now_ms()))
        })).await.into_iter().sum()
    }

    /// Why a vendor may be given no job now for an owner (see `vendors::room`), by its row's spend: free only (as a
    /// runner service's is unless set), or up to its monthly budget past the free amount, or no limit. None: it may.
    /// `free`: as if its row were free only (at a limit of the CI's or the queue's). Why, and what lets it have one.
    async fn no_room(&self, owner: &str, plan: &str, v: &'static Vendor, free: bool) -> Result<Option<(String, String)>> {
        let u = self.vendor_usage(owner, v).await?;
        // (Unset: a runner service is free only.)
        let (free_only, budget) = self.config.routing.pool(v.word).filter(|_| !free).map_or((true, None), |p| (p.free_only(), p.monthly_usd));
        // (What the CI spent past the free amount is read only when that is what decides.)
        let spend = way(To::Spend(Of::Runner(v.word), Within::Month));
        let has = |what: &str| (format!("{} has {what}", v.name), format!(", and its row is free only ({spend} lets it spend)"));
        let (room, why) = match vendors::room(v, plan, u.used, u.running, u.stalled, free_only, budget, self.clock.now_ms()) {
            // (Whatever is left there.)
            vendors::Room::Decided(d) if u.stalled => (d, (format!("{} has had a job waiting for over ten minutes", v.name), String::new())),
            vendors::Room::Decided(d) => (d, has("no free minutes left for another job")),
            vendors::Room::Budget(b) => (self.vendor_past_free(v).await? + u.running_usd < b, (format!("{} reached its limit of {} a month", v.name, crate::plane::dollars(b)), format!(" ({spend} raises it)"))),
            // (This owner's own: each organization's account there has its credit.)
            vendors::Room::Credit(c) => (u.before.1 + u.usd + u.running_usd < c, has("no free credit left for another job")),
            vendors::Room::Nothing => (false, has("nothing free")),
        };
        Ok((!room).then_some(why))
    }

    /// How many of a repository's owner's jobs a vendor has queued or running, as GitHub told of them: for its row's
    /// jobs at once when route jobs send it jobs (no job of SuperCI's own is kept for those).
    pub(super) async fn vendor_running(&self, repo: &str, v: &'static Vendor) -> Result<u32> {
        let owner = repo.split('/').next().unwrap_or_default().to_ascii_lowercase();
        Ok(self.store.list(&format!("{VENDOR_LIVE}{owner}:{}:", v.word)).await?.len() as u32)
    }

    /// Why a runner service may be given none of a repository's jobs now (see `no_room`; None: it may), by its owner's
    /// plan as GitHub last said it (none read: Free's). One known not to be on the organization is given none: a job
    /// sent there would wait until somebody cancels it.
    pub(super) async fn vendor_no_room(&self, repo: &str, v: &'static Vendor, free: bool) -> Result<Option<(String, String)>> {
        let named = repo.split('/').next().unwrap_or_default();
        let owner = named.to_ascii_lowercase();
        if self.vendor_missing(&owner, v).await? { return Ok(Some((format!("{} is not installed on {named}", v.name), format!(" ({})", self.vendor_page(&owner, v))))) }
        let plan = self.store.get(&format!("{VENDOR_PLAN}{owner}")).await?.unwrap_or_else(|| "free".into());
        self.no_room(&owner, &plan, v, free).await
    }

    /// What a runner service's price is worth to Auto now, for a repository's owner (see `vendors::paced`), and how many
    /// minutes on a machine of its its free amount still covers (see `vendors::free_minutes`).
    pub(super) async fn vendor_worth(&self, repo: &str, v: &'static Vendor, m: &'static vendors::Machine) -> Result<(f64, f64)> {
        let owner = repo.split('/').next().unwrap_or_default().to_ascii_lowercase();
        let plan = self.store.get(&format!("{VENDOR_PLAN}{owner}")).await?.unwrap_or_else(|| "free".into());
        let (u, now) = (self.vendor_usage(&owner, v).await?, self.clock.now_ms());
        Ok((vendors::paced(v, &plan, u.used, now), vendors::free_minutes(v, m, &plan, u.used, u.before.1 + u.usd, now)))
    }

    /// A job carried to a runner service's machine: its runner's configuration (`jit`, and the check of the job GitHub
    /// gives it, in a queue with rules) kept for the carrier, and the carrier started at GitHub on the service's label
    /// (the repository's `superci.yml`, on its own branch).
    /// The App of a repository's owner, and a token of its installation there.
    pub(super) async fn app_for(&self, repo: &str) -> Result<(&App, String)> {
        let owner = repo.split('/').next().unwrap_or_default().to_string();
        let app = self.config.apps().find(|a| a.owner.eq_ignore_ascii_case(&owner)).ok_or(format!("no GitHub App of {owner}'s here to start its carrier with"))?;
        let installation = github::installations(self.http, app, self.clock.now_ms()).await?.into_iter().find(|i| i.account.eq_ignore_ascii_case(&owner)).ok_or(format!("the App is not installed on {owner}"))?;
        Ok((app, self.installation_token(app, installation.id).await?))
    }

    /// `GET /github/default-branch?repo=OWNER/NAME`: the branch the dashboard's link commits the carrier on (GitHub's
    /// new-file page takes a branch's name, not `HEAD`).
    pub(super) async fn default_branch(&self, url: &url::Url) -> Result<Response> {
        let repo = url.query_pairs().find(|(k, _)| k == "repo").map(|(_, v)| v.into_owned()).unwrap_or_default();
        let (app, gh) = self.app_for(&repo).await?;
        let branch = github::repository(self.http, &app.api(), &gh, &repo).await?["default_branch"].as_str().unwrap_or("main").to_string();
        Ok(Response::json(&serde_json::json!({ "branch": branch })))
    }

    pub(super) async fn carry(&self, plane_url: &str, job: &mut Job, jit: &str, v: &'static Vendor, m: &Machine) -> Result<()> {
        let (app, gh) = self.app_for(&job.repo).await?;
        let now = self.clock.now_ms();
        // (A run from a computer's job alone: a CI job reaches a runner service through a route job.) Its branch, as the
        // run says it, and the parent an unpushed branch may use.
        let run = get_json::<serde_json::Value>(self.store, &format!("run:{}", job.run_id)).await?.unwrap_or_default();
        let mut branch = run["ref"].as_str().and_then(|r| r.strip_prefix("refs/heads/")).filter(|b| !b.is_empty()).map(str::to_owned).ok_or("A carrier needs a branch")?;
        let mut parent = run["carrier_parent"].as_str().map(str::to_owned);
        let name = job.name.clone();
        let repository = github::repository(self.http, &app.api(), &gh, &job.repo).await;
        loop {
            let nonce = crate::crypto::random_token(24);
            let key = format!("{CARRIER}{nonce}");
            let inputs = serde_json::json!({ "runner": m.label, "plane": plane_url, "nonce": nonce, "workflow": format!("SuperCI: {}", job.workflow), "job": name });
            self.store.put_until(&key, serde_json::json!({ "jit": jit, "repo": job.repo, "branch": branch, "job": job.job_id, "os": m.os }).to_string(), now + CARRIER_KEPT_MS).await?;
            let error = match github::dispatch(self.http, &app.api(), &gh, &job.repo, CARRIER_FILE, &branch, inputs).await {
                Ok(id) => { job.carrier_run_id = id; break }
                Err(error) => error,
            };
            self.store.delete(&key).await?;
            // Only a missing ref permits a local run to use its parent. A missing workflow on an existing branch
            // must pass the job to the next row. Never issue a second dispatch after an uncertain network result.
            if error.contains(": 422 ") && error.contains("No ref found for: ") {
                if let Some(base) = parent.take() { branch = base; continue }
            }
            if error.contains(": 404 ") || error.contains(": 422 ") {
                return Err(format!("{} needs .github/workflows/{CARRIER_FILE} on {branch} and its default branch ({})", job.repo, way(To::Carrier)))
            }
            return Err(error)
        }
        (job.cloud, job.state, job.error, job.launched_ms, job.machine_type) = (v.word.to_string(), "launched".into(), None, Some(now), Some(m.label.to_string()));
        // What it costs: nothing on GitHub's own machines for a public repository (GitHub counts none of its minutes),
        // nor within the vendor's free minutes this month (as used and running now); else the vendor's price.
        let owner = job.repo.split('/').next().unwrap_or_default().to_ascii_lowercase();
        let plan = self.store.get(&format!("{VENDOR_PLAN}{owner}")).await?;
        let u = self.vendor_usage(&owner, v).await?;
        let public = repository.as_ref().is_ok_and(|r| r["private"] == false);
        let free = (v.word == "github" && public) || vendors::minutes_left(v, plan.as_deref().unwrap_or("free"), u.used + u.running, self.clock.now_ms()).is_some_and(|left| left > 0.0);
        job.usd_per_hour = Some(if free { 0.0 } else { v.usd_min(m, self.clock.now_ms()) * 60.0 });
        Ok(())
    }

    /// `POST /carrier`: a carrier's job asks for the runner configuration kept for it, with GitHub's token for itself.
    /// Given once, to a token GitHub signed for the same repository's `superci.yml` on the dispatched branch: as the
    /// script that runs it there (`CARRIER_SH`, `CARRIER_PS1` on Windows) to a carrier that says its version
    /// (`carrier: 2`), else (a `superci.yml` from before 0.23.7, which holds the script itself) as its parts.
    pub(super) async fn carrier_config(&self, req: &Request) -> Result<Response> {
        #[derive(Deserialize)]
        struct Asked { token: String, nonce: String, #[serde(default)] carrier: u32 }
        let Ok(a) = serde_json::from_slice::<Asked>(&req.body) else { return Ok(Response::text(400, "a token and a nonce")) };
        let key = format!("{CARRIER}{}", a.nonce);
        let Some(kept) = get_json::<serde_json::Value>(self.store, &key).await? else { return Ok(nothing_here()) };
        use base64::Engine;
        let kid = a.token.split('.').next().and_then(|h| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(h.trim_end_matches('=')).ok())
            .and_then(|h| serde_json::from_slice::<serde_json::Value>(&h).ok()).and_then(|h| h["kid"].as_str().map(str::to_string));
        let Some(kid) = kid else { return Ok(Response::text(401, "not GitHub's token")) };
        let now = self.clock.now_ms();
        let keys = self.github_keys(&kid, now).await?;
        // Only pre-upgrade, in-flight nonces may lack a branch. No new dispatch uses this default.
        let (repo, branch) = (kept["repo"].as_str().unwrap_or_default(), kept["branch"].as_str().unwrap_or("superci"));
        if !crate::crypto::verify_rs256_jwt(&a.token, &keys, now / 1000).is_ok_and(|c| carrier_claims(&c, repo, branch)) { return Ok(Response::text(401, "not this repository's carrier")) }
        self.store.delete(&key).await?;
        if a.carrier < 2 { return Ok(Response::json(&serde_json::json!({ "jit": kept["jit"], "check": kept["check"] }))) }
        let (jit, check) = (kept["jit"].as_str().unwrap_or_default(), kept["check"].as_str().unwrap_or_default());
        // (Quoted as each shell reads a literal, though both are base64.)
        Ok(Response::text(200, &match kept["os"].as_str() {
            Some("windows") => { let q = |v: &str| format!("'{}'", v.replace('\'', "''")); format!("Remove-Item -Force -LiteralPath $PSCommandPath\n$jit = {}\n$check = {}\n{CARRIER_PS1}", q(jit), q(check)) }
            _ => { let q = |v: &str| format!("'{}'", v.replace('\'', r"'\''")); format!("rm -f \"$0\"\nexport JIT={} CHECK={}\n{CARRIER_SH}", q(jit), q(check)) }
        }))
    }

    /// Whether a queue has a label row (a vendor's word) among its runners: until one has, nothing here runs.
    pub(super) fn label_rows_on(&self) -> bool { self.config.queues().iter().any(|q| q.order.iter().any(|w| vendors::vendor(w).is_some())) }

    /// What label rows read of each organization, at most once an hour while one is in an order (from the sweep): its
    /// plan, GitHub's own minutes used and which runner services' Apps it has. Each needs the App's Organization
    /// administration (read), which is the organization's to give: without it, the plan is taken as Free's.
    /// (And the `SUPERCI` variables 0.22.0 wrote, deleted once.)
    pub(super) async fn refresh_label_rows(&self) -> Result<()> {
        let old = !self.store.list(LABEL_MAP).await?.is_empty();
        if !self.label_rows_on() && !old { return Ok(()) }
        let now = self.clock.now_ms();
        for app in self.config.apps() {
            for i in github::installations(self.http, app, now).await? {
                if old { let _ = self.forget_label_maps(app, i.id).await; }
                if !self.label_rows_on() || !app.owner_is_org { continue }
                let owner = app.owner.to_ascii_lowercase();
                // (Once an hour; every five minutes while GitHub's own minutes are within a fifth of the plan's, so
                // that its billing, hours late at worst, is not what lets them run out; and at once on a new version.)
                let every = if self.github_minutes_near_end(&owner).await { 300_000 } else { 3_600_000 };
                let key = format!("{VENDOR_READ}{owner}");
                let last: Option<(u64, String)> = get_json(self.store, &key).await?;
                if last.is_some_and(|(at, version)| version == crate::plane::VERSION && now.saturating_sub(at) < every) { continue }
                put_json(self.store, &key, &(now, crate::plane::VERSION)).await?;
                put_json(self.store, &format!("{VENDOR_APPS_READ}{owner}"), &now).await?;
                let token = self.installation_token(app, i.id).await?;
                let api = app.api();
                if let Ok(Some(plan)) = github::org_plan(self.http, &api, &token, &app.owner).await { self.store.put(&format!("{VENDOR_PLAN}{owner}"), plan).await? }
                let _ = self.read_github_billing(&api, &token, &app.owner).await;
                let _ = self.read_vendor_apps(&api, &token, &app.owner).await;
            }
        }
        // (When each was read, as 0.23.2 and before kept it: a key an hour.)
        for (k, _) in self.store.list(VENDOR_READ).await? { if k.matches(':').count() > 1 { self.store.delete(&k).await? } }
        // (What 0.22.0 kept: gone, its variables deleted where they could be.)
        for prefix in [LABEL_MAP, LABEL_FULL, LABEL_REPO] { for (k, _) in self.store.list(prefix).await? { self.store.delete(&k).await? } }
        Ok(())
    }

    /// An organization let its App read more of it: what is kept of when it was last read goes, so that it is read next.
    pub(super) async fn read_owner_again(&self, owner: &str) -> Result<()> {
        let owner = owner.to_ascii_lowercase();
        for read in [VENDOR_READ, VENDOR_APPS_READ] { self.store.delete(&format!("{read}{owner}")).await? }
        Ok(())
    }

    /// Whether GitHub's row is in an order and its included minutes for an organization are within a fifth of the end
    /// (as used minutes stand now: counted, or billed).
    async fn github_minutes_near_end(&self, owner: &str) -> bool {
        let v = vendors::vendor("github").expect("GitHub's row is among the runner services");
        if !self.config.queues().iter().any(|q| q.order.iter().any(|w| w == v.word)) { return false }
        let plan = self.store.get(&format!("{VENDOR_PLAN}{owner}")).await.ok().flatten();
        let plan = plan.as_deref().unwrap_or("free");
        let used = self.vendor_usage(owner, v).await.map(|u| u.used).unwrap_or_default();
        let (all, left) = (vendors::minutes_left(v, plan, 0.0, self.clock.now_ms()), vendors::minutes_left(v, plan, used, self.clock.now_ms()));
        all.zip(left).is_some_and(|(all, left)| left < all / 5.0)
    }

    /// Leaving: each repository's variable written by 0.22.0, of those the installation sees, deleted; how many.
    pub(super) async fn forget_label_maps(&self, app: &App, installation_id: u64) -> Result<usize> {
        let kept = self.store.list(LABEL_MAP).await?;
        if kept.is_empty() { return Ok(0) }
        let token = self.installation_token(app, installation_id).await?;
        let api = app.api();
        let seen = github::installation_repos(self.http, &api, &token).await?;
        let mut deleted = 0;
        let reached: Vec<String> = kept.into_iter().map(|(key, _)| key).filter(|key| seen.iter().any(|(name, ..)| name.eq_ignore_ascii_case(&key[LABEL_MAP.len()..]))).collect();
        for key in reached {
            let repo = &key[LABEL_MAP.len()..];
            github::delete_variable(self.http, &api, &token, &format!("repos/{repo}"), VARIABLE).await?;
            self.store.delete(&key).await?;
            deleted += 1;
        }
        Ok(deleted)
    }

    /// GitHub's own Actions minutes this month as its billing has them (Linux one each, Windows two, macOS ten, as its
    /// included minutes count them), kept for `vendor_usage`: only while GitHub's row is in an order.
    async fn read_github_billing(&self, api: &str, token: &str, owner: &str) -> Result<()> {
        if !self.config.queues().iter().any(|q| q.order.iter().any(|w| w == "github")) { return Ok(()) }
        let now = self.clock.now_ms();
        let (y, m, _) = civil((now / 86_400_000) as i64);
        let usage = github::billing_minutes(self.http, api, token, owner, y, m).await;
        put_json(self.store, &format!("{VENDOR_BILLED}{}:{}", owner.to_ascii_lowercase(), month_of(now)), &usage?).await
    }

    /// Which runner services' Apps the organization has installed, kept for the setup check. (Of its other Apps, nothing.)
    async fn read_vendor_apps(&self, api: &str, token: &str, owner: &str) -> Result<()> {
        let owner = owner.to_ascii_lowercase();
        let (kept, chosen) = (format!("{VENDOR_APPS}{owner}"), format!("{VENDOR_CHOSEN}{owner}"));
        let apps = match github::org_apps(self.http, api, token, &owner).await {
            // (The App may no longer read them: what GitHub said before is not known to be so now.)
            Err(e) if e.contains("not accessible by integration") => { self.store.delete(&chosen).await?; return self.store.delete(&kept).await }
            said => said?,
        };
        let of: Vec<_> = apps.into_iter().filter(|(a, _)| vendors::VENDORS.iter().any(|v| v.apps().any(|x| x == a))).collect();
        put_json(self.store, &chosen, &of.iter().filter_map(|(a, at)| Some((a, at.as_ref()?))).collect::<std::collections::BTreeMap<_, _>>()).await?;
        put_json(self.store, &kept, &of.iter().map(|(a, _)| a).collect::<Vec<_>>()).await
    }

    /// Whether an owner has a runner service's App, as far as it is known: as GitHub last said, else by a job it ran
    /// there. None: not known (GitHub tells it only to an App that may read the organization's administration). And,
    /// where it is on chosen repositories only, the page they are chosen on: a job of any other one would wait there.
    async fn vendor_there(&self, owner: &str, v: &'static Vendor, used: f64) -> Result<(Option<bool>, Option<String>)> {
        if v.app.is_none() { return Ok((Some(true), None)) }
        let kept = self.store.get_many(&[format!("{VENDOR_APPS}{owner}"), format!("{VENDOR_CHOSEN}{owner}")]).await?;
        let [apps, chosen] = [0, 1].map(|i| kept.get(i).and_then(|k| k.as_deref()).and_then(|k| serde_json::from_str::<serde_json::Value>(k).ok()));
        if let Some(apps) = apps {
            // (Any of its Apps will do. One on all repositories reaches them all, whatever another was let on.)
            let there: Vec<_> = v.apps().filter(|slug| apps.as_array().is_some_and(|a| a.iter().any(|a| a == slug))).collect();
            let pages: Option<Vec<_>> = there.iter().map(|slug| chosen.as_ref().and_then(|c| c[*slug].as_str().map(str::to_string))).collect();
            return Ok((Some(!there.is_empty()), pages.and_then(|p| p.into_iter().next())))
        }
        Ok(((used > 0.0 || self.store.get(&format!("{VENDOR_RAN}{owner}:{}", v.word)).await?.is_some()).then_some(true), None))
    }

    /// Whether an organization is known not to have a runner service's App, asked of GitHub again first.
    async fn vendor_missing(&self, owner: &str, v: &'static Vendor) -> Result<bool> {
        if self.vendor_there(owner, v, 0.0).await?.0 != Some(false) { return Ok(false) }
        self.read_vendor_apps_again(owner).await?;
        Ok(self.vendor_there(owner, v, 0.0).await?.0 == Some(false))
    }

    /// Which Apps an organization has, asked again at most every twenty seconds: somebody who just installed a runner
    /// service's, or let it on all repositories, need not wait for the hourly look.
    async fn read_vendor_apps_again(&self, owner: &str) -> Result<()> {
        let (now, key) = (self.clock.now_ms(), format!("{VENDOR_APPS_READ}{owner}"));
        if get_json::<u64>(self.store, &key).await?.is_some_and(|at| now.saturating_sub(at) < APPS_AGAIN_MS) { return Ok(()) }
        put_json(self.store, &key, &now).await?;
        // (GitHub not answering: as it last said.)
        let _: Result<()> = async {
            let (app, gh) = self.app_for(owner).await?;
            self.read_vendor_apps(&app.api(), &gh, owner).await
        }.await;
        Ok(())
    }

    /// A runner service's App at the GitHub an owner is of: where it is installed, or its installation looked after.
    fn vendor_page(&self, owner: &str, v: &'static Vendor) -> String {
        let host = self.config.apps().find(|a| a.owner.eq_ignore_ascii_case(owner)).and_then(|a| a.host.as_deref());
        format!("{}/apps/{}", github::web_base(host), v.app.unwrap_or_default())
    }

    /// How label rows stand, for the dashboard and `superci runners list`: per owner, its plan (none: not read, taken
    /// as Free's), and each vendor in an order with its minutes (used, left, running), whether its App is
    /// installed (None: not known, a personal account or no permission, and no job of it seen), where its repositories are
    /// chosen (None: it is on all of them) and whether its jobs stall. None: no label row. (`light`: as GitHub last said,
    /// nothing asked of it.)
    pub(super) async fn label_rows_status(&self, light: bool) -> serde_json::Value {
        if !self.label_rows_on() { return serde_json::Value::Null }
        let mut owners = vec![];
        for app in self.config.apps() {
            let owner = app.owner.to_ascii_lowercase();
            let [mut plan, read] = self.store.get_many(&[VENDOR_PLAN, VENDOR_READ].map(|k| format!("{k}{owner}"))).await.ok().and_then(|k| <[_; 2]>::try_from(k).ok()).unwrap_or_default();
            // (Never read, as when the first runner service was just put in the order: now, not at the next minute's look.)
            if !light && app.owner_is_org && read.is_none() {
                let _ = self.refresh_label_rows().await;
                plan = self.store.get(&format!("{VENDOR_PLAN}{owner}")).await.ok().flatten();
            }
            let rows = vendors::VENDORS.iter().filter(|v| self.config.queues().iter().any(|q| q.order.iter().any(|w| w == v.word)));
            let each = in_turn(rows.map(|v| async {
                let u = self.vendor_usage(&owner, v).await.unwrap_or_default();
                let left = vendors::minutes_left(v, plan.as_deref().unwrap_or("free"), u.used, self.clock.now_ms());
                let mut there = self.vendor_there(&owner, v, u.used).await.unwrap_or_default();
                // (Not there, or on chosen repositories only: that may just have changed.)
                if !light && matches!(there, (Some(false), _) | (_, Some(_))) {
                    let _ = self.read_vendor_apps_again(&owner).await;
                    there = self.vendor_there(&owner, v, u.used).await.unwrap_or_default();
                }
                let (installed, chosen_at) = there;
                serde_json::json!({ "vendor": v.word, "name": v.name, "used": u.used, "left": left, "running": u.running, "stalled": u.stalled, "installed": installed, "chosen_at": chosen_at,
                    "usd": u.usd, "running_usd": u.running_usd, "past_usd": u.past_free_usd(v, plan.as_deref().unwrap_or("free"), self.clock.now_ms()),
                    "credit_left": vendors::counted_credit(v, self.clock.now_ms()).map(|credit| credit - u.before.1 - u.usd),
                    "app": v.app.map(|_| self.vendor_page(&owner, v)), "free": v.free_words(self.clock.now_ms()) })
            })).await;
            owners.push(serde_json::json!({ "owner": app.owner, "plan": plan, "vendors": each, "month": month_of(self.clock.now_ms()) }));
        }
        serde_json::json!({ "owners": owners })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_carriers_token_of_the_same_repository_is_taken() {
        let c = |iss: &str, aud: &str, w: &str| serde_json::json!({ "iss": iss, "aud": aud, "workflow_ref": w });
        let (gh, ours) = ("https://token.actions.githubusercontent.com", "acme/app/.github/workflows/superci.yml@refs/heads/superci");
        assert!(carrier_claims(&c(gh, "superci", ours), "Acme/App", "superci"));
        assert!(!carrier_claims(&c("https://elsewhere", "superci", ours), "acme/app", "superci"));
        assert!(!carrier_claims(&c(gh, "sts.amazonaws.com", ours), "acme/app", "superci"));
        // (Only from the branch it was started on: its default branch's, where it was started there.)
        let main = "acme/app/.github/workflows/superci.yml@refs/heads/main";
        assert!(!carrier_claims(&c(gh, "superci", main), "acme/app", "superci") && carrier_claims(&c(gh, "superci", main), "acme/app", "main"));
        assert!(!carrier_claims(&c(gh, "superci", ours), "acme/app", "SuperCI"));
        assert!(!carrier_claims(&c(gh, "superci", ours), "acme/other", "superci"));
        assert!(!carrier_claims(&serde_json::json!({ "iss": gh, "aud": "superci" }), "acme/app", "superci"));
        assert_eq!(month_of(1_790_000_000_000), "2026-09");
        assert_eq!(futures::executor::block_on(in_turn(Vec::<std::future::Ready<u8>>::new())), Vec::<u8>::new());
        assert_eq!(futures::executor::block_on(in_turn([1, 2].map(std::future::ready))), [1, 2]);
    }

    #[test]
    fn the_carrier_asks_with_its_token_and_drops_it_before_the_job() {
        let ask = CARRIER_YML.find("/carrier").unwrap();
        let drop = CARRIER_YML.find("-u ACTIONS_ID_TOKEN_REQUEST_TOKEN").unwrap();
        assert!(ask < drop && CARRIER_YML.contains("audience=superci") && CARRIER_YML.contains("id-token: write") && CARRIER_YML.contains("runs-on: ${{ inputs.runner }}"));
        assert!(!CARRIER_YML.contains("  push:") && CARRIER_YML.contains("  workflow_dispatch:"));
        // A stub: it says its version and runs what the control plane sends, without its own tokens, on each OS.
        assert!(CARRIER_YML.matches(r#"\"carrier\":2"#).count() == 1 && CARRIER_YML.contains("carrier = 2") && CARRIER_YML.contains(r#"GITHUB_TOKEN bash -e "$script""#) && CARRIER_YML.contains("& $script"));
        assert!(CARRIER_YML.find("'GITHUB_TOKEN') { Remove-Item").unwrap() < CARRIER_YML.find("& $script").unwrap());
        assert!(CARRIER_YML.lines().count() < 60 && !CARRIER_YML.contains("Runner.Listener"));
        assert_eq!(CARRIER_YML.matches("it sent no carrier script").count(), 2, "an older control plane's answer is said, not run");
        for phase in ["Requesting a GitHub identity token", "Requesting a one-job runner"] { assert_eq!(CARRIER_YML.matches(phase).count(), 2) }
        assert_eq!(CARRIER_YML, include_str!("../../../.github/workflows/superci.yml"));
        assert!(crate::workflow::parse(CARRIER_YML).is_ok());
        // What it runs: the whole runner copied (GitHub's own machines keep its parts in versioned folders), its own
        // output read; a carrier whose job went to another runner ends green (its runner, taken back, stops).
        assert!(CARRIER_SH.contains("Still waiting for GitHub") && CARRIER_SH.contains("on the same machine") && CARRIER_PS1.contains("on the same machine"));
        assert!(CARRIER_SH.contains(r#"sed -u 's/^/  /' || true"#) && CARRIER_SH.contains("No job came: GitHub gave it to another runner") && CARRIER_PS1.trim_end().ends_with("exit 0"));
        assert!(CARRIER_SH.contains(r#"[ -e "$root/bin/System.IO.FileSystem.DriveInfo.dll" ]"#) && CARRIER_SH.contains("tar -cf - --exclude=./_work") && CARRIER_SH.contains(r#"grep -qs "Listening for Jobs" "$log""#) && CARRIER_SH.contains(r#"dest="$HOME/.superci-carried/$GITHUB_RUN_ID""#) && !CARRIER_SH.contains("$RUNNER_TEMP/carried") && CARRIER_SH.contains("sudo -n mkdir -p /home/runner/work")
            && CARRIER_SH.contains(r#"tar -xf - $late -C "$dest"; then"#) && CARRIER_SH.contains("echo --delay-directory-restore")
            && CARRIER_SH.contains("--exclude=./.superci-carried --exclude='./.superci-carried.*' ."));
        assert!(CARRIER_SH.contains("Preparing the runner on this machine") && CARRIER_PS1.contains("Preparing the runner on this machine") && CARRIER_PS1.contains("--jitconfig $jit") && CARRIER_PS1.contains("if ($check)"));
    }
}
