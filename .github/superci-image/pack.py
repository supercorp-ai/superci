#!/usr/bin/env python3
"""GitHub's runner image, as it is on the runner this runs on, packed as an OCI image (gzip layers) in a folder.

Usage: sudo python3 pack.py <out> <arch>   (arch: amd64 or arm64)

Layers by folder (big tool folders each their own), in a fixed order; what is the runner's own, the machine's own or
secret-ish (keys, the hosted agent, logs, the job's work folder) is left out. The version GitHub says is kept as the
image's labels.
"""
import concurrent.futures, hashlib, json, os, re, subprocess, sys, threading, time

out, arch = sys.argv[1], sys.argv[2]

# Never in the image: the system's live folders, the runner (superci-host puts its own), the machine's own state.
LEFT_OUT = [
    "proc", "sys", "dev", "run", "tmp", "mnt", "boot", "lost+found", "media", "srv", "snap", "swapfile",
    "home/runner/work", "home/runner/actions-runner", "home/runner/.ssh", "root/.ssh", "root/.azure", "home/runner/.docker/config.json",
    # GitHub's own fleet programs (its agent, its machine's bootstrap with its allocation's state): a job never sees them.
    "opt/hca", "opt/primer", "var/lib/primer", "opt/runner-cache", "opt/volume-initializer", "opt/post-generation",
    "var/lib/waagent", "var/lib/cloud", "var/lib/docker", "var/lib/containerd", "var/log", "var/tmp", "var/cache/apt/archives",
    "etc/ssh/ssh_host_*", "etc/machine-id", "var/lib/dbus/machine-id", "etc/hostname", "etc/hosts", "etc/resolv.conf",
    "var/lib/systemd/random-seed", "var/lib/sudo",
    # The kernel's modules (and /boot, above): a computer gets the kernel this runner booted from Ubuntu itself, its
    # modules with it, as the labels say (`dev.superci.kernel`).
    "usr/lib/modules",
    # CodeQL: GitHub's CodeQL terms allow no copies given on (others' images leave it out too). A computer fetches it
    # itself from GitHub, the version GitHub's image has (see the labels).
    "opt/hostedtoolcache/CodeQL",
]

# The runner running this job (GitHub's puts it where its version says, outside home/runner/actions-runner at times):
# its folder left out whole, with its credentials.
for pid in filter(str.isdigit, os.listdir("/proc")):
    try: exe = open(f"/proc/{pid}/cmdline", "rb").read().split(b"\0")[0].decode()
    except OSError: continue
    if exe.endswith(("/bin/Runner.Worker", "/bin/Runner.Listener")):
        runner = os.path.dirname(os.path.dirname(exe)).lstrip("/")
        if runner and runner not in LEFT_OUT: LEFT_OUT.append(runner); print(f"The runner's folder, left out: /{runner}", flush=True)

# What GitHub's runner has as a job starts, recorded in the image (`/etc/superci/github-runner.json`) for a job booted
# from it to be compared with: the services running, the system's settings, the limits the runner's jobs get (its
# listener's), Docker's cgroup driver. (Read before packing, so in the image.)
def run(*argv):
    try: return subprocess.run(argv, capture_output=True, text=True, timeout=20).stdout.strip()
    except (OSError, subprocess.SubprocessError): return ""
listener = next((pid for pid in filter(str.isdigit, os.listdir("/proc")) if b"Runner.Listener" in (open(f"/proc/{pid}/cmdline", "rb").read() if os.path.exists(f"/proc/{pid}/cmdline") else b"")), None)
limits = {}
for line in (open(f"/proc/{listener}/limits").read().splitlines()[1:] if listener else []):
    name, soft = line[:26].strip(), line[26:47].strip()
    if name in ("Max open files", "Max stack size", "Max core file size", "Max processes", "Max locked memory"): limits[name] = soft
