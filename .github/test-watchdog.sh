#!/usr/bin/env bash
# test-watchdog.sh LIMIT_S [EVERY_S]
#
# Each test supercov runs is a process of its own (`…/deps/<program> --exact <name> …`, or as supercov builds them now,
# `…/target/…/out/<program> --exact <name> …`). One that runs past LIMIT_S
# seconds is named as an error on the run's page and stopped (asked, then made to 5 s later), so that test fails and
# the rest of the part goes on, instead of the whole part ending at the job's limit with nothing said.
# Runs until it is stopped; looks every EVERY_S seconds (30).
set -u
limit=${1:?limit in seconds}
every=${2:-30}
# (Elapsed time as ps says it, [[dd-]hh:]mm:ss, in seconds: Linux's and macOS's ps alike.)
secs() {
  local t=$1 d=0 h=0 m=0 s=0
  [[ $t == *-* ]] && { d=${t%%-*}; t=${t#*-}; }
  IFS=: read -ra p <<< "$t"
  case ${#p[@]} in
    3) h=${p[0]}; m=${p[1]}; s=${p[2]} ;;
    2) m=${p[0]}; s=${p[1]} ;;
    *) s=${p[0]} ;;
  esac
  echo $(( 10#$d * 86400 + 10#$h * 3600 + 10#$m * 60 + 10#$s ))
}
said=" "
if (( limit % 60 == 0 )); then said_limit="$((limit / 60)) minutes"; else said_limit="$limit s"; fi
while sleep "$every"; do
  while read -r pid etime program flag name _; do
    [[ ($program == */deps/* || $program == */target/*) && $flag == --exact && -n ${name:-} ]] || continue
    (( $(secs "$etime") > limit )) || continue
    [[ $said == *" $pid "* ]] && continue
    said="$said$pid "
    echo "::error title=A test ran too long::$name ran past $said_limit: stopped (${program##*/})"
    kill -TERM "$pid" 2>/dev/null
    ( sleep 5; kill -KILL "$pid" 2>/dev/null ) &
  done < <(ps -axo pid=,etime=,args= 2>/dev/null || ps -eo pid=,etime=,args=)
done
