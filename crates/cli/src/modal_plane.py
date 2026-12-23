# A SuperCI control plane in your Modal workspace: a web endpoint GitHub sends jobs to, its state in a Modal Dict,
# its settings in a second Dict (written by the SuperCI dashboard), a schedule for the sweep, and one sandbox per
# job (GitHub's runner, registered just in time for that job). The control plane itself is SuperCI's Rust program
# (/opt/superci/plane, the same as on Cloudflare and AWS): this file hands it each request and does for it what only
# Modal's client can do. Deployed by the SuperCI dashboard with Modal's own `modal deploy`.
import asyncio
import base64
import hmac
import hashlib
import json
import os
import subprocess
import secrets
import time
import urllib.request
import warnings

# The image builder version every image here is built with (the runner's too), whatever the workspace's own is: the one
# SuperCI's Modal client was tested with (`IMAGE_BUILDER` in modal.rs). A client refuses a newer one than it knows, and
# a new workspace has Modal's newest. Read by Modal's client, so before it is imported.
os.environ["MODAL_IMAGE_BUILDER_VERSION"] = "__IMAGE_BUILDER__"

import modal


# What Modal says beside its answers (a client release it will stop taking): its client issues each as a ServerWarning.
# Heard here for the control plane's status (its `cloud:says`), so the dashboard says it before Modal stops taking it.
heard = []
_shown = warnings.showwarning


def hear(message, category, *rest, **kw):
    if issubclass(category, modal.exception.ServerWarning) and str(message) not in heard:
        heard.append(str(message))
    _shown(message, category, *rest, **kw)


warnings.showwarning = hear


# __RUNNER_COMMAND__

NAME = "__NAME__"
PLANE_ID = "__PLANE_ID__"
LABEL = "__LABEL__"

app = modal.App(NAME)
# Its jobs' sandboxes, in an app of their own: an update stops this app's old container as the new one starts (see the
# dashboard's `modal::deploy_plane`), and running jobs are not stopped with it.
JOBS = "__JOBS__"
jobs_app = []


async def jobs():
    if not jobs_app:
        jobs_app.append(await modal.App.lookup.aio(JOBS, create_if_missing=True))
    return jobs_app[0]

image = (
    modal.Image.debian_slim(python_version="3.12")
    .pip_install("fastapi[standard]==0.118.0")
    .add_local_file("/tmp/superci-plane", "/opt/superci/plane", copy=True)
    .add_local_file("/tmp/superci-job", "/opt/superci/superci-job", copy=True)
    .run_commands("chmod +x /opt/superci/plane")
)
# GitHub's runner image; the runner refuses root unless told it may (sandboxes start as root). With what GitHub's own
# runners have that it lacks and common actions use: xz and zstd (setup-zig's and others' archives, the cache's), zip,
# jq, git, and a C compiler (a Rust or Node build links with it).
runner_image = (
    modal.Image.from_registry("ghcr.io/actions/actions-runner:latest")
    .dockerfile_commands(["USER root", "RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends xz-utils zstd zip unzip jq git wget build-essential pkg-config && rm -rf /var/lib/apt/lists/*"])
    .env({"RUNNER_ALLOW_RUNASROOT": "1"})
)

# An image of the control plane's own (`superci runner_images`): a registry's address, made FROM GitHub's runner image
# with what a repository's jobs use in it already. Modal makes it once and keeps it by its address (a tag pushed again is
# not fetched again). The one thing checked is the runner, which starts the job: an image without it is not made, and
# the job says why.
NO_RUNNER = "test -x /home/runner/run.sh || { echo 'This image has no GitHub runner at /home/runner/run.sh: make it FROM ghcr.io/actions/actions-runner' >&2; exit 1; }"


def job_image(reference=None, secret=None):
    """The image a job's sandbox starts from: GitHub's runner image, or one of the control plane's own at `reference`
    (`secret`: the name of a Modal Secret with REGISTRY_USERNAME and REGISTRY_PASSWORD, for a private registry)."""
    if not reference:
        return runner_image
    return (
        modal.Image.from_registry(reference, secret=modal.Secret.from_name(secret) if secret else None)
        .dockerfile_commands(["USER root", f"RUN {NO_RUNNER}"])
        .env({"RUNNER_ALLOW_RUNASROOT": "1"})
    )