facts = {
    "services": sorted(run("systemctl", "list-units", "--type=service", "--state=running", "--no-legend", "--plain").split()[0::5]),
    "sysctl": {k: run("sysctl", "-n", k) for k in ("vm.max_map_count", "fs.inotify.max_user_watches", "fs.inotify.max_user_instances", "fs.file-max", "kernel.pid_max", "net.core.somaxconn", "vm.swappiness")},
    "limits": limits,
    "docker": run("docker", "info", "--format", "{{.CgroupDriver}} {{.CgroupVersion}}"),
}
os.makedirs("/etc/superci", exist_ok=True)
json.dump(facts, open("/etc/superci/github-runner.json", "w"), indent=1, sort_keys=True)
print(f"GitHub's runner: {len(facts['services'])} services running, {facts['docker']}", flush=True)

# What is looked for in every file as it is packed: the job's own token (never to be in the image, nor any file the
# runner keeps its credentials in) and what looks like a key or token, said by file and kind (never the value).
TOKEN = os.environ.get("TOKEN", "").encode()
FOUND, FAIL = {}, []
LOOKS = [("GitHub token", re.compile(rb"gh[pousr]_[A-Za-z0-9]{36}")), ("GitHub fine-grained token", re.compile(rb"github_pat_[A-Za-z0-9_]{82}")),
         ("AWS access key", re.compile(rb"AKIA[0-9A-Z]{16}")), ("private key", re.compile(rb"-----BEGIN [A-Z ]{0,20}PRIVATE KEY-----")),
         ("Azure storage key", re.compile(rb"AccountKey=[A-Za-z0-9+/]{40}")), ("Slack token", re.compile(rb"xox[abprs]-[0-9A-Za-z-]{10,}"))]
NAMES = re.compile(r"(^|/)(\.credentials|\.credentials_rsaparams|\.runner|\.git-credentials|\.netrc|\.pypirc|\.vault-token|id_rsa|id_ecdsa|id_ed25519|"
                   r"\.aws/credentials|\.azure/[^/]+\.json|\.kube/config|\.config/gh/hosts\.yml|\.docker/config\.json)$")
RUNNER_FILES = re.compile(r"(^|/)(\.credentials|\.credentials_rsaparams|\.runner)$")
lock = threading.Lock()

def found(name, kind):
    with lock:
        FOUND.setdefault(kind, set()).add(name)
        if kind == "the job's token" or (kind == "file" and RUNNER_FILES.search(name)): FAIL.append(f"{kind}: /{name}")

class Scan:
    """A tar stream's files followed as it goes by, each one's bytes looked through (a match across two chunks seen
    by the tail kept from the one before)."""
    def __init__(self): self.head, self.left, self.pad, self.name, self.long, self.take, self.tail = b"", 0, 0, "", None, None, b""
    def feed(self, b):
        i = 0
        while i < len(b):
            if self.left or self.pad:
                if self.left:
                    n = min(self.left, len(b) - i)
                    part = b[i:i + n]
                    if self.take is not None: self.take += part
                    else: self.look(self.tail + part); self.tail = (self.tail + part)[-256:]
                    self.left -= n; i += n
                    if not self.left: self.ended()
                else:
                    n = min(self.pad, len(b) - i); self.pad -= n; i += n
                continue
            n = min(512 - len(self.head), len(b) - i)
            self.head += b[i:i + n]; i += n
            if len(self.head) == 512: self.header(self.head); self.head = b""
    def header(self, h):
        if not h.strip(b"\0"): return
        raw = h[124:136]
        size = int.from_bytes(raw[1:], "big") if raw[0] & 0x80 else int(raw.strip(b"\0 ") or b"0", 8)
        kind = h[156:157]
        name = self.long or ((h[345:500].rstrip(b"\0") + b"/" if h[345:500].strip(b"\0") else b"") + h[0:100].rstrip(b"\0")).decode("utf-8", "replace")
        self.long = None
        self.name, self.left, self.pad, self.tail = name.removeprefix("./").lstrip("/"), size, (-size) % 512, b""
        self.take = b"" if kind in (b"L", b"x", b"K") else None
        self.kind = kind
        if kind not in (b"L", b"x", b"K") and NAMES.search(self.name): found(self.name, "file")
        if not size: self.ended()
    def ended(self):
        if self.take is None: return
        if self.kind == b"L": self.long = self.take.rstrip(b"\0").decode("utf-8", "replace")
        elif self.kind == b"x":
            for rec in self.take.split(b"\n"):
                if b" path=" in rec: self.long = rec.split(b" path=", 1)[1].decode("utf-8", "replace")
        self.take = None
    def look(self, b):
        if TOKEN and TOKEN in b: found(self.name, "the job's token")
        for kind, r in LOOKS:
            if r.search(b): found(self.name, kind)

