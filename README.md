<p>
<a href="https://superci.dev">
<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="https://raw.githubusercontent.com/supercorp-ai/superci/main/.github/readme/router-still.webp">
  <img alt="100 Linux jobs go through SuperCI, the open-source CI router. Your Mac takes 2, Cloudflare takes 20, and the other 78 go to AWS spot." src="https://raw.githubusercontent.com/supercorp-ai/superci/main/.github/readme/router.webp">
</picture>
</a>
</p>

# SuperCI

**OpenRouter for CI.** List the places where your GitHub Actions, GitLab CI and Gitea Actions jobs may run: your own Mac, AWS spot, Cloudflare, Blacksmith, GitHub's runners and 40 more. Each job goes to the first one that has room.

You change one line in a workflow:

```diff
 jobs:
   test:
-    runs-on: ubuntu-latest
+    runs-on: superci
```

To send jobs to GitHub's runners, Blacksmith and others too, add a [route job](#route-jobs).

- **7× cheaper on AWS spot.** 10,000 minutes cost $17 in your own AWS account and $120 on GitHub's runners.
- **$0 on your own Mac.** It runs macOS, iOS and Linux jobs, each in a fresh VM.
- **58,200 free minutes a month**, from sixteen providers. When one runs out, jobs go to the next.
- **CI before you push.** You or your coding agent run a workflow on the files as they are.
- **In your own accounts.** No servers or Kubernetes to look after, no SuperCI account, nothing added to the price.

## Start

```sh
npx @superci/cli dashboard
```

This opens your dashboard, on your own computer. There you:

