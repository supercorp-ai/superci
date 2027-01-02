//! Jobs in sandbox providers' machines (Daytona, E2B, Freestyle, Blaxel, Gaara, Tensorlake): one machine per job, made over the
//! provider's HTTP API with a time it ends by whatever happens, GitHub's runner started in it, and the machine deleted
//! when the job is over. Each provider's part is what it calls a machine and how a command runs there; the rest is one
//! path. The key is the caller's to hold and give: nothing here keeps it, and no error says it.
use crate::io::{Http, Request, Response, Result, Timer, Work};
use crate::spec::{Capacity, Size};
use base64::Engine;
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sandboxes { Daytona, E2b, Freestyle, Blaxel, Gaara, Tensorlake }

/// The machine a job asks for, and what starts its runner there (`start_script`).
#[derive(Clone, Debug)]
pub struct Ask { pub name: String, pub minutes: u32, pub cpu: u32, pub ram_gb: u32, pub disk_gb: u32, pub script: String }

/// A machine as its provider has it: its id, and the runner's name it was made for, where the provider keeps one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Machine { pub id: String, pub name: Option<String> }

/// The ones reached with a key of theirs, kept in the control plane. (Tensorlake can trust the control plane's own
/// signed tokens instead: not one of these.)
pub const KEYED: [Sandboxes; 5] = [Sandboxes::Daytona, Sandboxes::E2b, Sandboxes::Freestyle, Sandboxes::Blaxel, Sandboxes::Gaara];

