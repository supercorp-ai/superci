![SuperCI, the open-source CI router, sends 2 of 100 Linux jobs to your Mac, 20 to Cloudflare and 78 to AWS Spot.](https://raw.githubusercontent.com/supercorp-ai/superci/main/superci.jpg)

# SuperCI

OpenRouter for CI, and the cheapest way to run GitHub Actions: each job goes to the first cloud that can run it (AWS spot, Cloudflare, Modal, AWS on-demand when spot is full), in your own accounts at their prices with nothing added. On AWS spot, a 2 vCPU job costs $0.0008 a minute, against $0.006 on GitHub's runners. One command sets it up; there are no servers or Kubernetes to run. Free and open source (MIT), and an alternative to RunsOn, Blacksmith and Actions Runner Controller.

Jobs also go to your own computers, GitHub's runners, Avrea, Blacksmith, BuildPulse, Celesto, Checklane, compiler.dev, Coreload, CRACI, Depot, flockvm, GetMac, Groundbox, Homemade, InstaBox, Latchkey, macCI, machine.dev, Monk CI, Namespace, Runloft, runners.io, Sengi, StarSling and Vitko Runners, in the order you choose: [providers](https://superci.dev/docs/providers).

It also runs GitLab CI jobs.

```sh
npx @superci/cli dashboard
```

That opens your dashboard, on your own computer. Sign in with your cloud, put a control plane there with one click, connect a repository, and change one line in a workflow:

```yaml
jobs:
  test:
    runs-on: superci
```

No cloud account yet? Start on Modal, whose Starter plan includes $30 of compute a month (about 3,800 minutes on 2 CPUs): sign in with Modal in the dashboard. Modal runs no Docker and no Arm: GitLab jobs that run in Docker go to AWS or Cloudflare, Arm ones to AWS. A GitHub job that runs Docker itself fails on Modal, so give it `provider=aws` or `provider=cloudflare`.

Each job gets a machine of its own, of the size its label asks for (`superci/cpu=16`, `superci/arch=arm64`, `superci/gpu=any`, `superci/os=windows`), and the machine is gone when the job ends. You pay your cloud's prices; there is no service of ours in between.

A job can start from an image of your own, with its tools in it already: a folder in its repository with a `Dockerfile`, `.github/images/rust/`, that begins `FROM superci/ubuntu-26.04` (or `superci/xcode-27`, `superci/windows-2025`). Say `runs-on: superci/image=rust`. The first job makes it where it runs, the next ones start from what was kept, and each gets the image of its own commit. It is the same on your own Macs and computers, AWS, Cloudflare and Modal, and for GitLab ([Images](https://superci.dev/docs/images)).

On Modal, a job can also start from an image in a registry: make it `FROM ghcr.io/actions/actions-runner`, name it once (`superci runner_images create rust-ci --reference=ghcr.io/acme/ci:2026-10`), and say `runs-on: superci/image=rust-ci`. Give each build a tag of its own or use its digest: Modal keeps an image by its address. Move the name to a new build in one step with `superci runner_images update rust-ci --reference=ghcr.io/acme/ci:2026-11`. For a private registry, add `--modal-secret=NAME`, a Secret with `REGISTRY_USERNAME` and `REGISTRY_PASSWORD` in each Modal workspace that runs jobs: a further workspace (`modal:WORKSPACE`) reads its own.

Modal Functions are a row of their own in the order, as AWS's spot and on-demand are: preemptible, at a third of a sandbox's price, and taken out until you put them in: `superci runners order modal-functions modal`. Modal may preempt a Function; SuperCI then runs its job again by itself further down the order once its run has finished, and `superci status` counts the preemptions of the month.

Daytona, E2B and Freestyle run jobs in sandboxes of theirs, with an API key of yours kept in your control plane (in AWS or Cloudflare): connect one under Providers, or `SUPERCI_FREESTYLE_KEY=… superci runners create freestyle`.

One CI can run jobs in several AWS accounts, Cloudflare accounts or Modal workspaces, each its own runner with its own limits and spend: `superci login modal --add`, then `superci runners create modal --account=WORKSPACE`. Workflows do not change: `provider=modal` means every Modal runner, in the order's order.

Without Node, the same program installs as `superci`:

```sh
brew install supercorp-ai/tap/superci           # Homebrew
curl -fsSL https://superci.dev/install.sh | sh  # macOS and Linux, into ~/.local/bin
cargo install superci                           # built from source by Rust
```

Then `superci dashboard`.

Documentation: [superci.dev/docs](https://superci.dev/docs).

How it compares with [GitHub's own runners](https://superci.dev/compare/github-hosted-runners), [RunsOn](https://superci.dev/compare/runs-on), [Actions Runner Controller](https://superci.dev/compare/actions-runner-controller) and [the hosted services](https://superci.dev/compare/hosted-runner-services): [superci.dev/compare](https://superci.dev/compare), including [Blacksmith alternatives](https://superci.dev/compare/blacksmith-alternatives). What a month of your jobs would cost: [the calculator](https://superci.dev/calculator).

To let a coding agent move a repository's jobs (from GitHub's runners, Blacksmith, Depot, Namespace, WarpBuild, Ubicloud, BuildJet or RunsOn) and run its workflows before a push, add the [plugin](plugins/superci/README.md). In Claude Code:

```text
/plugin marketplace add supercorp-ai/superci
/plugin install superci@superci
```

In Codex:

```sh
codex plugin marketplace add supercorp-ai/superci
codex plugin add superci@superci
```

In other agents, the skill alone: `npx skills add supercorp-ai/superci`.

## Where did a GitHub job run?

Open **Set up job** in the job's log. Its **Machine** group, as GitHub's own runners have, says what took the job (even when the first place in your order had no room) and the CPU the job sees:

- `Cloudflare, 4 CPU, 12 GB` or `Modal, 2 CPU, 8 GB` for a container, `Modal Functions` for a Modal Function
- `AWS c7i.xlarge, us-east-1` for an AWS machine
- `your computer, 4 CPU, 16 GB` for a job on your own computers (never the computer's name: a log may be public)

An image's own setup information is left as it is.

## How it is put together

- **The dashboard** (`crates/cli`) runs on your computer. It deploys and updates everything else with SuperCI's own sign-ins to your clouds, kept in `~/.superci` (it reads no other tool's credentials), by workspace when you look after several CIs from one computer; everything it does is also a command on the same sign-ins, for scripts and coding agents (`superci status --json`, `superci planes update`, `superci runners update aws --max-jobs=20`; `superci` alone lists them), and `superci logout` removes them.
- **The control plane** (`crates/core`, with a thin runtime for each place it can live: `crates/plane-cloudflare`, `crates/plane-aws`, `crates/plane-modal`) runs in your cloud account. GitHub and GitLab tell it when a job is waiting, and it starts a machine for it at the first of your providers that can run it.
- **Launchers** (`crates/runners-cloudflare`, and a Modal app in `crates/cli/src/modal_launcher.py`) start containers for a control plane that lives in another cloud.
- **The cache program** (`crates/cache`) runs on each AWS machine and serves GitHub's cache to the job's actions, keeping it in a bucket of the control plane's in your account; it holds no keys.
- **The image reader** (`crates/image-reader`) lets a Cloudflare container run jobs inside GitHub's full runner image without holding it on its disk.

How it is built and where its trust lines are: [SECURITY.md](SECURITY.md). What changed in each version: [CHANGELOG.md](CHANGELOG.md).

## Build from source

```sh
./build.sh        # the control planes and agents the program carries inside it, then the program
cargo test --workspace
target/release/superci
```

`build.sh` needs Rust, [worker-build](https://crates.io/crates/worker-build), zig with [cargo-zigbuild](https://crates.io/crates/cargo-zigbuild), and `zip`.

The npm packages are packed with `./scripts/npm-pack.sh` (the program for macOS, Linux and Windows, and a launcher). A release is the workflow **Publish to npm** (`.github/workflows/publish.yml`), run by hand with the version: it builds, tests, tries the packages on macOS and Windows, publishes through npm's trusted publishing, and tags the release; then it publishes the crates (`scripts/crates-publish.sh`), writes the Homebrew formula into the tap (`scripts/brew-formula.sh`), and tries `install.sh`, all three from npm's files or the same source. A pull request is built and checked by `.github/workflows/test.yml` (main requires its build); once merged, every test is measured on main by `.github/workflows/coverage.yml` (passing at once when that exact code was measured already), and Test runs on main once a week.

## Contributors

- Domas Bitvinskas ([@Nedomas](https://github.com/Nedomas))
- Taras Kornichuk ([@artile](https://github.com/artile))
- [@hogyny](https://github.com/hogyny)
- [@alen-hubora](https://github.com/alen-hubora)
- Nathan Palmer ([@nathanpalmer](https://github.com/nathanpalmer))
- Philipp ([@Tentoxa](https://github.com/Tentoxa))
- [@jayjain-splink](https://github.com/jayjain-splink)
- Alejandro Garcia ([@ag-andesite](https://github.com/ag-andesite))
- Tom Longhurst ([@thomhurst](https://github.com/thomhurst))
- Douglas Coelho ([@douglaspontua](https://github.com/douglaspontua))

## License

MIT. See [LICENSE](LICENSE).