def image_refused(reference, e):
    """What a job is told when Modal could not make a sandbox from an image of the control plane's own (it is not in
    its registry, its registry is private and its Secret is missing or wrong, or it has no runner), or None when what
    failed was not the image (a build cut short, or timed out, is tried again)."""
    said = str(e)
    if isinstance(e, modal.exception.NotFoundError) or (isinstance(e, modal.exception.RemoteError) and said.startswith("Image build") and " failed" in said):
        return (f"Modal could not start from the image {reference}: Modal must be able to pull it (a private registry with a Modal Secret, "
                f"see `superci help runner_images`), and it must be made FROM ghcr.io/actions/actions-runner. Modal: {said}")
    return None


# __OWN_IMAGES__

# Jobs as Modal Functions (`superci runners update modal --mode=function`): deployed apart, as `superci-jobs-<id>` (see
# modal_jobs.py), one Function per image, named by its address.
def function_name(reference=None, secret=None):
    """The Function a job's image runs as: `run` for GitHub's runner image, else `run_` and the first 12 hex digits of
    the SHA-256 of its address and Secret (the same in the control plane's and the launcher's code)."""
    if not reference:
        return "run"
    return "run_" + hashlib.sha256(f"{reference}\n{secret or ''}".encode()).hexdigest()[:12]


async def start_function(jobs, q, cores, ram_gb, max_minutes, gpu):
    """A job's runner as a preemptible Function call of the app `jobs`, told the link it says a preemption with; its
    call's id (`fc-…`). A Function not deployed (Function mode set, or an image changed, and not deployed since) is
    said, as Modal refusing it."""
    name = function_name(q.get("image"), q.get("image_secret"))
    try:
        f = modal.Function.from_name(jobs, name).with_options(cpu=(cores,) * 2, memory=(ram_gb * 1024,) * 2, timeout=max_minutes * 60, gpu=gpu)
        call = await f.spawn.aio(q["jit"], q.get("fail"), q.get("notice"), *([q["check"]] if q.get("check") else []))
    except modal.exception.NotFoundError as e:
        return None, (f"Modal refused: no Function {name} in the app {jobs} (Function mode deploys one per image: "
                      f"`superci runners create modal`, or `modal --account=WORKSPACE`, deploys them again). Modal: {e}")
    return call.object_id, None


async def stop_machine(id):
    """Ends a job's sandbox (`sb-…`) or Function call (`fc-…`, its container with it)."""
    if id.startswith("fc-"):
        await modal.FunctionCall.from_id(id).cancel.aio(terminate_containers=True)
    else:
        sandbox = await modal.Sandbox.from_id.aio(id)
        await sandbox.terminate.aio()


FUNCTIONS = f"superci-functions-{PLANE_ID}"
state = modal.Dict.from_name(f"{NAME}-state", create_if_missing=True)
# Each kind of record (the key up to its first colon: job, live, rline, …) in a Dict of its own, so listing one kind
# never reads every record. Before, all were in `state`: until they are moved (`migrate`, at each sweep), what is not
# found in its kind's Dict is looked for there too.
kinds = {}
layout = {"kinds": False}


def kind_of(key):
    kind = key.split(":", 1)[0] if ":" in key else "_"
    safe = "".join(c if c.isalnum() or c in "-_" else "t" for c in kind)[:24] or "_"
    if safe not in kinds:
        kinds[safe] = modal.Dict.from_name(f"{NAME}-k-{safe}", create_if_missing=True)
    return kinds[safe]


async def moved():
    if not layout["kinds"]:
        layout["kinds"] = (await state.get.aio("__layout")) == "kinds"
    return layout["kinds"]
settings = modal.Dict.from_name(f"{NAME}-settings", create_if_missing=True)


