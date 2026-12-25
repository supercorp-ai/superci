//! Docker for GitHub's runner in Cloudflare's containers. Cloudflare's machines cannot make Docker's bridge networks
//! (no IP forwarding; a container's interface cannot even be added), but the machine's own network works fully. So the
//! runner's `docker` is this wrapper (installed ahead of /usr/bin/docker): Docker starts the first time a job uses it;
//! a job's network is only a name, and its containers use the machine's network; services' ports are their own (what
//! `docker port` says, for `job.services.<name>.ports`); service names point at 127.0.0.1 in the machine and in the
//! job's container. An image's build has the machine's network as well. Everything else goes to Docker unchanged. Two
//! services on one port would collide.

/// The wrapper, installed at /usr/local/bin/docker in the runner's container.
pub const WRAPPER: &str = r#"#!/bin/bash
real=/usr/bin/docker
state=/tmp/superci-docker
mkdir -p "$state"
# Docker starts on first use (most jobs never need it).
if ! "$real" info >/dev/null 2>&1; then
  (
    flock 9
    if ! "$real" info >/dev/null 2>&1; then
      sudo sh -c 'dockerd --iptables=false --ip6tables=false --ip-forward=false > /tmp/dockerd.log 2>&1 &'
      for i in $(seq 1 150); do "$real" info >/dev/null 2>&1 && break; sleep 0.2; done
    fi
  ) 9>"$state/lock"
fi
# A build's steps get the machine's network too, unless the build says which: on Docker's bridge they reach nothing here.
# Docker's own builder is told so for each build. One made for the job (docker/setup-buildx-action's) is made to give it.
case "$1 $2" in
  "build "*|"buildx build"|"buildx b"|"builder build"|"image build")
    n=2; [ "$1" != build ] || n=1
    said=; which=(); last=
    for a in "${@:n+1}"; do
      case "$a" in --network|--network=*) said=1 ;; --builder=*) which=("$a") ;; esac
      [ "$last" != --builder ] || which=(--builder "$a")
      last="$a"
    done
    if [ -z "$said" ] && "$real" buildx inspect "${which[@]}" 2>/dev/null | grep -q '^Driver: *docker$'; then exec "$real" "${@:1:n}" --network host "${@:n+1}"; fi ;;
  "buildx create")
    ours=1; flags=; last=
    for a in "${@:3}"; do
      case "$last" in
        --driver) [ "$a" = docker-container ] || ours= ;;
        --driver-opt) case "$a" in *network=*) ours= ;; esac ;;
        --buildkitd-flags) flags="$a" ;;
        --name|--node|--platform|--timeout|--config|--buildkitd-config) ;;
        # (A builder of another kind, on another machine, or with a network of its own: as it was asked for.)
        *) case "$a" in
          --driver=docker-container) ;;
          --driver=*|--driver-opt=*network=*|--leave) ours= ;;
          --buildkitd-flags=*) flags="${a#*=}" ;;
          -*) ;;
          *) ours= ;;
        esac ;;
      esac
      last="$a"
    done
    [ -z "$ours" ] || exec "$real" "$@" --driver-opt network=host --buildkitd-flags "${flags:+$flags }--oci-worker-net=host" ;;
