#!/bin/bash
# Keep the VM's DNS settings where the runner starts Docker without systemd.
# On hosted Ubuntu, give both the runner and Docker public DNS for apt.
set -eo pipefail
[ "$(cat /proc/1/comm)" = systemd ] || exit 0
# (Where systemd-resolved runs: GitHub's arm runners have it masked (at runtime too, which is-enabled says otherwise),
# their resolv.conf their own.)
if [ "$(systemctl show -p LoadState --value systemd-resolved 2>/dev/null)" = loaded ]; then
  sudo mkdir -p /etc/systemd/resolved.conf.d
  printf '[Resolve]\nDNS=1.1.1.1 8.8.8.8\n' | sudo tee /etc/systemd/resolved.conf.d/public.conf >/dev/null
  sudo systemctl restart systemd-resolved
fi
sudo mkdir -p /etc/docker
{ sudo cat /etc/docker/daemon.json 2>/dev/null || echo '{}'; } | jq '. + {"dns": ["1.1.1.1", "8.8.8.8"]}' | sudo tee /etc/docker/daemon.json.new >/dev/null
sudo mv /etc/docker/daemon.json.new /etc/docker/daemon.json
# (Its start limit cleared first: three starts a minute is all systemd allows it, and a job may have restarted it already.)
sudo systemctl reset-failed docker.service docker.socket 2>/dev/null || true
sudo systemctl restart docker
