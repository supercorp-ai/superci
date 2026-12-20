#!/usr/bin/env python3
"""The twins of the x64 image packed on this runner (GitHub's amd64 runner, the image itself), made into a folder that
is one more layer of it: for a Mac, whose x64 jobs run on Rosetta, arm64 builds of the image's short-lived tools and
compilers at the image's own versions, run natively in their place.

Usage: sudo python3 twins.py <root> <tools>   (tools: the handler, preload and rustc twin built for arm64, and
cpuinfo-x64 and openat2.so built for x64; see twins/)

The layer holds:
- /.arm: the arm64 packages (Ubuntu's ports archive, else Launchpad, at the x64 package's exact version), Rust's own
  arm64 rustc of the image's toolchain's version, Go's arm64 toolchain for each Go in the tool cache;
- /.twin: the table (x64 file, its twin, arguments, environment), the handler binfmt runs for marked files, the preload
  the twins run with (uname, /proc/cpuinfo as on x64), the rustc twin;
- each x64 file the table names, a copy marked as twinned (e_ident[EI_ABIVERSION] = 1): only those reach the handler,
  everything else runs on Rosetta as it is;
- the few links arm64 programs need at the paths they were built for.
"""
import glob, os, re, shutil, subprocess, sys, tarfile, tempfile, urllib.request

root, tools = sys.argv[1], sys.argv[2]
os.makedirs(f"{root}/.twin", exist_ok=True)
for name, mode in (("handler", 0o755), ("rustc-twin", 0o755), ("cpuinfo-x64", 0o755), ("twinpre.so", 0o644), ("openat2.so", 0o644)):
    shutil.copy(f"{tools}/{name}", f"{root}/.twin/{name}"); os.chmod(f"{root}/.twin/{name}", mode)

def run(*argv, check=True, **kw):
    return subprocess.run(argv, check=check, capture_output=True, text=True, **kw).stdout.strip()

# Short-lived tools that say nothing of the architecture, and the compilers. (perl stays on Rosetta: an arm64 perl
# says aarch64 in $Config{archname} and loads no XS module built for x64.)
TWINS = ["coreutils", "rust-coreutils", "gnu-coreutils", "bash", "dash", "sed", "grep", "gawk", "mawk", "findutils", "diffutils", "make", "tar", "gzip",
         "xz-utils", "zstd", "bzip2", "patch", "git", "m4", "file", "util-linux-extra", "dmidecode",
         "binutils-x86-64-linux-gnu"]
# (The compilers the image has, whichever gcc it is: gcc-15 on 26.04, gcc-13 and -14 on 24.04.)
TWINS += sorted(p for p in run("dpkg-query", "-W", "-f=${Package}\n", "gcc-*-x86-64-linux-gnu", "g++-*-x86-64-linux-gnu", "cpp-*-x86-64-linux-gnu", check=False).splitlines() if p)
CODENAME = run("sh", "-c", ". /etc/os-release; echo $VERSION_CODENAME")

# apt in a folder of its own, with Ubuntu's ports archive for arm64 only (the versions come from the image's dpkg): the
# runner's own apt state is left as it was. (Readable by _apt, which downloads; gpgv, run as _apt, writes in TMPDIR.)
st = tempfile.mkdtemp()
for d in ("parts", "lists/partial", "cache/archives/partial", "tmp", "debs"): os.makedirs(f"{st}/{d}")
open(f"{st}/sources.list", "w").close()
open(f"{st}/parts/ports.sources", "w").write(f"Types: deb\nURIs: http://ports.ubuntu.com/ubuntu-ports\nSuites: {CODENAME} {CODENAME}-updates {CODENAME}-security\n"
                                            "Components: main universe\nArchitectures: arm64\nSigned-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg\n")
for dirpath, dirs, files in os.walk(st):
    os.chmod(dirpath, 0o1777 if dirpath.endswith("/tmp") else 0o755)
    for f in files: os.chmod(os.path.join(dirpath, f), 0o644)
shutil.chown(f"{st}/debs", "_apt")
APT = ["-o", "APT::Architectures=arm64", "-o", f"Dir::Etc::sourcelist={st}/sources.list", "-o", f"Dir::Etc::sourceparts={st}/parts",
       "-o", f"Dir::State::lists={st}/lists", "-o", f"Dir::Cache={st}/cache", "-o", "Acquire::Retries=3"]
ENV = {**os.environ, "TMPDIR": f"{st}/tmp"}
subprocess.run(["apt-get", *APT, "update", "-qq"], check=True, env=ENV, timeout=600)

def version(p): return run("dpkg-query", "-W", "-f=${Version}", p, check=False)