def own_folders(parent, at_least_mb):
    """The folders under `parent` of at least that size, biggest first: each a layer of its own."""
    try: names = sorted(os.listdir("/" + parent))
    except FileNotFoundError: return []
    sized = []
    for n in names:
        p = f"/{parent}/{n}"
        if os.path.isdir(p) and not os.path.islink(p):
            mb = int(subprocess.run(["du", "-xsm", p], capture_output=True, text=True).stdout.split()[0] or 0)
            if mb >= at_least_mb: sized.append(f"{parent}/{n}")
    return sized

# (Biggest tools apart: a week whose tools did not change keeps their layers' size apart from the rest.)
apart = (own_folders("opt/hostedtoolcache", 100) + own_folders("usr/local/lib", 1000) + own_folders("usr/share", 1000)
         + own_folders("usr/local", 1000) + own_folders("opt", 300) + own_folders("usr/lib", 1000))
# (A folder inside another taken apart first: each folder once, the inner ones first.)
apart = sorted(set(apart), key=lambda p: -p.count("/"))
layers = [(p, [q for q in apart if q.startswith(p + "/")]) for p in apart]
layers.append((".", apart))

os.makedirs(f"{out}/blobs/sha256", exist_ok=True)

def pack(i, path, inner):
    """One layer packed: its blob's digest and size, its tar's digest. (Several at once: the runner's disk reads slowly
    one file after another, quicker side by side.)"""
    started = time.time()
    tmp = f"{out}/layer-{i}.tar.gz"
    excludes = [f"--exclude=./{x}" for x in LEFT_OUT + inner]
    tar = subprocess.Popen(["tar", "--create", "--file=-", "--one-file-system", "--numeric-owner", "--xattrs", "--sort=name",
                            "--ignore-failed-read", "--warning=no-file-changed", "--warning=no-file-removed", "--warning=no-file-ignored",
                            *excludes, "-C", "/", f"./{path}" if path != "." else "."], stdout=subprocess.PIPE)
    gz = subprocess.Popen(["pigz", "-p", "2", "-6"], stdin=subprocess.PIPE, stdout=open(tmp, "wb"))
    diff, scan = hashlib.sha256(), Scan()
    while chunk := tar.stdout.read(1 << 20):
        diff.update(chunk)
        gz.stdin.write(chunk)
        scan.feed(chunk)
    gz.stdin.close()
    # (tar's 1: files changed as it read them, as on a running machine; anything else is a failure.)
    if tar.wait() not in (0, 1) or gz.wait() != 0: sys.exit(f"packing {path} failed")
    h = hashlib.sha256()
    with open(tmp, "rb") as f:
        while chunk := f.read(1 << 20): h.update(chunk)
    digest, size = h.hexdigest(), os.path.getsize(tmp)
    os.replace(tmp, f"{out}/blobs/sha256/{digest}")
    print(f"{path}: {size >> 20} MB in {time.time() - started:.0f} s", flush=True)
    return (f"sha256:{diff.hexdigest()}", {"mediaType": "application/vnd.oci.image.layer.v1.tar+gzip", "digest": f"sha256:{digest}", "size": size,
                                           "annotations": {"dev.superci.folder": "/" if path == "." else f"/{path}"}})

with concurrent.futures.ThreadPoolExecutor(4) as pool:
    done = list(pool.map(lambda a: pack(*a), [(i, p, inner) for i, (p, inner) in enumerate(layers)]))
diff_ids, descriptors = [d for d, _ in done], [l for _, l in done]

# What was found, by kind: kept beside the image for its run's artifact; the job's token or the runner's credentials
# in it, and it is not given on.
json.dump({k: sorted(v) for k, v in FOUND.items()}, open(f"{out}/../secrets-{arch}.json", "w"), indent=1)
for kind, names in sorted(FOUND.items()):
    print(f"Found ({kind}): {len(names)} files" + "".join(f"\n  /{n}" for n in sorted(names)[:40]) + ("\n  ..." if len(names) > 40 else ""), flush=True)
