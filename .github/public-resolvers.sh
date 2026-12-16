#!/bin/bash
# On hosted Ubuntu, give both the runner and Docker public DNS for apt. Elsewhere (no systemd, or systemd-resolved not
# there: a SuperCI job VM, whose resolver its computer sets) the machine's DNS is left as it is.
set -eo pipefail
[ "$(cat /proc/1/comm)" = systemd ] || exit 0
[ "$(systemctl show -p LoadState --value systemd-resolved 2>/dev/null)" = loaded ] || exit 0
sudo mkdir -p /etc/systemd/resolved.conf.d
printf '[Resolve]\nDNS=1.1.1.1 8.8.8.8\n' | sudo tee /etc/systemd/resolved.conf.d/public.conf >/dev/null
sudo systemctl restart systemd-resolved
sudo mkdir -p /etc/docker
{ sudo cat /etc/docker/daemon.json 2>/dev/null || echo '{}'; } | jq '. + {"dns": ["1.1.1.1", "8.8.8.8"]}' | sudo tee /etc/docker/daemon.json.new >/dev/null
sudo mv /etc/docker/daemon.json.new /etc/docker/daemon.json
# (Its start limit cleared first: three starts a minute is all systemd allows it, and a job may have restarted it already.
# Not started: what Docker said, to see why.)
sudo systemctl reset-failed docker.service docker.socket 2>/dev/null || true
sudo systemctl restart docker || { sudo journalctl -u docker -n 20 --no-pager; sudo cat /etc/docker/daemon.json; exit 1; }
