#!/usr/bin/env python3
"""The image SuperCI copied from GitHub (an amd64 tag of ghcr.io/supercorp-ai/superci-image) as one squashfs file, for
Cloudflare's containers, which read it a piece at a time (crates/image-reader): the same files own computers run.

Usage: GH_TOKEN=... python3 squash.py <repository> <tag> <hot-paths.txt> <out.sqsh> <out hot.json> [piece bytes]

Its layers are read from the registry as they come, each one's files given to sqfstar in turn (the layers are folders
apart, so nothing is taken out by a later one; the shallowest first). The files a job opens first (hot-paths.txt, from hot-paths.sh) are
kept back and written last, after a marker: with the file system's tables, which sqfstar writes at the end, they make
one run of pieces, the hot list (the first piece, with the superblock, too). Folders the copy leaves out that a
machine mounts on (/proc, /tmp, …) are made, empty.
"""
import base64, hashlib, http.client, io, json, os, shutil, struct, subprocess, sys, tarfile, tempfile, threading, time, urllib.request

repo, tag, hot_file, out, hot_out = sys.argv[1:6]
piece = int(sys.argv[6]) if len(sys.argv) > 6 else 4 << 20
host, name = repo.split("/", 1)


def get(url, accept=None, rng=0):
    # (Signed in where there is a token: a private package's too.)
    own = os.environ.get("GH_TOKEN")
    basic = {"Authorization": "Basic " + base64.b64encode(f"x:{own}".encode()).decode()} if own else {}
    token = json.load(urllib.request.urlopen(urllib.request.Request(f"https://{host}/token?scope=repository:{name}:pull&service={host}", headers=basic), timeout=60))["token"]
    headers = {"Authorization": f"Bearer {token}", **({"Accept": accept} if accept else {}), **({"Range": f"bytes={rng}-"} if rng else {})}
    r = urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=120)
    if rng and r.status != 206: raise OSError(f"asked from byte {rng}, given {r.status}")
    return r


manifest = json.load(get(f"https://{host}/v2/{name}/manifests/{tag}", "application/vnd.oci.image.manifest.v1+json"))
hot = [l.strip().lstrip("/") for l in open(hot_file) if l.strip()]
hot_set = set(hot)
keep = tempfile.mkdtemp(dir=os.path.dirname(os.path.abspath(out)))

