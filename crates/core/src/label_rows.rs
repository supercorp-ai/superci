//! Label rows at the control plane: the `SUPERCI` variable of each repository whose jobs' `runs-on` lines read it,
//! keyed by job (`ci.yml/jobs/test`, as `superci workflows update` told them with their machines), written when what it
//! should say changes. A job with a key there runs on the vendor's machine GitHub gives it; one without keeps its
//! line's fallback (its `superci/…` label) and is SuperCI's.
//! Each vendor's free minutes are counted from GitHub's own job events, per organization (each has its own free
//! amount), and a vendor is given jobs only while what is left covers the jobs it runs now.
//! (A submodule of `plane`: it uses the control plane's own.)

use std::collections::{BTreeMap, HashMap};

use super::*;
use crate::vendors::{self, Machine, Vendor};

/// The map last written to a repository (`label-map:<owner/name>`, lowercase), so it is written only when it changes.
pub(super) const LABEL_MAP: &str = "label-map:";
/// How many of a repository's jobs its variable could not hold (past GitHub's 48 KB): they run on their lines' fallback.
pub(super) const LABEL_FULL: &str = "label-full:";
/// A repository seen running one of SuperCI's labels (`label-repo:<owner>:<owner/name>`, lowercase): it reads `SUPERCI`.
const LABEL_REPO: &str = "label-repo:";
/// The variable's name.
pub const VARIABLE: &str = "SUPERCI";
/// A vendor's job that ended, in the month it ended (`vendor-used:<owner>:<vendor>:<YYYY-MM>:<job id>`): the vendor's
/// free minutes it used, by its rule. One per job, however often GitHub tells of it.
const VENDOR_USED: &str = "vendor-used:";
/// What a vendor's job that ended cost, in dollars (`vendor-usd:<owner>:<vendor>:<YYYY-MM>:<job id>`): its whole
/// minutes times its machine's price, whether or not its free amount covered it.
const VENDOR_USD: &str = "vendor-usd:";
/// A vendor's job queued or running (`vendor-live:<owner>:<vendor>:<job id>`): when queued, when begun, its factor.
const VENDOR_LIVE: &str = "vendor-live:";
/// GitHub's own minutes this month as its billing said (`vendor-billed:<owner>:<YYYY-MM>`), read at most hourly.
const VENDOR_BILLED: &str = "vendor-billed:";
/// What each running job is taken to use still, in its minutes (times its factor): no vendor is given a job while
/// what is left would not cover that for every job it runs.
pub const MARGIN_MIN: f64 = 60.0;
/// A vendor whose job waited this long without beginning is out of room (its trial or credit ended, a waitlist): it
/// is passed over until its jobs begin again.
pub const STALL_MS: u64 = 10 * 60_000;
/// An owner's plan as GitHub last said it (`vendor-plan:<owner>`).
const VENDOR_PLAN: &str = "vendor-plan:";
/// The Apps installed on an organization as GitHub last said (`vendor-apps:<owner>`), read at most hourly.
const VENDOR_APPS: &str = "vendor-apps:";
/// How long a live record is kept without news (a job GitHub never told the end of).
const LIVE_KEPT_MS: u64 = 2 * 86_400_000;

/// The branch the carrier is on, alone (an orphan: nothing of the repository's code), and its file.
pub const CARRIER_BRANCH: &str = "superci";
pub const CARRIER_FILE: &str = "superci.yml";
/// A carrier's runner configuration, kept for it (`carrier:<nonce>`) until it asks with GitHub's token, half an hour.
const CARRIER: &str = "carrier:";
const CARRIER_KEPT_MS: u64 = 30 * 60_000;

