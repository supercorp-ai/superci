#!/usr/bin/env bash
# The Coverage run that passed every test, measured, on this very code: `.github/tested.sh TREE` prints its number, or
# nothing. TREE is a commit's git tree, so the workflows are part of it: the same tree is the same tests, run the same
# way. Such a run leaves a mark named after the tree (the last step of Coverage's "100% coverage"). Only this
# repository's own runs count, started by a push or by hand: a fork's pull request can carry workflows of its own.
# (Needs curl and jq alone, as the slim image has them; `-q`: a .curlrc that prints headers would print the token.)
# GH_TOKEN reads the repository's Actions.
set -euo pipefail
tree=$1
api() { curl -q -fsS --retry 2 -H "Authorization: Bearer $GH_TOKEN" "${GITHUB_API_URL:-https://api.github.com}/repos/$GITHUB_REPOSITORY/actions/$1"; }
runs=$(api "artifacts?name=tested-$tree&per_page=20" | jq -r '.artifacts[] | select(.expired | not) | .workflow_run.id')
for run in $runs; do
  if api "runs/$run" | jq -e --arg id "$run" --arg repo "$GITHUB_REPOSITORY" '(.id | tostring) == $id and .conclusion == "success" and .path == ".github/workflows/coverage.yml" and .head_repository.full_name == $repo and (.event == "push" or .event == "workflow_dispatch")' >/dev/null; then
    echo "$run"
    exit 0
  fi
done