def fetch(p, v):
    """The arm64 package at the x64 one's version (a cross compiler's own is that and "cross"), into the debs folder."""
    for line in run("apt-cache", *APT, "madison", f"{p}:arm64", check=False, env=ENV).splitlines():
        c = line.split("|")[1].strip()
        if c == v or c.startswith(v + "cross"):
            if subprocess.run(["apt-get", *APT, "download", "-qq", f"{p}:arm64={c}"], cwd=f"{st}/debs", env=ENV, capture_output=True).returncode == 0: return True
    # (Launchpad keeps every build: Ubuntu's, then git-core's PPA, which GitHub's image takes git from.)
    f = f"{p}_{v.split(':', 1)[-1]}_arm64.deb"
    for u in ("https://launchpad.net/ubuntu/+archive/primary/+files", "https://launchpad.net/~git-core/+archive/ubuntu/ppa/+files"):
        try:
            with urllib.request.urlopen(f"{u}/{f}", timeout=60) as r, open(f"{st}/debs/{f}", "wb") as o: shutil.copyfileobj(r, o)
            return True
        except OSError: pass
    return False

got = []
for p in TWINS:
    v = version(p)
    if not v: print(f"skip {p}: not on the image"); continue
    if fetch(p, v): got.append(p)
    else: print(f"skip {p}: no arm64 {v}")
# What they need: at the image's version where it has the package, else the archive's.
deps = run("apt-cache", *APT, "depends", "--recurse", "--no-recommends", "--no-suggests", "--no-conflicts", "--no-breaks", "--no-replaces",
           "--no-enhances", *[f"{p}:arm64" for p in got], env=ENV).splitlines()
for d in sorted({d for d in deps if not d.startswith((" ", "<"))}):
    n = d.split(":")[0]
    if n in TWINS: continue
    v = version(n)
    if not (v and fetch(n, v)): subprocess.run(["apt-get", *APT, "download", "-qq", d], cwd=f"{st}/debs", env=ENV, capture_output=True)
debs = sorted(os.listdir(f"{st}/debs"))
print(f"{len(got)} twinned packages, {len(debs)} debs")
for d in debs: subprocess.run(["dpkg-deb", "-x", f"{st}/debs/{d}", f"{root}/.arm"], check=True)
if not os.path.exists(f"{root}/.arm/usr/lib/aarch64-linux-gnu/libc.so.6"): sys.exit("the arm64 root has no libc")

def link(at, to):
    os.makedirs(os.path.dirname(f"{root}/{at}"), exist_ok=True)
    if not os.path.lexists(f"{root}/{at}"): os.symlink(to, f"{root}/{at}")
# What arm64 programs need, at the paths they were built for (none of them on the x64 image).
for p in ("usr/lib/aarch64-linux-gnu", "usr/libexec/gcc-cross", "usr/lib/gcc-cross", "usr/x86_64-linux-gnu"):
    if not os.path.lexists(f"/{p}"): link(p, f"/.arm/{p}")
link("usr/lib/ld-linux-aarch64.so.1", "/.arm/usr/lib/aarch64-linux-gnu/ld-linux-aarch64.so.1")
# The cross gcc's x64 runtime (crt objects, libgcc, headers) isn't in the arm64 archive: the image's own x64 gcc of the
# same version has those files.
for v in os.listdir("/usr/lib/gcc/x86_64-linux-gnu") if os.path.isdir("/usr/lib/gcc/x86_64-linux-gnu") else []:
    c = f"{root}/.arm/usr/lib/gcc-cross/x86_64-linux-gnu/{v}"
    if not os.path.isdir(c): continue
    for f in os.listdir(f"/usr/lib/gcc/x86_64-linux-gnu/{v}"):
        if not os.path.lexists(f"{c}/{f}"): os.symlink(f"/usr/lib/gcc/x86_64-linux-gnu/{v}/{f}", f"{c}/{f}")

def elf(path, machine):
    try:
        with open(path, "rb") as f: b = f.read(20)
    except OSError: return False
    return b[:4] == b"\x7fELF" and b[4] == 2 and int.from_bytes(b[18:20], "little") == machine

table = {}
WHERE = re.compile(r"^/(usr/bin|usr/sbin|bin|sbin|usr/lib/git-core|usr/lib/cargo/bin)/")
for p in got:
    files = run("dpkg-query", "-L", f"{p}:amd64", check=False) or run("dpkg-query", "-L", p, check=False)
    for f in files.splitlines():
        if not WHERE.match(f): continue
        r = os.path.realpath(f)
        if os.path.islink(r) or not os.path.isfile(r) or not elf(r, 0x3e) or not elf(f"{root}/.arm{r}", 0xb7): continue
        name = os.path.basename(r)
        if name.startswith(("x86_64-linux-gnu-gcc-", "x86_64-linux-gnu-g++-", "x86_64-linux-gnu-cpp-")) and name[-1].isdigit():
            table[r] = (f"/.arm{r}", "--sysroot=/", "")
        elif name == "bash": table[r] = (f"/.arm{r}", "", "HOSTTYPE=x86_64 MACHTYPE=x86_64-pc-linux-gnu")
        else: table[r] = (f"/.arm{r}", "", "")