esac
# Service names in the job's containers (once all are known, before its first step).
hosts() {
  [ -s "$state/aliases" ] || return 0
  [ "$state/patched" -nt "$state/aliases" ] && return 0
  line="127.0.0.1 $(sort -u "$state/aliases" | tr '\n' ' ')"
  for c in $(cat "$state/jobs" 2>/dev/null); do "$real" exec -u 0 "$c" sh -c "echo '$line' >> /etc/hosts" >/dev/null 2>&1; done
  touch "$state/patched"
}
case "$1" in
  network)
    case "$2" in
      create) name="${@: -1}"; touch "$state/net-$name"; echo "$name"; exit 0 ;;
      rm|remove) for n in "${@:3}"; do rm -f "$state/net-$n"; echo "$n"; done; exit 0 ;;
      prune|connect|disconnect) exit 0 ;;
    esac ;;
  create)
    shift; args=(); ports=(); aliases=(); ours=0
    while [ $# -gt 0 ]; do
      case "$1" in
        --network|--net) if [ -e "$state/net-$2" ]; then args+=(--network host); ours=1; else args+=("$1" "$2"); fi; shift 2 ;;
        --network=*|--net=*) n="${1#*=}"; if [ -e "$state/net-$n" ]; then args+=(--network host); ours=1; else args+=("$1"); fi; shift ;;
        --network-alias|--net-alias) aliases+=("$2"); shift 2 ;;
        --network-alias=*|--net-alias=*) aliases+=("${1#*=}"); shift ;;
        -p|--publish) ports+=("$2"); shift 2 ;;
        --publish=*) ports+=("${1#*=}"); shift ;;
        *) args+=("$1"); shift ;;
      esac
    done
    [ "$ours" = 1 ] || { ports=(); aliases=(); }
    out=$("$real" create "${args[@]}"); status=$?
    echo "$out"
    id=$(echo "$out" | tail -1)
    if [ "$status" = 0 ] && [ "$ours" = 1 ] && [ -n "$id" ]; then
      printf '%s\n' "${ports[@]}" > "$state/ports-$id"
      if [ ${#aliases[@]} -gt 0 ]; then
        printf '%s\n' "${aliases[@]}" >> "$state/aliases"
        sudo sh -c "echo '127.0.0.1 ${aliases[*]}' >> /etc/hosts" 2>/dev/null
      else
        echo "$id" >> "$state/jobs"
      fi
    fi
    exit $status ;;
  run)
    shift; args=()
    while [ $# -gt 0 ]; do
      case "$1" in
        --network|--net) if [ -e "$state/net-$2" ]; then args+=(--network host); else args+=("$1" "$2"); fi; shift 2 ;;
        --network=*|--net=*) n="${1#*=}"; if [ -e "$state/net-$n" ]; then args+=(--network host); else args+=("$1"); fi; shift ;;
        --network-alias|--net-alias) shift 2 ;;
        --network-alias=*|--net-alias=*) shift ;;
        *) args+=("$1"); shift ;;
      esac
    done
    exec "$real" run "${args[@]}" ;;
  port)
    id=$("$real" inspect --format '{{.Id}}' "$2" 2>/dev/null)
    f="$state/ports-$id"; [ -e "$f" ] || f="$state/ports-$2"
    if [ -e "$f" ]; then
      while read -r p; do
        [ -n "$p" ] || continue
        c="${p##*:}"; proto=tcp
        case "$c" in */udp) proto=udp ;; esac
        c="${c%/*}"
        echo "$c/$proto -> 0.0.0.0:$c"
      done < "$f"
      exit 0
    fi ;;
  exec) hosts ;;
esac
exec "$real" "$@"
"#;

