#!/usr/bin/env bash
# binfmt-watch.sh: on a Mac's x64 job VM (Rosetta's binfmt entry there), says when that entry changes or goes, with
# what was running then: x64 programs stopped starting ("Exec format error") partway through Coverage's parts there.
# Bash's builtins only, as after that change no x64 program starts. Nothing where there is no such entry.
set -u
d=/proc/sys/fs/binfmt_misc
[ -e "$d/rosetta" ] || exit 0
# (A FIFO held open both ways: reading it waits out its timeout, a sleep with no program.)
f=$(mktemp -u) && mkfifo "$f" && exec 9<>"$f" && rm -f "$f" || exit 0
state() {
  local s="" l
  for f in "$d"/status "$d"/rosetta "$d"/twin; do
    [ -e "$f" ] || { s+="$f: gone; "; continue; }
    while IFS= read -r l; do case $l in enabled|disabled|interpreter*|flags*) s+="${f##*/}: $l; " ;; esac; done < "$f"
  done
  for f in /rosetta/rosetta /run/rosetta/rosetta; do [ -e "$f" ] && s+="$f: here; "; done
  printf '%s' "$s"
}
running() {
  local p a
  for p in /proc/[0-9]*; do
    a=""; while IFS= read -r -d '' x; do a+="$x "; done < "$p/cmdline" 2>/dev/null
    case $a in *--exact*|*docker*|*containerd*|*systemctl*|*modprobe*|*binfmt*|*mount*) echo "  ${p#/proc/}: ${a:0:300}" ;; esac
  done
}
was=$(state)
echo "binfmt: $was"
while read -rt 5 -u 9 || true; do
  now=$(state)
  [ "$now" = "$was" ] && continue
  echo "::warning title=Rosetta binfmt changed::${SECONDS}s into the tests, was: $was now: $now"
  running
  for e in "$d"/*; do echo "  entry: ${e##*/}"; done
  was=$now
done
