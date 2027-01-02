---
name: superci
description: Moves a repository's GitHub Actions, GitLab CI or Gitea Actions jobs to SuperCI runners (your own Mac, Linux or Windows computers, your AWS, Cloudflare or Modal account, or another provider), from GitHub's hosted or larger runners, Blacksmith, Depot, Namespace, WarpBuild, Ubicloud, BuildJet, RunsOn or actuated. Also runs a repository's workflows from the working tree without pushing. Use when asked to switch CI runners, lower CI costs, run jobs on the user's own machines or cloud, run CI before a push on SuperCI, or find out why a SuperCI job did not start.
license: MIT
---

# SuperCI

SuperCI is an open-source CI router. It sends each job to the first place in the user's order that can run it: their own computers (a fresh VM per job), their AWS, Cloudflare or Modal account (a fresh machine per job), or another provider such as Blacksmith. A job moves by changing its `runs-on` line.

To only run the workflows on the working tree, do step 1, then step 6. For a job that did not start, go to the last section. The CLI is `npx @superci/cli` (or `superci` when installed); every command takes `--json`, never asks a question, and exits 3 with a `needs` field when a person must act first.

## 1. Check SuperCI is set up

```sh
npx @superci/cli status --json        # control plane, runners, connections
npx @superci/cli labels list --json   # the label names workflows may use
npx @superci/cli runners list --json  # where jobs may go, in order
npx @superci/cli hosts list --json    # the user's own computers, if any
```

