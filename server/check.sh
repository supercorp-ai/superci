#!/bin/sh
# check.sh IMAGE VERSION: the image as somebody runs it, before it is put anywhere. It is started as the Compose file has it
# (a file system it cannot write to, no rights but the few it needs), a control plane is set up in it, and both are there
# after it is stopped and started, and after another container takes its place on the same volume.
set -eu
image=$1 version=$2 name=superci-check at=http://127.0.0.1:18977
ends() { docker rm -f "$name" >/dev/null 2>&1 || true; docker volume rm "$name" >/dev/null 2>&1 || true; }
fails() { echo "check.sh: $*" >&2; docker logs "$name" 2>&1 | sed 's/k=.*/k=…/' >&2 || true; exit 1; }
trap ends EXIT
ends
starts() {
  docker run -d --name "$name" --read-only --tmpfs /tmp --cap-drop ALL --cap-add CHOWN --cap-add DAC_OVERRIDE --cap-add FOWNER --cap-add SETGID --cap-add SETUID \
    --security-opt no-new-privileges -e SUPERCI_URL=https://ci.acme.dev -v "$name:/data" -p 127.0.0.1:18977:8977 "$image" >/dev/null
}
answers() { curl -fsS --retry 30 --retry-delay 1 --retry-all-errors "$at$1" || fails "$1 does not answer"; }
plane() { answers /control-plane/health | sed -n 's/.*"plane":"\([a-z0-9]*\)".*/\1/p'; }
stops() {
  docker stop -t 15 "$name" >/dev/null
  ended=$(docker inspect -f '{{.State.ExitCode}}' "$name")
  [ "$ended" = 0 ] || fails "stopped, it ended with $ended"
}

starts
answers /health >/dev/null
docker logs "$name" 2>&1 | grep -qF "https://ci.acme.dev/" || fails "it does not say where to set it up"
[ "$(docker exec "$name" superci --version)" = "superci $version" ] || fails "it is not $version"
docker exec "$name" superci planes create server || fails "no control plane was set up"
was=$(plane)
[ -n "$was" ] || fails "no control plane answers"
answers /ready | grep -q '"ok":true' || fails "it is not ready"
# (Whoever it goes on as is no root, and what it keeps is that user's alone.)
[ -z "$(docker exec "$name" find /data -user root)" ] || fails "some of what it keeps is root's"
[ "$(docker exec "$name" stat -c '%a %U' /data/workspaces/default/plane.db)" = "600 nobody" ] || fails "others can read what it keeps"
docker exec "$name" superci planes backup /data/backup.db
i=0
until [ "$(docker inspect -f '{{.State.Health.Status}}' "$name")" = healthy ]; do i=$((i + 1)); [ "$i" -lt 60 ] || fails "Docker does not find it healthy"; sleep 1; done

stops
docker start "$name" >/dev/null
[ "$(plane)" = "$was" ] || fails "started again, it is another"
stops
docker rm "$name" >/dev/null
starts
[ "$(plane)" = "$was" ] || fails "in a new container, it is another"
echo "The image works: $image"
