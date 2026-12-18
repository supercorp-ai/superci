# A packed image (image-reader's index, hot list, reader and pieces) published to a container registry, every file
# a blob named by its own SHA-256, as image-reader reads it there (see crates/image-reader). The pieces are read from
# a packed folder or from the address an image is published at now, each checked against the index as it goes; what
# the registry has already (a piece the last image had too) is passed by. One manifest holds them all, so the registry
# keeps them; it is tagged with each of `<tag>` (several: comma between; SETUP in the environment: kept as its
# `dev.superci.setup`). With --reader, the index names that reader program instead (a new index, so a new
# address). Prints the image's address: the index's blob.
#   GH_TOKEN=... python3 push-pieces.py <folder or https address> ghcr.io/<owner>/<repository> <tag>[,<tag>…] [--reader FILE]
import base64, concurrent.futures, hashlib, json, os, sys, time, urllib.error, urllib.request

src, ref, tag = sys.argv[1:4]
reader = sys.argv[sys.argv.index("--reader") + 1] if "--reader" in sys.argv else None
host, repo = ref.split("/", 1)
api = f"https://{host}/v2/{repo}"
token = [None]


def renew():
    basic = base64.b64encode(f"x:{os.environ['GH_TOKEN']}".encode()).decode()
    req = urllib.request.Request(f"https://{host}/token?service={host}&scope=repository:{repo}:pull,push", headers={"Authorization": f"Basic {basic}"})
    token[0] = json.load(urllib.request.urlopen(req, timeout=30))["token"]


def call(method, url, body=None, headers={}, ok=(200, 201, 202)):
    """A request to the registry, with its token (taken again when it ends); a passing failure asked again."""
    for attempt in range(8):
        req = urllib.request.Request(url, data=body, method=method, headers={"Authorization": f"Bearer {token[0]}", **headers})
        try:
            r = urllib.request.urlopen(req, timeout=300)
            return r.status, r.headers, r.read()
        except urllib.error.HTTPError as e:
            if e.code in ok or (method == "HEAD" and e.code == 404): return e.code, e.headers, b""
            if e.code == 401: renew(); continue
            if e.code not in (408, 429, 500, 502, 503, 504): raise SystemExit(f"{method} {url}: {e.code} {e.read()[:300]!r}")
        except (urllib.error.URLError, TimeoutError, ConnectionError) as e:
            print(f"{method} {url}: {e}, again", file=sys.stderr)
        time.sleep(min(60, 2 ** attempt))
    raise SystemExit(f"{method} {url}: gave up")


def read(name):
    if src.startswith("https://"):
        for attempt in range(6):
            try: return urllib.request.urlopen(urllib.request.Request(f"{src}/{name}", headers={"User-Agent": "curl/8"}), timeout=120).read()
            except Exception as e: print(f"{src}/{name}: {e}, again", file=sys.stderr); time.sleep(2 ** attempt)
        raise SystemExit(f"{src}/{name}: could not be read")
    return open(os.path.join(src, name), "rb").read()


def push(data, want=None):
    """One blob, unless the registry has it; checked against the checksum it is meant to have."""
    sum = hashlib.sha256(data).hexdigest()
    if want and sum != want: raise SystemExit(f"a file is not what the index says ({sum} for {want})")
    if call("HEAD", f"{api}/blobs/sha256:{sum}")[0] == 200: return sum, len(data), False
    _, h, _ = call("POST", f"{api}/blobs/uploads/", b"", {"Content-Length": "0"})
    at = h["Location"]
    at = at if at.startswith("https://") else f"https://{host}{at}"
    call("PUT", f"{at}{'&' if '?' in at else '?'}digest=sha256:{sum}", data, {"Content-Type": "application/octet-stream", "Content-Length": str(len(data))})
    return sum, len(data), True


renew()
index = json.loads(read("index.json"))
sums = index["sha256"]
files = []  # (blob checksum, size)
if reader:
    data = open(reader, "rb").read()
    files.append(push(data)[:2])
    index["readers"] = {"x86_64": hashlib.sha256(data).hexdigest()}
elif index.get("readers", {}).get("x86_64"):
    files.append(push(read("reader-x86_64"), index["readers"]["x86_64"])[:2])
if index.get("hot"): files.append(push(read("hot.json"), index["hot"])[:2])

started, sent, passed = time.time(), [0], [0]
def piece(i):
    # (One the registry has: not read again.)
    code, h, _ = call("HEAD", f"{api}/blobs/sha256:{sums[i]}")
    if code == 200:
        passed[0] += 1
        return sums[i], int(h["Content-Length"])
    sum, size, new = push(read(f"p/{i:06d}"), sums[i])
    if new: sent[0] += size
    else: passed[0] += 1
    if i % 200 == 0: print(f"piece {i} of {len(sums)}: {sent[0] >> 20} MB sent, {passed[0]} passed by, {time.time() - started:.0f} s", flush=True)
    return sum, size
with concurrent.futures.ThreadPoolExecutor(16) as ex: files += list(ex.map(piece, range(len(sums))))

body = json.dumps(index, separators=(",", ":")).encode()
isum, isize, _ = push(body)
files.append((isum, isize))
empty = push(b"{}")
layers, seen = [], set()
for s, n in files:
    if s not in seen: seen.add(s); layers.append({"mediaType": "application/octet-stream", "digest": f"sha256:{s}", "size": n})
manifest = {"schemaVersion": 2, "mediaType": "application/vnd.oci.image.manifest.v1+json", "artifactType": "application/vnd.superci.image-pieces.v1",
            "config": {"mediaType": "application/vnd.oci.empty.v1+json", "digest": f"sha256:{empty[0]}", "size": 2},
            "layers": layers, "annotations": {"dev.superci.index": f"sha256:{isum}", **({"dev.superci.setup": os.environ["SETUP"]} if os.environ.get("SETUP") else {})}}
# (Each tag once every piece is there: one that moves, as `full-ubuntu24`, never names a part-sent image.)
for t in tag.split(","): call("PUT", f"{api}/manifests/{t}", json.dumps(manifest).encode(), {"Content-Type": "application/vnd.oci.image.manifest.v1+json"})
print(f"{len(sums)} pieces, {sent[0] >> 20} MB sent, {passed[0]} passed by, in {time.time() - started:.0f} s; manifest {len(json.dumps(manifest)) >> 10} KB, tagged {tag}")
print(f"https://{host}/v2/{repo}/blobs/sha256:{isum}")
