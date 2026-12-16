#!/usr/bin/python3
# Docker's runtime on a Mac's x64 job, run by Rosetta. Each container's config, before runc creates it:
# - a hook that runs another process's /proc/PID/exe (dockerd's own libnetwork-setkey) would start Rosetta itself; it is
#   pointed at that process's x64 program instead;
# - a glibc container gets openat2 back (Rosetta has none; Ubuntu 26.04's tar needs it): the twins' shim, mounted and
#   preloaded. (Not in a musl one, whose loader would say at each start that it cannot load it.)
import json, os, re, sys
SHIM, AT = "/.twin/openat2.so", "/run/superci/openat2.so"
a = sys.argv[1:]
bundle = None
for i, x in enumerate(a):
    if x in ("--bundle", "-b") and i + 1 < len(a): bundle = a[i + 1]
    elif x.startswith("--bundle="): bundle = x.split("=", 1)[1]
if bundle and ("create" in a or "run" in a):
    p = os.path.join(bundle, "config.json")
    try:
        c = json.load(open(p)); changed = False
        for hooks in (c.get("hooks") or {}).values():
            for h in hooks:
                m = re.fullmatch(r"/proc/(\d+)/exe", h.get("path", ""))
                if m:
                    exe = open(f"/proc/{m.group(1)}/cmdline", "rb").read().split(b"\0")[0].decode()
                    h["path"] = exe if exe.startswith("/") else "/usr/bin/" + exe; changed = True
        root = os.path.join(bundle, (c.get("root") or {}).get("path", "rootfs"))
        if os.path.exists(SHIM) and os.path.lexists(os.path.join(root, "lib64/ld-linux-x86-64.so.2")):
            c.setdefault("mounts", []).append({"destination": AT, "type": "bind", "source": SHIM, "options": ["rbind", "ro"]})
            env = c.setdefault("process", {}).setdefault("env", [])
            have = next((i for i, e in enumerate(env) if e.startswith("LD_PRELOAD=")), None)
            if have is None: env.append(f"LD_PRELOAD={AT}")
            else: env[have] = f"LD_PRELOAD={AT}:{env[have].split('=', 1)[1]}"
            changed = True
        if changed: json.dump(c, open(p, "w"))
    except Exception as e: print(f"runc-rosetta: {e}", file=sys.stderr)
# (A process started in such a container later, as `docker exec` starts a container job's steps: preloaded too.)
def flag(name):
    for i, x in enumerate(a):
        if x == name and i + 1 < len(a): return a[i + 1]
        if x.startswith(name + "="): return x.split("=", 1)[1]
proc = flag("--process") if "exec" in a else None
if proc:
    try:
        state = json.load(open(os.path.join(flag("--root") or "/run/runc", a[-1], "state.json")))
        if any(m.get("destination") == AT for m in state.get("config", {}).get("mounts", [])):
            q = json.load(open(proc)); env = q.setdefault("env", [])
            if not any(e.startswith(f"LD_PRELOAD={AT}") for e in env):
                have = next((i for i, e in enumerate(env) if e.startswith("LD_PRELOAD=")), None)
                if have is None: env.append(f"LD_PRELOAD={AT}")
                else: env[have] = f"LD_PRELOAD={AT}:{env[have].split('=', 1)[1]}"
                json.dump(q, open(proc, "w"))
    except Exception as e: print(f"runc-rosetta: {e}", file=sys.stderr)
os.execv("/usr/bin/runc", ["runc"] + a)
