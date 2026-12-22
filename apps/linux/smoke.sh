#!/usr/bin/env bash
# SuperCI for Linux, run for real on a virtual screen (Xvfb, a D-Bus session for its tray) against a stand-in
# superci-host and a host folder as one serving with jobs writes it: each page opened and pictured (into
# $SNAPS, else ./snaps), the app checked to have started the host's service as its own, and to stay up.
#   bash apps/linux/smoke.sh PATH/TO/superci-app
set -euo pipefail
app=$(realpath "$1")
snaps=$(realpath -m "${SNAPS:-snaps}")
work=$(mktemp -d)
trap 'kill $(jobs -p) 2>/dev/null || true; rm -rf "$work"' EXIT
mkdir -p "$snaps" "$work/home/.superci/host/logs" "$work/bin" "$work/config"
export HOME="$work/home" XDG_CONFIG_HOME="$work/config" SUPERCI_HOME="$work/home/.superci"
host="$SUPERCI_HOME/host"
# (The stand-in: says its version, has no service until one is made, and keeps what it was asked.)
cat > "$work/bin/superci-host" <<'SH'
#!/bin/sh
echo "$*" >> "$SUPERCI_HOME/asked"
case "$*" in
  --version) echo "superci-host 0.26.0" ;;
  "service retrieve") if [ -f "$SUPERCI_HOME/service" ]; then cat "$SUPERCI_HOME/service"; else echo '{"service":false,"by_app":false}'; fi ;;
  "service create"*) case "$*" in *--by-app*) b=true ;; *) b=false ;; esac; echo "{\"service\":true,\"by_app\":$b}" > "$SUPERCI_HOME/service"; echo "Serving." ;;
  "service delete"*) rm -f "$SUPERCI_HOME/service"; echo "Stopped." ;;
  *) echo "ok" ;;
esac
SH
chmod +x "$work/bin/superci-host"
# (Its icons in an icon theme, as the packages put them: GTK gives only those their colours.)
export XDG_DATA_HOME="$work/data"
mkdir -p "$XDG_DATA_HOME/icons/hicolor/symbolic/apps"
cp "$(dirname "$0")"/data/icons/*-symbolic.svg "$XDG_DATA_HOME/icons/hicolor/symbolic/apps/"
export SUPERCI_HOST_PROGRAM="$work/bin/superci-host"
echo '{}' > "$host/host.json"
now=$(($(date +%s) * 1000))
write_status() {
  cat > "$host/status.json" <<JSON
{"version":"0.26.0","state":"on","at_ms":$(($(date +%s) * 1000)),
 "joins":[{"plane":"https://acmeci.example.com","host":"h1","runner":"acmeci","state":"on"}],
 "room":{"jobs":4,"linux_jobs":2,"cpus":12,"memory_mb":32768,"job_cpus":4,"job_memory_mb":16384,"github_sizing":true,"free_disk_gb":180,
   "notes":["No x64 jobs: GitHub's full image needs about 66 GB and a job 20 GB, with 10 GB kept free; 91 GB is free here. Free some room."]},
 "running":[{"name":"j1","runner":"acmeci","os":"linux","cpu":4,"memory_mb":16384,"repo":"acme/tools","title":"test (2)","started_ms":$((now - 95000))}]}
JSON
}
write_status
printf 'SuperCI allocation 2 8192 20\n2026-12-20 10:00:00Z: Running job: build\n2026-12-20 10:03:10Z: Job build completed with result: Succeeded\nSuperCI run acme/tools 42 VGVzdA== true\n' > "$host/logs/a.log"
printf '2026-12-20 11:00:00Z: Running job: lint\n2026-12-20 11:00:40Z: Job lint completed with result: Failed\n' > "$host/logs/b.log"
# (Its failed job's steps, as a real one's host kept them.)
cp -r "$(dirname "$0")/../fixtures/job.steps" "$host/logs/b.steps"
( while sleep 2; do write_status; done ) &
Xvfb :99 -screen 0 1100x760x24 >/dev/null 2>&1 &
export DISPLAY=:99 GDK_BACKEND=x11 GTK_A11Y=none
sleep 1
eval "$(dbus-launch --sh-syntax)"
for page in this recent log resources images workspaces general pair; do
  SUPERCI_APP_OPEN=$page "$app" > "$work/$page.out" 2>&1 &
  pid=$!
  sleep 4
  kill -0 $pid || { echo "SuperCI for Linux ended on $page:"; cat "$work/$page.out"; exit 1; }
  import -window root "$snaps/$page.png"
  kill $pid; wait $pid 2>/dev/null || true
done
# (Opened joined with no service: it started one, its own.)
grep -q "service create .*--by-app" "$SUPERCI_HOME/asked" || { echo "The app did not start the host's service as its own:"; cat "$SUPERCI_HOME/asked"; exit 1; }
grep -q -- "--total-cpus=" "$SUPERCI_HOME/asked" && ! grep -q -- "--macos-jobs" "$SUPERCI_HOME/asked" || { echo "Not serve's flags for Linux:"; cat "$SUPERCI_HOME/asked"; exit 1; }
test -f "$XDG_CONFIG_HOME/superci/app.json"
echo "SuperCI for Linux opened every page; pictures in $snaps."