/// The carrier: a job of the repository's own on a vendor's label, started by the control plane (`workflow_dispatch`),
/// that runs a run from a computer's job there. It asks the control plane for that job's runner configuration with
/// GitHub's token for itself (bound to this file on this branch), then starts the vendor's own GitHub runner with it,
/// without its own tokens (the carried job cannot reach them), and ends with the job.
pub const CARRIER_YML: &str = r#"# SuperCI's carrier (superci.dev/docs/runs-from-a-computer): runs a job started from a computer on the machine
# a vendor gives this job. Written by `superci repositories update`; this branch holds nothing else.
name: SuperCI
run-name: ${{ inputs.workflow || 'SuperCI carrier' }}
# (Its push runs nothing: GitHub starts a workflow by hand only once it knows it, and it knows one that lives on a
# branch of its own from that branch's first push.)
on:
  push:
    branches: [superci]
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
    if: github.event_name == 'workflow_dispatch'
    name: ${{ inputs.job }}
    runs-on: ${{ inputs.runner }}
    timeout-minutes: 360
    steps:
      - name: Carry the job
        if: runner.os != 'Windows'
        shell: bash
        env:
          PLANE: ${{ inputs.plane }}
          NONCE: ${{ inputs.nonce }}
        run: |
          set -euo pipefail
          if [ -z "${SUPERCI_CLEAN:-}" ]; then
            id=$(curl -fsS -H "Authorization: bearer $ACTIONS_ID_TOKEN_REQUEST_TOKEN" "$ACTIONS_ID_TOKEN_REQUEST_URL&audience=superci" | sed -n 's/.*"value":"\([^"]*\)".*/\1/p')
            jit=$(curl -fsS -X POST -H 'content-type: application/json' "$PLANE/carrier" -d "{\"token\":\"$id\",\"nonce\":\"$NONCE\"}" | sed -n 's/.*"jit":"\([^"]*\)".*/\1/p')
            # (Again without this job's own tokens: no process of the carried job keeps them.)
            exec env -u ACTIONS_ID_TOKEN_REQUEST_TOKEN -u ACTIONS_ID_TOKEN_REQUEST_URL -u ACTIONS_RUNTIME_TOKEN -u GITHUB_TOKEN SUPERCI_CLEAN=1 JIT="$jit" bash -e "$0"
          fi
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
          if [ -n "$root" ] && [ -x "$root/run.sh" ] && [ -e "$root/bin/System.IO.FileSystem.DriveInfo.dll" ]; then
            # The whole runner, as it lies (GitHub's own machines keep its parts in versioned folders beside `bin`;
            # its .env keeps the vendor's hooks and cache), without its registration, logs or work.
            (cd "$root" && tar -cf - --exclude=./_work --exclude=./_diag --exclude=./.runner --exclude='./.credentials*' .) | tar -xf - -C "$dest"
          else
            v=$(curl -fsSI https://github.com/actions/runner/releases/latest | tr -d '\r' | sed -n 's|^[Ll]ocation: .*/tag/v||p')
            os=$([ "$RUNNER_OS" = macOS ] && echo osx || echo linux); arch=$([ "$RUNNER_ARCH" = ARM64 ] && echo arm64 || echo x64)
            curl -fsSL "https://github.com/actions/runner/releases/download/v$v/actions-runner-$os-$arch-$v.tar.gz" | tar -xz -C "$dest"
          fi
          cd "$dest"
          ./run.sh --jitconfig "$JIT" 2>&1 | tee "$log" | sed -u 's/^/  /'
          grep -qs "Listening for Jobs" "$log" || { echo "The carried job's runner never connected to the control plane"; exit 1; }
      - name: Carry the job (Windows)
        if: runner.os == 'Windows'
        shell: pwsh
        env:
          PLANE: ${{ inputs.plane }}
          NONCE: ${{ inputs.nonce }}
        run: |
          $id = (Invoke-RestMethod -Headers @{ Authorization = "bearer $env:ACTIONS_ID_TOKEN_REQUEST_TOKEN" } "$($env:ACTIONS_ID_TOKEN_REQUEST_URL)&audience=superci").value
          $jit = (Invoke-RestMethod -Method Post -ContentType 'application/json' -Body (@{ token = $id; nonce = $env:NONCE } | ConvertTo-Json) "$env:PLANE/carrier").jit
          foreach ($n in 'ACTIONS_ID_TOKEN_REQUEST_TOKEN','ACTIONS_ID_TOKEN_REQUEST_URL','ACTIONS_RUNTIME_TOKEN','GITHUB_TOKEN') { Remove-Item "Env:$n" -ErrorAction SilentlyContinue }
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
          Set-Location $dest; & .\run.cmd --jitconfig $jit
"#;

/// Whether GitHub's token is a carrier's of this repository: for SuperCI, from its `superci.yml` on its own branch.
pub fn carrier_claims(c: &serde_json::Value, repo: &str) -> bool {
    let workflow = format!("{}/.github/workflows/{CARRIER_FILE}@refs/heads/{CARRIER_BRANCH}", repo.to_ascii_lowercase());
    c["iss"] == "https://token.actions.githubusercontent.com" && c["aud"] == AUDIENCE && c["workflow_ref"].as_str().is_some_and(|w| w.to_ascii_lowercase() == workflow)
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
struct Live { queued_ms: u64, #[serde(default)] started_ms: Option<u64>, factor: f64, #[serde(default)] usd_min: f64 }

/// What a vendor has used this month for an owner (its minutes, and what its jobs cost in dollars), and what its
/// running jobs could still use (minutes, dollars).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Usage { pub used: f64, pub running: f64, pub stalled: bool, pub usd: f64, pub running_usd: f64 }

impl<'a> ControlPlane<'a> {
    /// A job of this CI's queued: its repository kept as one that reads `SUPERCI`, and the maps written again when it
    /// is new. Never holds the job up: what fails is noted (a permission refused shows on the dashboard) and tried
    /// again with the next new repository, or the sweep.
    pub(super) async fn notice_label(&self, ev: &github::JobEvent, app: &App) {
        if !self.label_rows_on() { return }
        let now = crate::io::json(&self.clock.now_ms());
        let repo = self.store.put_if_absent(&format!("{LABEL_REPO}{}:{}", app.owner.to_ascii_lowercase(), ev.repo.to_ascii_lowercase()), now).await;
        if !repo.unwrap_or(false) { return }
        let _ = self.write_label_map(app, ev.installation_id).await;
    }

    /// A `workflow_job` event on a vendor's label (one of GitHub's own on a private repository: public ones are free):
    /// counted as the vendor counts it. The month it ended takes its minutes, rounded up per job.
    pub(super) async fn count_vendor_job(&self, payload: &serde_json::Value) {
        if !self.label_rows_live().await { return }
        let job = &payload["workflow_job"];
        let labels: Vec<&str> = job["labels"].as_array().into_iter().flatten().filter_map(|l| l.as_str()).collect();
        let Some((v, m)) = labels.iter().find_map(|l| vendors::of_label(l)) else { return };
        if v.word == "github" && payload["repository"]["private"] != true { return }
        // (GitHub says both of every job.)
        let id = job["id"].as_u64().unwrap_or_default();
        let owner = payload["repository"]["full_name"].as_str().unwrap_or_default().split('/').next().unwrap_or_default().to_ascii_lowercase();
        let now = self.clock.now_ms();
        let live = format!("{VENDOR_LIVE}{owner}:{}:{id}", v.word);
        let at = |k: &str| job[k].as_str().and_then(crate::aws::parse_iso_ms);
        let _ = match payload["action"].as_str().unwrap_or_default() {
            "queued" => self.store.put_until(&live, crate::io::json(&Live { queued_ms: now, started_ms: None, factor: m.factor, usd_min: m.usd_min }), now + LIVE_KEPT_MS).await,
            "in_progress" => self.store.put_until(&live, crate::io::json(&Live { queued_ms: at("created_at").unwrap_or(now), started_ms: Some(at("started_at").unwrap_or(now)), factor: m.factor, usd_min: m.usd_min }), now + LIVE_KEPT_MS).await,
            "completed" => {
                let _ = self.store.delete(&live).await;
                let (start, end) = (at("started_at").unwrap_or(now), at("completed_at").unwrap_or(now));
                let minutes = v.minutes(m, end.saturating_sub(start) / 1000);
                if minutes > 0.0 {
                    let _ = put_json(self.store, &format!("{VENDOR_USED}{owner}:{}:{}:{id}", v.word, month_of(end)), &minutes).await;
                    let _ = put_json(self.store, &format!("{VENDOR_USD}{owner}:{}:{}:{id}", v.word, month_of(end)), &((end.saturating_sub(start) / 1000).div_ceil(60) as f64 * m.usd_min)).await;
                }
                Ok(())
            }
            _ => Ok(()),
        };
    }

    /// A vendor's use this month for an owner: its jobs counted here, GitHub's own as its billing said when that is
    /// more (jobs from before label rows, ones not told of), and what its jobs now could still use.
    pub(super) async fn vendor_usage(&self, owner: &str, v: &Vendor) -> Result<Usage> {
        let now = self.clock.now_ms();
        let month = month_of(now);
        let owner = owner.to_ascii_lowercase();
        let counted: f64 = self.store.list(&format!("{VENDOR_USED}{owner}:{}:{month}:", v.word)).await?.iter().filter_map(|(_, m)| m.parse::<f64>().ok()).sum();
        let billed = if v.word == "github" { get_json::<f64>(self.store, &format!("{VENDOR_BILLED}{owner}:{month}")).await?.unwrap_or(0.0) } else { 0.0 };
        let live: Vec<Live> = self.store.list(&format!("{VENDOR_LIVE}{owner}:{}:", v.word)).await?.iter().filter_map(|(_, l)| serde_json::from_str(l).ok()).collect();
        let usd: f64 = self.store.list(&format!("{VENDOR_USD}{owner}:{}:{month}:", v.word)).await?.iter().filter_map(|(_, u)| u.parse::<f64>().ok()).sum();
        Ok(Usage {
            used: counted.max(billed),
            running: live.iter().map(|l| l.factor * MARGIN_MIN).sum(),
            stalled: live.iter().any(|l| l.started_ms.is_none() && now.saturating_sub(l.queued_ms) > STALL_MS),
            usd,
            running_usd: live.iter().map(|l| l.usd_min * MARGIN_MIN).sum(),
        })
    }

    /// What the CI's jobs on a vendor cost past its free amount this month, every organization's together.
    pub(super) async fn vendor_past_free(&self, v: &Vendor) -> Result<f64> {
        in_turn(self.config.apps().map(|app| async move {
            let owner = app.owner.to_ascii_lowercase();
            let plan = self.store.get(&format!("{VENDOR_PLAN}{owner}")).await?;
            let u = self.vendor_usage(&owner, v).await?;
            Ok(vendors::past_free_usd(v, plan.as_deref().unwrap_or("free"), u.used, u.usd))
        })).await.into_iter().sum()
    }

    /// Whether a vendor may be given jobs now for an owner (see `vendors::room`), by its row's spend: free only (as
    /// a runner service's is unless set), or up to its monthly budget past the free amount, or no limit.
    pub(super) async fn has_room(&self, owner: &str, plan: &str, v: &Vendor) -> Result<bool> {
        let u = self.vendor_usage(owner, v).await?;
        // (Unset: a runner service is free only.)
        let (free_only, budget) = self.config.routing.pool(v.word).map_or((true, None), |p| (p.free_only(), p.monthly_usd));
        // (What the CI spent past the free amount is read only when that is what decides.)
        let free = vendors::minutes_left(v, plan, u.used).is_some_and(|left| left - u.running > 0.0);
        let past = if free || free_only || u.stalled || budget.is_none() { 0.0 } else { self.vendor_past_free(v).await? };
        Ok(vendors::room(v, plan, u.used, u.running, u.stalled, free_only, budget, past, u.running_usd))
    }

    /// The vendor's row a run from a computer's job goes to: the first row of its queue, when that is a vendor's with
    /// its machine and room (one that refuses carried jobs passed over). None: SuperCI's own rows take it. Refused,
    /// saying how, when its repository has no carrier.
    pub(super) async fn carrier_row(&self, queue: &Queue, spec: &Spec, repo: &str) -> Result<Option<(&'static Vendor, &'static Machine)>> {
        if !self.label_rows_on() { return Ok(None) }
        let owner = repo.split('/').next().unwrap_or_default().to_ascii_lowercase();
        let plan = self.store.get(&format!("{VENDOR_PLAN}{owner}")).await?.unwrap_or_else(|| "free".into());
        for w in &queue.order {
            let Some(v) = vendors::vendor(w) else { return Ok(None) };
            let Some(m) = v.machine(spec, false).filter(|_| v.carrier) else { continue };
            if !self.has_room(&owner, &plan, v).await? { continue }
            if !self.config.routing.carriers.iter().any(|r| r.eq_ignore_ascii_case(repo)) {
                return Err(format!("{} is first in the order for its machine, and {repo} has no carrier for runs from a computer: `superci repositories update` in its checkout sets it up (once), or `superci runs create --runners=api` runs it on SuperCI's own runners", v.name))
            }
            return Ok(Some((v, m)))
        }
        Ok(None)
    }

    /// A run from a computer's job carried to a vendor's machine: its runner's configuration kept for the carrier, and
    /// the carrier started at GitHub on the vendor's label (the repository's `superci.yml`, on its own branch).
    pub(super) async fn carry(&self, plane_url: &str, job: &mut Job, v: &Vendor, m: &Machine) -> Result<()> {
        let owner = job.repo.split('/').next().unwrap_or_default().to_string();
        let app = self.config.apps().find(|a| a.owner.eq_ignore_ascii_case(&owner)).ok_or(format!("no GitHub App of {owner}'s here to start its carrier with"))?;
        let now = self.clock.now_ms();
        let installation = github::installations(self.http, app, now).await?.into_iter().find(|i| i.account.eq_ignore_ascii_case(&owner)).ok_or(format!("the App is not installed on {owner}"))?;
        let gh = self.installation_token(app, installation.id).await?;
        let name = format!("{}-{}{}", runner_prefix(self.config.name(), &self.config.plane_id), job.job_id, job.runner_suffix);
        let jit = self.hand_local(plane_url, job, &name).await?;
        let nonce = crate::crypto::random_token(24);
        self.store.put_until(&format!("{CARRIER}{nonce}"), serde_json::json!({ "jit": jit, "repo": job.repo, "job": job.job_id }).to_string(), now + CARRIER_KEPT_MS).await?;
        let workflow = get_json::<serde_json::Value>(self.store, &format!("run:{}", job.run_id)).await?.and_then(|r| r["path"].as_str().map(str::to_string)).unwrap_or_default();
        let inputs = serde_json::json!({ "runner": m.label, "plane": plane_url, "nonce": nonce, "workflow": workflow, "job": job.name });
        github::dispatch(self.http, &app.api(), &gh, &job.repo, CARRIER_FILE, CARRIER_BRANCH, inputs).await
            .map_err(|e| if e.contains(": 404 ") { format!("{}'s carrier is not there (its branch {CARRIER_BRANCH}): `superci repositories update` in its checkout puts it back", job.repo) } else { e })?;
        (job.cloud, job.state, job.error, job.launched_ms) = (v.word.to_string(), "launched".into(), None, Some(now));
        self.keep(&job_key(job), &*job).await
    }

    /// `POST /carrier`: a carrier's job asks for the runner configuration kept for it, with GitHub's token for itself.
    /// Given once, to a token GitHub signed for the same repository's `superci.yml` on its branch `superci`.
    pub(super) async fn carrier_config(&self, req: &Request) -> Result<Response> {
        #[derive(Deserialize)]
        struct Asked { token: String, nonce: String }
        let Ok(a) = serde_json::from_slice::<Asked>(&req.body) else { return Ok(Response::text(400, "a token and a nonce")) };
        let key = format!("{CARRIER}{}", a.nonce);
        let Some(kept) = get_json::<serde_json::Value>(self.store, &key).await? else { return Ok(nothing_here()) };
        use base64::Engine;
        let kid = a.token.split('.').next().and_then(|h| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(h.trim_end_matches('=')).ok())
            .and_then(|h| serde_json::from_slice::<serde_json::Value>(&h).ok()).and_then(|h| h["kid"].as_str().map(str::to_string));
        let Some(kid) = kid else { return Ok(Response::text(401, "not GitHub's token")) };
        let now = self.clock.now_ms();
        let keys = self.github_keys(&kid, now).await?;
        let repo = kept["repo"].as_str().unwrap_or_default();
        if !crate::crypto::verify_rs256_jwt(&a.token, &keys, now / 1000).is_ok_and(|c| carrier_claims(&c, repo)) { return Ok(Response::text(401, "not this repository's carrier")) }
        self.store.delete(&key).await?;
        Ok(Response::json(&serde_json::json!({ "jit": kept["jit"] })))
    }

    /// Whether a queue has a label row (a vendor's word) among its runners: until one has, nothing here runs.
    /// Label rows on, or a map written while they were that still sends a label somewhere: a runner service taken out
    /// or removed keeps its jobs counted, and the maps written again (empty), until no map names one.
    pub(super) async fn label_rows_live(&self) -> bool {
        self.label_rows_on() || self.store.list(LABEL_MAP).await.is_ok_and(|maps| maps.iter().any(|(_, m)| m.as_str() != "{}"))
    }

    pub(super) fn label_rows_on(&self) -> bool { self.config.queues().iter().any(|q| q.order.iter().any(|w| vendors::vendor(w).is_some())) }

    /// Every owner's map decided and written again when it changed (from the sweep: a vendor taken out of the order,
    /// moved, out of room, a new month).
    pub(super) async fn refresh_label_maps(&self) -> Result<()> {
        if !self.label_rows_live().await { return Ok(()) }
        for app in self.config.apps() {
            for i in github::installations(self.http, app, self.clock.now_ms()).await? { let _ = self.write_label_map(app, i.id).await; }
        }
        Ok(())
    }

    /// Each repository's map, decided anew, written as its own variable where it changed: the repositories of the
    /// owner that read `SUPERCI` and the installation sees; one that no longer does has its variable deleted.
    pub(super) async fn write_label_map(&self, app: &App, installation_id: u64) -> Result<()> {
        let token = self.installation_token(app, installation_id).await?;
        let api = app.api();
        let plan = if app.owner_is_org {
            let plan = github::org_plan(self.http, &api, &token, &app.owner).await;
            self.note_permission("github", "organization_administration", &plan).await;
            plan.ok().flatten()
        } else { None };
        if app.owner_is_org { let _ = self.read_github_billing(&api, &token, &app.owner).await; let _ = self.read_vendor_apps(&api, &token, &app.owner).await; }
        if let Some(p) = &plan { let _ = self.store.put(&format!("{VENDOR_PLAN}{}", app.owner.to_ascii_lowercase()), p.clone()).await; }
        let room = self.vendor_room(&app.owner, plan.as_deref().unwrap_or("free")).await?;
        let used = self.used_repos(&app.owner).await?;
        let seen = github::installation_repos(self.http, &api, &token).await?;
        let here: Vec<String> = seen.iter().filter(|(name, ..)| used.iter().any(|u| u.eq_ignore_ascii_case(name))).map(|(name, ..)| name.clone()).collect();
        let mut written = Ok(());
        for repo in &here {
            let key = format!("{LABEL_MAP}{}", repo.to_ascii_lowercase());
            let map = self.repo_map(repo, &room);
            let value = vendors::map_value(&map);
            // (Jobs its variable could not hold, counted for its card; none, forgotten.)
            let full = format!("{LABEL_FULL}{}", repo.to_ascii_lowercase());
            let left_out = map.len() - serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&value).map_or(0, |m| m.len());
            if left_out > 0 { self.store.put(&full, left_out.to_string()).await? } else if self.store.get(&full).await?.is_some() { self.store.delete(&full).await? }
            // (Nothing changed, or nothing to say and nothing said before: nothing written.)
            let was = self.store.get(&key).await?;
            if was.as_deref() == Some(value.as_str()) || (was.is_none() && value == "{}") { continue }
            written = github::set_variable(self.http, &api, &token, &format!("repos/{repo}"), VARIABLE, &value).await;
            if written.is_err() { break }
            self.store.put(&key, value).await?;
        }
        // (A repository the installation sees that no longer reads it: its variable deleted. One it no longer sees
        // cannot be reached: left.)
        let prefix = format!("{LABEL_MAP}{}/", app.owner.to_ascii_lowercase());
        for (key, _) in self.store.list(&prefix).await? {
            let repo = &key[LABEL_MAP.len()..];
            if written.is_err() || here.iter().any(|h| h.eq_ignore_ascii_case(repo)) || !seen.iter().any(|(name, ..)| name.eq_ignore_ascii_case(repo)) { continue }
            written = github::delete_variable(self.http, &api, &token, &format!("repos/{repo}"), VARIABLE).await;
            if written.is_ok() { self.store.delete(&key).await? }
        }
        self.note_permission("github", "actions_variables", &written).await;
        written
    }

    /// Leaving: each repository's variable written by this control plane, of those the installation sees, deleted;
    /// how many. (Left, they would send its jobs on to a runner service after the control plane is gone.)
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

    /// The repositories of an owner that read `SUPERCI`: seen running SuperCI's labels, set to (`route_repos`) or with
    /// jobs routed (`route_jobs`), less those taken out (`route_repos_out`); lowercase, sorted.
    pub(super) async fn used_repos(&self, owner: &str) -> Result<Vec<String>> {
        let owner = owner.to_ascii_lowercase();
        let prefix = format!("{LABEL_REPO}{owner}:");
        let routing = &self.config.routing;
        let mut repos: Vec<String> = self.store.list(&prefix).await?.into_iter().map(|(k, _)| k[prefix.len()..].to_string())
            .chain(routing.route_repos.iter().chain(routing.route_jobs.keys()).map(|r| r.to_ascii_lowercase()).filter(|r| r.split('/').next() == Some(owner.as_str())))
            .filter(|r| !routing.route_repos_out.iter().any(|o| o.eq_ignore_ascii_case(r))).collect();
        repos.sort();
        repos.dedup();
        Ok(repos)
    }

    /// GitHub's own Actions minutes this month as its billing has them (Linux one each, Windows two, macOS ten, as its
    /// included minutes count them), kept for `vendor_usage`: read at most once an hour, only while GitHub's row is in
    /// an order.
    async fn read_github_billing(&self, api: &str, token: &str, owner: &str) -> Result<()> {
        if !self.config.queues().iter().any(|q| q.order.iter().any(|w| w == "github")) { return Ok(()) }
        let now = self.clock.now_ms();
        let hour = format!("vendor-billed-read:{}:{}", owner.to_ascii_lowercase(), now / 3_600_000);
        if !self.store.put_if_absent(&hour, now.to_string()).await? { return Ok(()) }
        let (y, m, _) = civil((now / 86_400_000) as i64);
        let usage = github::billing_minutes(self.http, api, token, owner, y, m).await;
        self.note_permission("github", "organization_administration", &usage).await;
        put_json(self.store, &format!("{VENDOR_BILLED}{}:{}", owner.to_ascii_lowercase(), month_of(now)), &usage?).await
    }

    /// Which vendors' Apps the organization has installed, kept for the setup check: read at most once an hour.
    async fn read_vendor_apps(&self, api: &str, token: &str, owner: &str) -> Result<()> {
        let now = self.clock.now_ms();
        let owner = owner.to_ascii_lowercase();
        if !self.store.put_if_absent(&format!("vendor-apps-read:{owner}:{}", now / 3_600_000), now.to_string()).await? { return Ok(()) }
        let apps = github::org_apps(self.http, api, token, &owner).await;
        self.note_permission("github", "organization_administration", &apps).await;
        put_json(self.store, &format!("{VENDOR_APPS}{owner}"), &apps?).await
    }

    /// How label rows stand, for the dashboard and `superci runners list`: per owner, its plan, where the variable is
    /// and what it says, and each vendor in an order with its minutes (used, left, running), whether its App is
    /// installed (None: not known, a personal account or no permission) and whether its jobs stall. None: no label row.
    pub(super) async fn label_rows_status(&self) -> serde_json::Value {
        if !self.label_rows_on() { return serde_json::Value::Null }
        let mut owners = vec![];
        for app in self.config.apps() {
            let owner = app.owner.to_ascii_lowercase();
            let plan = self.store.get(&format!("{VENDOR_PLAN}{owner}")).await.ok().flatten();
            let apps: Option<Vec<String>> = get_json(self.store, &format!("{VENDOR_APPS}{owner}")).await.ok().flatten();
            let rows = vendors::VENDORS.iter().filter(|v| self.config.queues().iter().any(|q| q.order.iter().any(|w| w == v.word)));
            let each = in_turn(rows.map(|v| async {
                let u = self.vendor_usage(&owner, v).await.unwrap_or_default();
                let left = vendors::minutes_left(v, plan.as_deref().unwrap_or("free"), u.used);
                let installed = match v.app { None => Some(true), Some((slug, _)) => apps.as_ref().map(|a| a.iter().any(|s| s == slug)) };
                serde_json::json!({ "vendor": v.word, "name": v.name, "used": u.used, "left": left, "running": u.running, "stalled": u.stalled, "installed": installed,
                    "usd": u.usd, "past_usd": vendors::past_free_usd(v, plan.as_deref().unwrap_or("free"), u.used, u.usd),
                    "app": v.app.map(|(slug, _)| format!("{}/apps/{slug}", github::web_base(app.host.as_deref()))), "free": v.free_words() })
            })).await;
            // (The repositories that read it, each said as seen running SuperCI's labels or added, with its jobs
            // routed and its map as last written.)
            let mut repos = vec![];
            for r in self.used_repos(&app.owner).await.unwrap_or_default() {
                let map = self.store.get(&format!("{LABEL_MAP}{r}")).await.ok().flatten().and_then(|m| serde_json::from_str::<serde_json::Value>(&m).ok());
                repos.push(serde_json::json!({ "repo": r, "added": self.config.routing.route_repos.iter().any(|x| x.eq_ignore_ascii_case(&r)),
                    "jobs": self.config.routing.route_jobs.get(&r).map_or(0, |j| j.len()), "map": map,
                    "left_out": self.store.get(&format!("{LABEL_FULL}{r}")).await.ok().flatten().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0) }));
            }
            owners.push(serde_json::json!({ "owner": app.owner, "plan": plan, "vendors": each, "month": month_of(self.clock.now_ms()), "repos": repos }));
        }
        serde_json::json!({ "owners": owners })
    }

    /// Whether each vendor in an order has room now for an owner. (Blacksmith and GitHub bill past their free amount
    /// and are kept to it by the count; the others stop by themselves, or once their jobs stall.)
    async fn vendor_room(&self, owner: &str, plan: &str) -> Result<HashMap<&'static str, bool>> {
        let rows = vendors::VENDORS.iter().filter(|v| self.config.queues().iter().any(|q| q.order.iter().any(|w| w == v.word)));
        in_turn(rows.map(|v| async move { self.has_room(owner, plan, v).await.map(|r| (v.word, r)) })).await.into_iter().collect()
    }

    /// A repository's jobs routed (`route_jobs`), each to the vendor label its machine stands for now (see
    /// `vendors::decide`): its queue's rows, in order, each vendor while it has room. A queue with rules (who may use
    /// it, pinned repositories) keeps its jobs: a vendor's machine would run any job with the label.
    fn repo_map(&self, repo: &str, room: &HashMap<&'static str, bool>) -> BTreeMap<String, String> {
        let has = |v: &Vendor| room.get(v.word).copied().unwrap_or(false);
        let mut map = BTreeMap::new();
        for (key, label) in self.config.routing.route_jobs.get(&repo.to_ascii_lowercase()).into_iter().flatten() {
            let Some(Ok(spec)) = self.config.parse(label) else { continue };
            let Ok(queue) = self.config.queue_for(spec.queue.as_deref()) else { continue };
            if queue.allow.has_rules() || !queue.pins.is_empty() { continue }
            let order: Vec<&str> = queue.order.iter().map(String::as_str).collect();
            map.extend(vendors::decide(&order, &[(key.clone(), self.config.machine_for(&spec))], false, &has));
        }
        map
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_carriers_token_of_the_same_repository_is_taken() {
        let c = |iss: &str, aud: &str, w: &str| serde_json::json!({ "iss": iss, "aud": aud, "workflow_ref": w });
        let (gh, ours) = ("https://token.actions.githubusercontent.com", "acme/app/.github/workflows/superci.yml@refs/heads/superci");
        assert!(carrier_claims(&c(gh, "superci", ours), "Acme/App"));
        assert!(!carrier_claims(&c("https://elsewhere", "superci", ours), "acme/app"));
        assert!(!carrier_claims(&c(gh, "sts.amazonaws.com", ours), "acme/app"));
        assert!(!carrier_claims(&c(gh, "superci", "acme/app/.github/workflows/superci.yml@refs/heads/main"), "acme/app"));
        assert!(!carrier_claims(&c(gh, "superci", ours), "acme/other"));
        assert!(!carrier_claims(&serde_json::json!({ "iss": gh, "aud": "superci" }), "acme/app"));
        assert_eq!(month_of(1_790_000_000_000), "2026-09");
        assert_eq!(futures::executor::block_on(in_turn(Vec::<std::future::Ready<u8>>::new())), Vec::<u8>::new());
        assert_eq!(futures::executor::block_on(in_turn([1, 2].map(std::future::ready))), [1, 2]);
    }

    #[test]
    fn the_carrier_asks_with_its_token_and_drops_it_before_the_job() {
        let ask = CARRIER_YML.find("/carrier").unwrap();
        let drop = CARRIER_YML.find("-u ACTIONS_ID_TOKEN_REQUEST_TOKEN").unwrap();
        assert!(ask < drop && CARRIER_YML.contains("audience=superci") && CARRIER_YML.contains("id-token: write") && CARRIER_YML.contains("runs-on: ${{ inputs.runner }}"));
        // (Known to GitHub from its branch's first push, which runs nothing: it can be started by hand from then on.)
        assert!(CARRIER_YML.contains("push:\n    branches: [superci]") && CARRIER_YML.contains("if: github.event_name == 'workflow_dispatch'"));
        // The whole runner copied (GitHub's own machines keep its parts in versioned folders), its own output read.
        assert!(CARRIER_YML.contains(r#"[ -e "$root/bin/System.IO.FileSystem.DriveInfo.dll" ]"#) && CARRIER_YML.contains("tar -cf - --exclude=./_work") && CARRIER_YML.contains(r#"grep -qs "Listening for Jobs" "$log""#) && CARRIER_YML.contains(r#"dest="$HOME/.superci-carried/$GITHUB_RUN_ID""#) && !CARRIER_YML.contains("$RUNNER_TEMP/carried") && CARRIER_YML.contains("sudo -n mkdir -p /home/runner/work"));
        assert!(crate::workflow::parse(CARRIER_YML).is_ok());
    }
}
