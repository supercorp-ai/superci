#!/bin/sh
# check-update.sh IMAGE SUPERCI VERSION [docker run arguments]: a container of an older IMAGE, run as the Compose file has
# it, is told by SUPERCI (the CLI of VERSION) to bring itself to VERSION, and does: with all it kept, without Docker being
# asked for anything, and still after the container is stopped and started, and replaced by a new one of the same image.
set -eu
image=$1 cli=$2 version=$3 name=superci-check-update at=http://127.0.0.1:18979
shift 3
SUPERCI_HOME=$(mktemp -d); export SUPERCI_HOME
ends() { docker rm -f "$name" >/dev/null 2>&1 || true; docker volume rm "$name" >/dev/null 2>&1 || true; }
fails() { echo "check-update.sh: $*" >&2; docker logs "$name" 2>&1 | sed 's/--code=.*/--code=…/' >&2 || true; exit 1; }
trap 'ends; rm -r "$SUPERCI_HOME"' EXIT
ends
starts() {
  docker run -d --name "$name" --read-only --tmpfs /tmp --cap-drop ALL --security-opt no-new-privileges -e SUPERCI_ADDRESS=$at -v "$name:/data" -p 127.0.0.1:18979:8978 "$@" "$image" >/dev/null
  works
}
works() { curl -fsS --retry 30 --retry-delay 1 --retry-all-errors "$at/ready" >/dev/null || fails "it does not answer"; }
says() { curl -fsS "$at/health" | sed -n "s/.*\"$1\":\"\([^\"]*\)\".*/\1/p"; }
is_new() {
  [ "$(says version)" = "$version" ] || fails "$1, it is $(says version) and not $version"
  [ "$(says plane)" = "$was" ] || fails "$1, it is another"
  "$cli" secrets list | grep -q NPM_TOKEN || fails "$1, the secret is gone"
}

starts "$@"
was=$(says plane) from=$(says version)
[ "$from" != "$version" ] || fails "it is $version already"
code=$(docker exec "$name" superci-control-plane code | sed -n 's/.*--code=\([A-Za-z0-9_-]*\).*/\1/p')
"$cli" join "$at" "--code=$code" --no-browser
V=kept-well "$cli" secrets create NPM_TOKEN --value-env=V
since=$(docker inspect -f '{{.State.StartedAt}} {{.RestartCount}}' "$name")
"$cli" planes update --confirm || fails "it was not updated"
is_new "updated"
[ "$(docker inspect -f '{{.State.StartedAt}} {{.RestartCount}}' "$name")" = "$since" ] || fails "its container was started again"
docker stop -t 15 "$name" >/dev/null
[ "$(docker inspect -f '{{.State.ExitCode}}' "$name")" = 0 ] || fails "stopped, it did not end well"
docker start "$name" >/dev/null
works
is_new "started again"
docker rm -f "$name" >/dev/null
starts "$@"
is_new "in a new container"
echo "It brings itself from $from to $version: $image"
