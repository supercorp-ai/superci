![SuperCI, the open-source CI router, sends 2 of 100 Linux jobs to your Mac, 20 to Cloudflare and 78 to AWS Spot.](https://raw.githubusercontent.com/supercorp-ai/superci/main/superci.jpg)

# SuperCI

Your GitHub Actions and GitLab CI jobs, on fresh machines in your own AWS, Cloudflare or Modal account.

```sh
npx @superci/cli dashboard
```

That opens your dashboard, on your own computer. Sign in with your cloud, put a control plane there with one click, connect a repository, and change one line in a workflow:

```yaml
runs-on: superci
```

- Documentation: https://superci.dev/docs
- Source: https://github.com/supercorp-ai/superci

This package is a small launcher (its command is `superci`). The program itself comes in a package for your system (macOS, Linux or Windows; arm64 or x64), installed with it.

Without Node: `brew install supercorp-ai/tap/superci`, `curl -fsSL https://superci.dev/install.sh | sh`, or `cargo install superci`.

MIT licensed.