With several workspaces on the machine, the command says so: ask the user which and add `--workspace=ID`. Use the first label from `labels list` everywhere below (`superci` unless the user made their own). Exit status 3 means a person is needed: tell the user the `needs` command and stop. Only a person can sign in to a cloud, create the GitHub App (`superci connections create github OWNER` opens GitHub's pages), or make a GitLab or Gitea token. With nothing set up, tell them to run `npx @superci/cli dashboard`. Never ask for a cloud key, a token or a password in the conversation.

## 2. Find every runner

Search `.github/workflows/` (and `.gitlab-ci.yml` with its `include:` files, or `.gitea/workflows/`) for `runs-on`, matrix values that feed it, reusable workflows and composite actions. Change matrix values rather than `runs-on: ${{ matrix.os }}`, and a reusable workflow where it is defined. One label per job, not a list.

`npx @superci/cli workflows update --dry-run` says what the CLI itself would change: the `runs-on` line of each plain job, with forks' pull requests kept on GitHub's runners. Use it for those once step 5 agrees with every line it would change, and edit the rest (matrix values, vendor labels) by hand. Leave a workflow that another tool generates (cargo-dist's `release.yml`, for one) as it is, and say so.

## 3. Map each label

Keep the job's size as `key=value` pairs after the label. Memory follows CPUs at 4 GB each; add `ram=` only when the old machine had more.

| Before | After |
|---|---|
| `ubuntu-latest`, `ubuntu-24.04`, `ubuntu-22.04` | `superci` |
| `ubuntu-24.04-arm`, `ubuntu-22.04-arm` | `superci/arch=arm64` |
| GitHub larger runner with N cores (name chosen by its owner, e.g. `ubuntu-24.04-16core`) | `superci/cpu=N` |
| `windows-latest`, `windows-2025` | `superci/os=windows` (AWS) |
| `macos-26` | `superci/image=macos-26`: macOS 26 with the newest Xcode 26 the user's Macs have. Only with one of their Apple silicon Macs connected |
| `xcode-27` | `superci/image=xcode-27`, the same with Xcode 27 |
| `macos-latest`, `macos-15`, with full Xcode or a simulator | `superci/image=macos-26`, or the Xcode the workflow selects: `superci/image=xcode-26.3` |
| `macos-latest`, `macos-15`, without either | `superci/os=macos`: small, with Xcode's Command Line Tools |
| A job that starts VMs (`/dev/kvm`: Android's emulator, Firecracker) | `superci/nested-virt=true`, only with Cloudflare or a computer of the user's that has KVM |
| `blacksmith-Nvcpu-ubuntu-2404`, `buildjet-Nvcpu-ubuntu-2204` (`-arm`) | `superci/cpu=N` (`/arch=arm64`) |
| `depot-ubuntu-24.04` (`-arm`) (`-N`) | `superci/cpu=2`, or `superci/cpu=N` (`/arch=arm64`) |
| `warp-ubuntu-latest-x64-Nx`, `warp-ubuntu-2404-arm64-Nx` | `superci/cpu=N` (`/arch=arm64`) |
| `ubicloud-standard-N` (`-arm`) | `superci/cpu=N` (`/arch=arm64`) |
| `actuated-Ncpu-Mgb`, `actuated-arm64-Ncpu-Mgb` | `superci/cpu=N/ram=M` (`/arch=arm64`) |
| `runs-on=${{ github.run_id }}/cpu=N/...` or `runner=Ncpu-linux-x64` | `superci/cpu=N`; `family=` and `spot=false` carry over as they are |
| `namespace-profile-NAME` | The profile's size, from the user or `nsc`: `16x32` is `superci/cpu=16/ram=32` |
| A GPU job | `superci/gpu=any`, or `gpu=l4` and so on |

https://superci.dev/docs/labels.md lists every key (`disk=`, `image=ubuntu26`, `provider=aws`, ...). A label SuperCI does not understand fails the job at once, saying why.

A job that installs the same tools at each run can start from an image that has them. Move its install steps into `.github/images/NAME/Dockerfile` (GitLab: `.gitlab/images/NAME/`), whose first line is `FROM superci/ubuntu-26.04` (`superci/xcode-26.3`, `superci/windows-2025`), and write `runs-on: superci/image=NAME` (`superci/os=macos/image=NAME`). A pull request that changes the file runs in the changed image. `superci images build NAME` tries it before a push, on a Mac or Linux computer. The file: `FROM`, `RUN`, `COPY`, `ENV`, `WORKDIR`, one stage; no secrets in it. https://superci.dev/docs/images.md has the rest.

`superci xcodes list` says which Xcodes the user's Macs have and which jobs wait for one. A missing one is Apple's to give, to a person who signs in there: give the user the link it prints.

On Modal a job can also start from an image in a registry: one `FROM ghcr.io/actions/actions-runner`, named once with `superci runner_images create NAME --reference=REGISTRY/IMAGE:TAG` (a tag of its own for each build, or a digest), then `runs-on: superci/image=NAME`. A new build: `superci runner_images update NAME --reference=REGISTRY/IMAGE:NEWTAG`, one change, never a delete and a create. Only Modal runs it; on AWS or Cloudflare, keep the install steps.

`provider=modal` (or `aws`, `cloudflare`) means every runner of that provider, in the order's order: a CI may have several accounts of one provider, and a workflow does not name which. Do not add one to a label to pick an account.

On Modal, `modal-functions` is a row of its own, like `aws-on-demand`: preemptible Modal Functions at a third of a sandbox's price, taken out until put in (`superci runners order modal-functions modal`; a further runner's is `WORD-functions`). A preempted job fails on GitHub and is run again by itself further down the order once its run has finished; `superci status` says how many this month.

### Providers with runners of their own

A plain label goes to the user's own computers and clouds. For providers with runners of their own too (GitHub, Blacksmith, Depot and others that `runners list` shows), add a route job that lists each job with its label, and let each job read where it runs:

```yaml
jobs:
  superci:
    uses: supercorp-ai/superci/.github/workflows/route.yml@v0
    with:
      jobs: |
        build: superci
        test: { runs-on: superci/cpu=4, count: 3 }
  build:
    needs: superci
    runs-on: ${{ fromJSON(needs.superci.outputs.runs-on).build }}
  test:
    needs: [superci, build]
    strategy: { matrix: { shard: [1, 2, 3] } }
    runs-on: ${{ fromJSON(needs.superci.outputs.runs-on).test[strategy.job-index] }}
```

Only add it when the user has such a provider in their order. https://superci.dev/docs/free-minutes.md has the details.

## 4. Replace vendor actions

| Before | After |
|---|---|
| `useblacksmith/cache`, `buildjet/cache`, `WarpBuilds/cache`, `ubicloud/cache`, `runs-on/cache` | `actions/cache`, same inputs |
| `useblacksmith/setup-node`, `buildjet/setup-node` | `actions/setup-node`, same inputs |
| `namespacelabs/nscloud-cache-action` | `actions/cache` with the same paths and a `key` |
| `useblacksmith/setup-docker-builder`, `namespacelabs/nscloud-setup-buildx-action` | `docker/setup-buildx-action` |
| `useblacksmith/build-push-action` | `docker/build-push-action` with `cache-from: type=gha` and `cache-to: type=gha,mode=max` |
| `useblacksmith/stickydisk` | No equivalent: `actions/cache` for the same path, and say so in the pull request |
| `depot/build-push-action` | Leave it if the user keeps Depot for Docker builds (it builds on Depot's machines from any runner); otherwise `docker/build-push-action` |

On AWS, `actions/cache` and Docker's `type=gha` reach a cache in the user's own account with no change.

## 5. What stays where it is

Leave these jobs alone, each with a `# stays on GitHub: <why>` (or `# stays on GitLab: <why>`) comment:

- macOS jobs, when no Mac of the user's is connected;
- npm publishing with provenance (it needs a GitHub-hosted runner);
- jobs that need KVM, when nothing in the user's order has it (AWS and Modal never do);
- on a public repository, fork pull requests and `pull_request_target`, which SuperCI refuses: `runs-on: ${{ github.event.pull_request.head.repo.fork && 'ubuntu-latest' || 'superci' }}`. A public repository also has to be allowed first (`superci public_repos create OWNER/REPO`).

For GitLab, tag jobs `superci` (replacing `saas-linux-*`, or once in `default: tags`): `superci/cpu=4` for medium, `superci/cpu=8` for large, `superci/cpu=16` for xlarge, `superci/arch=arm64` for arm64. Keep `image:` and `services:`. Those jobs run in Docker, so not on Modal. A tag that names a system or an image runs the job on that machine itself, without Docker: `superci/os=windows`, `superci/image=xcode-27` in place of `image: macos-27-xcode-27` on `saas-macos-*`.

For Gitea, change the `runs-on` line as for GitHub, to SuperCI's label alone. Only Linux jobs move: they run in Docker, on AWS or the user's own computers. Each repository is turned on once: `npx @superci/cli repositories update OWNER/NAME --enabled=true`.

## 6. Run it before pushing

```sh
npx @superci/cli runs create --workflow=.github/workflows/ci.yml --quiet
```

That runs the working tree as it is on the user's SuperCI machines, with nothing pushed, and prints each step's result and the end of a failed one. Add `--job=NAME` for one job and those it needs. The run uses the user's machines and can cost money, so run it when they asked for it or agreed to it. A workflow that deploys or publishes does so here too: do not run one without a clear yes. It has no `GITHUB_TOKEN`, so a step that needs one fails here and not on GitHub.

When moving jobs, one that fails only on the new runner goes back to its old label, with the reason in the pull request.

To switch back without a commit later, name a variable in the workflow: `runs-on: ${{ vars.CI_RUNS_ON || 'ubuntu-latest' }}`, with `CI_RUNS_ON` set to the SuperCI label.

## 7. Open one pull request

One pull request (one merge request on GitLab) with a before → after table of every job's runner, the jobs that stayed and why, and the vendor actions replaced. After it merges, `npx @superci/cli jobs list --json` shows each job's machine and cost.

## When a job never starts

- `npx @superci/cli status`: the control plane is up and runners are on.
- `npx @superci/cli labels list`: the job's label must be one of these.
- `npx @superci/cli connections list --json`: the GitHub App must be installed on the repository.
- `npx @superci/cli deliveries list`: what GitHub says it sent to the control plane.
- `npx @superci/cli jobs retrieve JOB_ID`: how one job's start went, step by step. `npx @superci/cli jobs list` says why a job failed.

The usual reasons are at https://superci.dev/docs/troubleshooting.md: a repository the App is not installed on, a public repository not allowed yet, no Mac online for `os=macos`, no Mac with the Xcode a job needs (`superci xcodes list`), or a machine nothing in the order can run.

Docs: https://superci.dev/docs (each page also as Markdown, e.g. https://superci.dev/docs/labels.md).
