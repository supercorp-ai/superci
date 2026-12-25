# A job with an image of its own in a container of Modal's or Cloudflare's: what starts its superci-job, which takes the
# job and has the last word on what the container has (see `snapshots`). A container started from a kept disk runs this
# too, so whatever an earlier one left of it is written again.
r() { if [ "$(id -u)" = 0 ]; then "$@"; else sudo -E "$@"; fi; }
j=/opt/superci/superci-job
r rm -f "$root/.setup_info"
export SUPERCI_ORDER="${SUPERCI_ORDER:-$1}" LANG="${LANG:-C.UTF-8}"
r mkdir -p /opt/superci && r curl -fsSL --retry 3 -m 60 -o $j "$program" && r chmod 755 $j || exit 1
# Where the image is ("": this container's own disk), which build of it, and why it cannot be had, which the job is told.
own_image() {
  export SUPERCI_BUILD="$2" SUPERCI_WHY="$3"
  if [ -n "$1" ]; then
    r mkdir -p "$1/opt/superci" && r cp $j "$1$j"
    exec sudo -E chroot "$1" $j here --container --runner=/opt/actions-runner
  fi
  # (The job is root where nothing may become root, and GitHub's image lets root use no sudo.)
  if [ "$(id -u)" = 0 ]; then
    sudo -n true 2>/dev/null || echo 'root ALL=(ALL:ALL) NOPASSWD:ALL' >> /etc/sudoers
    exec $j here --container
  fi
  exec sudo -E $j here --container
}
