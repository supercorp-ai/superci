#!/usr/bin/env python3
"""A folder packed as an OCI image of one layer (gzip), in a folder: the twins of an image, given on as `<tag>-twins`.

Usage: sudo python3 layer.py <folder> <out> <tag>   (TWINS: how they were made, kept as the label dev.superci.twins)

The layer's files are under the image's root as the folder has them; superci-host unpacks it after the image's own.
"""
import hashlib, json, os, subprocess, sys

folder, out, tag = sys.argv[1:4]
os.makedirs(f"{out}/blobs/sha256", exist_ok=True)
tmp = f"{out}/layer.tar.gz"
tar = subprocess.Popen(["tar", "--create", "--file=-", "--numeric-owner", "--sort=name", "--owner=0", "--group=0", "-C", folder, "."], stdout=subprocess.PIPE)
gz = subprocess.Popen(["pigz", "-6"], stdin=subprocess.PIPE, stdout=open(tmp, "wb"))
diff = hashlib.sha256()
while chunk := tar.stdout.read(1 << 20): diff.update(chunk); gz.stdin.write(chunk)
gz.stdin.close()
if tar.wait() or gz.wait(): sys.exit("packing the twins failed")
h = hashlib.sha256()
with open(tmp, "rb") as f:
    while chunk := f.read(1 << 20): h.update(chunk)
digest, size = h.hexdigest(), os.path.getsize(tmp)
os.replace(tmp, f"{out}/blobs/sha256/{digest}")

def blob(obj):
    b = json.dumps(obj, separators=(",", ":"), sort_keys=True).encode()
    d = hashlib.sha256(b).hexdigest()
    with open(f"{out}/blobs/sha256/{d}", "wb") as f: f.write(b)
    return {"digest": f"sha256:{d}", "size": len(b)}

labels = {"dev.superci.twins": os.environ.get("TWINS", ""), "dev.superci.twins-of": tag, "org.opencontainers.image.source": "https://github.com/supercorp-ai/superci"}
config = blob({"architecture": "amd64", "os": "linux", "config": {"Labels": labels}, "rootfs": {"type": "layers", "diff_ids": [f"sha256:{diff.hexdigest()}"]}})
manifest = blob({"schemaVersion": 2, "mediaType": "application/vnd.oci.image.manifest.v1+json", "config": {"mediaType": "application/vnd.oci.image.config.v1+json", **config},
                 "layers": [{"mediaType": "application/vnd.oci.image.layer.v1.tar+gzip", "digest": f"sha256:{digest}", "size": size}], "annotations": labels})
json.dump({"schemaVersion": 2, "manifests": [{"mediaType": "application/vnd.oci.image.manifest.v1+json", **manifest, "annotations": {"org.opencontainers.image.ref.name": "image"}}]},
          open(f"{out}/index.json", "w"))
json.dump({"imageLayoutVersion": "1.0.0"}, open(f"{out}/oci-layout", "w"))
print(json.dumps({"twins-of": tag, "mb": size >> 20}))