# Rust: Rust's own arm64 rustc of the image's default toolchain's version, building for x86_64 through the rustc twin
# (see twins/rustc-twin), with the toolchain's own x86_64 standard library.
for x in sorted(glob.glob("/home/runner/.rustup/toolchains/*-x86_64-unknown-linux-gnu"))[:1]:
    v = run(f"{x}/bin/rustc", "-V").split()[1]
    with tempfile.TemporaryDirectory() as t:
        url = f"https://static.rust-lang.org/dist/rust-{v}-aarch64-unknown-linux-gnu.tar.xz"
        with urllib.request.urlopen(url, timeout=600) as r: tarfile.open(fileobj=r, mode="r|xz").extractall(t, filter="fully_trusted")
        subprocess.run([f"{t}/rust-{v}-aarch64-unknown-linux-gnu/install.sh", f"--prefix={root}/.arm/rust", "--components=rustc,rust-std-aarch64-unknown-linux-gnu",
                        "--disable-ldconfig"], check=True, capture_output=True)
    os.symlink(f"{x}/lib/rustlib/x86_64-unknown-linux-gnu", f"{root}/.arm/rust/lib/rustlib/x86_64-unknown-linux-gnu")
    # Every other target of the toolchain likewise, as a job adds it (`rustup target add wasm32-unknown-unknown`): until
    # then a link to nothing, as missing as before. (A wasm or musl build failed, its target not in this sysroot.)
    for target in run(f"{x}/bin/rustc", "--print", "target-list").split():
        if not os.path.lexists(f"{root}/.arm/rust/lib/rustlib/{target}"):
            os.symlink(f"{x}/lib/rustlib/{target}", f"{root}/.arm/rust/lib/rustlib/{target}")
    # (A proc-macro, built for arm64, is linked by rust-lld against the arm64 libraries: their plain names here.)
    os.makedirs(f"{root}/.twin/rust-host-libs")
    for lib in ("c.so.6", "m.so.6", "gcc_s.so.1", "pthread.so.0", "dl.so.2", "rt.so.1", "util.so.1"):
        if os.path.exists(f"{root}/.arm/usr/lib/aarch64-linux-gnu/lib{lib}"):
            os.symlink(f"/.arm/usr/lib/aarch64-linux-gnu/lib{lib}", f"{root}/.twin/rust-host-libs/lib{lib.split('.so')[0]}.so")
    for t in ("rustc", "rustdoc"): table[os.path.realpath(f"{x}/bin/{t}")] = ("/.twin/rustc-twin", "", "")
    print(f"rustc {v}: twinned")

# Go: each Go in the tool cache, as its arm64 toolchain building for amd64 (Go's builds are the same bytes whatever builds
# them; cgo stays on, as Go turns it off when it thinks it cross-compiles).
for g in sorted(glob.glob("/opt/hostedtoolcache/go/*/x64")):
    v = g.split("/")[-2]
    try:
        with urllib.request.urlopen(f"https://go.dev/dl/go{v}.linux-arm64.tar.gz", timeout=600) as r:
            tarfile.open(fileobj=r, mode="r|gz").extractall(f"{root}/.arm/opt/go{v}", filter="fully_trusted")
    except OSError as e: print(f"skip go {v}: {e}"); continue
    table[f"{g}/bin/go"] = (f"/.arm/opt/go{v}/go/bin/go", "", "GOARCH=amd64 CGO_ENABLED=1")
    table[f"{g}/bin/gofmt"] = (f"/.arm/opt/go{v}/go/bin/gofmt", "", "")
    print(f"go {v}: twinned")

# (What no build reads, left out: the arm64 packages' docs, manuals and translations; Go's own tests and docs.)
for d in ("usr/share/doc", "usr/share/man", "usr/share/info", "usr/share/locale", "usr/share/lintian", "rust/share/doc", "rust/share/man"):
    shutil.rmtree(f"{root}/.arm/{d}", ignore_errors=True)
for g in glob.glob(f"{root}/.arm/opt/go*/go"):
    for d in ("test", "doc", "api", "misc"): shutil.rmtree(f"{g}/{d}", ignore_errors=True)

# Each x64 file the table names: a copy, marked as twinned, in the layer.
for x in sorted(table):
    if not os.path.isfile(f"{root}{table[x][0]}"): del table[x]; continue
    os.makedirs(os.path.dirname(f"{root}{x}"), exist_ok=True)
    shutil.copy2(x, f"{root}{x}")
    with open(f"{root}{x}", "r+b") as f: f.seek(8); f.write(b"\x01")
with open(f"{root}/.twin/table", "w") as t:
    for x in sorted(table): t.write("\t".join((x, *table[x])).rstrip("\t") + "\n")
shutil.rmtree(st)
print(f"{len(table)} files twinned")