/// The runner inside GitHub's full image, which a Cloudflare container's disk cannot hold: the image stays where it
/// is published (`SUPERCI_IMAGE`, a public address; see the `image-reader` crate) and shows up here as one file, mounted
/// read-only with a writable layer on the container's own disk; only what a job reads is fetched. GitHub's runner
/// (this container's own, at /opt/actions-runner inside) then starts in it as `runner`, with the image's environment
/// (/etc/environment, read as names and values, never run), as on GitHub's machines. Docker keeps its data on the
/// container's disk.
///
/// An address that ends in its index's checksum (as `image-reader pack` names what it makes) is checked here: the
/// index against the address, the reader program against the index (and the reader checks every piece). In a container
/// registry (`https://ghcr.io/v2/<repository>/blobs/sha256:<the index's checksum>`) each file is the blob of its own
/// checksum, and a token for what anyone may read is taken where the registry's refusal says. A tag there
/// (`https://ghcr.io/v2/<repository>/manifests/<tag>`, as `full-ubuntu24`, which SuperCI moves to each day's copy of
/// GitHub's image) is read once as the job starts: the index its manifest names (`dev.superci.index`) is the one the
/// job is pinned to, and checked as above.
///
/// If the image cannot be had, the job does not run in the container's small image instead (it would fail there for
/// want of tools, without saying why): what was set up is taken down, and the job fails at once saying so (`SUPERCI_FAIL`,
/// as for a job nothing can run).
const FULL_IMAGE: &str = r#"full_image() {
  local img=/mnt/image root=/mnt/image/merged pin="${SUPERCI_IMAGE##*/}" why="" want dev blobs="" token="" build=""
  case "$pin" in *[!0-9a-f]*) pin="" ;; esac
  [ ${#pin} -ge 16 ] || pin=""
  local at="$SUPERCI_IMAGE"
  case "$at" in */v2/*/blobs/sha256:*) blobs="${at%sha256:*}"; pin="${at##*sha256:}" ;; */v2/*/manifests/*) blobs="${at%manifests/*}blobs/"; pin="" ;; esac
  # (A file at the address; from a registry, with its token once it asks for one. A fourth word: what is accepted.)
  fetch() {
    local code
    if [ -n "$token" ]; then code=$(curl -sSL --retry 2 -m "$3" -o "$2" -D /tmp/image-headers -w '%{http_code}' -H "Accept: ${4:-*/*}" -H "Authorization: Bearer $token" "$1")
    else code=$(curl -sSL --retry 2 -m "$3" -o "$2" -D /tmp/image-headers -w '%{http_code}' -H "Accept: ${4:-*/*}" "$1"); fi
    if [ "$code" = 401 ] && [ -n "$blobs" ] && [ -z "$token" ]; then
      local said realm
      said=$(tr -d '\r' < /tmp/image-headers | sed -n 's/^[Ww][Ww][Ww]-[Aa]uthenticate: Bearer //p' | head -1)
      realm=$(echo "$said" | sed -n 's/.*realm="\([^"]*\)".*/\1/p')
      [ -n "$realm" ] || return 1
      token=$(curl -fsS --retry 2 -m 15 "$realm?service=$(echo "$said" | sed -n 's/.*service="\([^"]*\)".*/\1/p')&scope=$(echo "$said" | sed -n 's/.*scope="\([^"]*\)".*/\1/p')" | tr -d ' \n' | sed -n 's/.*"token":"\([^"]*\)".*/\1/p')
      [ -n "$token" ] || return 1
      fetch "$@"; return
    fi
    [ "$code" = 200 ]
  }
  up() {
    # (A tag: the index it names today, the address from here on.)
    if [ -n "$blobs" ] && [ -z "$pin" ]; then
      fetch "$at" /tmp/image-manifest.json 15 application/vnd.oci.image.manifest.v1+json || { why="its tag could not be read"; return 1; }
      pin=$(tr -d ' \n' < /tmp/image-manifest.json | grep -o '"dev.superci.index":"sha256:[0-9a-f]\{64\}"' | cut -d: -f3 | tr -d '"')
      [ -n "$pin" ] || { why="its tag names no image"; return 1; }
      at="${blobs}sha256:$pin"
      echo "superci: GitHub's full image, $at" >&2
    fi
    fetch "$( [ -n "$blobs" ] && echo "$at" || echo "$at/index.json")" /tmp/image-index.json 15 || { why="its index could not be fetched"; return 1; }
    build=$(sha256sum /tmp/image-index.json | cut -d' ' -f1)
    if [ -n "$pin" ]; then case "$build" in "$pin"*) ;; *) why="its index is not the one the address names"; return 1 ;; esac; fi
    # (A disk kept from an earlier container has what was changed in the build it had, which is worth nothing on another.)
    [ "$(cat $img/build 2>/dev/null)" = "$build" ] || sudo rm -rf $img/up $img/work $img/docker $img/cache $img/build
    sudo mkdir -p $img/file $img/lower $img/cache $img/up $img/work $root $img/docker && echo "$build" | sudo tee $img/build >/dev/null || { why="no room for it on this machine"; return 1; }
    want=$(tr -d ' \n' < /tmp/image-index.json | grep -o '"x86_64":"[0-9a-f]\{64\}"' | cut -d'"' -f4)
    fetch "$( [ -n "$blobs" ] && echo "${blobs}sha256:$want" || echo "$at/reader-x86_64")" /tmp/image-reader 30 && chmod +x /tmp/image-reader || { why="its reader program could not be fetched"; return 1; }
    if [ -n "$pin" ] || [ -n "$want" ]; then [ "$(sha256sum /tmp/image-reader | cut -d' ' -f1)" = "$want" ] || { why="its reader program is not the one its index names"; return 1; }; fi
    sudo sh -c "nohup /tmp/image-reader '$at' $img/file $img/cache > /tmp/image-reader.log 2>&1 & echo \$! > /tmp/image-reader.pid"
    for i in $(seq 1 600); do ls $img/file/* >/dev/null 2>&1 && break; sudo kill -0 "$(cat /tmp/image-reader.pid 2>/dev/null)" 2>/dev/null || break; sleep 0.05; done
    ls $img/file/* >/dev/null 2>&1 || { why="it did not come up ($(tail -1 /tmp/image-reader.log 2>/dev/null | tr -d '\r\n%' | cut -c1-160))"; return 1; }
    sudo mount -t squashfs -o loop,ro $img/file/* $img/lower || { why="it could not be mounted"; return 1; }
    dev=$(findmnt -n -o SOURCE $img/lower 2>/dev/null); [ -n "$dev" ] && echo 4096 | sudo tee /sys/block/${dev##*/}/queue/read_ahead_kb >/dev/null 2>&1
    sudo mount -t overlay overlay -o lowerdir=$img/lower,upperdir=$img/up,workdir=$img/work $root || { why="its writable layer could not be made"; return 1; }
    # (Its top root's and its home not writable by others, as on GitHub's runners: tools that keep a cache under it
    # (SWC, Go, Nix) refuse one whose parents another user could replace.)
    sudo chown 0:0 $root && sudo chmod 755 $root && { [ ! -d $root/home/runner ] || sudo chmod go-w $root/home/runner; }
    sudo mount -t proc proc $root/proc && sudo mount --rbind /sys $root/sys && sudo mount --rbind /dev $root/dev || { why="it could not be set up"; return 1; }
    sudo mkdir -p $root/var/lib/docker $root/opt/actions-runner
    sudo mount --bind $img/docker $root/var/lib/docker && sudo mount --bind ${SUPERCI_RUNNER_DIR:-/home/runner} $root/opt/actions-runner || { why="it could not be set up"; return 1; }
    sudo rm -f $root/etc/resolv.conf; sudo cp /etc/resolv.conf $root/etc/resolv.conf
    echo "127.0.0.1 $(hostname)" | sudo tee -a $root/etc/hosts >/dev/null
    printf '%s' "$SUPERCI_DOCKER" | sudo tee $root/usr/local/bin/docker >/dev/null && sudo chmod 755 $root/usr/local/bin/docker
    # The runner's files here are this machine's runner's: the image's must be the same one.
    [ "$(sudo chroot $root /usr/bin/id -u runner 2>/dev/null)" = "$(id -u)" ] || { why="its user runner is not this machine's (id $(id -u))"; return 1; }
    # A queue with rules: the job-started hook that asks whether the job may use it (see SUPERCI_CHECK below), inside.
    if [ -n "$SUPERCI_CHECK" ]; then echo "$SUPERCI_CHECK" | base64 -d | sudo tee $root/tmp/superci-check.sh >/dev/null && sudo chmod 755 $root/tmp/superci-check.sh || { why="it could not be set up"; return 1; }; hook=/tmp/superci-check.sh; fi
  }
  local hook=""
  if up; then
    [ -n "$SUPERCI_ORDER" ] && own_image "$root" "$build"
    exec sudo chroot $root /usr/bin/sudo -u runner -H bash -c 'while IFS= read -r l; do k=${l%%=*}; v=${l#*=}; v=${v#\"}; v=${v%\"}; case "$k" in ""|[0-9]*|*[!A-Za-z0-9_]*) ;; *) [ "$k" != "$l" ] && export "$k=$v" ;; esac; done < /etc/environment; export LANG="${LANG:-C.UTF-8}"; [ -n "$1" ] && export ACTIONS_RUNNER_HOOK_JOB_STARTED=$1; cd /opt/actions-runner && exec ./run.sh --jitconfig "$0"' "$SUPERCI_JIT" "$hook"
  fi
  sudo umount -R -l $root >/dev/null 2>&1; sudo umount -l $img/lower >/dev/null 2>&1
  sudo kill "$(cat /tmp/image-reader.pid 2>/dev/null)" >/dev/null 2>&1; sudo umount -l $img/file >/dev/null 2>&1
  echo "superci: GitHub's full image could not be loaded from $SUPERCI_IMAGE: $why" >&2
  [ -n "$SUPERCI_ORDER" ] && own_image "" "" "GitHub's image could not be loaded from $SUPERCI_IMAGE: $why"
  SUPERCI_FAIL=$(printf '::error title=SuperCI could not run this job::The full image could not be loaded from %s: %s. Try the job again; if it keeps happening, check the address in the SuperCI dashboard (Runners, Cloudflare).' "$SUPERCI_IMAGE" "$why" | base64 | tr -d '\n')
}
[ -n "$SUPERCI_IMAGE" ] && [ -z "$SUPERCI_FAIL" ] && full_image
"#;