async def read_settings():
    """Touch each entry so Modal's seven-day inactivity expiry cannot remove settings kept only through listings."""
    keys = [k async for k in settings.keys.aio()]
    values = await asyncio.gather(*(settings.get.aio(k) for k in keys))
    return {k: v for k, v in zip(keys, values) if v is not None}


# Modal drops a Dict entry after seven days with no read or write of it (its documentation: "An individual Dict entry
# will expire after 7 days of inactivity"), and a listing is not said to count. A control plane nobody uses for a week
# (no job, no request) reads nothing, so once a day every entry of each of its Dicts is read: the settings Dict, the
# old one and each kind's, found by Modal's own listing (kinds made by an earlier version too). Read only, never
# written back, so what is taken out meanwhile stays out. Records with an end still go at their end (`expire`).
KEEP_ALIVE_EVERY = 24 * 3600
KEEP_ALIVE_SIDE_BY_SIDE = 32


def ours(name):
    return name in (f"{NAME}-state", f"{NAME}-settings") or name.startswith(f"{NAME}-k-")


async def keep_alive():
    """Reads every entry of this control plane's Dicts when a day has passed since the last time; how many it read."""
    last = await state.get.aio("__kept_alive_at")
    if last is not None and time.time() - float(last) < KEEP_ALIVE_EVERY:
        return 0
    side_by_side = asyncio.Semaphore(KEEP_ALIVE_SIDE_BY_SIDE)

    async def read(d, k):
        async with side_by_side:
            await d.get.aio(k)

    read_now = 0
    for d in await modal.Dict.objects.list.aio():
        if ours(d.name):
            keys = [k async for k in d.keys.aio()]
            await asyncio.gather(*(read(d, k) for k in keys))
            read_now += len(keys)
    await state.put.aio("__kept_alive_at", str(time.time()))
    return read_now


# How many messages a container answers side by side: each by a control plane program of its own, as AWS's Lambda
# answers its requests (each store operation atomic in itself; the upkeep already runs in a container of its own).
SIDE_BY_SIDE = 8


