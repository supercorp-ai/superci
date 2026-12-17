# GitHub's runner shows each .setup_info group just below the machine name.
# Run before run.sh, outside the job hooks. Leave an image's own file alone.
(
  set -C
  [ ! -e "$root/.setup_info" ] || exit 0
  if [ -r /proc/cpuinfo ]; then
    cpu=$(awk -F ': ' '/^(model name|Hardware)[[:space:]]*:/{print $2;exit}' /proc/cpuinfo)
  else
    cpu=$(sysctl -n machdep.cpu.brand_string)
  fi
  # Some guests (including Modal Functions) report the literal model "unknown".
  case "$cpu" in ""|unknown|Unknown) cpu=$(uname -m);; esac
  cpu=$(printf %s "$cpu" | LC_ALL=C tr -cd '[:alnum:] ._()+@/-' | cut -c1-128)
  # What the machine lacks of GitHub's runner, said before a step finds it: no /dev/kvm (nested virtualisation, as
  # GitHub's x64 runner has it), no Docker where the machine says so ($docker).
  more=""
  if [ "$(uname -s)" = Linux ] && [ ! -c /dev/kvm ]; then more="$more\\nNested virtualization: none here (the label nested-virt=true asks for a machine with it)"; fi
  [ -z "${docker:-}" ] || more="$more\\nDocker: $docker"
  printf '[{"group":"Machine","detail":"%s\\nCPU: %s%s"}]\n' "$machine" "${cpu:-unknown}" "$more" > "$root/.setup_info"
) 2>/dev/null || :