/// What starts GitHub's runner in a Cloudflare container: inside GitHub's full image when one is set (`SUPERCI_IMAGE`; see
/// `FULL_IMAGE`; a job whose image cannot be had fails saying so), else as the container's own image has it: the wrapper first (from SUPERCI_DOCKER), then the runner with
/// its just-in-time configuration (from SUPERCI_JIT, kept off the command line). A queue with rules gives its runner a
/// job-started hook (`SUPERCI_CHECK`, base64 of `aws::check_hook`'s script) that asks whether the job may use it.
pub fn start() -> String {
    // The full image bind-mounts this directory at /opt/actions-runner.
    format!("(root=\"${{SUPERCI_RUNNER_DIR:-/home/runner}}\"; machine=\"Cloudflare, ${{SUPERCI_SIZE:-4 CPU, 12 GB}}\"\n{})\nunset SUPERCI_SIZE\n{KVM}{FULL_IMAGE}{PLAIN}", crate::github::SETUP_INFO)
}

/// What starts a job with an image of its own in a container of `cloud`'s (see `container.sh`): `machine` is what the
/// job's log says it runs on, `program` where the container fetches its `superci-job`. Cloudflare's is in an image read
/// a piece at a time, as `FULL_IMAGE` has it.
pub fn start_image(cloud: &str, machine: &str, program: &str) -> String {
    let plain = |s: &str| s.chars().filter(|c| *c != '\'').collect::<String>();
    let (setup, own) = (crate::github::SETUP_INFO, include_str!("container.sh"));
    let (docker, ends) = if cloud == "cloudflare" { ("", format!("{KVM}{FULL_IMAGE}")) } else { ("docker='none in Modal'\n", "own_image \"\" \"$SUPERCI_BUILD\"\n".to_string()) };
    format!("root=/home/runner machine='{}' program='{}'\n{own}{docker}{setup}\n{ends}", plain(machine), plain(program))
}