if FAIL: sys.exit("Not given on, as it holds:\n  " + "\n  ".join(FAIL))

def blob(obj):
    b = json.dumps(obj, separators=(",", ":"), sort_keys=True).encode()
    d = hashlib.sha256(b).hexdigest()
    with open(f"{out}/blobs/sha256/{d}", "wb") as f: f.write(b)
    return {"digest": f"sha256:{d}", "size": len(b)}

said = {g["group"]: g["detail"] for g in json.load(open("/imagegeneration/imagedata.json"))}
image = dict(l.split(": ", 1) for l in said["Runner Image"].splitlines() if ": " in l)
# (CodeQL as GitHub's tool cache keeps it, `<version>/<arch>`: fetched by the computer, never in the image.)
codeql = sorted(f"{v}/{a}" for v in os.listdir("/opt/hostedtoolcache/CodeQL") for a in os.listdir(f"/opt/hostedtoolcache/CodeQL/{v}") if not a.endswith(".complete")) if os.path.isdir("/opt/hostedtoolcache/CodeQL") else []
# (The kernel this runner booted, as Ubuntu's archive has it: its version, its packages' version, and the SHA-256s of
# its kernel (unsigned, as a VM boots it) and its modules, for a computer to fetch and check. None found: not said.)
release = os.uname().release
build = run("dpkg-query", "-W", "-f=${Version}", f"linux-image-{release}") or run("dpkg-query", "-W", "-f=${Version}", f"linux-image-unsigned-{release}")
# (Ubuntu's indexes read into a folder of their own, left out: the image keeps GitHub's apt state as it is.)
apt = ["-o", "Dir::State::lists=/tmp/superci-apt/lists", "-o", "Dir::Cache=/tmp/superci-apt/cache"]
for d in ("lists/partial", "cache/archives/partial"): os.makedirs(f"/tmp/superci-apt/{d}", exist_ok=True)
subprocess.run(["apt-get", *apt, "-o", "Acquire::Retries=3", "update", "-qq"], capture_output=True, timeout=300)
def deb_sha(package):
    return next((l.split(": ", 1)[1] for l in run("apt-cache", *apt, "show", f"{package}={build}").splitlines() if l.startswith("SHA256: ")), "")
shas = [deb_sha(f"linux-image-unsigned-{release}"), deb_sha(f"linux-modules-{release}")]
kernel = f"{release} {build} {shas[0]} {shas[1]}" if build and all(len(s) == 64 for s in shas) else ""
print(f"The runner's kernel: {kernel or release + ' (not found in Ubuntu archive: not said)'}", flush=True)
labels = {"dev.superci.github-image": image.get("Image", ""), "dev.superci.github-version": image.get("Version", ""), "dev.superci.codeql": " ".join(codeql), "dev.superci.setup": os.environ.get("SETUP", ""),
          # (Its jobs boot with its systemd, as GitHub's runner boots: superci-host reads this.)
          **({"dev.superci.boot": "systemd"} if os.path.exists("/lib/systemd/systemd") else {}),
          **({"dev.superci.kernel": kernel} if kernel else {}),
          "org.opencontainers.image.source": "https://github.com/supercorp-ai/superci"}
env = [l.strip() for l in open("/etc/environment") if "=" in l and not l.startswith("#")]
config = blob({"architecture": arch, "os": "linux", "config": {"Env": [e.replace('"', "") for e in env], "Labels": labels},
               "rootfs": {"type": "layers", "diff_ids": diff_ids}})
manifest = blob({"schemaVersion": 2, "mediaType": "application/vnd.oci.image.manifest.v1+json",
                 "config": {"mediaType": "application/vnd.oci.image.config.v1+json", **config}, "layers": descriptors, "annotations": labels})
json.dump({"schemaVersion": 2, "manifests": [{"mediaType": "application/vnd.oci.image.manifest.v1+json", **manifest,
                                              "annotations": {"org.opencontainers.image.ref.name": "image"}}]}, open(f"{out}/index.json", "w"))
json.dump({"imageLayoutVersion": "1.0.0"}, open(f"{out}/oci-layout", "w"))
print(json.dumps({"version": image.get("Version", ""), "layers": len(descriptors), "mb": sum(d["size"] for d in descriptors) >> 20}))