class Plane:
    """The control plane programs of a container, each answering one message at a time."""

    def __init__(self):
        self.free = []
        self.slots = asyncio.Semaphore(SIDE_BY_SIDE)
        self.cached = ({}, 0.0)
        # A swap is a read then a write (a Dict has no write over what was read): one at a time, so two programs
        # answering side by side never both take what one read (a job claimed twice, a write of settings lost). This
        # is the one container that writes: at most one runs (`max_containers=1`), the schedule has the sweep run in
        # it (see `sweep`), and an update stops the old one as the new one starts (Modal's `recreate` deploy
        # strategy: see the dashboard's `modal::deploy_plane`).
        self.swapping = asyncio.Lock()

    def process(self):
        """A program not answering anything now, or a new one."""
        while self.free:
            p = self.free.pop()
            if p.poll() is None:
                return p
        env = dict(os.environ, PLANE_ID=PLANE_ID, LABEL=LABEL)
        return subprocess.Popen(["/opt/superci/plane"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env)

    async def secrets(self, bearer="", fresh=False):
        values, at = self.cached
        # A dashboard key not seen yet (a new session set it a moment ago), or a move's step (it needs what the
        # dashboard wrote a moment ago): read again now, at most every second.
        unknown = fresh or (len(bearer) >= 16 and not any(k.startswith("DEVICE_KEY_") and v == bearer for k, v in values.items()))
        if time.time() - at > (1 if unknown else 10):
            values = await read_settings()
            self.cached = (values, time.time())
        return values

    async def get(self, key):
        value = await kind_of(key).get.aio(key)
        if value is None and not await moved():
            value = await state.get.aio(key)
        return value

    async def drop(self, key):
        """A record taken out, from its kind's Dict and (until the records are moved) the old one."""
        for d in ([kind_of(key)] + ([] if await moved() else [state])):
            try:
                await d.pop.aio(key)
            except KeyError:
                pass

    async def end(self, key, until):
        """A record's end, kept beside it as the control plane's `io::Ending` keeps one (the same records): its end
        (`~e:<key>`) and a mark that sorts by it (`~x:<until>:<key>`) for `expire`; written without one, it has none
        (an older mark then removes nothing). Written side by side: each is a call to Modal's API."""
        if until is None:
            await self.drop(f"~e:{key}")
        else:
            mark = f"~x:{int(until):013d}:{key}"
            await asyncio.gather(kind_of(f"~e:{key}").put.aio(f"~e:{key}", str(until)), kind_of(mark).put.aio(mark, ""))

    async def answer(self, q):
        op = q["op"]
        if op == "get":
            return {"value": await self.get(q["key"])}
        if op == "get_many":
            # Side by side: each is a call to Modal's API (the status a page shows asks for some 150 records).
            return {"values": list(await asyncio.gather(*(self.get(k) for k in q["keys"])))}
        if op == "put":
            await asyncio.gather(kind_of(q["key"]).put.aio(q["key"], q["value"]), self.end(q["key"], q.get("until")))
            return {}
        if op == "put_if_absent":
            if not await moved() and (await state.get.aio(q["key"])) is not None:
                return {"created": False}
            created = bool(await kind_of(q["key"]).put.aio(q["key"], q["value"], skip_if_exists=True))
            if created:
                await self.end(q["key"], None)
            return {"created": created}
        if op == "swap":
            # Read, then written, one swap at a time in this container (see `swapping`).
            async with self.swapping:
                if await self.get(q["key"]) != q.get("was"):
                    return {"swapped": False}
                await asyncio.gather(kind_of(q["key"]).put.aio(q["key"], q["value"]), self.end(q["key"], q.get("until")))
                return {"swapped": True}
        if op == "delete":
            await asyncio.gather(self.drop(q["key"]), self.drop(f"~e:{q['key']}"))
            return {}
        if op == "expire":
            # What has passed its end, by its marks: taken out while the mark is still its end (written again since,
            # it keeps its newer one); each mark that is due goes.
            due = []
            for mark, _ in (await self.answer({"op": "list", "prefix": "~x:"}))["items"]:
                until, _, key = mark[3:].partition(":")
                if until.isdigit() and key and int(until) <= q["now_ms"]:
                    due.append((mark, int(until), key))

            async def gone(mark, until, key):
                ended = await self.get(f"~e:{key}") == str(until)
                if ended:
                    await asyncio.gather(self.drop(key), self.drop(f"~e:{key}"))
                await self.drop(mark)
                return ended
            return {"gone": sum(await asyncio.gather(*(gone(*d) for d in due)))}
        if op == "list":
            items = {k: v async for k, v in kind_of(q["prefix"]).items.aio() if isinstance(k, str) and k.startswith(q["prefix"])}
            if not await moved():
                async for k, v in state.items.aio():
                    if isinstance(k, str) and k.startswith(q["prefix"]) and k not in items:
                        items[k] = v
            return {"items": sorted(([k, v] for k, v in items.items()), key=lambda kv: kv[0])}
        if op == "migrate":
            # Moves up to `budget` records from the old Dict into their kinds' (not over one written there since).
            if await moved():
                return {"done": True}
            budget, batch = q.get("budget", 500), []
            async for k in state.keys.aio():
                if isinstance(k, str) and not k.startswith("__"):
                    batch.append(k)
                    if len(batch) > budget:
                        break
            for k in batch[:budget]:
                value = await state.get.aio(k)
                if value is not None:
                    await kind_of(k).put.aio(k, value, skip_if_exists=True)
                try:
                    await state.pop.aio(k)
                except KeyError:
                    pass
            if len(batch) > budget or (batch and budget == 0):
                return {"done": False}
            await state.put.aio("__layout", "kinds")
            layout["kinds"] = True
            return {"done": True}
        if op == "wake":
            due = await state.get.aio("__wake_at")
            if due is None or q["at_ms"] < due:
                await state.put.aio("__wake_at", q["at_ms"])
            return {}
        if op == "sandbox_start":
            if q.get("function"):
                id, error = await start_function(FUNCTIONS, q, float(q["cores"]), int(q["ram_gb"]), int(q["max_minutes"]), q.get("gpu"))
                return {"error": error} if error else {"id": id}
            size = dict(cpu=(float(q["cores"]),) * 2, memory=(int(q["ram_gb"]) * 1024,) * 2, timeout=int(q["max_minutes"]) * 60, gpu=q.get("gpu"))
            try:
                if q.get("order"):
                    sandbox = await own_sandbox(await jobs(), q, **size)
                    return {"id": sandbox.object_id} if sandbox else {"fetching": True}
                image = job_image(q.get("image"), q.get("image_secret"))
                if q.get("image") and q.get("waits") and not await fetched(await jobs(), q["image"], image, q["waits"]):
                    return {"fetching": True}
                sandbox = await modal.Sandbox.create.aio(
                    *runner_command(q["jit"], q.get("fail"), q.get("check"), q),
                    app=await jobs(), image=image, workdir="/home/runner",
                    # The cores the control plane sends: as many as the CPUs the job asks for, as a job sees them (one
                    # a core, see providers/modal). Held to what it asks for, so it is billed exactly that (Modal bills
                    # the higher of reserved and used).
                    # Its GPU: one of Modal's ("T4", "L4", …), or none.
                    **size,
                )
            except modal.exception.InvalidError as e:
                # What was asked cannot be had (no GPUs without a payment method): said as it is, not tried again.
                return {"error": f"Modal refused: {e}"}
            except (modal.exception.NotFoundError, modal.exception.RemoteError) as e:
                if q.get("order"):
                    return {"error": f"Modal refused: {e}"}
                refused = q.get("image") and image_refused(q["image"], e)
                if not refused:
                    raise
                return {"error": refused}
            return {"id": sandbox.object_id}
        if op == "sandbox_snapshot":
            return {"id": await keep_disk(q["id"])}
        if op == "job_program":
            with open("/opt/superci/superci-job", "rb") as f:
                return {"program": base64.b64encode(f.read()).decode()}
        if op == "sandbox_stop":
            await stop_machine(q["id"])
            return {}
        return {"error": f"unknown question {op}"}

    async def run(self, message):
        async with self.slots:
            p = self.process()
            try:
                m = await self.exchange(p, message)
            except BaseException:
                # (Left mid-message: not handed another.)
                p.kill()
                raise
            self.free.append(p)
            return m

    async def exchange(self, p, message):
        auth = message.get("headers", {}).get("authorization", "")
        fresh = message.get("url", "").split("?")[0].split("/", 3)[-1].startswith("move/")
        message["secrets"] = await self.secrets(auth[7:] if auth.startswith("Bearer ") else "", fresh)

        def write(obj):
            p.stdin.write((json.dumps(obj) + "\n").encode())
            p.stdin.flush()

        await asyncio.to_thread(write, message)
        while True:
            line = await asyncio.to_thread(p.stdout.readline)
            if not line:
                raise RuntimeError("the control plane stopped")
            m = json.loads(line)
            if m.get("type") != "ask":
                return m
            try:
                a = await self.answer(m)
            except Exception as e:  # what Modal said goes back to the control plane as its error
                a = {"error": f"{type(e).__name__}: {e}"}
            await asyncio.to_thread(write, a)


plane = Plane()
told = set()


async def after(url, what):
    """Has a program do what the control plane left for after an answer (see `later` in the program)."""
    m = await plane.run({"kind": "later", "url": url, "what": what})
    if m.get("error"):
        print(f"superci: {m['error']}")
    await tell()


async def sweep_key():
    """What the schedule shows the web container to have it run the sweep there (see `sweep`): made once, in the state
    Dict only this app reads."""
    await state.put.aio("__sweep_key", secrets.token_hex(24), skip_if_exists=True)
    return await state.get.aio("__sweep_key")


async def run_sweep():
    m = await plane.run({"kind": "alarm"})
    await tell()
    if m.get("error"):
        print(f"superci: {m['error']}")


async def tell():
    """Keeps what Modal said that the status does not have yet, as the control plane keeps a launcher's (`cloud:says`:
    once each, the newest ten)."""
    new = [s for s in heard if s not in told]
    if not new:
        return
    kept = json.loads(await kind_of("cloud:says").get.aio("cloud:says") or "[]")
    for s in new:
        if {"cloud": "modal", "said": s} not in kept:
            kept.append({"cloud": "modal", "said": s})
    await kind_of("cloud:says").put.aio("cloud:says", json.dumps(kept[-10:]))
    told.update(new)


@app.function(image=image, max_containers=1, scaledown_window=300, timeout=900)
@modal.concurrent(max_inputs=50)
@modal.asgi_app(label=NAME)
def web():
    from fastapi import FastAPI, Request
    from fastapi.responses import Response
    from starlette.background import BackgroundTask

    api = FastAPI(docs_url=None, redoc_url=None, openapi_url=None)

    # The sweep, asked by the schedule (see `sweep`): run here, beside the requests, so its swaps and theirs are made
    # one at a time (see `Plane.swapping`). Not the control plane's own: answered here, and only with the key.
    @api.post("/.superci/sweep")
    async def sweep_here(request: Request):
        if not hmac.compare_digest(request.headers.get("x-superci-sweep", ""), await sweep_key()):
            return Response(status_code=404)
        await run_sweep()
        return Response(status_code=204)

    @api.api_route("/{path:path}", methods=["GET", "POST", "PUT", "DELETE", "PATCH", "HEAD"])
    async def handle(request: Request, path: str):
        body = await request.body()
        query = f"?{request.url.query}" if request.url.query else ""
        url = f"https://{request.headers.get('host', '')}{request.url.path}{query}"
        m = await plane.run({"kind": "request", "method": request.method, "url": url, "headers": dict(request.headers),
                             "body": base64.b64encode(body).decode()})
        await tell()
        headers = {k: v for k, v in m.get("headers", {}).items() if k.lower() not in ("content-length", "transfer-encoding")}
        # An answer that says to wait (a runner asking for a message when there is none) waits here, the program let
        # go: the requests behind it are answered meanwhile.
        hold = next((v for k, v in headers.items() if k.lower() == "x-superci-hold"), None)
        if hold and hold.isdigit():
            await asyncio.sleep(int(hold) / 1000)
        # What the control plane left for after its answer (a queued job's sandbox): GitHub has its answer first (it
        # waits ten seconds), then a program is given it.
        left = BackgroundTask(after, url, m["later"]) if m.get("later") else None
        return Response(content=base64.b64decode(m.get("body", "")), status_code=m.get("status", 500), headers=headers, background=left)

    return api


# Its container goes as soon as it is done (2 s): with Modal's default (a minute) a sweep every minute kept one up
# around the clock, a standing cost of about $5 a month.
@app.function(image=image, schedule=modal.Period(minutes=1), timeout=600, scaledown_window=2)
async def sweep():
    """Has the control plane's sweep run when one is due (it asks for the next one itself): in the web container, where
    every request is answered, so the sweep's writes and the requests' are never made side by side by two containers
    (a Dict has no write over what was read). Not answered there: asked again at the next minute."""
    # An idle CI still needs everything it keeps next week (see `keep_alive`).
    try:
        await keep_alive()
    except Exception as e:
        print(f"superci: its records were not kept alive ({e}): tried again in a minute")
    due = await state.get.aio("__wake_at")
    if due is None or due > time.time() * 1000:
        return
    try:
        await state.pop.aio("__wake_at")
    except KeyError:
        pass
    url, key = await web.get_web_url.aio(), await sweep_key()
    asked = urllib.request.Request(f"{url}/.superci/sweep", method="POST", headers={"x-superci-sweep": key})
    try:
        await asyncio.to_thread(lambda: urllib.request.urlopen(asked, timeout=590).close())
    except Exception as e:
        print(f"superci: the sweep was not run ({e}): asked again in a minute")
        await state.put.aio("__wake_at", int(time.time() * 1000))