/// A container's `/dev/kvm` is root's alone; GitHub's runner opens it to every user (its udev rule, mode 0666), so a
/// job's VMs (an Android emulator, Firecracker) start as the runner user. Where there is none, nothing.
const KVM: &str = "[ ! -c /dev/kvm ] || sudo chmod 666 /dev/kvm >/dev/null 2>&1 || :\n";

const PLAIN: &str = r#"if [ -n "$SUPERCI_FAIL" ]; then printf '#!/bin/bash\necho %s | base64 -d\nexit 1\n' "$SUPERCI_FAIL" > /tmp/superci-fail.sh && chmod 755 /tmp/superci-fail.sh && export ACTIONS_RUNNER_HOOK_JOB_STARTED=/tmp/superci-fail.sh
elif [ -n "$SUPERCI_CHECK" ]; then echo "$SUPERCI_CHECK" | base64 -d > /tmp/superci-check.sh && chmod 755 /tmp/superci-check.sh && export ACTIONS_RUNNER_HOOK_JOB_STARTED=/tmp/superci-check.sh || exit 1; fi
unset SUPERCI_CHECK
printf '%s' "$SUPERCI_DOCKER" | sudo tee /usr/local/bin/docker >/dev/null && sudo chmod 755 /usr/local/bin/docker
unset SUPERCI_DOCKER
# (/ and the runner's home not writable by others, as on GitHub's runners: Cloudflare's / belongs to a user the image
# does not have, and the home is open to all.)
sudo chown 0:0 / >/dev/null 2>&1; sudo chmod go-w / /home/runner >/dev/null 2>&1 || :
# (UTF-8 as on GitHub's runners, whose machines set it: a container starts with no locale, and Ruby, Python and
# others then read files as ASCII. A step's own LANG or LC_ALL still wins.)
export LANG="${LANG:-C.UTF-8}"
exec /home/runner/run.sh --jitconfig "$SUPERCI_JIT""#;

