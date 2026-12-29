# Contributing

Found something wrong, or missing? [Open an issue](https://github.com/supercorp-ai/superci/issues). For a security problem, see [SECURITY.md](SECURITY.md) first.

## How it is put together

- **The dashboard** (`crates/cli`) runs on your computer. It deploys and updates everything else with SuperCI's own sign-ins to your clouds, kept in `~/.superci` (it reads no other tool's credentials), by workspace when you look after several CIs from one computer; everything it does is also a command on the same sign-ins, for scripts and coding agents (`superci status --json`, `superci planes update`, `superci runners update aws --max-jobs=20`; `superci` alone lists them), and `superci logout` removes them.
- **The control plane** (`crates/core`, with a thin runtime for each place it can live: `crates/plane-cloudflare`, `crates/plane-aws`, `crates/plane-modal`) runs in your cloud account. GitHub and GitLab tell it when a job is waiting, and it starts a machine for it at the first of your providers that can run it.
- **Launchers** (`crates/runners-cloudflare`, and a Modal app in `crates/cli/src/modal_launcher.py`) start containers for a control plane that lives in another cloud.
- **The cache program** (`crates/cache`) runs on each AWS machine and serves GitHub's cache to the job's actions, keeping it in a bucket of the control plane's in your account; it holds no keys.
- **The image reader** (`crates/image-reader`) lets a Cloudflare container run jobs inside GitHub's full runner image without holding it on its disk.

How it is built and where its trust lines are: [SECURITY.md](SECURITY.md).

## Build from source

```sh
./build.sh        # the control planes and agents the program carries inside it, then the program
cargo test --workspace
target/release/superci
```

`build.sh` needs Rust, [worker-build](https://crates.io/crates/worker-build), zig with [cargo-zigbuild](https://crates.io/crates/cargo-zigbuild), and `zip`.

## How a pull request is checked

A pull request is built and checked by `.github/workflows/test.yml` (main requires its build). Once merged, every test is measured on main by `.github/workflows/coverage.yml` (passing at once when that exact code was measured already), and Test runs on main once a week.

## How a release is made

The npm packages are packed with `./scripts/npm-pack.sh` (the program for macOS, Linux and Windows, and a launcher). A release is the workflow **Publish to npm** (`.github/workflows/publish.yml`), run by hand with the version. It builds while Coverage runs every test on that commit, and tries the packages on macOS and Windows. Once every test has passed, it publishes through npm's trusted publishing and tags the release. Then it publishes the crates (`scripts/crates-publish.sh`), writes the Homebrew formula into the tap (`scripts/brew-formula.sh`), and tries `install.sh`, all three from npm's files or the same source.

What changed in each version: [CHANGELOG.md](CHANGELOG.md).
