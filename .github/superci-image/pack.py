#!/usr/bin/env python3
"""GitHub's runner image, as it is on the runner this runs on, packed as an OCI image (gzip layers) in a folder.

Usage: sudo python3 pack.py <out> <arch>   (arch: amd64 or arm64)

Layers by folder (big tool folders each their own), in a fixed order; what is the runner's own, the machine's own or
secret-ish (keys, the hosted agent, logs, the job's work folder) is left out. The version GitHub says is kept as the
image's labels.
"""
import hashlib, json, os, subprocess, sys

out, arch = sys.argv[1], sys.argv[2]

# Never in the image: the system's live folders, the runner (superci-host puts its own), the machine's own state.
LEFT_OUT = [
    "proc", "sys", "dev", "run", "tmp", "mnt", "boot", "lost+found", "media", "srv", "snap", "swapfile",
    "home/runner/work", "home/runner/actions-runner", "home/runner/.ssh", "root/.ssh", "home/runner/.docker/config.json",
    "opt/hca", "opt/runner-cache", "opt/volume-initializer", "opt/post-generation",
    "var/lib/waagent", "var/lib/cloud", "var/lib/docker", "var/lib/containerd", "var/log", "var/tmp", "var/cache/apt/archives",
    "etc/ssh/ssh_host_*", "etc/machine-id", "var/lib/dbus/machine-id", "etc/hostname", "etc/hosts", "etc/resolv.conf",
    "var/lib/systemd/random-seed", "var/lib/sudo",
    # Software whose terms allow no copies given on: the Android SDK (its licence: no redistribution), CodeQL (GitHub's
    # CodeQL terms), Google Chrome and Microsoft Edge with its driver (their EULAs). A computer fetches these itself.
    "usr/local/lib/android", "opt/hostedtoolcache/CodeQL", "opt/google/chrome", "opt/microsoft/msedge",
    "usr/local/share/edge_driver",
]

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
diff_ids, descriptors = [], []
for path, inner in layers:
    tmp = f"{out}/layer.tar.gz"
    excludes = [f"--exclude=./{x}" for x in LEFT_OUT + inner]
    tar = subprocess.Popen(["tar", "--create", "--file=-", "--one-file-system", "--numeric-owner", "--xattrs", "--sort=name",
                            "--ignore-failed-read", "--warning=no-file-changed", "--warning=no-file-removed", "--warning=no-file-ignored",
                            *excludes, "-C", "/", f"./{path}" if path != "." else "."], stdout=subprocess.PIPE)
    gz = subprocess.Popen(["pigz", "-6"], stdin=subprocess.PIPE, stdout=open(tmp, "wb"))
    diff = hashlib.sha256()
    while chunk := tar.stdout.read(1 << 20):
        diff.update(chunk)
        gz.stdin.write(chunk)
    gz.stdin.close()
    # (tar's 1: files changed as it read them, as on a running machine; anything else is a failure.)
    if tar.wait() not in (0, 1) or gz.wait() != 0: sys.exit(f"packing {path} failed")
    h = hashlib.sha256()
    with open(tmp, "rb") as f:
        while chunk := f.read(1 << 20): h.update(chunk)
    digest, size = h.hexdigest(), os.path.getsize(tmp)
    os.replace(tmp, f"{out}/blobs/sha256/{digest}")
    diff_ids.append(f"sha256:{diff.hexdigest()}")
    descriptors.append({"mediaType": "application/vnd.oci.image.layer.v1.tar+gzip", "digest": f"sha256:{digest}", "size": size,
                        "annotations": {"dev.superci.folder": "/" if path == "." else f"/{path}"}})
    print(f"{path}: {size >> 20} MB", flush=True)

def blob(obj):
    b = json.dumps(obj, separators=(",", ":"), sort_keys=True).encode()
    d = hashlib.sha256(b).hexdigest()
    with open(f"{out}/blobs/sha256/{d}", "wb") as f: f.write(b)
    return {"digest": f"sha256:{d}", "size": len(b)}

said = {g["group"]: g["detail"] for g in json.load(open("/imagegeneration/imagedata.json"))}
image = dict(l.split(": ", 1) for l in said["Runner Image"].splitlines() if ": " in l)
labels = {"dev.superci.github-image": image.get("Image", ""), "dev.superci.github-version": image.get("Version", ""),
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
