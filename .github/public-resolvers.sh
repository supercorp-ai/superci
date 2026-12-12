#!/bin/bash
# Keep the VM's DNS settings where the runner starts Docker without systemd.
# On hosted Ubuntu, give both the runner and Docker public DNS for apt.
set -eo pipefail
[ "$(cat /proc/1/comm)" = systemd ] || exit 0
sudo mkdir -p /etc/systemd/resolved.conf.d
printf '[Resolve]\nDNS=1.1.1.1 8.8.8.8\n' | sudo tee /etc/systemd/resolved.conf.d/public.conf >/dev/null
sudo systemctl restart systemd-resolved
sudo mkdir -p /etc/docker
{ sudo cat /etc/docker/daemon.json 2>/dev/null || echo '{}'; } | jq '. + {"dns": ["1.1.1.1", "8.8.8.8"]}' | sudo tee /etc/docker/daemon.json.new >/dev/null
sudo mv /etc/docker/daemon.json.new /etc/docker/daemon.json
sudo systemctl restart docker
