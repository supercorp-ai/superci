#!/bin/sh
# check.sh IMAGE SUPERCI VERSION: the image as somebody runs it, before it is put anywhere. It is started as the Compose
# file has it (an ordinary user with no rights, a file system it cannot write to); SUPERCI, this version's CLI, is let in
# with the code it prints and keeps a secret there; and all of it is there after it is stopped and started, after another
# container takes its place on the same volume, and after a copy of it is put back.
set -eu
image=$1 cli=$2 version=$3 name=superci-check at=http://127.0.0.1:18978
SUPERCI_HOME=$(mktemp -d); export SUPERCI_HOME
ends() { docker rm -f "$name" >/dev/null 2>&1 || true; docker volume rm "$name" >/dev/null 2>&1 || true; }
fails() { echo "check.sh: $*" >&2; docker logs "$name" 2>&1 | sed 's/--code=.*/--code=…/' >&2 || true; exit 1; }
trap 'ends; rm -r "$SUPERCI_HOME"' EXIT
ends
# What the container is run with, as in compose.yaml; then what it runs.
run() {
  docker run "$@"
}
has="--read-only --tmpfs /tmp --cap-drop ALL --security-opt no-new-privileges -e SUPERCI_ADDRESS=$at -v $name:/data"
starts() {
  # shellcheck disable=SC2086
  run -d --name "$name" $has -p 127.0.0.1:18978:8978 "$image" >/dev/null
  works
}
works() { curl -fsS --retry 30 --retry-delay 1 --retry-all-errors "$at/ready" >/dev/null || fails "it does not answer"; }
plane() { curl -fsS "$at/health" | sed -n 's/.*"plane":"\([a-z0-9]*\)".*/\1/p'; }
stops() {
  docker stop -t 15 "$name" >/dev/null
  ended=$(docker inspect -f '{{.State.ExitCode}}' "$name")
  [ "$ended" = 0 ] || fails "stopped, it ended with $ended"
}
keeps() {
  [ "$(plane)" = "$was" ] || fails "$1, it is another"
  "$cli" secrets list | grep -q NPM_TOKEN || fails "$1, the secret is gone"
}

starts
[ "$(docker exec "$name" superci-control-plane version)" = "superci-control-plane $version" ] || fails "it is not $version"
was=$(plane)
[ -n "$was" ] || fails "it says no id"
[ "$(docker exec "$name" id -u)" != 0 ] || fails "it is root"
[ -z "$(docker exec "$name" find /data -type f -perm /077)" ] || fails "others can read what it keeps"
i=0
until [ "$(docker inspect -f '{{.State.Health.Status}}' "$name")" = healthy ]; do i=$((i + 1)); [ "$i" -lt 60 ] || fails "Docker does not find it healthy"; sleep 1; done

# The command its log gives, typed on a computer of theirs.
said=$(docker logs "$name" 2>&1 | grep -o "join $at --code=[A-Za-z0-9_-]*" | head -1)
[ -n "$said" ] || fails "its log does not say how to connect to it"
"$cli" join "$at" "--code=${said#*--code=}" --no-browser
V=kept-well "$cli" secrets create NPM_TOKEN --value-env=V
keeps "connected"
code=$(docker exec "$name" superci-control-plane code | sed -n 's/.*--code=\([A-Za-z0-9_-]*\).*/\1/p')
"$cli" join "$at" "--code=$code" --no-browser

stops
docker start "$name" >/dev/null
works
keeps "started again"
docker exec "$name" superci-control-plane copy /data/mine.db
"$cli" secrets delete NPM_TOKEN --confirm
stops
docker rm "$name" >/dev/null
# shellcheck disable=SC2086
run --rm $has "$image" restore /data/mine.db
starts
keeps "in a new container, from the copy"
echo "The image works: $image"