sq = subprocess.Popen(["sqfstar", "-comp", "zstd", "-b", "256K", "-no-progress", "-quiet", "-force", out], stdin=subprocess.PIPE)
to = tarfile.open(fileobj=sq.stdin, mode="w|", format=tarfile.PAX_FORMAT, encoding="utf-8", errors="surrogateescape")
seen, later, later_links, held = set(), {}, [], 0
# (Each layer a folder, its folders inside taken apart into layers of their own; the root's layer holds the folders
# above them. Shallowest first: a folder comes before what is in it.)
folder = lambda l: l.get("annotations", {}).get("dev.superci.folder", "/")
layers = sorted(manifest["layers"], key=lambda l: (folder(l) != "/", folder(l).count("/"), folder(l)))
for n, layer in enumerate(layers):
    gz = subprocess.Popen([shutil.which("pigz") or "gzip", "-dc"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    # (The blob into pigz from a thread of its own, its output read here. A download cut short, as big layers' are at
    # times, goes on from where it stopped; what came is checked against the layer's size and digest.)
    failed = []
    def feed(layer=layer, dst=gz.stdin, failed=failed):
        url, size, done, sha, tries = f"https://{host}/v2/{name}/blobs/{layer['digest']}", layer["size"], 0, hashlib.sha256(), 0
        try:
            while done < size:
                try:
                    with get(url, rng=done) as src:
                        while chunk := src.read(1 << 20): dst.write(chunk); sha.update(chunk); done += len(chunk)
                except (OSError, http.client.HTTPException) as e:
                    if isinstance(e, BrokenPipeError): raise
                    print(f"layer {layer['digest'][7:19]}: cut at {done} of {size} ({e})", flush=True)
                if done < size:
                    tries += 1
                    if tries > 8: raise RuntimeError(f"cut at {done} of {size} bytes, eight times")
                    time.sleep(2 * tries)
            if done != size or "sha256:" + sha.hexdigest() != layer["digest"]: raise RuntimeError(f"{done} bytes not its digest")
        except Exception as e: failed.append(e)
        finally: dst.close()
    feeder = threading.Thread(target=feed, daemon=True); feeder.start()
    files = 0
    with tarfile.open(fileobj=gz.stdout, mode="r|", encoding="utf-8", errors="surrogateescape") as src:
        for m in src:
            m.name = m.name.removeprefix("./").lstrip("/") or "."
            if m.name in seen or os.path.basename(m.name).startswith(".wh."): continue
            seen.add(m.name)
            files += 1
            if m.isreg() and m.name in hot_set:
                # (Kept back for the end: its bytes on this disk meanwhile.)
                path = os.path.join(keep, str(len(later)))
                with open(path, "wb") as f:
                    data = src.extractfile(m)
                    while chunk := data.read(1 << 20): f.write(chunk)
                later[m.name] = (m, path)
                held += m.size
                continue
            if m.islnk():
                m.linkname = m.linkname.removeprefix("./").lstrip("/")
                if m.linkname in later: later_links.append(m); continue
            to.addfile(m, src.extractfile(m) if m.isreg() else None)
    feeder.join()
    if failed: sys.exit(f"layer {n}: {failed[0]}")
    if gz.wait() != 0: sys.exit(f"layer {n}: pigz failed")
    print(f"layer {n} ({folder(layer)}): {files} entries", flush=True)

# What a machine mounts on, which the copy leaves out: made, empty (/tmp and /var/tmp open to all, as on GitHub's).
for d, mode in [("proc", 0o555), ("sys", 0o555), ("dev", 0o755), ("run", 0o755), ("tmp", 0o1777), ("mnt", 0o755), ("boot", 0o755), ("media", 0o755),
                ("srv", 0o755), ("var/tmp", 0o1777), ("var/log", 0o755), ("var/lib/docker", 0o710), ("var/cache/apt/archives", 0o755), ("home/runner/work", 0o755)]:
    if d not in seen:
        m = tarfile.TarInfo(d); m.type, m.mode = tarfile.DIRTYPE, mode
        if d.startswith("home/runner"): m.uid = m.gid = 1001
        to.addfile(m); seen.add(d)
# The marker: a mebibyte no compressor shrinks, so it lies in the file as it is and says where the kept-back files begin.
marker = os.urandom(1 << 20)
m = tarfile.TarInfo("etc/superci/hot-start"); m.size, m.mode = len(marker), 0o644
to.addfile(m, io.BytesIO(marker))
for name, (m, path) in later.items():
    with open(path, "rb") as f: to.addfile(m, f)
    os.remove(path)
for m in later_links: to.addfile(m)
to.close(); sq.stdin.close()
if sq.wait() != 0: sys.exit("sqfstar failed")
os.rmdir(keep)

# Where the marker is: the hot list is the superblock's piece, then from the marker's piece to the end (the kept-back
# files and the file system's tables).
size = os.path.getsize(out)
with open(out, "rb") as f:
    used = struct.unpack("<Q", f.read(48)[40:48])[0]
    at, start, tail = 0, None, b""
    while start is None:
        chunk = f.read(64 << 20)
        if not chunk: break
        i = (tail + chunk).find(marker[:4096])
        if i >= 0: start = at - len(tail) + i
        tail = chunk[-4095:]; at += len(chunk)
if start is None: sys.exit("the marker is not in the file as it is (compressed?)")
pieces = [0] + list(range(max(1, start // piece), (min(used, size) - 1) // piece + 1))
json.dump(pieces, open(hot_out, "w"))
print(json.dumps({"bytes": size, "pieces": (size + piece - 1) // piece, "hot_pieces": len(pieces), "hot_mb": len(pieces) * piece >> 20,
                  "hot_files": len(later), "hot_files_mb": held >> 20, "hot_listed": len(hot), "entries": len(seen)}), flush=True)
