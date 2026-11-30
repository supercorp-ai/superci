![CI on AWS spot. 8.6x cheaper.](https://raw.githubusercontent.com/supercorp-ai/superci/main/superci.jpg)

# SuperCI

OpenRouter for CI, and the cheapest way to run GitHub Actions: each job goes to the first cloud that can run it (AWS spot, Cloudflare, Modal, AWS on-demand when spot is full), in your own accounts at their prices with nothing added. On AWS spot, a 2 vCPU job costs $0.0008 a minute, against $0.006 on GitHub's runners. One command sets it up; there are no servers or Kubernetes to run. Free and open source (MIT), and an alternative to RunsOn, Blacksmith and Actions Runner Controller.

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

Each job gets a machine of its own, of the size its label asks for (`superci/cpu=16`, `superci/arch=arm64`, `superci/gpu=any`, `superci/os=windows`), and the machine is gone when the job ends. You pay your cloud's prices; there is no service of ours in between.

On Modal, a job can start from an image of your own with its tools in it already: make it `FROM ghcr.io/actions/actions-runner`, name it once (`superci runner_images create rust-ci --reference=ghcr.io/acme/ci:2026-10`), and say `runs-on: superci/image=rust-ci`. Give each build a tag of its own or use its digest: Modal keeps an image by its address. Move the name to a new build in one step with `superci runner_images update rust-ci --reference=ghcr.io/acme/ci:2026-11`. For a private registry, add `--modal-secret=NAME`, a Secret with `REGISTRY_USERNAME` and `REGISTRY_PASSWORD` in each Modal workspace that runs jobs: a further workspace (`modal:WORKSPACE`) reads its own.

Modal Functions are a row of their own in the order, as AWS's spot and on-demand are: preemptible, at a third of a sandbox's price, and taken out until you put them in: `superci runners order modal-functions modal`. Modal may preempt a Function; SuperCI then runs its job again by itself further down the order once its run has finished, and `superci status` counts the preemptions of the month.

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

To let a coding agent move a repository's jobs (from GitHub's runners, Blacksmith, Depot, Namespace, WarpBuild, Ubicloud, BuildJet or RunsOn), add the skill in [`skills/superci`](skills/superci/SKILL.md):

```sh
npx skills add supercorp-ai/superci
```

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

The npm packages are packed with `./scripts/npm-pack.sh` (the program for macOS, Linux and Windows, and a launcher). A release is the workflow **Publish to npm** (`.github/workflows/publish.yml`), run by hand with the version: it builds, tests, tries the packages on macOS and Windows, publishes through npm's trusted publishing, and tags the release; then it publishes the crates (`scripts/crates-publish.sh`), writes the Homebrew formula into the tap (`scripts/brew-formula.sh`), and tries `install.sh`, all three from npm's files or the same source. A pull request is built and tested by `.github/workflows/test.yml` and every test measured by `.github/workflows/coverage.yml`; main takes it through a merge queue, where Coverage measures what main becomes (passing at once when that exact code was measured already), and Test runs on main once a week.

## Contributors

Everyone who opened a pull request or an issue, or said what they found in one:

- [Domas Bitvinskas](https://github.com/Nedomas)
- [Taras Kornichuk](https://github.com/artile): Modal deploys in a new workspace and Modal sign-ins, images of your own and preemptible Functions on Modal, several Modal workspaces, a Modal control plane kept through an idle week, preempted Functions stopped in seconds, and the dashboard on a remote server ([#2](https://github.com/supercorp-ai/superci/pull/2), [#3](https://github.com/supercorp-ai/superci/issues/3), [#4](https://github.com/supercorp-ai/superci/pull/4), [#6](https://github.com/supercorp-ai/superci/pull/6), [#7](https://github.com/supercorp-ai/superci/pull/7), [#8](https://github.com/supercorp-ai/superci/issues/8), [#9](https://github.com/supercorp-ai/superci/pull/9), [#10](https://github.com/supercorp-ai/superci/pull/10), [#11](https://github.com/supercorp-ai/superci/pull/11), [#22](https://github.com/supercorp-ai/superci/pull/22), [#23](https://github.com/supercorp-ai/superci/pull/23), [#26](https://github.com/supercorp-ai/superci/pull/26), [#27](https://github.com/supercorp-ai/superci/pull/27), [#29](https://github.com/supercorp-ai/superci/pull/29))
- [Johannes Nicolai](https://github.com/jonico): the awesome-runners badge ([#15](https://github.com/supercorp-ai/superci/pull/15))
- [Laith Shadeed](https://github.com/l3eo0): tagging AWS resources for cost ownership ([#32](https://github.com/supercorp-ai/superci/pull/32), [#33](https://github.com/supercorp-ai/superci/pull/33), [#34](https://github.com/supercorp-ai/superci/pull/34), [#35](https://github.com/supercorp-ai/superci/pull/35), [#36](https://github.com/supercorp-ai/superci/pull/36))
- [Hogyny](https://github.com/hogyny): holding a job to one AWS region, and a fixed outbound address ([#39](https://github.com/supercorp-ai/superci/issues/39), [#44](https://github.com/supercorp-ai/superci/issues/44))
- [alen-hubora](https://github.com/alen-hubora): jobs at once shown as the control plane counts them, the AWS function's time kept at updates, and jobs run again after a spot reclaim ([#40](https://github.com/supercorp-ai/superci/issues/40), [#41](https://github.com/supercorp-ai/superci/issues/41), [#51](https://github.com/supercorp-ai/superci/issues/51))
- [Nathan Palmer](https://github.com/nathanpalmer): `superci keys create` on Cloudflare control planes ([#42](https://github.com/supercorp-ai/superci/pull/42))
- [Philipp](https://github.com/Tentoxa): every region an AWS account has, secrets decrypted only when one changed, copies of the runner image by kind, and spot reclaims kept to their pool ([#47](https://github.com/supercorp-ai/superci/issues/47), [#48](https://github.com/supercorp-ai/superci/pull/48), [#49](https://github.com/supercorp-ai/superci/pull/49), [#50](https://github.com/supercorp-ai/superci/pull/50), [#52](https://github.com/supercorp-ai/superci/pull/52))

## License

MIT. See [LICENSE](LICENSE).