/// The templates E2B's machines start from, made once in the team's account (`e2b_templates`), as Daytona's below: one
/// a size, as a template's size is its machines'. (E2B's resizable templates are a private beta, 2026-12-23: a team
/// without it is refused them.)
const E2B: &[(&str, u32, u32, u32)] = &[("superci-runner-2cpu", 2, 4, 10), ("superci-runner-4cpu", 4, 8, 10), ("superci-runner-8cpu", 8, 8, 10)];
/// How long a machine may take to run before it is given up (seconds, asked once each).
const STARTS_WITHIN: u32 = 60;
/// The sizes Daytona's machines are asked in: CPUs, GiB of memory, GiB of disk (4, 8 and 10 the most an account has one of
/// unless Daytona raised it, 2026-12-24). Each is a container of `UBUNTU`: its own machines are Debian.
const DAYTONA: &[(&str, u32, u32, u32)] = &[("", 2, 4, 8), ("", 4, 8, 10)];
/// What is put on Ubuntu 24.04 where a provider makes the machine's image for us: what the runner's start needs, Docker,
/// and what jobs expect to find: ssh for private repositories, time zones, a Python, and the libraries the Pythons of
/// actions/setup-python load (without them Django's own tests failed on Daytona, 2026-12-25).
macro_rules! tools { () => { "apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends ca-certificates curl sudo git openssh-client gnupg jq xz-utils zstd zip unzip wget rsync file tzdata build-essential pkg-config python3 python3-pip python3-venv libsqlite3-0 libreadline8t64" } }
const PACKAGES: &str = concat!(tools!(), " iptables docker.io docker-buildx docker-compose-v2");
/// (The runner's newest release fetched into its user's home; made its user's, its version beside it.)
macro_rules! fetched { () => { r#"v=$(curl -fsSI https://github.com/actions/runner/releases/latest | tr -d '\r' | sed -n 's|^[Ll]ocation: .*/tag/v||p') && arch=$([ "$(uname -m)" = aarch64 ] && echo arm64 || echo x64) && curl -fsSL -o /tmp/runner.tgz "https://github.com/actions/runner/releases/download/v$v/actions-runner-linux-$arch-$v.tar.gz" && tar -xzf /tmp/runner.tgz -C /home/runner && rm /tmp/runner.tgz"# } }
macro_rules! placed { () => { r#"chown -R runner:runner /home/runner && echo "$v" > /opt/superci-runner"# } }
/// GitHub's runner put in that image too, in its user's home, with what it needs and its version beside it (root's file,
/// which no job changes): a machine whose image has the newest starts it at once, where fetching it and installing what
/// it needs took some 20 seconds of each job's start (E2B, 2026-12-24).
const RUNNER: &str = concat!("useradd -m -s /bin/bash runner && ", fetched!(), " && /home/runner/bin/installdependencies.sh && ", placed!());
/// The same on a machine of Freestyle's, whose image has what the runner needs (see `Sandboxes::keep`).
const READY: &str = concat!("{ id runner >/dev/null 2>&1 || useradd -m -s /bin/bash runner; } && ", fetched!(), " && ", placed!());
/// How long Freestyle keeps a machine with the runner in it (seconds): a new runner is in it within a day of its release,
/// and an account that runs no jobs keeps nothing.
const KEPT_SECONDS: u32 = 86_400;
/// Freestyle's own Ubuntu 24.04 machines, least first: their size is the snapshot's.
const FREESTYLE: &[(&str, u32, u32, u32)] = &[("freestyle/ubuntu-sm", 2, 4, 16), ("freestyle/ubuntu", 4, 8, 32), ("freestyle/ubuntu-lg", 8, 16, 64), ("freestyle/ubuntu-xl", 16, 32, 128), ("freestyle/ubuntu-2xl", 32, 64, 128)];

/// Blaxel's machines: a CPU for each 2 GB of memory, and a disk of their own beside it (10 GB, the most its free tier
/// gives one: what is not on it is written to memory). All of them its own image for GitHub's runner: Ubuntu 24.04, its
/// Docker started and on that disk.
const BLAXEL: &[(&str, u32, u32, u32)] = &[("blaxel/github-runner:latest", 2, 4, 10), ("blaxel/github-runner:latest", 4, 8, 10)];

/// Gaara's machines, by the size it is asked for: its disks as its plans page has them for a paid plan (20 GB on its Free
/// one). Their kernel has no iptables and no bridges, so Docker's networks, and a job's service containers, do not work
/// there (tried 2027-01-02): none has Docker.
const GAARA: &[(&str, u32, u32, u32)] = &[("small", 2, 4, 25), ("default", 4, 8, 50), ("large", 8, 16, 100)];
/// What Gaara's machines start from, kept in the team's account: a small one's files with the runner and the tools in
/// them (`gaara_kept`), of which one of any size starts as fast as Gaara's own (1.6 s, 2027-01-02; with nothing kept, a
/// job waits some 15 s more for the same).
const GAARA_KEPT: &str = "superci-runner";
const GAARA_SNAPSHOTS: &str = "https://app.gaara.sh/v1/snapshots";

/// Daytona's API, unless its key came with another address: Daytona shows one with each key.
pub const DAYTONA_API: &str = "https://app.daytona.io/api";

/// A key as it is kept, taken apart: the key, and its API's address (Daytona's alone may have one of its own, after a
/// space, which no key has: see `Sandboxes::kept`).
fn parts(kept: &str) -> (&str, &str) { kept.split_once(' ').unwrap_or((kept, DAYTONA_API)) }

/// The least of a provider's own machines that is what a job asks for.
fn least(of: &[(&'static str, u32, u32, u32)], a: &Ask) -> Result<(&'static str, Size)> {
    of.iter().find(|(_, cpu, ram, disk)| *cpu >= a.cpu && *ram >= a.ram_gb && *disk >= a.disk_gb)
        .map(|(of, cpu, ram, disk)| (*of, Size { cpu: *cpu, ram_gb: *ram, disk_gb: *disk, gpu: None }))
        .ok_or_else(|| format!("no machine of {} CPU, {} GB memory and {} GB disk", a.cpu, a.ram_gb, a.disk_gb))
}

/// What a machine runs for a job: GitHub's runner (its newest release: fetched, unless its image has it) started with the job's
/// configuration, as a user with sudo. It is written to a file only its user reads, which it deletes as it starts.
/// A failing runner says why and fails its job before any step; a queue with rules' asks first whether the job it was
/// given may run there (as on every other machine: see `aws::check_hook`). GitLab's jobs run in none.
/// What the runner needs is installed only where some of it is not there: GitHub's script for it asks Ubuntu's archive
/// each time, 6 to 11 seconds of a start on Freestyle and Blaxel, whose images have it all (2026-12-24).
/// A container sees its host's CPUs, not its own share: its job is kept on as many of them as it has, so what counts
/// them (`nproc`) says the machine's.
pub fn start_script(of: Sandboxes, work: &Work, size: Size) -> Result<String> {
    let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
    let (jit, hook) = match work {
        Work::GitHub { jit, check: None } => (jit, None),
        Work::GitHub { jit, check: Some(link) } => (jit, Some(crate::aws::check_hook(link)?)),
        Work::Fail { jit, why } => (jit, Some(b64(&format!("#!/bin/bash\necho {} | base64 -d\nexit 1\n", quoted(why))))),
        Work::GitLab { .. } => return Err(format!("{} runs no GitLab jobs yet", of.name())),
        Work::Gitea { .. } => return Err(format!("{} runs no Gitea jobs yet", of.name())),
        Work::Image { .. } => return Err(format!("{} runs no images made from a repository's folder", of.name())),
    };
    // (Written where the job's own steps cannot change it: it is root's.)
    let (write, with) = match hook {
        Some(h) => (format!("echo {h} | base64 -d | $sudo tee /opt/superci-hook.sh >/dev/null\n$sudo chmod 755 /opt/superci-hook.sh\n"), "ACTIONS_RUNNER_HOOK_JOB_STARTED=/opt/superci-hook.sh "),
        None => (String::new(), ""),
    };
    // (Nothing on Daytona's machines starts Docker's daemon.)
    // (Blaxel's: the runner and its work on the disk, as all else there is written to memory; and a name for the
    // machine, which has none.)
    let first = match of { Sandboxes::Daytona => DOCKER, Sandboxes::Blaxel => "$sudo mkdir -p /runner/home && $sudo mount --bind /runner/home /home/runner\n$sudo hostname superci && echo '127.0.1.1 superci' | $sudo tee -a /etc/hosts >/dev/null\n",
        // (Its own name is none it finds; and a user may open 1,024 files there, where GitHub's own runners have 65,536.)
        Sandboxes::Gaara => "echo \"127.0.1.1 $(hostname)\" | $sudo tee -a /etc/hosts >/dev/null\necho 'runner - nofile 65536' | $sudo tee /etc/security/limits.d/superci.conf >/dev/null\n", _ => "" };
    // (What a job's cache is packed with, not in Gaara's own machine: put in beside the runner, where nothing was kept.)
    let (beside, both) = if of == Sandboxes::Gaara { ("command -v zstd >/dev/null || { $sudo apt-get update && $sudo apt-get install -y --no-install-recommends zstd; } >/dev/null 2>&1 &\n", "wait\n") } else { ("", "") };
    let info = b64(&format!("root=/home/runner\nmachine='{}, {} CPU, {} GB'\n{}", of.name(), size.cpu, size.ram_gb, crate::github::SETUP_INFO));
    Ok(format!(r#"#!/bin/bash
rm -f "$0"
set -e
sudo=$([ "$(id -u)" = 0 ] || echo "sudo -n")
command -v sudo >/dev/null && command -v curl >/dev/null || {{ $sudo apt-get update && $sudo apt-get install -y sudo curl ca-certificates; }} >/dev/null 2>&1
[ ! -c /dev/kvm ] || $sudo chmod 666 /dev/kvm || :
id runner >/dev/null 2>&1 || $sudo useradd -m -s /bin/bash runner
echo 'runner ALL=(ALL) NOPASSWD:ALL' | $sudo tee /etc/sudoers.d/superci-runner >/dev/null
{first}{beside}! getent group docker >/dev/null || $sudo usermod -aG docker runner
v=$(curl -fsSI https://github.com/actions/runner/releases/latest | tr -d '\r' | sed -n 's|^[Ll]ocation: .*/tag/v||p')
has=$(cat /opt/superci-runner 2>/dev/null || :)
[ -n "$has" ] && [ "$has" = "${{v:-$has}}" ] || {{
arch=$([ "$(uname -m)" = aarch64 ] && echo arm64 || echo x64)
curl -fsSL "https://github.com/actions/runner/releases/download/v$v/actions-runner-linux-$arch-$v.tar.gz" | $sudo tar -xz -C /home/runner
$sudo chown -R runner:runner /home/runner
}}
needs() {{ for l in libicuuc libssl libkrb5 libz; do "$(command -v ldconfig || echo /sbin/ldconfig)" -p | grep "$l\.so" >/dev/null || return 0; done; return 1; }}
! needs || $sudo /home/runner/bin/installdependencies.sh >/dev/null 2>&1
{both}{write}echo {info} | base64 -d | sudo -n -u runner bash || :
on=
read -r quota period 2>/dev/null </sys/fs/cgroup/cpu.max || quota=max
[ "$quota" = max ] || {{ n=$(( (quota + period - 1) / period )); [ "$n" -ge "$(nproc)" ] || on="taskset -c $(seq 0 $(( $(nproc) - 1 )) | shuf -n "$n" | paste -sd,)"; }}
{group}exec $on sudo -n -H -u runner env LANG=C.UTF-8 {with}/home/runner/run.sh --jitconfig {jit}
"#, group = crate::aws::OWN_GROUP.replace("SUDO", "$sudo"), jit = quoted(jit)))
}

/// Docker's daemon started, where nothing on a machine does it.
const DOCKER: &str = r#"$sudo docker info >/dev/null 2>&1 || {
$sudo sh -c 'setsid nohup dockerd >/var/log/dockerd.log 2>&1 </dev/null &'
for i in 1 2 3 4 5 6 7 8 9 10; do $sudo docker info >/dev/null 2>&1 && break; sleep 1; done
}
"#;

/// A shell's word for `s`.
fn quoted(s: &str) -> String { format!("'{}'", s.replace('\'', r"'\''")) }

/// The command that starts `script` and is over at once: what it starts goes on by itself (a provider's command ends
/// with its call, or after minutes).
fn detached(script: &str) -> String {
    let b = base64::engine::general_purpose::STANDARD.encode(script);
    format!("umask 077; f=$(mktemp /tmp/superci.XXXXXX) && echo {b} | base64 -d > $f && (setsid nohup bash $f > /tmp/superci.log 2>&1 < /dev/null &)")
}

/// The command that runs `script` as long as it goes on, where the command is what keeps its machine awake.
fn attached(script: &str) -> String {
    let b = base64::engine::general_purpose::STANDARD.encode(script);
    format!("u=$(umask); umask 077; f=$(mktemp /tmp/superci.XXXXXX) && echo {b} | base64 -d > $f && umask $u && exec bash $f > /tmp/superci.log 2>&1")
}

fn encoded(s: &str) -> String { url::form_urlencoded::byte_serialize(s.as_bytes()).collect() }

/// `s` as part of an address: what a provider answered goes into the next call's, so only an id's own characters.
fn id_of(v: &Value) -> Result<String> {
    v.as_str().filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).map(str::to_string).ok_or_else(|| "its answer names no machine".into())
}

impl Sandboxes {
    /// One jobs run at, by its word.
    pub fn of(word: &str) -> Option<Sandboxes> { KEYED.into_iter().find(|s| s.word() == word) }

    /// The secret its key is kept in.
    pub fn secret(self) -> String { format!("SANDBOX_KEY_{}", self.account()) }

    /// Its provider's word in capitals, as its key's settings are named: the row's own word, less what tells it from
    /// another row of the same provider (Gaara's CI is one, its sandboxes another).
    pub fn account(self) -> String { self.word().trim_end_matches("-sandboxes").to_uppercase() }

    /// Its provider, as people call it: where its key is made.
    pub fn provider_name(self) -> &'static str { self.name().trim_end_matches(" Sandboxes") }

    /// A key and its API's address as the control plane keeps them, in one secret: so neither is ever without the other,
    /// and a key goes nowhere but to the address it was given with. None: not an address a key may go to.
    pub fn kept(self, key: &str, address: &str) -> Option<String> {
        let address = address.trim().trim_end_matches('/');
        if address.is_empty() || (self == Sandboxes::Daytona && address == DAYTONA_API) { return Some(key.to_string()) }
        let plain = url::Url::parse(address).is_ok_and(|u| u.scheme() == "https" && u.username().is_empty() && u.password().is_none() && u.query().is_none() && u.fragment().is_none());
        (self == Sandboxes::Daytona && plain && address.len() <= 200 && address.bytes().all(|b| b.is_ascii_graphic())).then(|| format!("{key} {address}"))
    }

    /// The address a kept key's API is at, where it is not the usual one.
    pub fn address(self, kept: &str) -> Option<&str> { kept.split_once(' ').map(|(_, at)| at) }

    /// What its machines can be, on its largest plan (a smaller plan's account refuses the larger ones, and the job goes
    /// on down the order): Ubuntu 24.04 with less on it than GitHub's runner image.
    /// On its largest plan: see `capacity_on`.
    pub fn capacity(self) -> Capacity {
        let (max_cpu, max_ram_gb, max_disk_gb, std_disk_gb) = match self {
            Sandboxes::Daytona => (4, 8, 10, 8),
            Sandboxes::E2b => (8, 8, 10, 10),
            Sandboxes::Freestyle => (32, 64, 128, 16),
            Sandboxes::Blaxel => (4, 8, 10, 10),
            Sandboxes::Gaara => (8, 16, 100, 20),
            Sandboxes::Tensorlake => (8, 16, 10, 10),
        };
        Capacity { max_cpu, max_ram_gb, max_disk_gb, arch: vec!["x64".into()], os: vec!["linux".into()], on_demand: true, images: vec!["ubuntu24".into()], own_images: false, folders: vec![], xcodes: vec![],
            std_cpu: 2, std_ram_gb: 4, std_disk_gb, ram_per_cpu: 2, max_unasked_ram_gb: 0, min_ram_per_cpu: 0, disk_per_cpu: 0, usual: None, gpus: vec![], scratch: false, nested_virt: false }
    }

    /// What it runs on `plan` (none said: its first): Freestyle's, Blaxel's and Gaara's machines grow with it.
    pub fn capacity_on(self, plan: Option<&str>) -> Capacity {
        let mut c = self.capacity();
        if self == Sandboxes::Freestyle && plan != Some("pro") {
            (c.max_cpu, c.max_ram_gb, c.max_disk_gb) = if plan == Some("hobby") { (8, 16, 64) } else { (4, 8, 32) };
        }
        if self == Sandboxes::Blaxel && plan != Some("tier-1") { (c.max_cpu, c.max_ram_gb) = (2, 4) }
        if self == Sandboxes::Gaara {
            (c.max_cpu, c.max_ram_gb, c.max_disk_gb) = match plan { Some("pro" | "scale") => (8, 16, 100), Some("starter") => (4, 8, 50), _ => (2, 4, 20) };
        }
        c
    }

    /// Its machines of set sizes, least first; none: of any size.
    fn machines_of(self) -> &'static [(&'static str, u32, u32, u32)] {
        match self { Sandboxes::Daytona => DAYTONA, Sandboxes::E2b => E2B, Sandboxes::Freestyle => FREESTYLE, Sandboxes::Blaxel => BLAXEL, Sandboxes::Gaara => GAARA, Sandboxes::Tensorlake => &[] }
    }

    /// The machine it starts for a job of `size`: of a provider with machines of set sizes, the least that has it.
    pub fn sized(self, size: Size) -> Size {
        self.machines_of().iter().find(|(_, cpu, ram, disk)| *cpu >= size.cpu && *ram >= size.ram_gb && *disk >= size.disk_gb).map_or(size, |(_, cpu, ram, disk)| Size { cpu: *cpu, ram_gb: *ram, disk_gb: *disk, gpu: None })
    }

    /// The longest it lets a machine live, in minutes, on `plan` (none said: its first): E2B an hour, a day on Pro;
    /// Gaara the five hours a day its Free plan has.
    pub fn longest_minutes(self, plan: Option<&str>) -> u32 {
        match (self, plan) { (Sandboxes::E2b, p) if p != Some("pro") => 60, (Sandboxes::Gaara, None | Some("free")) => 300, _ => 24 * 60 }
    }

    /// How many jobs run there at once unless set otherwise: what its first plan runs (Daytona's 10 vCPU: 5 machines), and
    /// at Gaara, which says an account's plan, what that plan does (of its 4 CPUs; half as many of its largest).
    pub fn at_once(self, plan: Option<&str>) -> u32 {
        match (self, plan) {
            (Sandboxes::Daytona, _) => 5,
            (Sandboxes::Gaara, Some("free")) => 2,
            (Sandboxes::Gaara, Some("starter")) => 60,
            (Sandboxes::Gaara, Some("pro")) => 200,
            (Sandboxes::Gaara, Some("scale")) => 625,
            _ => 10,
        }
    }

    /// What it said when it refused a machine because the account has as much running as it may, not for what was
    /// asked: one that ends makes room. How much that is depends on the account and on the machines' sizes (on their
    /// first plans, of machines of 2 CPUs and 4 GB: two at Daytona and at Blaxel, 2026-12-24). Not what a plan gives
    /// for a month and is used up (Freestyle's data, 429 too): no machine that ends makes room then.
    pub fn full(self, e: &str) -> Option<String> {
        let said = e.strip_prefix(self.name())?.strip_prefix(": ")?;
        // (Gaara's own word for it says which limit, whatever the status.)
        if self == Sandboxes::Gaara {
            let (said, code) = said.split_once(' ')?.1.rsplit_once(" (")?;
            return matches!(code, "running_limit)" | "too_many_requests)").then(|| said.chars().take(160).collect());
        }
        let said = said.strip_prefix("429 ").or_else(|| said.strip_prefix("400 ").filter(|s| self == Sandboxes::Daytona && s.contains(" limit exceeded")))?;
        if said.contains(" allowance ") { return None }
        Some(said.split('\n').next().unwrap_or(said).chars().take(160).collect())
    }

    pub fn word(self) -> &'static str { match self { Sandboxes::Daytona => "daytona", Sandboxes::E2b => "e2b", Sandboxes::Freestyle => "freestyle", Sandboxes::Blaxel => "blaxel", Sandboxes::Gaara => "gaara-sandboxes", Sandboxes::Tensorlake => "tensorlake" } }

    pub fn name(self) -> &'static str { match self { Sandboxes::Daytona => "Daytona", Sandboxes::E2b => "E2B", Sandboxes::Freestyle => "Freestyle", Sandboxes::Blaxel => "Blaxel", Sandboxes::Gaara => "Gaara Sandboxes", Sandboxes::Tensorlake => "Tensorlake" } }

    /// Where its machines are: all of them, or one.
    fn at(self, key: &str, id: Option<&str>) -> String {
        let all = match self {
            Sandboxes::Daytona => format!("{}/sandbox", parts(key).1),
            Sandboxes::E2b => "https://api.e2b.app/sandboxes".into(),
            Sandboxes::Freestyle => "https://api.freestyle.sh/v5/vms".into(),
            Sandboxes::Blaxel => "https://api.blaxel.ai/v0/sandboxes".into(),
            Sandboxes::Gaara => "https://app.gaara.sh/v1/sandboxes".into(),
            Sandboxes::Tensorlake => "https://api.tensorlake.ai/sandboxes".into(),
        };
        match id { Some(i) => format!("{all}/{i}"), None => all }
    }

    fn request(self, method: &str, url: &str, key: &str, body: Option<Value>) -> Request {
        let (r, key) = (Request::new(method, url), parts(key).0);
        let r = if self == Sandboxes::E2b { r.with_header("x-api-key", key) } else { r.with_header("authorization", &format!("Bearer {key}")) };
        // (The version its answers are read as: a later one lists in pages.)
        let r = if self == Sandboxes::Blaxel { r.with_header("blaxel-version", "2026-04-16") } else { r };
        match body { Some(b) => r.with_header("content-type", "application/json").with_body(b.to_string()), None => r }
    }

    /// Its answer, or what it refused, in its words (never with the key it was asked with).
    async fn call(self, http: &dyn Http, r: Request, key: &str) -> Result<Response> { self.answered(http.send(r).await, key) }

    fn answered(self, a: Result<Response>, key: &str) -> Result<Response> {
        let key = parts(key).0;
        let a = a.map_err(|e| format!("{}: {}", self.name(), e.replace(key, "…")))?;
        if a.status < 300 { return Ok(a) }
        let said = serde_json::from_slice::<Value>(&a.body).ok();
        // (Gaara's messages may change; its codes are what to go by.)
        let code = said.as_ref().filter(|_| self == Sandboxes::Gaara).and_then(|v| v["code"].as_str()).map(|c| format!(" ({})", c.chars().take(60).collect::<String>())).unwrap_or_default();
        let said = said.and_then(|v| ["message", "error", "detail"].iter().find_map(|k| v[k].as_str().or_else(|| v[k]["message"].as_str()).map(str::to_string)))
            .unwrap_or_else(|| a.body_text());
        Err(format!("{}: {} {}{code}", self.name(), a.status, said.replace(key, "…").chars().take(300).collect::<String>()))
    }

    async fn ask(self, http: &dyn Http, method: &str, url: &str, key: &str, body: Option<Value>) -> Result<Value> {
        let a = self.call(http, self.request(method, url, key, body), key).await?;
        serde_json::from_slice(&a.body).map_err(|e| format!("{}: {e}", self.name()))
    }

    /// The machine a job asks for, as the provider is asked for it: where, and with what.
    fn made(self, key: &str, a: &Ask) -> Result<(String, Value)> {
        let seconds = a.minutes * 60;
        // (Of the machines it has; Tensorlake's are of any size.)
        let (of, size) = match self.machines_of() { [] => ("", Size { cpu: a.cpu, ram_gb: a.ram_gb, disk_gb: a.disk_gb, gpu: None }), of => least(of, a)? };
        Ok(match self {
            // (Its image is made as the machine starts, and kept a day there: about 25 s for the first job, a second or two
            // for the next. Never stopped for being idle, as a job is quiet to Daytona; deleted when stopped, and by its
            // time.)
            Sandboxes::Daytona => (self.at(key, None), json!({ "name": a.name, "buildInfo": { "dockerfileContent": format!("FROM ubuntu:24.04\nRUN {PACKAGES} && {RUNNER} && rm -rf /var/lib/apt/lists/*\n") }, "cpu": size.cpu, "memory": size.ram_gb, "disk": size.disk_gb,
                "labels": { "superci": a.name }, "autoStopInterval": 0, "autoDeleteInterval": 0, "ttlMinutes": a.minutes })),
            Sandboxes::E2b => ("https://api.e2b.app/v2/sandboxes".into(), json!({ "templateID": of, "timeout": seconds, "metadata": { "superci": a.name } })),
            // (A machine there reaches nothing it is not allowed to: here the internet, as a job's elsewhere.)
            Sandboxes::Freestyle => (self.at(key, None), json!({ "displayName": a.name, "snapshotId": of, "metadata": { "superci": a.name }, "ttlSeconds": seconds, "idleTimeoutSeconds": -1, "autoDeleteSeconds": 0,
                "firewall": { "rules": [{ "action": "allow", "source": {}, "destination": { "public": true } }] } })),
            // (Its kernel has iptables only when asked: Docker's networks need them. No less than five minutes, its least.)
            // (Its names are 49 characters at most: a longer one's end, which has the job and which of its machines it is.)
            Sandboxes::Blaxel => (self.at(key, None), json!({ "metadata": { "name": a.name[a.name.len().saturating_sub(49)..].trim_start_matches('-'), "labels": { "superci": a.name } }, "spec": {
                "runtime": { "image": of, "memory": size.ram_gb * 1024, "ttl": format!("{}m", a.minutes.max(5)), "extraArgs": { "iptables": "enabled" } },
                "volumes": [{ "name": "work", "mountPath": "/runner", "type": "ephemeral", "sizeMb": size.disk_gb * 1024 }] } })),
            Sandboxes::Gaara => (self.at(key, None), gaara_asked(&a.name, of, seconds)),
            // (Without a name it ends at its time; one with a name would be kept, asleep. The time counts from the
            // last call to it, which is the one that starts the runner.)
            Sandboxes::Tensorlake => (self.at(key, None), json!({ "image": "tensorlake/ubuntu-systemd:24.04", "resources": { "cpus": size.cpu, "memory_mb": size.ram_gb * 1024, "disk_mb": size.disk_gb * 1024 }, "timeout_secs": seconds })),
        })
    }

    /// Its id in an answer about it.
    fn id(self, v: &Value) -> Result<String> {
        // (Blaxel's is its name.)
        let v = if self == Sandboxes::Blaxel { &v["metadata"] } else { v };
        id_of(&v[match self { Sandboxes::Blaxel => "name", Sandboxes::E2b => "sandboxID", Sandboxes::Tensorlake => "sandbox_id", _ => "id" }]).map_err(|e| format!("{}: {e}", self.name()))
    }

    /// Whether it runs, by an answer about it: yes, not yet, or never (it failed).
    fn runs(self, v: &Value) -> Result<bool> {
        // (Blaxel's `state` is whether it is paused.)
        let state = v["state"].as_str().filter(|_| self != Sandboxes::Blaxel).or_else(|| v["status"].as_str()).unwrap_or("running");
        match state {
            "started" | "running" | "DEPLOYED" => Ok(true),
            "FAILED" | "DELETING" | "TERMINATED" | "error" | "build_failed" | "destroyed" | "destroying" | "terminated" | "failed" | "stopped" | "paused" | "deleted" => Err(format!("{}: the machine did not start ({state}{})", self.name(), v["errorReason"].as_str().map(|r| format!(": {r}")).unwrap_or_default())),
            _ => Ok(false),
        }
    }

    /// Runs `command` in a machine that may live `seconds`; over when the command is.
    async fn run(self, http: &dyn Http, key: &str, made: &Value, id: &str, command: &str, seconds: u32) -> Result<()> {
        let failed = |code: i64, said: &str| Err(format!("{}: the runner did not start (exit {code}) {}", self.name(), said.chars().take(300).collect::<String>().trim()));
        match self {
            Sandboxes::Daytona => {
                // (The usual one is for the usual address alone: another's key goes only where its own answers say.)
                let usual = (parts(key).1 == DAYTONA_API).then_some("https://proxy.app.daytona.io/toolbox");
                let base = made["toolboxProxyUrl"].as_str().filter(|u| u.starts_with("https://")).or(usual).ok_or("Daytona: its answer does not say where to start the runner")?.trim_end_matches('/');
                // (Without a shell of its own around it, as its commands have none.)
                let v = self.ask(http, "POST", &format!("{base}/{id}/process/execute"), key, Some(json!({ "command": format!("bash -c {}", quoted(command)), "timeout": 60 }))).await?;
                match v["exitCode"].as_i64().unwrap_or(0) { 0 => Ok(()), c => failed(c, v["result"].as_str().unwrap_or_default()) }
            }
            Sandboxes::Freestyle => {
                let v = self.ask(http, "POST", &format!("{}/exec-await", self.at(key, Some(id))), key, Some(json!({ "command": command, "timeoutMs": 60_000 }))).await?;
                match v["statusCode"].as_i64().unwrap_or(0) { 0 => Ok(()), c => failed(c, v["stderr"].as_str().unwrap_or_default()) }
            }
            Sandboxes::Blaxel => {
                // (Asked of the machine itself, with the account's key: only where Blaxel's machines are.)
                let base = made["metadata"]["url"].as_str().filter(|u| url::Url::parse(u).is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some_and(|h| h.ends_with(".bl.run")))).ok_or("Blaxel: its answer does not say where to start the runner")?;
                let at = format!("{}/process", base.trim_end_matches('/'));
                // (A machine no one is connected to is paused within seconds, its job with it, but for a command that
                // keeps it awake: one that waits as long as the machine may live.)
                self.ask(http, "POST", &at, key, Some(json!({ "command": format!("sleep {seconds}"), "keepAlive": true, "timeout": seconds }))).await?;
                let v = self.ask(http, "POST", &at, key, Some(json!({ "command": format!("bash -c {}", quoted(command)), "waitForCompletion": true, "timeout": 60 }))).await?;
                match v["exitCode"].as_i64().unwrap_or(0) { 0 => Ok(()), c => failed(c, v["stderr"].as_str().unwrap_or_default()) }
            }
            // (Gaara's for a long one: over, here, once it has begun; the machine is awake as long as it goes on.)
            Sandboxes::Gaara => self.ask(http, "POST", &format!("{}/commands", self.at(key, Some(id))), key, Some(json!({ "command": ["bash", "-c", command], "command_id": "superci-runner", "root": true, "timeout": seconds.min(86_400) }))).await.map(|_| ()),
            // (Tensorlake answers once the command has begun; it is not waited for.)
            Sandboxes::Tensorlake => {
                let base = made["ingress_endpoint"].as_str().filter(|u| u.starts_with("https://")).map_or(format!("https://{id}.sandbox.tensorlake.ai"), |u| u.trim_end_matches('/').to_string());
                self.ask(http, "POST", &format!("{base}/api/v1/processes"), key, Some(json!({ "command": "bash", "args": ["-c", command] }))).await.map(|_| ())
            }
            Sandboxes::E2b => {
                let domain = made["domain"].as_str().unwrap_or("e2b.app");
                let body = framed(&json!({ "process": { "cmd": "/bin/bash", "args": ["-c", command] }, "stdin": false }));
                let mut r = Request::new("POST", &format!("https://49983-{id}.{domain}/process.Process/Start")).with_header("content-type", "application/connect+json").with_header("connect-protocol-version", "1")
                    .with_header("authorization", &format!("Basic {}", base64::engine::general_purpose::STANDARD.encode("root:"))).with_body(body);
                if let Some(t) = made["envdAccessToken"].as_str() { r = r.with_header("x-access-token", t) }
                let a = self.call(http, r, key).await?;
                match ended(&a.body)? { (0, _) => Ok(()), (c, said) => failed(c, &said) }
            }
        }
    }

    /// The machine asked for: what its provider answered, and what to keep it as once the runner is in it, where it was
    /// not kept yet. (Freestyle's alone: its own images have no runner, and fetching it for each job, some 140 MB, used up
    /// the free data of a month in about 200 jobs, 2026-12-24.) Its 400 is for a kept one that is not there.
    /// (Gaara's starts from what was kept there when its key was given, `gaara_kept`; with nothing kept, or a key that may
    /// not read it, from Gaara's own.)
    async fn asked_for(self, http: &dyn Http, key: &str, url: &str, mut body: Value) -> Result<(Value, Option<String>)> {
        if self == Sandboxes::Gaara {
            let mut from = body.clone();
            from["from_snapshot"] = GAARA_KEPT.into();
            return match self.ask(http, "POST", url, key, Some(from)).await {
                Err(e) if e.starts_with("Gaara Sandboxes: 404 ") || e.ends_with(NO_RIGHT) => self.ask(http, "POST", url, key, Some(body)).await,
                answered => answered,
            }.map(|made| (made, None))
        }
        if self != Sandboxes::Freestyle { return Ok((self.ask(http, "POST", url, key, Some(body)).await?, None)) }
        let own = body["snapshotId"].take();
        let slug = own.as_str().unwrap_or_default().replace("freestyle/", "superci-");
        body["snapshotId"] = slug.as_str().into();
        match self.ask(http, "POST", url, key, Some(body.clone())).await {
            Err(e) if e.starts_with("Freestyle: 400 ") => {}
            answered => return Ok((answered?, None)),
        }
        body["snapshotId"] = own;
        Ok((self.ask(http, "POST", url, key, Some(body)).await?, Some(slug)))
    }

    /// GitHub's runner fetched into a new machine of Freestyle's, and the machine kept as it then is, memory and disk, for
    /// the next jobs' to start from: before it is given its job, so nothing of the job, nor what its runner signs in with,
    /// is in what is kept. Whatever fails, the job runs there all the same: its start fetches what is missing. (Several
    /// jobs at once: the first one's is kept, the others' refused, as their name is taken.)
    async fn keep(self, http: &dyn Http, key: &str, id: &str, slug: &str) {
        let at = self.at(key, Some(id));
        let command = format!(r#"sudo=$([ "$(id -u)" = 0 ] || echo "sudo -n"); $sudo bash -c {}"#, quoted(READY));
        let ready = self.ask(http, "POST", &format!("{at}/exec-await"), key, Some(json!({ "command": command, "timeoutMs": 60_000 }))).await;
        // (No status: stopped at its time, half done.)
        if ready.is_ok_and(|v| v["statusCode"] == 0) {
            let _ = self.ask(http, "POST", &format!("{at}/snapshot"), key, Some(json!({ "slug": slug, "displayName": "SuperCI: GitHub's runner", "ttlSeconds": KEPT_SECONDS }))).await;
        }
    }

    /// Waits until a machine runs, by its provider's answers about it: the last one left in `made`.
    async fn up(self, http: &dyn Http, key: &str, made: &mut Value, id: &str, pause: impl AsyncFn(u64)) -> Result<()> {
        let mut asked = 0;
        while !self.runs(made)? {
            if asked == STARTS_WITHIN { return Err(format!("{}: the machine did not start in {STARTS_WITHIN} seconds", self.name())) }
            asked += 1;
            pause(1000).await;
            *made = self.ask(http, "GET", &self.at(key, Some(id)), key, None).await?;
        }
        Ok(())
    }

    /// Starts a job's machine and its runner; its id. A machine whose runner could not be started is deleted.
    pub async fn start(self, http: &dyn Http, key: &str, a: &Ask, timer: &dyn Timer) -> Result<String> {
        let (url, body) = self.made(key, a).map_err(|e| format!("{}: {e}", self.name()))?;
        let (mut made, keep_as) = self.asked_for(http, key, &url, body).await?;
        let id = self.id(&made)?;
        let started = async {
            self.up(http, key, &mut made, &id, async |ms| timer.pause(ms).await).await?;
            if let Some(slug) = &keep_as { self.keep(http, key, &id, slug).await }
            let command = if self == Sandboxes::Gaara { attached(&a.script) } else { detached(&a.script) };
            self.run(http, key, &made, &id, &command, a.minutes * 60).await
        }.await;
        match started {
            Ok(()) => Ok(id),
            Err(e) => match self.stop(http, key, &id).await { Ok(()) => Err(e), Err(left) => Err(format!("{e}; and it is still there: {left}")) },
        }
    }

    /// Starts the machine for `work` (a job's runner, or one that fails its job), named `name`, for `minutes`; its id.
    #[allow(clippy::too_many_arguments)]
    pub async fn start_work(self, http: &dyn Http, key: &str, name: &str, minutes: u32, size: Size, work: &Work, timer: &dyn Timer) -> Result<String> {
        let script = start_script(self, work, size)?;
        self.start(http, key, &Ask { name: name.into(), minutes, cpu: size.cpu, ram_gb: size.ram_gb, disk_gb: size.disk_gb, script }, timer).await
    }

    /// Deletes a machine; one already gone is as asked.
    pub async fn stop(self, http: &dyn Http, key: &str, id: &str) -> Result<()> {
        let id = id_of(&id.into())?;
        let a = http.send(self.request("DELETE", &self.at(key, Some(&id)), key, None)).await;
        if a.as_ref().is_ok_and(|a| a.status == 404) { return Ok(()) }
        self.answered(a, key).map(|_| ())
    }

    /// The machines SuperCI made there, whichever of its runners they are for. (Tensorlake keeps no mark on a machine
    /// without a name: every one in the project, with none.)
    pub async fn machines(self, http: &dyn Http, key: &str) -> Result<Vec<Machine>> {
        let (mut found, mut next) = (vec![], None::<String>);
        // (A hundred pages: more than any account's machines at once, and an end if a provider's pages have none.)
        for _ in 0..100 {
            let at = |base: &str, q: &str| format!("{base}?{q}{}", next.as_ref().map(|n| format!("&{}={}", match self { Sandboxes::E2b => "nextToken", Sandboxes::Freestyle => "offset", _ => "cursor" }, encoded(n))).unwrap_or_default());
            let url = match self { Sandboxes::E2b => at("https://api.e2b.app/v2/sandboxes", "limit=100"), Sandboxes::Gaara => at(&self.at(key, None), "label=superci"), _ => at(&self.at(key, None), "limit=100") };
            let a = self.call(http, self.request("GET", &url, key, None), key).await?;
            let v: Value = serde_json::from_slice(&a.body).map_err(|e| format!("{}: {e}", self.name()))?;
            let rows = match self { Sandboxes::Daytona => &v["items"], Sandboxes::E2b | Sandboxes::Blaxel => &v, Sandboxes::Freestyle => &v["vms"], Sandboxes::Gaara | Sandboxes::Tensorlake => &v["sandboxes"] }.as_array().cloned().unwrap_or_default();
            // (One Blaxel is deleting is listed for a while yet.)
            for r in rows.iter().filter(|r| self != Sandboxes::Blaxel || r["status"] != "DELETING") {
                let name = match self { Sandboxes::Daytona | Sandboxes::Gaara => &r["labels"], Sandboxes::Blaxel => &r["metadata"]["labels"], _ => &r["metadata"] }["superci"].as_str().map(str::to_string);
                if name.is_some() || self == Sandboxes::Tensorlake { found.push(Machine { id: self.id(r)?, name }) }
            }
            next = match self {
                Sandboxes::Daytona => v["nextCursor"].as_str().map(str::to_string),
                Sandboxes::E2b => a.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("x-next-token")).map(|(_, t)| t.clone()),
                Sandboxes::Freestyle => (rows.len() == 100).then(|| (next.as_ref().and_then(|n| n.parse::<usize>().ok()).unwrap_or(0) + 100).to_string()),
                Sandboxes::Blaxel | Sandboxes::Gaara => None,
                Sandboxes::Tensorlake => v["next_cursor"].as_str().or_else(|| v["cursor"].as_str()).map(str::to_string),
            }.filter(|n| !n.is_empty());
            if next.is_none() { break }
        }
        Ok(found)
    }
}

/// What a machine of Gaara's is asked for with.
// (Deleted with its files at its time. Its names are 40 characters at most. Without Gaara's sign-in, which its machines
// have unless told otherwise, and without the secrets its workspace keeps: a job is given neither. It pauses when idle,
// which is no matter: a command it was given, here the runner, keeps it awake.)
fn gaara_asked(name: &str, size: &str, seconds: u32) -> Value {
    json!({ "name": name[name.len().saturating_sub(40)..].trim_start_matches('-'), "size": size, "labels": { "superci": name }, "timeout": seconds, "internet": true, "gaara_sign_in": false, "secrets": [] })
}

/// How Gaara refuses what a key may not do.
const NO_RIGHT: &str = " (key_no_right)";

/// What is known once Gaara's machine for the runner was made: the account's plan, and whether its files are kept there
/// (a key for sandboxes alone may not keep any: each job's start then fetches what it needs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GaaraKept { pub plan: Option<String>, pub kept: bool }

/// Makes what Gaara's machines start from in the key's account (`GAARA_KEPT`), or makes it anew: a small machine with the
/// runner and the tools put in it, its files kept, the machine deleted. Some fifteen seconds.
pub async fn gaara_kept(http: &dyn Http, key: &str, pause: impl AsyncFn(u64)) -> Result<GaaraKept> {
    let g = Sandboxes::Gaara;
    let mut made = g.ask(http, "POST", &g.at(key, None), key, Some(gaara_asked("superci-runner", "small", 600))).await?;
    let id = g.id(&made)?;
    let plan = made["money"]["plan"]["id"].as_str().map(str::to_string);
    let kept = async {
        // (Whether the key may keep anything, before what is to be kept is made.)
        let had = match g.ask(http, "GET", GAARA_SNAPSHOTS, key, None).await { Err(e) if e.ends_with(NO_RIGHT) => return Ok(false), had => had? };
        g.up(http, key, &mut made, &id, &pause).await?;
        let at = format!("{}/commands", g.at(key, Some(&id)));
        g.ask(http, "POST", &at, key, Some(json!({ "command": ["bash", "-c", format!("exec >/tmp/superci.log 2>&1; {} && {RUNNER} && rm -rf /var/lib/apt/lists/* && sync", tools!())], "command_id": "superci-tools", "root": true, "timeout": 300 }))).await?;
        // (Each asking waits ten seconds there for it to end.)
        let mut ended = Value::Null;
        for _ in 0..30 {
            ended = g.ask(http, "GET", &format!("{at}/superci-tools?stdout=0&stderr=0&wait=10"), key, None).await?;
            if ended["state"] == "finished" { break }
            pause(1000).await;
        }
        if ended["exit_code"] != 0 { return Err(format!("{}: the tools for the runner were not installed ({})", g.name(), ended["end_reason"].as_str().unwrap_or("out of time"))) }
        // (A name is one's alone: the one before it goes first. Jobs started in between start from Gaara's own.)
        // (A key that may not delete it: it stays, and is started from as before.)
        match gaara_gone(http, key, &had).await { Err(e) if e.ends_with(NO_RIGHT) => return Ok(true), gone => gone? }
        match g.ask(http, "POST", &format!("{}/snapshots", g.at(key, Some(&id))), key, Some(json!({ "name": GAARA_KEPT }))).await { Err(e) if e.ends_with(NO_RIGHT) => Ok(false), kept => kept.map(|_| true) }
    }.await;
    // (Not deleted now, it is by its time.)
    let _ = g.stop(http, key, &id).await;
    kept.map(|kept| GaaraKept { plan, kept })
}

/// Deletes what was kept there (`gaara_kept`), where the key may: nothing of SuperCI's stays once its key goes.
pub async fn gaara_forgotten(http: &dyn Http, key: &str) -> Result<()> {
    let had = Sandboxes::Gaara.ask(http, "GET", GAARA_SNAPSHOTS, key, None).await?;
    gaara_gone(http, key, &had).await
}

/// Deletes SuperCI's own of the snapshots listed (`had`): the one of its name, where there is one.
async fn gaara_gone(http: &dyn Http, key: &str, had: &Value) -> Result<()> {
    let g = Sandboxes::Gaara;
    let Some(own) = had["snapshots"].as_array().and_then(|s| s.iter().find(|s| s["name"] == GAARA_KEPT)) else { return Ok(()) };
    let id = id_of(&own["id"]).map_err(|e| format!("{}: {e}", g.name()))?;
    g.ask(http, "DELETE", &format!("{GAARA_SNAPSHOTS}/{id}"), key, None).await.map(|_| ())
}

/// A message as E2B's machines take one (Connect's framing: a byte of flags, four of length, the message).
fn framed(v: &Value) -> Vec<u8> {
    let b = v.to_string().into_bytes();
    [&[0][..], &(b.len() as u32).to_be_bytes(), &b].concat()
}

/// How a command E2B ran ended: its exit code and what it said, from the messages of its answer. The last message (its
/// flag 2) has the error of a call that failed, though the answer's status says it did not.
fn ended(body: &[u8]) -> Result<(i64, String)> {
    let (mut rest, mut said, mut code) = (body, String::new(), None);
    while let Some((head, after)) = rest.split_first_chunk::<5>() {
        let n = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
        let Some(message) = after.get(..n) else { break };
        rest = &after[n..];
        let v: Value = serde_json::from_slice(message).map_err(|e| format!("E2B: {e}"))?;
        if let Some(e) = v["error"]["message"].as_str().or_else(|| v["error"]["code"].as_str()) { return Err(format!("E2B: {e}")) }
        for stream in ["stdout", "stderr"] {
            if let Some(d) = v["event"]["data"][stream].as_str().and_then(|d| base64::engine::general_purpose::STANDARD.decode(d).ok()) { said += &String::from_utf8_lossy(&d) }
        }
        // (An exit code of 0 is left out, as Protobuf's JSON leaves out every zero.)
        if v["event"]["end"].is_object() { code = Some(v["event"]["end"]["exitCode"].as_i64().unwrap_or(0)) }
    }
    code.map(|c| (c, said)).ok_or_else(|| "E2B: the command's end was not said".into())
}

/// Makes the templates E2B's machines start from in the team's account (Ubuntu 24.04 with what the runner's start
/// needs, one a size): asked once, and again to make them anew. Their builds go on there; each one's ids to ask about it
/// with (`e2b_template_ready`).
pub async fn e2b_templates(http: &dyn Http, key: &str) -> Result<Vec<(String, String)>> {
    let e2b = Sandboxes::E2b;
    let mut made = vec![];
    for (name, cpu, ram_gb, _) in E2B {
        let v = e2b.ask(http, "POST", "https://api.e2b.app/v3/templates", key, Some(json!({ "name": name, "cpuCount": cpu, "memoryMB": ram_gb * 1024 }))).await?;
        let (template, build) = (id_of(&v["templateID"])?, id_of(&v["buildID"])?);
        let r = e2b.request("POST", &format!("https://api.e2b.app/v2/templates/{template}/builds/{build}"), key, Some(json!({ "fromImage": "ubuntu:24.04", "steps": [{ "type": "RUN", "args": [format!("{PACKAGES} && {RUNNER}"), "root"] }] })));
        e2b.call(http, r, key).await?;
        made.push((template, build));
    }
    Ok(made)
}

/// Whether the template's build is done: not yet, or why it failed.
pub async fn e2b_template_ready(http: &dyn Http, key: &str, template: &str, build: &str) -> Result<bool> {
    let v = Sandboxes::E2b.ask(http, "GET", &format!("https://api.e2b.app/templates/{template}/builds/{build}/status"), key, None).await?;
    match v["status"].as_str() {
        Some("ready") => Ok(true),
        Some("error") => Err(format!("E2B: the template was not made: {}", v["reason"]["message"].as_str().unwrap_or("no reason given"))),
        _ => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A provider that gives these answers in turn, and keeps what it was asked. (Their shapes are from each provider's
    /// own API description, read 2026-12-22; not yet recorded from a real account.)
    struct Provider { answers: RefCell<Vec<Result<Response>>>, asked: RefCell<Vec<Request>> }
    #[async_trait::async_trait(?Send)]
    impl Http for Provider {
        async fn send(&self, r: Request) -> Result<Response> { self.asked.borrow_mut().push(r); self.answers.borrow_mut().remove(0) }
    }
    fn provider(answers: Vec<Result<Response>>) -> Provider { Provider { answers: answers.into(), asked: RefCell::default() } }
    fn ok(v: Value) -> Result<Response> { Ok(Response::json(&v)) }
    fn refused(status: u16, said: &str) -> Result<Response> { Ok(Response::new(status, "application/json", said.to_string())) }
    impl Provider {
        fn asked(&self) -> Vec<String> { self.asked.borrow().iter().map(|r| format!("{} {}", r.method, r.url)).collect() }
        fn body(&self, i: usize) -> Value { serde_json::from_slice(&self.asked.borrow()[i].body).unwrap() }
        fn header(&self, i: usize, k: &str) -> Option<String> { self.asked.borrow()[i].header(k).map(str::to_string) }
    }
    fn run<T>(f: impl std::future::Future<Output = T>) -> T { futures::executor::block_on(f) }
    struct AtOnce;
    #[async_trait::async_trait(?Send)]
    impl Timer for AtOnce { async fn wake_in(&self, _ms: u64) -> Result<()> { Ok(()) } }
    /// Each provider's own words for an account that runs no more now (as each refused one, 2026-12-24), and what is no
    /// such thing.
    #[test]
    fn a_full_account_is_told_from_a_machine_refused_for_itself() {
        let daytona = "Daytona: 400 Total memory limit exceeded. Maximum allowed: 10GiB.\nTo increase concurrency limits, upgrade your organization's Tier by visiting https://app.daytona.io/dashboard/limits.";
        assert_eq!(Sandboxes::Daytona.full(daytona).as_deref(), Some("Total memory limit exceeded. Maximum allowed: 10GiB."));
        assert_eq!(Sandboxes::E2b.full("E2B: 429 you have reached the maximum number of concurrent E2B sandboxes (10). If you need more, please visit 'https://e2b.dev/docs/billing'").as_deref(), Some("you have reached the maximum number of concurrent E2B sandboxes (10). If you need more, please visit 'https://e2b.dev/docs/billing'"));
        assert_eq!(Sandboxes::Freestyle.full("Freestyle: 429 Account resource limit exceeded").as_deref(), Some("Account resource limit exceeded"));
        let blaxel = "Blaxel: 429 Total ephemeral volume size across sandboxes would be 30720 MB (20480 MB in use + 10240 MB requested), exceeding the account quota of 20480 MB. Reduce the volume size, delete sandboxes that hold ephemeral volumes, or upgrade your tier";
        assert_eq!(Sandboxes::Blaxel.full(blaxel).map(|s| (s.len(), s.starts_with("Total ephemeral volume size across sandboxes would be 30720 MB"))), Some((160, true)));
        for (of, said) in [(Sandboxes::Daytona, "Daytona: 400 Invalid image"), (Sandboxes::Blaxel, "Blaxel: 400 Volume limit exceeded"), (Sandboxes::Freestyle, "Freestyle: 402 no credit left"),
            (Sandboxes::Freestyle, "Freestyle: 429 Cannot start this VM because the allowance for data_transfer has been used. Add a card to unlock the full Free allowance, wait for the allowance to reset, or upgrade to Hobby; then resume the VM manually."), (Sandboxes::Daytona, "Daytona did not answer"), (Sandboxes::E2b, "Daytona: 429 later")] {
            assert_eq!(of.full(said), None, "{said}");
        }
    }

    fn ask() -> Ask { Ask { name: "superci-abc-1".into(), minutes: 70, cpu: 2, ram_gb: 4, disk_gb: 8, script: "echo hello".into() } }
    fn start(s: Sandboxes, p: &Provider, a: &Ask) -> Result<String> { run(s.start(p, "k-secret", a, &AtOnce)) }
    /// E2B's answer to a command: each message framed, the last one with the flag that ends it.
    fn stream(messages: &[Value]) -> Result<Response> { Ok(Response::new(200, "application/connect+json", messages.iter().flat_map(framed).collect::<Vec<u8>>())) }

    /// Only an answer of success is one: a redirect, which no client here follows, is said as refused.
    #[test]
    fn an_answer_that_is_not_success_is_refused() {
        let listed = |status: u16| run(Sandboxes::Freestyle.machines(&provider(vec![refused(status, r#"{"vms":[],"message":"moved"}"#)]), "k-secret"));
        assert!(listed(299).is_ok_and(|m| m.is_empty()));
        assert!(listed(300).is_err_and(|e| e == "Freestyle: 300 moved"));
    }

    #[test]
    fn each_provider_is_known_by_its_word() {
        for (s, word, name, secret) in [(Sandboxes::Daytona, "daytona", "Daytona", "SANDBOX_KEY_DAYTONA"), (Sandboxes::E2b, "e2b", "E2B", "SANDBOX_KEY_E2B"), (Sandboxes::Freestyle, "freestyle", "Freestyle", "SANDBOX_KEY_FREESTYLE"), (Sandboxes::Blaxel, "blaxel", "Blaxel", "SANDBOX_KEY_BLAXEL"), (Sandboxes::Gaara, "gaara-sandboxes", "Gaara Sandboxes", "SANDBOX_KEY_GAARA")] {
            assert_eq!((Sandboxes::of(word), s.word(), s.name(), s.secret().as_str()), (Some(s), word, name, secret));
        }
        // (Beside Gaara's CI, a provider of its own word: this is its sandboxes' row, its key made at Gaara.)
        assert_eq!((Sandboxes::of("gaara"), Sandboxes::Gaara.provider_name(), Sandboxes::E2b.provider_name()), (None, "Gaara", "E2B"));
        // (Tensorlake's takes no key here, so no job goes there yet.)
        assert_eq!((Sandboxes::of("modal"), Sandboxes::of("tensorlake"), Sandboxes::Tensorlake.word(), Sandboxes::Tensorlake.name()), (None, None, "tensorlake", "Tensorlake"));
    }

    /// Every size a provider says it has starts a machine there, and no job is priced below the machine it gets.
    #[test]
    fn what_a_provider_can_run_is_what_it_starts() {
        let size = |cpu, ram_gb, disk_gb| Size { cpu, ram_gb, disk_gb, gpu: None };
        for s in [Sandboxes::Daytona, Sandboxes::E2b, Sandboxes::Freestyle, Sandboxes::Blaxel, Sandboxes::Gaara, Sandboxes::Tensorlake] {
            let c = s.capacity();
            for spec in ["superci".to_string(), format!("superci/cpu={}", c.max_cpu), format!("superci/cpu=1/ram={}", c.max_ram_gb), format!("superci/disk={}", c.max_disk_gb)] {
                let fit = c.fit(&crate::spec::Spec::parse(&spec, "superci").unwrap().unwrap()).unwrap();
                let got = s.sized(fit);
                assert!(got.cpu >= fit.cpu && got.ram_gb >= fit.ram_gb && got.disk_gb >= fit.disk_gb, "{spec}: {got:?}");
                assert!(s.made("k-secret", &Ask { cpu: got.cpu, ram_gb: got.ram_gb, disk_gb: got.disk_gb, ..ask() }).is_ok(), "{} {spec}", s.name());
            }
        }
        assert_eq!((Sandboxes::Daytona.sized(size(3, 4, 8)), Sandboxes::Freestyle.sized(size(2, 8, 16)), Sandboxes::E2b.sized(size(3, 4, 8))), (size(4, 8, 10), size(4, 8, 32), size(4, 8, 10)));
        assert_eq!((Sandboxes::E2b.longest_minutes(None), Sandboxes::E2b.longest_minutes(Some("pro")), Sandboxes::Daytona.longest_minutes(None)), (60, 1440, 1440));
        assert_eq!(KEYED.map(|s| s.at_once(None)), [5, 10, 10, 10, 10]);
        // (By the plan where the provider says it, and there alone.)
        assert_eq!(["free", "starter", "pro", "scale", "gold"].map(|p| Sandboxes::Gaara.at_once(Some(p))), [2, 60, 200, 625, 10]);
        assert_eq!(KEYED.map(|s| s.at_once(Some("pro"))), [5, 10, 10, 10, 200]);
        assert_eq!([None, Some("free"), Some("starter"), Some("pro"), Some("scale")].map(|p| Sandboxes::Gaara.longest_minutes(p)), [300, 300, 1440, 1440, 1440]);
        // What one costs an hour: Gaara's by the machine, at its sandboxes' prices and not its CI's; the others' by CPU and GB.
        let usd = |s, cpu, ram_gb| (crate::plane::sandbox_usd_per_hour(s, size(cpu, ram_gb, 8), 1_798_848_000_000) * 1e6).round() / 1e6;
        assert_eq!([usd(Sandboxes::Gaara, 2, 4), usd(Sandboxes::Gaara, 3, 4), usd(Sandboxes::Gaara, 8, 16), usd(Sandboxes::Freestyle, 2, 4)], [0.009, 0.018, 0.036, 0.13224]);
        let most = |s: Sandboxes, plan| { let c = s.capacity_on(plan); (c.max_cpu, c.max_ram_gb, c.max_disk_gb) };
        assert_eq!([None, Some("free"), Some("hobby"), Some("pro")].map(|p| most(Sandboxes::Freestyle, p)), [(4, 8, 32), (4, 8, 32), (8, 16, 64), (32, 64, 128)]);
        assert_eq!([None, Some("tier-0"), Some("tier-1")].map(|p| most(Sandboxes::Blaxel, p)), [(2, 4, 10), (2, 4, 10), (4, 8, 10)]);
        assert_eq!([None, Some("free"), Some("starter"), Some("pro"), Some("scale")].map(|p| most(Sandboxes::Gaara, p)), [(2, 4, 20), (2, 4, 20), (4, 8, 50), (8, 16, 100), (8, 16, 100)]);
        assert_eq!((most(Sandboxes::E2b, None), most(Sandboxes::Daytona, Some("pro"))), ((8, 8, 10), (4, 8, 10)));
    }

    /// The runner's start is a shell's (checked by one), its configuration one word whatever is in it.
    #[test]
    #[cfg(unix)]
    fn the_start_script_and_its_command_are_a_shells() {
        let size = Size { cpu: 2, ram_gb: 4, disk_gb: 8, gpu: None };
        let of = |work: Work| start_script(Sandboxes::E2b, &work, size);
        assert_eq!(of(Work::Image { order: "{}".into(), start: "true".into(), from: None }).unwrap_err(), "E2B runs no images made from a repository's folder");
        let job = of(Work::GitHub { jit: "ab'c$(x)".into(), check: None }).unwrap();
        assert!(job.contains(r"--jitconfig 'ab'\''c$(x)'") && job.contains("exec $on sudo -n -H -u runner env LANG=C.UTF-8 /home/runner/run.sh") && !job.contains("superci-hook") && !job.contains("dockerd"));
        let decoded = |script: &str, before: &str| { let b = script.lines().find(|l| l.contains(before)).unwrap().split_whitespace().nth(1).unwrap().to_string(); String::from_utf8(base64::engine::general_purpose::STANDARD.decode(b).unwrap()).unwrap() };
        assert!(decoded(&job, "-u runner bash").contains("machine='E2B, 2 CPU, 4 GB'"));
        // One that fails its job before any step, saying why; and one that asks first whether it may run the job.
        let why = base64::engine::general_purpose::STANDARD.encode("::error::no such machine");
        let fails = of(Work::Fail { jit: "j".into(), why: why.clone() }).unwrap();
        assert!(fails.contains("env LANG=C.UTF-8 ACTIONS_RUNNER_HOOK_JOB_STARTED=/opt/superci-hook.sh /home/runner/run.sh"));
        let ran = std::process::Command::new("bash").args(["-c", &decoded(&fails, "tee /opt/superci-hook.sh")]).output().unwrap();
        assert_eq!((ran.status.code(), String::from_utf8(ran.stdout).unwrap().as_str()), (Some(1), "::error::no such machine"));
        let asks = of(Work::GitHub { jit: "j".into(), check: Some("https://plane.example/check?t=1".into()) }).unwrap();
        assert!(decoded(&asks, "tee /opt/superci-hook.sh").contains("https://plane.example/check?t=1"));
        assert_eq!(of(Work::GitHub { jit: "j".into(), check: Some("http://x".into()) }), Err("invalid check address".into()));
        assert_eq!(of(Work::GitLab { url: "u".into(), token: "t".into() }), Err("E2B runs no GitLab jobs yet".into()));
        assert_eq!(of(Work::Gitea { runner: "{}".into(), check: None }), Err("E2B runs no Gitea jobs yet".into()));
        // (Work it cannot start a runner for: no machine is made.)
        let p = provider(vec![]);
        assert_eq!(run(Sandboxes::E2b.start_work(&p, "k", "n", 10, size, &Work::GitHub { jit: "j".into(), check: Some("http://x".into()) }, &AtOnce)), Err("invalid check address".into()));
        assert!(p.asked().is_empty());
        // Daytona's: Docker's daemon started, before the runner's user is put in its group.
        let daytona = start_script(Sandboxes::Daytona, &Work::GitHub { jit: "j".into(), check: None }, size).unwrap();
        assert!(daytona.find("nohup dockerd").unwrap() < daytona.find("usermod -aG docker").unwrap());
        // Blaxel's: the runner's folder on its disk before anything is put there; its image has Docker.
        // Gaara's: what packs a cache put in beside the runner where it is missing, and there before the job begins; its
        // name one it finds, and as many open files as GitHub's own.
        let gaara = start_script(Sandboxes::Gaara, &Work::GitHub { jit: "j".into(), check: None }, size).unwrap();
        let at = |s: &str| gaara.find(s).unwrap_or_else(|| panic!("no {s} in {gaara}"));
        assert!(at("command -v zstd") < at("v=$(curl") && at("installdependencies.sh") < at("\nwait\n") && at("\nwait\n") < at("run.sh --jitconfig"), "{gaara}");
        assert!(gaara.contains("127.0.1.1 $(hostname)") && gaara.contains("runner - nofile 65536") && !daytona.contains("nofile") && !daytona.contains("\nwait\n"));
        #[cfg(unix)]
        assert!(std::process::Command::new("bash").args(["-n", "-c", &gaara]).status().unwrap().success());
        let blaxel = start_script(Sandboxes::Blaxel, &Work::GitHub { jit: "j".into(), check: None }, size).unwrap();
        assert!(blaxel.find("mount --bind /runner/home /home/runner").unwrap() < blaxel.find("run.sh").unwrap() && blaxel.contains("$sudo hostname superci && ") && !blaxel.contains("dockerd"));
        for text in [job.clone(), daytona, blaxel, fails, asks, detached(&job)] { assert!(std::process::Command::new("bash").args(["-n", "-c", &text]).status().unwrap().success()) }
        let sent = detached("echo hello");
        assert!(sent.contains("ZWNobyBoZWxsbw==") && sent.contains("setsid nohup"));
    }

    /// A machine fetches GitHub's runner only when its image has none, or an older one than GitHub's newest (what it needs
    /// installed only where some of it is missing); GitHub not saying which is newest, the image's is used.
    #[test]
    #[cfg(unix)]
    fn a_machine_whose_image_has_the_newest_runner_fetches_none() {
        let size = Size { cpu: 2, ram_gb: 4, disk_gb: 8, gpu: None };
        let script = start_script(Sandboxes::E2b, &Work::GitHub { jit: "j".into(), check: None }, size).unwrap();
        let part = &script[script.find("v=$(curl").unwrap()..script.find("echo cm9vd").unwrap()];
        let all = "libicuuc.so.74 libssl.so.3 libkrb5.so.3 libz.so.1";
        let did = |newest: &str, has: Option<&str>, libraries: &str| {
            let dir = std::env::temp_dir().join(format!("superci-runner-ready-{}-{newest}-{}", std::process::id(), has.unwrap_or("none")));
            std::fs::create_dir_all(&dir).unwrap();
            let at = dir.join("superci-runner");
            if let Some(v) = has { std::fs::write(&at, format!("{v}\n")).unwrap() }
            // (What it calls, saying so in place of doing it.)
            let log = dir.join("log");
            std::fs::write(&log, "").unwrap();
            let calls = format!(r#"set -e; log={}; sudo=said; said() {{ case "$1" in *installdependencies.sh) echo installs >>"$log" ;; *) echo "$1" >>"$log" ;; esac; cat >/dev/null; }}
curl() {{ case "$1" in -fsSI) [ -z "{newest}" ] || printf 'Location: https://github.com/actions/runner/releases/tag/v{newest}\r\n' ;; *) echo "fetch ${{2##*/}}" >>"$log" ;; esac; }}
ldconfig() {{ printf '\t%s (libc6) => /lib\n' {libraries}; }}
command() {{ echo ldconfig; }}
"#, quoted(log.to_str().unwrap()));
            let ran = std::process::Command::new("bash").args(["-c", &format!("{calls}{}", part.replace("/opt/superci-runner", at.to_str().unwrap()))]).stdin(std::process::Stdio::null()).output().unwrap();
            let said = std::fs::read_to_string(&log).unwrap();
            std::fs::remove_dir_all(&dir).unwrap();
            assert!(ran.status.success(), "{said}{}", String::from_utf8_lossy(&ran.stderr));
            // (Fetched and unpacked side by side: in either order.)
            let mut did: Vec<String> = said.lines().map(|l| l.replace("-arm64-", "-x64-")).collect();
            did.sort();
            did
        };
        assert_eq!(did("2.340.0", Some("2.340.0"), all), Vec::<String>::new());
        assert_eq!(did("", Some("2.340.0"), all), Vec::<String>::new());
        assert_eq!(did("2.341.0", Some("2.340.0"), all), ["chown", "fetch actions-runner-linux-x64-2.341.0.tar.gz", "tar"]);
        // One whose image has what the runner needs, as Blaxel's and Freestyle's: the runner fetched, nothing installed.
        assert_eq!(did("2.341.0", None, all), ["chown", "fetch actions-runner-linux-x64-2.341.0.tar.gz", "tar"]);
        // Any of it missing: installed.
        assert_eq!(did("2.341.0", None, "libssl.so.3"), ["chown", "fetch actions-runner-linux-x64-2.341.0.tar.gz", "installs", "tar"]);
        for l in all.split(' ') { assert_eq!(did("2.340.0", Some("2.340.0"), &all.replace(l, "libother.so")), ["installs"], "{l}") }
        // Both images are made with it, its version kept where the start looks for it.
        assert!(RUNNER.ends_with(r#"echo "$v" > /opt/superci-runner"#) && script.contains("cat /opt/superci-runner "));
        assert!(std::process::Command::new("bash").args(["-n", "-c", RUNNER]).status().unwrap().success());
    }

    #[test]
    fn daytona_starts_the_least_ubuntu_that_fits_once_it_runs() {
        let p = provider(vec![ok(json!({ "id": "sb-1", "state": "pending_build", "toolboxProxyUrl": "https://proxy.eu.daytona.io/toolbox/" })), ok(json!({ "id": "sb-1", "state": "started", "toolboxProxyUrl": "https://proxy.eu.daytona.io/toolbox/" })), ok(json!({ "exitCode": 0, "result": "" }))]);
        assert_eq!(start(Sandboxes::Daytona, &p, &ask()).unwrap(), "sb-1");
        assert_eq!(p.asked(), ["POST https://app.daytona.io/api/sandbox", "GET https://app.daytona.io/api/sandbox/sb-1", "POST https://proxy.eu.daytona.io/toolbox/sb-1/process/execute"]);
        let ubuntu = format!("FROM ubuntu:24.04\nRUN {PACKAGES} && {RUNNER} && rm -rf /var/lib/apt/lists/*\n");
        assert_eq!(p.body(0), json!({ "name": "superci-abc-1", "buildInfo": { "dockerfileContent": ubuntu }, "cpu": 2, "memory": 4, "disk": 8, "labels": { "superci": "superci-abc-1" }, "autoStopInterval": 0, "autoDeleteInterval": 0, "ttlMinutes": 70 }));
        assert_eq!((p.header(0, "authorization").as_deref(), p.body(2)["timeout"].as_u64()), (Some("Bearer k-secret"), Some(60)));
        assert!(p.body(2)["command"].as_str().unwrap().starts_with("bash -c '"));
        // A refusal is the answer.
        let p = provider(vec![refused(403, r#"{"message":"Total CPU limit exceeded"}"#)]);
        assert_eq!((start(Sandboxes::Daytona, &p, &ask()), p.asked().len()), (Err("Daytona: 403 Total CPU limit exceeded".into()), 1));
        // More than its smallest: the next; more than its largest: refused before anything is asked.
        let p = provider(vec![ok(json!({ "id": "sb-2" })), ok(json!({}))]);
        assert_eq!(start(Sandboxes::Daytona, &p, &Ask { ram_gb: 8, ..ask() }).unwrap(), "sb-2");
        assert_eq!((["cpu", "memory", "disk"].map(|k| p.body(0)[k].as_u64()), p.asked()[1].as_str()), ([Some(4), Some(8), Some(10)], "POST https://proxy.app.daytona.io/toolbox/sb-2/process/execute"));
        for a in [Ask { cpu: 8, ..ask() }, Ask { ram_gb: 16, ..ask() }, Ask { disk_gb: 40, ..ask() }] {
            let p = provider(vec![]);
            assert!(start(Sandboxes::Daytona, &p, &a).unwrap_err().starts_with("Daytona: no machine of ") && p.asked().is_empty());
        }
    }

    /// A key from another address of Daytona's: every call goes there, the key alone in its header, and nowhere else.
    #[test]
    fn a_daytona_key_goes_only_to_the_address_it_came_with() {
        let of = |address: &str| Sandboxes::Daytona.kept("k-secret", address);
        for usual in ["", " ", DAYTONA_API, "https://app.daytona.io/api/"] { assert_eq!(of(usual).as_deref(), Some("k-secret"), "{usual}") }
        let own = of(" https://daytona.acme.dev/api/ ").unwrap();
        assert_eq!((own.as_str(), Sandboxes::Daytona.address(&own), Sandboxes::Daytona.address("k-secret")), ("k-secret https://daytona.acme.dev/api", Some("https://daytona.acme.dev/api"), None));
        let long = format!("https://daytona.acme.dev/{}", "a".repeat(200));
        for no in ["http://daytona.acme.dev/api", "daytona.acme.dev", "https://me@daytona.acme.dev", "https://:pw@daytona.acme.dev", "https://daytona.acme.dev/api?a=1", "https://daytona.acme.dev/#a", "https://daytona.acme.dev/a b", &long] { assert_eq!(of(no), None, "{no}") }
        assert_eq!((Sandboxes::E2b.kept("k", ""), Sandboxes::E2b.kept("k", DAYTONA_API)), (Some("k".into()), None));
        let from = |p: &Provider| run(Sandboxes::Daytona.start(p, &own, &ask(), &AtOnce));
        let p = provider(vec![ok(json!({ "id": "sb-1", "state": "starting" })), ok(json!({ "id": "sb-1", "state": "started", "toolboxProxyUrl": "https://proxy.acme.dev/toolbox" })), ok(json!({}))]);
        assert_eq!(from(&p).unwrap(), "sb-1");
        assert_eq!(p.asked(), ["POST https://daytona.acme.dev/api/sandbox", "GET https://daytona.acme.dev/api/sandbox/sb-1", "POST https://proxy.acme.dev/toolbox/sb-1/process/execute"]);
        assert_eq!([0, 1, 2].map(|i| p.header(i, "authorization")), [(); 3].map(|_| Some("Bearer k-secret".to_string())));
        // Not said where a command goes there: not sent to the usual one, and the machine deleted.
        let p = provider(vec![ok(json!({ "id": "sb-2" })), ok(json!({}))]);
        assert_eq!(from(&p).unwrap_err(), "Daytona: its answer does not say where to start the runner");
        assert_eq!(p.asked()[1], "DELETE https://daytona.acme.dev/api/sandbox/sb-2");
        // Refused: the key not in what is said.
        let p = provider(vec![refused(401, r#"{"message":"no such key k-secret"}"#)]);
        assert_eq!(run(Sandboxes::Daytona.machines(&p, &own)).err().as_deref(), Some("Daytona: 401 no such key …"));
        assert_eq!(p.asked(), ["GET https://daytona.acme.dev/api/sandbox?limit=100"]);
    }

    #[test]
    fn freestyle_starts_an_ubuntu_that_reaches_the_internet_and_ends_by_its_time() {
        let p = provider(vec![ok(json!({ "id": "vm1", "state": "running" })), ok(json!({ "statusCode": 0 }))]);
        assert_eq!(start(Sandboxes::Freestyle, &p, &Ask { cpu: 8, ..ask() }).unwrap(), "vm1");
        assert_eq!(p.asked(), ["POST https://api.freestyle.sh/v5/vms", "POST https://api.freestyle.sh/v5/vms/vm1/exec-await"]);
        assert_eq!(p.body(0), json!({ "displayName": "superci-abc-1", "snapshotId": "superci-ubuntu-lg", "metadata": { "superci": "superci-abc-1" }, "ttlSeconds": 4200, "idleTimeoutSeconds": -1, "autoDeleteSeconds": 0,
            "firewall": { "rules": [{ "action": "allow", "source": {}, "destination": { "public": true } }] } }));
        // A command that fails: said with its words, and the machine deleted.
        let p = provider(vec![ok(json!({ "id": "vm1" })), ok(json!({ "statusCode": 127, "stderr": "no setsid\n" })), ok(json!({}))]);
        assert_eq!(start(Sandboxes::Freestyle, &p, &ask()).unwrap_err(), "Freestyle: the runner did not start (exit 127) no setsid");
        assert_eq!(p.asked()[2], "DELETE https://api.freestyle.sh/v5/vms/vm1");
    }

    #[test]
    fn freestyles_first_machine_is_kept_with_the_runner_in_it_before_it_has_its_job() {
        let vm = "https://api.freestyle.sh/v5/vms";
        let (none, made, done) = (|| refused(400, r#"{"message":"snapshot does not exist"}"#), || ok(json!({ "id": "vm1", "state": "running" })), || ok(json!({ "statusCode": 0 })));
        let all = ["", "", "/vm1/exec-await", "/vm1/snapshot", "/vm1/exec-await"].map(|p| format!("POST {vm}{p}"));
        let p = provider(vec![none(), made(), done(), ok(json!({ "snapshotId": "sh-1" })), done()]);
        assert_eq!(start(Sandboxes::Freestyle, &p, &ask()).unwrap(), "vm1");
        assert_eq!(p.asked(), all);
        // Asked again for its own image, the same in all else; the job only in the last call, after it is kept.
        assert_eq!([p.body(0), p.body(1)].map(|b| b["snapshotId"].clone()), ["superci-ubuntu-sm", "freestyle/ubuntu-sm"]);
        let but = |mut b: Value| { b["snapshotId"].take(); b };
        assert_eq!(but(p.body(0)), but(p.body(1)));
        assert_eq!(p.body(2), json!({ "command": format!(r#"sudo=$([ "$(id -u)" = 0 ] || echo "sudo -n"); $sudo bash -c {}"#, quoted(READY)), "timeoutMs": 60000 }));
        assert_eq!(p.body(3), json!({ "slug": "superci-ubuntu-sm", "displayName": "SuperCI: GitHub's runner", "ttlSeconds": 86400 }));
        assert_eq!(p.body(4)["command"], detached("echo hello"));
        // Its name taken by another job's: this one goes on. The runner not fetched, or not in time: nothing kept.
        let p = provider(vec![none(), made(), done(), refused(409, "{}"), done()]);
        assert_eq!((start(Sandboxes::Freestyle, &p, &ask()).unwrap(), p.asked().len()), ("vm1".into(), 5));
        for not in [ok(json!({ "statusCode": 22 })), ok(json!({ "statusCode": null })), Err("offline".into())] {
            let p = provider(vec![none(), made(), not, done()]);
            assert_eq!((start(Sandboxes::Freestyle, &p, &ask()).unwrap(), p.asked()), ("vm1".into(), [&all[0], &all[1], &all[2], &all[4]].map(String::clone).to_vec()));
        }
        // Refused for anything else, or refused its own image too: that is the answer.
        let p = provider(vec![refused(429, r#"{"message":"Account resource limit exceeded"}"#)]);
        assert_eq!((start(Sandboxes::Freestyle, &p, &ask()), p.asked().len()), (Err("Freestyle: 429 Account resource limit exceeded".into()), 1));
        let p = provider(vec![none(), refused(400, r#"{"message":"bad metadata"}"#)]);
        assert_eq!((start(Sandboxes::Freestyle, &p, &ask()), p.asked().len()), (Err("Freestyle: 400 bad metadata".into()), 2));
    }

    #[test]
    #[cfg(unix)]
    fn a_kept_machine_has_the_newest_runner_and_its_version_only_once_it_is_whole() {
        let ready = |newest: &str, user: bool| {
            let dir = std::env::temp_dir().join(format!("superci-kept-{}-{newest}-{user}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let (at, log) = (dir.join("version"), dir.join("log"));
            std::fs::write(&log, "").unwrap();
            // (What it calls, saying so in place of doing it.)
            let calls = format!(r#"log={}; for c in useradd tar rm chown; do eval "$c() {{ echo $c >>\"\$log\"; }}"; done
id() {{ {user}; }}
curl() {{ case "$1" in -fsSI) printf 'Location: https://github.com/actions/runner/releases/tag/v{newest}\r\n' ;; *) echo "fetch ${{4##*/}}" >>"$log"; [ -n "{newest}" ] ;; esac; }}
"#, quoted(log.to_str().unwrap()));
            let ran = std::process::Command::new("bash").args(["-c", &format!("{calls}{}", READY.replace("/opt/superci-runner", at.to_str().unwrap()))]).status().unwrap();
            let said = std::fs::read_to_string(&log).unwrap().replace("-arm64-", "-x64-");
            let version = std::fs::read_to_string(&at).ok();
            std::fs::remove_dir_all(&dir).unwrap();
            (ran.success(), said.lines().map(str::to_string).collect::<Vec<_>>(), version)
        };
        let all = ["useradd", "fetch actions-runner-linux-x64-2.341.0.tar.gz", "tar", "rm", "chown"];
        assert_eq!(ready("2.341.0", false), (true, all.map(String::from).to_vec(), Some("2.341.0\n".into())));
        assert_eq!(ready("2.341.0", true), (true, all[1..].iter().map(|s| s.to_string()).collect(), Some("2.341.0\n".into())));
        // GitHub did not say which is the newest: nothing is said to be there.
        assert_eq!(ready("", true), (false, vec!["fetch actions-runner-linux-x64-.tar.gz".into()], None));
    }

    /// (Its answers as a real account gave them, 2026-12-23.)
    #[test]
    fn blaxel_starts_its_runner_image_and_keeps_it_awake() {
        let made = |url: Value| ok(json!({ "metadata": { "name": "superci-abc-1", "labels": { "superci": "superci-abc-1" }, "url": url }, "status": "DEPLOYED", "state": "STANDBY" }));
        let at = "https://sbx-superci-abc-1-uwdvpa.us-pdx-1.bl.run";
        let p = provider(vec![made(json!(at)), ok(json!({ "status": "running" })), ok(json!({ "status": "completed", "exitCode": 0 }))]);
        assert_eq!(start(Sandboxes::Blaxel, &p, &ask()).unwrap(), "superci-abc-1");
        assert_eq!(p.asked(), ["POST https://api.blaxel.ai/v0/sandboxes".to_string(), format!("POST {at}/process"), format!("POST {at}/process")]);
        assert_eq!(p.body(0), json!({ "metadata": { "name": "superci-abc-1", "labels": { "superci": "superci-abc-1" } }, "spec": {
            "runtime": { "image": "blaxel/github-runner:latest", "memory": 4096, "ttl": "70m", "extraArgs": { "iptables": "enabled" } },
            "volumes": [{ "name": "work", "mountPath": "/runner", "type": "ephemeral", "sizeMb": 10240 }] } }));
        assert_eq!((p.header(0, "authorization").as_deref(), p.header(0, "blaxel-version").as_deref()), (Some("Bearer k-secret"), Some("2026-04-16")));
        assert_eq!(p.body(1), json!({ "command": "sleep 4200", "keepAlive": true, "timeout": 4200 }));
        assert!(p.body(2)["command"].as_str().unwrap().starts_with("bash -c '") && p.body(2)["waitForCompletion"] == true);
        // Its least time is five minutes.
        let p = provider(vec![refused(400, r#"{"message":"Ephemeral volume 'work' is too large"}"#)]);
        assert_eq!(start(Sandboxes::Blaxel, &p, &Ask { minutes: 1, cpu: 4, ..ask() }).unwrap_err(), "Blaxel: 400 Ephemeral volume 'work' is too large");
        assert_eq!((p.body(0)["spec"]["runtime"]["ttl"].as_str(), p.body(0)["spec"]["runtime"]["memory"].as_u64()), (Some("5m"), Some(8192)));
        // More than its largest: refused before anything is asked.
        let p = provider(vec![]);
        assert!(start(Sandboxes::Blaxel, &p, &Ask { cpu: 8, ..ask() }).unwrap_err().starts_with("Blaxel: no machine of 8 CPU") && p.asked().is_empty());
        // A machine said to be anywhere but at Blaxel's is not sent the key, and is deleted.
        for url in [json!(null), json!("not an address"), json!("data:x"), json!("http://a.bl.run"), json!("https://a.bl.run.elsewhere.dev")] {
            let p = provider(vec![made(url), ok(json!({}))]);
            assert_eq!(start(Sandboxes::Blaxel, &p, &ask()).unwrap_err(), "Blaxel: its answer does not say where to start the runner");
            assert_eq!(p.asked()[1..], ["DELETE https://api.blaxel.ai/v0/sandboxes/superci-abc-1"]);
        }
        // It could not be kept awake, its command failed, or it was never made: said.
        let p = provider(vec![made(json!(at)), refused(500, r#"{"message":"busy"}"#), ok(json!({}))]);
        assert_eq!(start(Sandboxes::Blaxel, &p, &ask()).unwrap_err(), "Blaxel: 500 busy");
        let p = provider(vec![made(json!(at)), ok(json!({})), refused(502, "gone"), ok(json!({}))]);
        assert_eq!(start(Sandboxes::Blaxel, &p, &ask()).unwrap_err(), "Blaxel: 502 gone");
        let p = provider(vec![made(json!(at)), ok(json!({})), ok(json!({ "exitCode": 1, "stderr": "no setsid\n" })), ok(json!({}))]);
        assert_eq!(start(Sandboxes::Blaxel, &p, &ask()).unwrap_err(), "Blaxel: the runner did not start (exit 1) no setsid");
        // A name longer than Blaxel takes: its end, the whole of it kept in the label it is found by.
        for (runner, made) in [("a-ci-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "a-ci-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"), ("superci-benchmarks-em8uqfklv5o4-159452214032-1a2b3c", "perci-benchmarks-em8uqfklv5o4-159452214032-1a2b3c"), ("acme-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")] {
            let (_, body) = Sandboxes::Blaxel.made("k", &Ask { name: runner.into(), ..ask() }).unwrap();
            assert_eq!(body["metadata"], json!({ "name": made, "labels": { "superci": runner } }));
        }
        let p = provider(vec![ok(json!({ "metadata": { "name": "superci-abc-1" }, "status": "FAILED" })), ok(json!({}))]);
        assert_eq!(start(Sandboxes::Blaxel, &p, &ask()).unwrap_err(), "Blaxel: the machine did not start (FAILED)");
        // Listed without those it is deleting.
        let row = |name: &str, status: &str| json!({ "metadata": { "name": name, "labels": { "superci": name } }, "status": status });
        let p = provider(vec![ok(json!([row("a", "DEPLOYED"), row("b", "DELETING"), { "metadata": { "name": "c" }, "status": "DEPLOYED" }]))]);
        assert_eq!(run(Sandboxes::Blaxel.machines(&p, "k")).unwrap(), [Machine { id: "a".into(), name: Some("a".into()) }]);
        assert_eq!(p.asked().len(), 1);
    }

    /// (Its answers as a real account gave them, 2027-01-02.)
    #[test]
    fn gaara_starts_from_what_was_kept_and_else_from_its_own() {
        let all = "https://app.gaara.sh/v1/sandboxes";
        let (made, began) = (|state: &str| ok(json!({ "id": "7a31d718-be60-4738-905f-bae484999ef6", "state": state, "money": { "plan": { "id": "pro" } } })), || Ok(Response::new(202, "application/json", r#"{"command_id":"superci-runner","state":"running"}"#)));
        let id = "7a31d718-be60-4738-905f-bae484999ef6";
        let none = || refused(404, r#"{"code":"not_found","error":"Not found"}"#);
        let no_right = || refused(403, r#"{"code":"key_no_right","error":"This API key isn't allowed to do that."}"#);
        let p = provider(vec![made("starting"), made("running"), began()]);
        assert_eq!(start(Sandboxes::Gaara, &p, &ask()).unwrap(), id);
        assert_eq!(p.asked(), [format!("POST {all}"), format!("GET {all}/{id}"), format!("POST {all}/{id}/commands")]);
        // No secret of the workspace's and no sign-in of Gaara's in it, and gone with its files at its time.
        assert_eq!(p.body(0), json!({ "name": "superci-abc-1", "size": "small", "from_snapshot": "superci-runner", "labels": { "superci": "superci-abc-1" }, "timeout": 4200, "internet": true, "gaara_sign_in": false, "secrets": [] }));
        // The runner is the command itself, as long as its job goes on: what keeps the machine awake.
        assert_eq!(p.body(2), json!({ "command": ["bash", "-c", attached("echo hello")], "command_id": "superci-runner", "root": true, "timeout": 4200 }));
        assert_eq!(p.header(0, "authorization").as_deref(), Some("Bearer k-secret"));
        // Nothing kept, or a key that may not read it: the same machine from Gaara's own, in one more call.
        for refusal in [none(), no_right()] {
            let p = provider(vec![refusal, made("running"), began()]);
            assert_eq!(start(Sandboxes::Gaara, &p, &ask()).unwrap(), id);
            let mut from = p.body(0);
            from.as_object_mut().unwrap().remove("from_snapshot");
            assert_eq!((p.body(1), p.asked().len()), (from, 3));
        }
        // Refused for anything else: that is the answer, with Gaara's own word for it; an account that runs no more is told by it.
        let p = provider(vec![refused(409, r#"{"code":"running_limit","error":"Free has 2 sandboxes. Delete one first, or pick a plan. You weren't charged."}"#)]);
        let e = start(Sandboxes::Gaara, &p, &ask()).unwrap_err();
        assert_eq!((e.as_str(), p.asked().len()), ("Gaara Sandboxes: 409 Free has 2 sandboxes. Delete one first, or pick a plan. You weren't charged. (running_limit)", 1));
        assert_eq!(Sandboxes::Gaara.full(&e).as_deref(), Some("Free has 2 sandboxes. Delete one first, or pick a plan. You weren't charged."));
        assert_eq!(Sandboxes::Gaara.full("Gaara Sandboxes: 429 Your plan starts up to 45 sandboxes in a minute. (too_many_requests)").as_deref(), Some("Your plan starts up to 45 sandboxes in a minute."));
        for not in ["Gaara Sandboxes: 402 Today's 5 free hours are used up. (free_hours_used)", "Gaara Sandboxes: 503 All servers are full right now. (server_busy)", "Gaara Sandboxes: 500 no code", "Gaara Sandboxes: gone"] { assert_eq!(Sandboxes::Gaara.full(not), None, "{not}") }
        // Paused or deleted before it began, or never begun: said, and deleted.
        for state in ["paused", "deleted"] {
            let p = provider(vec![made(state), ok(json!({ "ok": true }))]);
            assert_eq!(start(Sandboxes::Gaara, &p, &ask()).unwrap_err(), format!("Gaara Sandboxes: the machine did not start ({state})"));
            assert_eq!(p.asked()[1], format!("DELETE {all}/{id}"));
        }
        let p = provider(vec![made("running"), refused(422, r#"{"code":"not_supported","error":"This sandbox can't do that yet."}"#), ok(json!({ "ok": true }))]);
        assert_eq!(start(Sandboxes::Gaara, &p, &ask()).unwrap_err(), "Gaara Sandboxes: 422 This sandbox can't do that yet. (not_supported)");
        // A larger job's, and a name longer than Gaara takes: its end, the whole of it in the label it is found by.
        let long = "superci-benchmarks-em8uqfklv5o4-159452214032-1a2b3c";
        let (_, body) = Sandboxes::Gaara.made("k", &Ask { name: long.into(), cpu: 8, minutes: 3000, ..ask() }).unwrap();
        assert_eq!((body["size"].as_str(), body["name"].as_str(), body["labels"]["superci"].as_str()), (Some("large"), Some("chmarks-em8uqfklv5o4-159452214032-1a2b3c"), Some(long)));
        // Listed by that label, every one in one answer.
        let p = provider(vec![ok(json!({ "sandboxes": [{ "id": "a", "state": "running", "labels": { "superci": "superci-abc-1" } }, { "id": "b", "state": "running", "labels": {} }] }))]);
        assert_eq!(run(Sandboxes::Gaara.machines(&p, "k")).unwrap(), [Machine { id: "a".into(), name: Some("superci-abc-1".into()) }]);
        assert_eq!(p.asked(), [format!("GET {all}?label=superci")]);
    }

    /// What its machines start from, made when its key is given, in whatever state the account is; and every way it can
    /// fail, the machine it was made in deleted each time.
    #[test]
    fn gaara_keeps_a_machines_files_with_the_runner_in_them() {
        let (all, snaps) = ("https://app.gaara.sh/v1/sandboxes", "https://app.gaara.sh/v1/snapshots");
        let made = || ok(json!({ "id": "vm1", "state": "running", "money": { "plan": { "id": "pro" } } }));
        let had = |v: Value| ok(json!({ "snapshots": v }));
        let done = || ok(json!({ "state": "finished", "exit_code": 0, "end_reason": "exited" }));
        let (fine, no_right, busy) = (|| ok(json!({ "ok": true })), || refused(403, r#"{"code":"key_no_right","error":"no"}"#), || refused(503, r#"{"code":"server_busy","error":"busy"}"#));
        let kept = |answers| { let p = provider(answers); (run(gaara_kept(&p, "k-secret", async |_| ())), p) };
        let old = || had(json!([{ "id": "snap_1", "name": "before-edit" }, { "id": "snap_2", "name": "superci-runner" }]));
        let (got, p) = kept(vec![made(), old(), fine(), ok(json!({ "state": "running" })), done(), fine(), fine(), fine()]);
        assert_eq!(got, Ok(GaaraKept { plan: Some("pro".into()), kept: true }));
        let asked = format!("GET {all}/vm1/commands/superci-tools?stdout=0&stderr=0&wait=10");
        assert_eq!(p.asked(), [format!("POST {all}"), format!("GET {snaps}"), format!("POST {all}/vm1/commands"), asked.clone(), asked, format!("DELETE {snaps}/snap_2"), format!("POST {all}/vm1/snapshots"), format!("DELETE {all}/vm1")]);
        // (From Gaara's own, never from the one before; the person's own snapshots are theirs.)
        assert!(p.body(0)["from_snapshot"].is_null() && p.body(0)["size"] == "small" && p.body(6) == json!({ "name": "superci-runner" }), "{}", p.body(0));
        let tools = p.body(2)["command"][2].as_str().unwrap().to_string();
        assert!(tools.contains(RUNNER) && tools.contains("zstd") && !tools.contains("docker") && PACKAGES.contains("docker.io"), "{tools}");
        #[cfg(unix)]
        assert!(std::process::Command::new("bash").args(["-n", "-c", &tools]).status().unwrap().success());
        // A key that may keep nothing (for sandboxes alone), or may not take the old one's place: known, and no fault.
        let (got, p) = kept(vec![made(), no_right(), fine()]);
        assert_eq!((got.unwrap().kept, p.asked().len()), (false, 3));
        assert!(!kept(vec![made(), had(json!([])), fine(), done(), no_right(), fine()]).0.unwrap().kept);
        assert!(kept(vec![made(), old(), fine(), done(), no_right(), fine()]).0.unwrap().kept);
        // An account whose plan is not said.
        assert_eq!(kept(vec![ok(json!({ "id": "vm1" })), no_right(), fine()]).0.unwrap().plan, None);
        // Each step refused: said, and the machine deleted.
        let said = "Gaara Sandboxes: 503 busy (server_busy)";
        for answers in [vec![made(), busy(), fine()], vec![made(), had(json!([])), busy(), fine()], vec![made(), had(json!([])), fine(), busy(), fine()], vec![made(), old(), fine(), done(), busy(), fine()], vec![made(), had(json!([])), fine(), done(), busy(), fine()]] {
            let (got, p) = kept(answers);
            assert_eq!((got.unwrap_err().as_str(), p.asked().last().cloned()), (said, Some(format!("DELETE {all}/vm1"))));
        }
        assert_eq!((kept(vec![busy()]).0.unwrap_err().as_str(), kept(vec![ok(json!({}))]).0.unwrap_err().as_str()), (said, "Gaara Sandboxes: its answer names no machine"));
        assert_eq!(kept(vec![ok(json!({ "id": "vm1", "state": "failed" })), had(json!([])), fine()]).0.unwrap_err(), "Gaara Sandboxes: the machine did not start (failed)");
        assert_eq!(kept(vec![made(), had(json!([{ "name": "superci-runner", "id": "../x" }])), fine(), done(), fine()]).0.unwrap_err(), "Gaara Sandboxes: its answer names no machine");
        // The tools not installed: an error of theirs, or not in time (asked thirty times).
        assert_eq!(kept(vec![made(), had(json!([])), fine(), ok(json!({ "state": "finished", "exit_code": 100, "end_reason": "exited" })), fine()]).0.unwrap_err(), "Gaara Sandboxes: the tools for the runner were not installed (exited)");
        let (got, p) = kept([vec![made(), had(json!([])), fine()], (0..30).map(|_| ok(json!({ "state": "running" }))).collect(), vec![fine()]].into_iter().flatten().collect());
        assert_eq!((got.unwrap_err().as_str(), p.asked().len()), ("Gaara Sandboxes: the tools for the runner were not installed (out of time)", 34));
        // Gone with its key: SuperCI's alone, where there is one.
        let gone = |answers| { let p = provider(answers); (run(gaara_forgotten(&p, "k-secret")), p.asked()) };
        assert_eq!(gone(vec![old(), fine()]), (Ok(()), vec![format!("GET {snaps}"), format!("DELETE {snaps}/snap_2")]));
        assert_eq!((gone(vec![had(json!([]))]).0, gone(vec![ok(json!({}))]).0, gone(vec![busy()]).0), (Ok(()), Ok(()), Err(said.to_string())));
    }

    /// The runner's command, there, is over when the runner is, its file read by no one else and gone as it starts.
    #[test]
    #[cfg(unix)]
    fn a_command_that_keeps_its_machine_awake_goes_on_as_long_as_its_script() {
        let out = std::env::temp_dir().join(format!("superci-attached-{}", std::process::id()));
        let script = format!("ls -l \"$0\" | cut -c1-10 > {0}; umask >> {0}; rm -f \"$0\"; exit 7", out.display());
        let was = std::process::Command::new("bash").args(["-c", &format!("umask 022; {}", attached(&script))]).status().unwrap();
        let said = std::fs::read_to_string(&out).unwrap();
        std::fs::remove_file(&out).unwrap();
        assert_eq!((was.code(), said.as_str()), (Some(7), "-rw-------\n0022\n"));
    }

    #[test]
    fn tensorlake_starts_the_runner_where_it_says_the_machine_is() {
        let p = provider(vec![ok(json!({ "sandbox_id": "t1", "status": "running", "ingress_endpoint": "https://t1.eu.tensorlake.ai/" })), ok(json!({ "pid": 9, "status": "running" }))]);
        assert_eq!(start(Sandboxes::Tensorlake, &p, &ask()).unwrap(), "t1");
        assert_eq!(p.asked(), ["POST https://api.tensorlake.ai/sandboxes", "POST https://t1.eu.tensorlake.ai/api/v1/processes"]);
        assert_eq!(p.body(0), json!({ "image": "tensorlake/ubuntu-systemd:24.04", "resources": { "cpus": 2, "memory_mb": 4096, "disk_mb": 8192 }, "timeout_secs": 4200 }));
        assert_eq!((p.body(1)["command"].as_str(), p.body(1)["args"][0].as_str()), (Some("bash"), Some("-c")));
        // Without an address said, or with one that is not HTTPS (the key goes there): its usual one.
        for made in [json!({ "sandbox_id": "t1" }), json!({ "sandbox_id": "t1", "ingress_endpoint": "http://elsewhere" })] {
            let p = provider(vec![ok(made), ok(json!({}))]);
            start(Sandboxes::Tensorlake, &p, &ask()).unwrap();
            assert_eq!(p.asked()[1], "POST https://t1.sandbox.tensorlake.ai/api/v1/processes");
        }
    }

    #[test]
    fn e2b_starts_from_its_template_with_the_machines_own_token() {
        let end = json!({ "event": { "end": { "exited": true, "status": "exit status 0" } } });
        let p = provider(vec![ok(json!({ "sandboxID": "i1", "envdAccessToken": "tok", "domain": "e2b.dev" })), stream(&[json!({ "event": { "start": { "pid": 5 } } }), end.clone(), json!({})])]);
        assert_eq!(start(Sandboxes::E2b, &p, &ask()).unwrap(), "i1");
        assert_eq!(p.asked(), ["POST https://api.e2b.app/v2/sandboxes", "POST https://49983-i1.e2b.dev/process.Process/Start"]);
        assert_eq!(p.body(0), json!({ "templateID": "superci-runner-2cpu", "timeout": 4200, "metadata": { "superci": "superci-abc-1" } }));
        assert_eq!((p.header(0, "x-api-key").as_deref(), p.header(0, "authorization")), (Some("k-secret"), None));
        // (The account's key never goes to the machine: its own token does.)
        assert_eq!((p.header(1, "x-access-token").as_deref(), p.header(1, "x-api-key"), p.header(1, "authorization").as_deref()), (Some("tok"), None, Some("Basic cm9vdDo=")));
        let sent = p.asked.borrow()[1].body.clone();
        assert_eq!((sent[0], u32::from_be_bytes([sent[1], sent[2], sent[3], sent[4]]) as usize), (0, sent.len() - 5));
        // Neither token nor domain said.
        let p = provider(vec![ok(json!({ "sandboxID": "i1" })), stream(&[end])]);
        start(Sandboxes::E2b, &p, &ask()).unwrap();
        assert_eq!((p.asked()[1].as_str(), p.header(1, "x-access-token")), ("POST https://49983-i1.e2b.app/process.Process/Start", None));
    }

    #[test]
    fn a_command_e2b_could_not_run_is_said() {
        let failed = |messages: &[Value]| { let p = provider(vec![ok(json!({ "sandboxID": "i1" })), stream(messages), Ok(Response::new(204, "", ""))]); let e = start(Sandboxes::E2b, &p, &ask()).unwrap_err(); assert_eq!(p.asked()[2], "DELETE https://api.e2b.app/sandboxes/i1"); e };
        let data = |stream: &str, d: &str| json!({ "event": { "data": { stream: d } } });
        assert_eq!(failed(&[data("stdout", "b25l"), data("stderr", "dHdv"), data("stderr", "?"), json!({ "event": { "end": { "exitCode": 3 } } })]), "E2B: the runner did not start (exit 3) onetwo");
        assert_eq!(failed(&[json!({ "error": { "code": "unauthenticated", "message": "bad token" } })]), "E2B: bad token");
        assert_eq!(failed(&[json!({ "error": { "code": "unavailable" } })]), "E2B: unavailable");
        assert_eq!(failed(&[json!({ "event": {} })]), "E2B: the command's end was not said");
        // Cut short, in a message's head or in the message; a message that is no JSON.
        assert!(ended(&[0, 0]).is_err() && ended(&[0, 0, 0, 0, 9, b'{']).is_err());
        assert!(ended(&[0, 0, 0, 0, 1, b'x']).unwrap_err().starts_with("E2B: expected value"));
    }

    #[test]
    fn a_machine_that_does_not_start_is_deleted_and_said() {
        let p = provider(vec![ok(json!({ "id": "sb-1", "state": "creating" })), ok(json!({ "state": "error", "errorReason": "no room" })), refused(404, "{}")]);
        assert_eq!(start(Sandboxes::Daytona, &p, &ask()).unwrap_err(), "Daytona: the machine did not start (error: no room)");
        let p = provider(vec![ok(json!({ "sandbox_id": "t1", "status": "terminated" })), refused(500, r#"{"error":"try later"}"#)]);
        assert_eq!(start(Sandboxes::Tensorlake, &p, &ask()).unwrap_err(), "Tensorlake: the machine did not start (terminated); and it is still there: Tensorlake: 500 try later");
        // Running, but its runner not started: the command refused, or over with an error of its own.
        let p = provider(vec![ok(json!({ "id": "sb_1" })), refused(500, r#"{"message":"busy"}"#), ok(json!({}))]);
        assert_eq!((start(Sandboxes::Daytona, &p, &ask()).unwrap_err().as_str(), p.asked()[2].as_str()), ("Daytona: 500 busy", "DELETE https://app.daytona.io/api/sandbox/sb_1"));
        let p = provider(vec![ok(json!({ "id": "sb-1" })), ok(json!({ "exitCode": 127, "result": "no setsid\n" })), ok(json!({}))]);
        assert_eq!(start(Sandboxes::Daytona, &p, &ask()).unwrap_err(), "Daytona: the runner did not start (exit 127) no setsid");
        // Never running: given up after a minute of asking.
        let p = provider((0..=STARTS_WITHIN).map(|_| ok(json!({ "id": "sb-1", "state": "creating" }))).chain([ok(json!({}))]).collect());
        assert_eq!(start(Sandboxes::Daytona, &p, &ask()).unwrap_err(), "Daytona: the machine did not start in 60 seconds");
        assert_eq!(p.asked().len(), STARTS_WITHIN as usize + 2);
        // Asked about and not answered.
        let p = provider(vec![ok(json!({ "id": "sb-1", "state": "creating" })), Err("timed out".into()), ok(json!({}))]);
        assert_eq!(start(Sandboxes::Daytona, &p, &ask()).unwrap_err(), "Daytona: timed out");
    }

    /// What a provider refuses is said in its words, and never with the key.
    #[test]
    fn a_refusal_is_said_without_the_key() {
        for (answer, said) in [(refused(402, r#"{"message":"no credit"}"#), "Daytona: 402 no credit"), (refused(401, r#"{"error":{"message":"bad key k-secret"}}"#), "Daytona: 401 bad key …"),
            (refused(422, r#"{"detail":"cpu"}"#), "Daytona: 422 cpu"), (refused(502, "<html>"), "Daytona: 502 <html>"), (refused(400, "{}"), "Daytona: 400 {}"), (Err("no route for k-secret".into()), "Daytona: no route for …")] {
            assert_eq!(start(Sandboxes::Daytona, &provider(vec![answer]), &ask()).unwrap_err(), said);
        }
        assert!(start(Sandboxes::Daytona, &provider(vec![refused(200, "x")]), &ask()).unwrap_err().starts_with("Daytona: expected value"));
        // An answer without an id, or with one that would change the address it goes into.
        for v in [json!({}), json!({ "id": "" }), json!({ "id": "../keys" })] { assert_eq!(start(Sandboxes::Daytona, &provider(vec![ok(v)]), &ask()).unwrap_err(), "Daytona: its answer names no machine") }
    }

    #[test]
    fn a_machine_already_gone_is_stopped() {
        assert_eq!(run(Sandboxes::Freestyle.stop(&provider(vec![refused(404, "{}")]), "k", "vm1")), Ok(()));
        assert_eq!(run(Sandboxes::Freestyle.stop(&provider(vec![Err("offline".into())]), "k", "vm1")), Err("Freestyle: offline".into()));
        let p = provider(vec![]);
        assert!(run(Sandboxes::Freestyle.stop(&p, "k", "a/b")).is_err() && p.asked().is_empty());
    }

    #[test]
    fn the_machines_supercis_own_are_listed_page_by_page() {
        let m = |id: &str, name: Option<&str>| Machine { id: id.into(), name: name.map(str::to_string) };
        let p = provider(vec![ok(json!({ "items": [{ "id": "a", "labels": { "superci": "one" } }, { "id": "b", "labels": {} }], "nextCursor": "n&2" })), ok(json!({ "items": [{ "id": "c", "labels": { "superci": "two" } }], "nextCursor": null }))]);
        assert_eq!(run(Sandboxes::Daytona.machines(&p, "k")).unwrap(), [m("a", Some("one")), m("c", Some("two"))]);
        assert_eq!(p.asked(), ["GET https://app.daytona.io/api/sandbox?limit=100", "GET https://app.daytona.io/api/sandbox?limit=100&cursor=n%262"]);
        let mut first = Response::json(&json!([{ "sandboxID": "i1", "metadata": { "superci": "one" } }]));
        first.headers.push(("X-Next-Token".into(), "t2".into()));
        let p = provider(vec![Ok(first), ok(json!([]))]);
        assert_eq!(run(Sandboxes::E2b.machines(&p, "k")).unwrap(), [m("i1", Some("one"))]);
        assert_eq!(p.asked(), ["GET https://api.e2b.app/v2/sandboxes?limit=100", "GET https://api.e2b.app/v2/sandboxes?limit=100&nextToken=t2"]);
        let full = json!({ "vms": (0..100).map(|i| json!({ "id": format!("v{i}"), "metadata": null })).collect::<Vec<_>>() });
        let p = provider(vec![ok(full.clone()), ok(full), ok(json!({ "vms": [{ "id": "mine", "metadata": { "superci": "x" } }] }))]);
        assert_eq!(run(Sandboxes::Freestyle.machines(&p, "k")).unwrap(), [m("mine", Some("x"))]);
        assert_eq!(p.asked()[1..], ["GET https://api.freestyle.sh/v5/vms?limit=100&offset=100", "GET https://api.freestyle.sh/v5/vms?limit=100&offset=200"]);
        let p = provider(vec![ok(json!({ "sandboxes": [{ "sandbox_id": "t1" }], "next_cursor": "z" })), ok(json!({ "sandboxes": [{ "sandbox_id": "t2" }], "cursor": "" }))]);
        assert_eq!(run(Sandboxes::Tensorlake.machines(&p, "k")).unwrap(), [m("t1", None), m("t2", None)]);
        // Pages without an end stop; an answer that is no list has none; a refusal or no JSON is said.
        let p = provider((0..100).map(|_| ok(json!({ "nextCursor": "again" }))).collect());
        assert_eq!((run(Sandboxes::Daytona.machines(&p, "k")).unwrap(), p.asked().len()), (vec![], 100));
        assert!(run(Sandboxes::Daytona.machines(&provider(vec![refused(403, "{}")]), "k")).is_err() && run(Sandboxes::Daytona.machines(&provider(vec![refused(200, "x")]), "k")).is_err());
        assert!(run(Sandboxes::Daytona.machines(&provider(vec![ok(json!({ "items": [{ "id": 5, "labels": { "superci": "x" } }] }))]), "k")).is_err());
    }

    #[test]
    fn e2bs_templates_are_made_one_a_size_and_waited_for() {
        let made = |n: u32| [ok(json!({ "templateID": format!("tpl{n}"), "buildID": format!("b-{n}") })), refused(202, "")];
        let p = provider((1..4).flat_map(made).collect());
        assert_eq!(run(e2b_templates(&p, "k")).unwrap(), [1, 2, 3].map(|n| (format!("tpl{n}"), format!("b-{n}"))));
        assert_eq!(p.asked()[..2], ["POST https://api.e2b.app/v3/templates", "POST https://api.e2b.app/v2/templates/tpl1/builds/b-1"]);
        // (Each of a set size: a team is refused a template whose machines choose theirs.)
        assert_eq!([p.body(0), p.body(2), p.body(4)], [("superci-runner-2cpu", 2, 4096), ("superci-runner-4cpu", 4, 8192), ("superci-runner-8cpu", 8, 8192)].map(|(n, c, m)| json!({ "name": n, "cpuCount": c, "memoryMB": m })));
        assert_eq!((p.body(1)["fromImage"].as_str(), p.body(1)["steps"][0]["args"][1].as_str()), (Some("ubuntu:24.04"), Some("root")));
        for answers in [vec![refused(403, "{}")], vec![ok(json!({ "buildID": "b" }))], vec![ok(json!({ "templateID": "t" }))], vec![ok(json!({ "templateID": "t", "buildID": "b" })), refused(500, "{}")]] { assert!(run(e2b_templates(&provider(answers), "k")).is_err()) }
        let ready = |a: Result<Response>| run(e2b_template_ready(&provider(vec![a]), "k", "tpl", "b-1"));
        assert_eq!((ready(ok(json!({ "status": "ready" }))), ready(ok(json!({ "status": "building" })))), (Ok(true), Ok(false)));
        assert_eq!(ready(ok(json!({ "status": "error", "reason": { "message": "apt failed" } }))), Err("E2B: the template was not made: apt failed".into()));
        assert_eq!(ready(ok(json!({ "status": "error" }))), Err("E2B: the template was not made: no reason given".into()));
        assert!(ready(refused(404, "{}")).is_err());
    }
}
