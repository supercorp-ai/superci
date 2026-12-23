# A job with an image of its own in a container of Modal's or Cloudflare's: what starts its superci-job, which takes the
# job and has the last word on what the container has (see `snapshots`). A container started from a kept disk runs this
# too, so whatever an earlier one left of it is written again.
r() { if [ "$(id -u)" = 0 ]; then "$@"; else sudo -E "$@"; fi; }
r rm -f "$root/.setup_info"
export SUPERCI_ORDER="${SUPERCI_ORDER:-$1}" LANG="${LANG:-C.UTF-8}"
j=/opt/superci/superci-job
r mkdir -p /opt/superci && r curl -fsSL --retry 3 -m 60 -o $j "$program" && r chmod 755 $j || exit 1
if [ "$(id -u)" = 0 ]; then exec $j here --container; else exec sudo -E $j here --container; fi
