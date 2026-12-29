# SuperCI plugin

Your coding agent moves a repository's CI jobs to [SuperCI](https://superci.dev), the open-source CI router. Each job then runs on your own Mac, Linux or Windows computers, in your AWS, Cloudflare or Modal account, or at another provider such as Blacksmith, in the order you set.

The plugin has one skill, `superci`. With it, the agent can:

- **Move the jobs.** It maps every `runs-on` label (GitHub's, Blacksmith's, Depot's, Namespace's and others), replaces vendor actions, leaves the jobs that should stay where they are, and prepares one pull request with a before and after table.
- **Run the workflows before you push.** It runs your working tree on your SuperCI machines and reads which step failed.
- **Find out why a job did not start**, from what SuperCI recorded about it.

## Install

Claude Code:

```text
/plugin marketplace add supercorp-ai/superci
/plugin install superci@superci
```

Codex:

```bash
codex plugin marketplace add supercorp-ai/superci
codex plugin add superci@superci
```

Other agents that read skills: `npx skills add supercorp-ai/superci`.

## What it needs

- Node.js, for `npx @superci/cli`, or the `superci` program ([other ways to install it](https://superci.dev/docs/commands)).
- SuperCI set up once by you: `npx @superci/cli dashboard`. The agent cannot sign in to a cloud or create a GitHub App for you, and tells you when one of those is needed.

## What it does with your data

The plugin itself collects and sends nothing. The `superci` program uses the sign-ins you made in it, kept in `~/.superci`, and talks to your own control plane, in your own cloud account. Running a workflow from your computer sends the files git tracks, and new ones it does not ignore, to that control plane, and to the runner your order picks. Supercorp receives none of it. See the [privacy policy](https://superci.dev/privacy) and [how SuperCI is secured](https://superci.dev/security).

An agent that should only start runs, on a machine without your sign-ins, can use a run key: `superci keys create agent --runs`.