1. Sign in to AWS, Cloudflare or Modal, and deploy your control plane to it.
2. Connect GitHub, GitLab or Gitea.
3. Add the places your jobs may run, and put them in order.
4. Change `runs-on` in a workflow, or add a [route job](#route-jobs). (In GitLab it's `tags: [superci]`.)

Or give this to your coding agent:

```text
Set up SuperCI in this repo using https://superci.dev/llms.txt
```

No cloud account yet? [Start on Modal](https://superci.dev/docs/getting-started). Its Starter plan includes $30 of compute a month, once a card is on file.

<p>
<a href="https://superci.dev/demo">
<picture>
  <source media="(max-width: 600px)" srcset="https://raw.githubusercontent.com/supercorp-ai/superci/main/.github/readme/dashboard-phone.webp">
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/supercorp-ai/superci/main/.github/readme/dashboard-dark.webp">
  <img alt="The dashboard: a day's runs, how long they took and waited, what they cost, and which provider each one ran on." src="https://raw.githubusercontent.com/supercorp-ai/superci/main/.github/readme/dashboard-light.webp">
</picture>
</a>
</p>

**[Click through this dashboard →](https://superci.dev/demo)**

## What 10,000 minutes a month cost

<p>
<a href="https://superci.dev/calculator">
<picture>
  <source media="(max-width: 600px)" srcset="https://raw.githubusercontent.com/supercorp-ai/superci/main/.github/readme/cost-phone.webp">
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/supercorp-ai/superci/main/.github/readme/cost-dark.webp">
  <img alt="GitHub $120, Depot $120, Blacksmith $80, WarpBuild $80, Ubicloud $25, AWS spot $17, your computer $0." src="https://raw.githubusercontent.com/supercorp-ai/superci/main/.github/readme/cost-light.webp">
</picture>
</a>
</p>

<sub>List prices of December 2026, for Linux on x64 with 4 CPUs. AWS spot is the machine `superci` gets, with 8 GB of memory, at N. Virginia's price of December 28, disk and address included. With 16 GB it's $18. Spot prices move from day to day.</sub>

**[Work out your own month →](https://superci.dev/calculator)**

## CI on your Mac

<p>
<a href="https://superci.dev/mac">
<picture>
  <source media="(max-width: 600px)" srcset="https://raw.githubusercontent.com/supercorp-ai/superci/main/.github/readme/mac-phone.webp">
  <img alt="The SuperCI app on a Mac, with an iOS build and a Linux test job running." src="https://raw.githubusercontent.com/supercorp-ai/superci/main/.github/readme/mac.webp">
</picture>
</a>
</p>

The app takes jobs while your Mac has room for them, and each one gets a fresh VM. GitHub charges $0.062 a minute for its Macs. Windows and Linux computers can take Linux jobs too.

<p>
<a href="https://github.com/supercorp-ai/superci/releases/latest/download/SuperCI-mac.zip"><img alt="Download for Mac" height="40" src="https://raw.githubusercontent.com/supercorp-ai/superci/main/.github/readme/download-mac.webp"></a> <a href="https://github.com/supercorp-ai/superci/releases/latest/download/SuperCI-windows-x64-setup.exe"><img alt="Download for Windows" height="40" src="https://raw.githubusercontent.com/supercorp-ai/superci/main/.github/readme/download-windows.webp"></a> <a href="https://superci.dev/docs/own-computers#add-a-computer"><img alt="Set up on Linux" height="40" src="https://raw.githubusercontent.com/supercorp-ai/superci/main/.github/readme/download-linux.webp"></a>
</p>

## Where jobs can run

<p>
<a href="https://superci.dev/docs/providers">
<picture>
  <source media="(max-width: 600px)" srcset="https://raw.githubusercontent.com/supercorp-ai/superci/main/.github/readme/providers-phone.webp">
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/supercorp-ai/superci/main/.github/readme/providers-dark.webp">
  <img alt="Your computers, Avrea, AWS, bead, BerryBox, Blacksmith, Blaxel, BlinkVM, Boat, BuildPulse, Celesto, Checklane, Cloudflare, compiler.dev, Coreload, CRACI, Daytona, Depot, E2B, FFxF, FlameWill, flockvm, Freestyle, Gaara, GetMac, GitHub, Groundbox, Homemade, InstaBox, Jog, Latchkey, Luxor, macCI, machine.dev, Modal, Monk CI, Namespace, Promigence, Runloft, runners.io, Sengi, StarSling, tempus.build, TestMu, Ubicloud, Vitko Runners, WarpBuild, XenoBox and Zipline." src="https://raw.githubusercontent.com/supercorp-ai/superci/main/.github/readme/providers-light.webp">
</picture>
</a>
</p>

You choose the order, and how many jobs or dollars each one may take.

**[Compare their prices →](https://superci.dev/benchmarks/ci-prices)**

### Route jobs

`runs-on: superci` sends a job to your own computers, AWS, Cloudflare, Modal, Daytona, E2B, Freestyle, Blaxel or Gaara. To send jobs to GitHub's runners, Blacksmith and all the others too, add a route job:

```yaml
jobs:
  superci:
    uses: supercorp-ai/superci/.github/workflows/route.yml@v0
    with:
      jobs: |
        test: superci
  test:
    needs: superci
    runs-on: ${{ fromJSON(needs.superci.outputs.runs-on).test }}
```

It tells each job where to run: the first place in your order that has room. SuperCI answers it without starting a machine, so it uses no minutes.

GitLab CI jobs run on your own computers, AWS and Cloudflare, and need no route job.

**[More on route jobs →](https://superci.dev/docs/route-jobs)**

## Run CI before you push

<p>
<a href="https://superci.dev/agents">
<picture>
  <source media="(max-width: 600px)" srcset="https://raw.githubusercontent.com/supercorp-ai/superci/main/.github/readme/agents-phone.webp">
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/supercorp-ai/superci/main/.github/readme/agents-dark.webp">
  <img alt="A coding agent runs CI with superci runs create. A test fails, the agent edits the file and runs CI again, and it passes. Nothing was pushed." src="https://raw.githubusercontent.com/supercorp-ai/superci/main/.github/readme/agents-light.webp">
</picture>
</a>
</p>

```sh
superci runs create --workflow=.github/workflows/ci.yml
```

This runs the workflow on the files in front of you, with nothing pushed, and shows which step failed.

To let your coding agent do it, add the [SuperCI plugin](plugins/superci/README.md) to Claude Code or Codex. For any other agent, add the skill:

```sh
npx skills add supercorp-ai/superci
```

## For a team

```sh
superci server --url=https://ci.acme.dev
```

This puts the dashboard on a server of yours, for everybody. People sign in with GitHub, GitLab, Gitea or Tailscale. A **Viewer** looks, an **Operator** also starts and cancels runs, and an **Admin** changes everything. Whoever leaves the organization is out within the hour, with their keys.

It is also an image, `ghcr.io/supercorp-ai/superci`, and Render runs it for you:

[![Deploy to Render](https://render.com/images/deploy-to-render-button.svg)](https://render.com/deploy?repo=https://github.com/supercorp-ai/superci)

Each person can work from their own computer too, with no sign-in to a cloud:

```sh
superci join https://ci.acme.dev
```

**[Set one up →](https://superci.dev/docs/team)**

## On your own server

The control plane runs in your AWS, Cloudflare or Modal account, or on a server of yours, with no cloud account at all:

```sh
curl -fO https://raw.githubusercontent.com/supercorp-ai/superci/main/control-plane/compose.yaml
printf 'SUPERCI_ADDRESS=https://ci.acme.dev\nCOMPOSE_PROFILES=caddy\n' > .env
docker compose up -d && docker compose logs control-plane
```

Its log gives the command that connects your computer. Everybody else signs in with GitHub, GitLab or Gitea, and an update is one press in the dashboard. Everything is kept in one file on that server, with a copy made each day.

**[Set one up →](https://superci.dev/docs/your-own-server)**

## Pick a machine

| `runs-on` | The job gets |
|---|---|
| `superci/cpu=16` | 16 CPUs |
| `superci/arch=arm64` | Arm |
| `superci/os=macos` | macOS |
| `superci/os=windows` | Windows |
| `superci/gpu=any` | a GPU |
| `superci/image=rust` | your own image |
| `superci/provider=aws` | AWS and nowhere else |

[Every label](https://superci.dev/docs/labels), and [how to make an image](https://superci.dev/docs/images) from a Dockerfile in your repository.

## How it works

1. GitHub, GitLab or Gitea tells your control plane that a job is waiting.
2. The control plane starts a machine at the first place in your order that has room.
3. The machine joins as a self-hosted runner, runs that one job, and is deleted.

When a [route job](#route-jobs) sends a job to GitHub's runners, Blacksmith or another such provider, that provider starts the machine.

The control plane is one small function in your own AWS, Cloudflare or Modal account, or a container on your server. [SECURITY.md](SECURITY.md) says what each part may do.

## More

- [Documentation](https://superci.dev/docs)
- How it compares with [GitHub's own runners](https://superci.dev/compare/github-hosted-runners), [RunsOn](https://superci.dev/compare/runs-on), [Actions Runner Controller](https://superci.dev/compare/actions-runner-controller) and [other Blacksmith alternatives](https://superci.dev/compare/blacksmith-alternatives)
- [What changed in each version](CHANGELOG.md)
- [How it is put together, and how to build it](CONTRIBUTING.md)

Without Node, install the same program as `superci`:

```sh
brew install supercorp-ai/tap/superci           # Homebrew
curl -fsSL https://superci.dev/install.sh | sh  # macOS and Linux, into ~/.local/bin
cargo install superci                           # built from source by Rust
```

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
- Shmuel Hizmi ([@shmuelhizmi](https://github.com/shmuelhizmi))
- Alex Pan ([@HelloAlexPan](https://github.com/HelloAlexPan))
- [@kyya](https://github.com/kyya)
- Assaf Arkin ([@assaf](https://github.com/assaf))
- Jackson Cantrell ([@CantrellJax](https://github.com/CantrellJax))
- Uğur İlter ([@ilterugur](https://github.com/ilterugur))

## License

MIT. See [LICENSE](LICENSE).