#[cfg(all(test, unix))]
mod tests {
    /// A build has the machine's network, in Docker's own builder and in one made for the job, unless it or its builder
    /// has another; all else goes to Docker as it was asked. (Docker here says what it was asked.)
    #[test]
    fn a_build_has_the_machines_network_unless_another_is_named() {
        let dir = std::env::temp_dir().join(format!("superci-build-{}", crate::crypto::random_id(10)));
        std::fs::create_dir(&dir).unwrap();
        let program = |name: &str, body: &str| {
            let f = dir.join(name);
            std::fs::write(&f, body).unwrap();
            std::fs::set_permissions(&f, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            f.display().to_string()
        };
        let real = program("real", r#"#!/bin/bash
case "$1 $2 $*" in
  "info "*) ;;
  "buildx inspect "*gone*) exit 1 ;;
  "buildx inspect "*mine*) printf 'Name:   mine\nDriver: docker-container\n' ;;
  "buildx inspect "*) printf 'Name:   default\nDriver: docker\n' ;;
  *) printf '%s|' "$@" ;;
esac
"#);
        let docker = program("docker", &super::WRAPPER.replace("real=/usr/bin/docker\n", &format!("real={real}\n")).replace("state=/tmp/superci-docker\n", &format!("state={}/state\n", dir.display())));
        let asked = |args: &[&str]| {
            let o = std::process::Command::new(&docker).args(args).output().unwrap();
            assert!(o.status.success() && o.stderr.is_empty(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
            String::from_utf8(o.stdout).unwrap()
        };
        let host = "--driver-opt|network=host|--buildkitd-flags|";
        for (args, as_asked) in [
            (&["build", "-t", "a", "."][..], "build|--network|host|-t|a|.|".to_string()),
            (&["buildx", "build", "--push", "."], "buildx|build|--network|host|--push|.|".into()),
            (&["buildx", "b", "."], "buildx|b|--network|host|.|".into()),
            (&["image", "build", "a b"], "image|build|--network|host|a b|".into()),
            (&["builder", "build", "--builder", "default", "."], "builder|build|--network|host|--builder|default|.|".into()),
            // A network of its own, a builder of its own, no builder found: as asked.
            (&["build", "--network", "none", "."], "build|--network|none|.|".into()),
            (&["build", "--network=none", "."], "build|--network=none|.|".into()),
            (&["buildx", "build", "--builder", "mine", "."], "buildx|build|--builder|mine|.|".into()),
            (&["buildx", "build", "--builder=mine", "."], "buildx|build|--builder=mine|.|".into()),
            (&["build", "--builder=gone", "."], "build|--builder=gone|.|".into()),
            // A builder made for the job, as docker/setup-buildx-action asks for one.
            (&["buildx", "create"], format!("buildx|create|{host}--oci-worker-net=host|")),
            (&["buildx", "create", "--name", "b", "--driver", "docker-container", "--buildkitd-flags", "--debug", "--use"], format!("buildx|create|--name|b|--driver|docker-container|--buildkitd-flags|--debug|--use|{host}--debug --oci-worker-net=host|")),
            (&["buildx", "create", "--driver=docker-container", "--driver-opt", "image=x", "--buildkitd-flags=--debug"], format!("buildx|create|--driver=docker-container|--driver-opt|image=x|--buildkitd-flags=--debug|{host}--debug --oci-worker-net=host|")),
            // One elsewhere, of another kind, with its own network, or taken apart: as asked.
            (&["buildx", "create", "--driver", "remote", "tcp://a"], "buildx|create|--driver|remote|tcp://a|".into()),
            (&["buildx", "create", "--driver=kubernetes"], "buildx|create|--driver=kubernetes|".into()),
            (&["buildx", "create", "--name", "b", "ssh://a"], "buildx|create|--name|b|ssh://a|".into()),
            (&["buildx", "create", "--driver-opt", "image=x,network=y"], "buildx|create|--driver-opt|image=x,network=y|".into()),
            (&["buildx", "create", "--driver-opt=network=y"], "buildx|create|--driver-opt=network=y|".into()),
            (&["buildx", "create", "--leave", "--node", "n"], "buildx|create|--leave|--node|n|".into()),
            (&["buildx", "ls"], "buildx|ls|".into()),
            (&["compose", "build"], "compose|build|".into()),
            (&["ps"], "ps|".into()),
        ] { assert_eq!(asked(args), as_asked, "{args:?}") }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn github_sees_the_container_size_and_cpu_even_before_the_full_image_starts() {
        let dir = std::env::temp_dir().join(format!("superci-setup-{}", crate::crypto::random_id(10)));
        std::fs::create_dir(&dir).unwrap();
        let start = super::start();
        let (setup, _) = start.split_once("full_image()").unwrap();
        let run = || std::process::Command::new("bash").args(["-ec", setup])
            .env("SUPERCI_RUNNER_DIR", &dir).env("SUPERCI_SIZE", "2 CPU, 8 GB").status().unwrap();
        assert!(run().success());
        let path = dir.join(".setup_info");
        let info: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(info[0]["group"], "Machine");
        assert!(info[0]["detail"].as_str().unwrap().starts_with("Cloudflare, 2 CPU, 8 GB\nCPU: "));
        std::fs::remove_file(&path).unwrap();
        // Simulate a guest that exposes its architecture but masks the CPU model.
        let masked = format!("awk() {{ echo unknown; }}\nsysctl() {{ echo unknown; }}\nuname() {{ echo x86_64; }}\n{setup}");
        assert!(std::process::Command::new("bash").args(["-ec", &masked])
            .env("SUPERCI_RUNNER_DIR", &dir).status().unwrap().success());
        let info: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(info[0]["detail"], "Cloudflare, 4 CPU, 12 GB\nCPU: x86_64");
        std::fs::remove_file(&path).unwrap();
        // A Linux machine without /dev/kvm says so, and one that says it has no Docker says that too.
        let bare = format!("awk() {{ echo Xeon; }}\nsysctl() {{ echo Xeon; }}\nuname() {{ echo Linux; }}\n[ ! -c /dev/kvm ] || exit 3\ndocker='none in Modal'\n{setup}");
        let status = std::process::Command::new("bash").args(["-ec", &bare]).env("SUPERCI_RUNNER_DIR", &dir).status().unwrap();
        if status.code() != Some(3) {
            assert!(status.success());
            let info: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(info[0]["detail"], "Cloudflare, 4 CPU, 12 GB\nCPU: Xeon\nNested virtualization: none here (the label nested-virt=true asks for a machine with it)\nDocker: none in Modal");
        }
        std::fs::write(&path, "existing").unwrap();
        assert!(run().success());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "existing");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_container_for_an_image_of_ones_own_starts_superci_job() {
        for (cloud, its, other) in [("cloudflare", "/usr/local/bin/docker", "none in Modal"), ("modal", "none in Modal", "image-reader")] {
            let s = super::start_image(cloud, "Its 4 CPU, 8 GB", "https://plane.example/cache/x/image-program");
            assert!(s.starts_with("root=/home/runner machine='Its 4 CPU, 8 GB' program='https://plane.example/cache/x/image-program'\n") && s.contains(its) && !s.contains(other), "{s}");
            let bash = std::process::Command::new("bash").args(["-n", "-c", &s]).output().unwrap();
            assert!(bash.status.success(), "{}", String::from_utf8_lossy(&bash.stderr));
        }
        assert!(super::start_image("modal", "a'b", "c").contains("machine='ab'"));
    }
}
