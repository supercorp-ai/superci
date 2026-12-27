#!/bin/sh
# Makes this commit carry VERSION for a release, and refuses when something a release needs is not there yet:
#   ./scripts/release-prepare.sh 0.20.5
# It sets the workspace's version and the CLI's exact pins of its own crates, dates the changelog's entry for it
# ("## 0.20.5" becomes "## 0.20.5 — 2026-11-28"), updates Cargo.lock, and checks that the image builds pinned passed
# the live image check (scripts/image-check.passed). Nothing is committed or published: the next steps are said.
set -eu
cd "$(dirname "$0")/.."
version=${1:?say the version: ./scripts/release-prepare.sh 0.20.5}
echo "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || { echo "$version is not a version (0.20.5)" >&2; exit 2; }
[ -z "$(git status --porcelain)" ] || { echo "Uncommitted changes here: commit or put them away first." >&2; exit 1; }
was=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[ "$was" != "$version" ] || { echo "This commit carries $version already." >&2; exit 1; }
grep -Eq "^## $version( |\$)" CHANGELOG.md || { echo "CHANGELOG.md has no entry for $version (## $version)." >&2; exit 1; }
python3 scripts/changelog-check.py >&2 || { echo "Make those links first." >&2; exit 1; }
# What existing users have is what this release is compared with: the last release, not one before it.
compared=$(sed -n 's/^released = .*version = "=\([^"]*\)".*/\1/p' crates/compat/Cargo.toml)
[ "$compared" = "$was" ] || { echo "The compatibility suite compares with $compared, and the last release is $was: move it first (see crates/compat/Cargo.toml)." >&2; exit 1; }
pinned=$(sed -n 's/^pub const IMAGE_RELEASE: &str = "\(.*\)";/\1/p' crates/core/src/aws.rs)
grep -qx "$pinned" scripts/image-check.passed 2>/dev/null || { echo "The pinned image builds ($pinned) have not passed scripts/image-check.sh." >&2; exit 1; }
# GitHub's small image, which containers start from: the newest build of it that is published for them (see
# .github/workflows/superci-image.yml; its pieces are made last), and for arm64 computers' jobs (`-arm64`).
token=$(curl -q -fsS -m 20 "https://ghcr.io/token?service=ghcr.io&scope=repository:supercorp-ai/superci-image:pull" | sed 's/.*"token":"\([^"]*\)".*/\1/')
there() { [ "$(curl -q -sS -m 20 -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $token" -H "Accept: application/vnd.oci.image.manifest.v1+json" "https://ghcr.io/v2/supercorp-ai/superci-image/manifests/$1")" = 200 ]; }
published() { there "full-ubuntu-slim-$1" && there "ubuntu-slim-$1-arm64"; }
slim=$(curl -q -fsS -m 20 "https://api.github.com/repos/actions/runner-images/releases?per_page=100" | sed -n 's|.*"tag_name": "ubuntu-slim/\([^"]*\)".*|\1|p' | sort -V | tail -1)
if [ -n "$slim" ] && published "$slim"; then sed -i.bak "s/^pub const SLIM_BUILD: &str = \".*\";/pub const SLIM_BUILD: \&str = \"$slim\";/" crates/core/src/ours.rs && rm -f crates/core/src/ours.rs.bak; fi
slim=$(sed -n 's/^pub const SLIM_BUILD: &str = "\(.*\)";/\1/p' crates/core/src/ours.rs)
published "$slim" || { echo "GitHub's small image is not published at its pinned build ($slim), for containers and for arm64 computers: run the SuperCI image workflow first." >&2; exit 1; }
# The version, and the CLI's pins of its own crates (exact: they are published together).
sed -i.bak "s/^version = \"$was\"/version = \"$version\"/" Cargo.toml
sed -i.bak "s/version = \"=$was\"/version = \"=$version\"/g" crates/cli/Cargo.toml crates/core/Cargo.toml
rm -f Cargo.toml.bak crates/cli/Cargo.toml.bak crates/core/Cargo.toml.bak
# The changelog's entry dated, unless it is.
grep -Eq "^## $version — " CHANGELOG.md || { sed -i.bak "s/^## $version\$/## $version — $(date -u +%Y-%m-%d)/" CHANGELOG.md && rm -f CHANGELOG.md.bak; }
cargo update --workspace --offline >/dev/null 2>&1 || cargo update --workspace >/dev/null
# The apps for Linux and Windows (outside the workspace, each its own lock) carry it too.
for app in apps/linux apps/windows/native; do
  sed -i.bak "s/^version = \"$was\"/version = \"$version\"/" "$app/Cargo.toml"
  rm -f "$app/Cargo.toml.bak"
  (cd "$app" && { cargo update --workspace --offline >/dev/null 2>&1 || cargo update --workspace >/dev/null; })
  grep -q "^version = \"$version\"" "$app/Cargo.toml" || { echo "$app/Cargo.toml was not moved to $version." >&2; exit 1; }
done
sed -i.bak "s|<Version>$was</Version>|<Version>$version</Version>|" apps/windows/SuperCI.csproj && rm -f apps/windows/SuperCI.csproj.bak
grep -q "<Version>$version</Version>" apps/windows/SuperCI.csproj || { echo "apps/windows/SuperCI.csproj was not moved to $version." >&2; exit 1; }
# The plugin for coding agents: Claude Code and Codex offer an update when its version moves.
for manifest in plugins/superci/.claude-plugin/plugin.json plugins/superci/.codex-plugin/plugin.json; do
  sed -i.bak "s/^  \"version\": \".*\"/  \"version\": \"$version\"/" "$manifest" && rm -f "$manifest.bak"
  grep -q "^  \"version\": \"$version\"" "$manifest" || { echo "$manifest was not moved to $version." >&2; exit 1; }
done
[ "$(grep -c "\"=$version\"" crates/cli/Cargo.toml)" = 4 ] || { echo "The CLI's pins were not all moved: see crates/cli/Cargo.toml." >&2; exit 1; }
[ "$(grep -c "\"=$version\"" crates/core/Cargo.toml)" = 2 ] || { echo "Core's pins on superci-providers were not both moved: see crates/core/Cargo.toml." >&2; exit 1; }
echo "This commit now carries $version ($was before). Next: commit, let Test and Coverage pass, merge into main, then run"
echo "  gh workflow run publish.yml --ref main -f version=$version -f dry_run=true"
echo "and, once that passed, the same without dry_run."
