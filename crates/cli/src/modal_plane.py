# A SuperCI control plane in your Modal workspace: a web endpoint GitHub sends jobs to, its state in a Modal Dict,
# its settings in a second Dict (written by the SuperCI dashboard), a schedule for the sweep, and one sandbox per
# job (GitHub's runner, registered just in time for that job). The control plane itself is SuperCI's Rust program
# (/opt/superci/plane, the same as on Cloudflare and AWS): this file hands it each request and does for it what only
# Modal's client can do. Deployed by the SuperCI dashboard with Modal's own `modal deploy`.
import asyncio
import base64
import concurrent.futures
import contextlib
import hmac
import hashlib
import json
import os
import subprocess
import secrets
import time
import urllib.request
import warnings
import weakref
import zlib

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


def kind_name(key):
    kind = key.split(":", 1)[0] if ":" in key else "_"
    return "".join(c if c.isalnum() or c in "-_" else "t" for c in kind)[:24] or "_"


def kind_of(key):
    safe = kind_name(key)
    if safe not in kinds:
        kinds[safe] = modal.Dict.from_name(f"{NAME}-k-{safe}", create_if_missing=True)
    return kinds[safe]


async def moved():
    if not layout["kinds"]:
        layout["kinds"] = (await state.get.aio("__layout")) == "kinds"
    return layout["kinds"]
settings = modal.Dict.from_name(f"{NAME}-settings", create_if_missing=True)


async def read_settings(names=()):
    """Touch each entry so Modal's seven-day inactivity expiry cannot remove settings kept only through listings. Those
    known from the last time (`names`) are read beside the listing, and only new ones after it."""
    async def listed():
        return [k async for k in settings.keys.aio()]

    keys, *values = await asyncio.gather(listed(), *(settings.get.aio(k) for k in names))
    read = dict(zip(names, values))
    new = [k for k in keys if k not in read]
    read.update(zip(new, await asyncio.gather(*(settings.get.aio(k) for k in new))))
    return {k: read[k] for k in keys if read[k] is not None}


# Modal drops a Dict entry after seven days with no read or write of it (its documentation: "An individual Dict entry
# will expire after 7 days of inactivity"), and a listing is not said to count. A control plane nobody uses for a week
# (no job, no request) reads nothing, so once a day every entry of each of its Dicts is read: the settings Dict, the
# old one and each kind's, found by Modal's own listing (kinds made by an earlier version too). Read only, never
# written back, so what is taken out meanwhile stays out. Records with an end still go at their end (`expire`).
KEEP_ALIVE_EVERY = 24 * 3600
KEEP_ALIVE_SIDE_BY_SIDE = 32
# Modal lists a Dict's entries one after another, some 120 a second: tens of thousands take minutes. So the reading has a
# function of its own (`keep`), with hours to do it in, the Dicts side by side; it says each minute that it is at it, so
# that no other starts beside it and one that was stopped is started again.
KEEP_ALIVE_SAID_EVERY = 60
# How many ends the sweep looks through itself; more are listed beside it (`ended`), jobs waiting for the sweep.
ENDS_LISTED = 2000


def ours(name):
    return name in (f"{NAME}-state", f"{NAME}-settings") or name.startswith(f"{NAME}-k-")


def due_marks(marks, now_ms):
    """The marks of `marks` (`~x:<until>:<key>`) that are due: each with its end and its record's key."""
    due = []
    for mark in marks:
        until, _, key = mark[3:].partition(":")
        if until.isdigit() and key and int(until) <= now_ms:
            due.append((mark, int(until), key))
    return due


async def keep_alive_due():
    """Whether a day has passed since every entry was read, and none is at it; the one that asks is then to."""
    last, now = await state.get.aio("__kept_alive_at"), time.time()
    if last is not None and now - float(last) < KEEP_ALIVE_EVERY:
        return False
    if now < float(await state.get.aio("__keeping_alive") or 0):
        return False
    await state.put.aio("__keeping_alive", str(now + 5 * KEEP_ALIVE_SAID_EVERY))
    return True


async def keep_alive():
    """Reads every entry of this control plane's Dicts; how many it read."""
    side_by_side = asyncio.Semaphore(KEEP_ALIVE_SIDE_BY_SIDE)

    async def at_it():
        while True:
            await state.put.aio("__keeping_alive", str(time.time() + 5 * KEEP_ALIVE_SAID_EVERY))
            await asyncio.sleep(KEEP_ALIVE_SAID_EVERY)

    async def read(d, k):
        async with side_by_side:
            await d.get.aio(k)

    async def read_all(d):
        keys = [k async for k in d.keys.aio()]
        await asyncio.gather(*(read(d, k) for k in keys))
        return len(keys)

    said = asyncio.create_task(at_it())
    try:
        read_now = sum(await asyncio.gather(*(read_all(d) for d in await modal.Dict.objects.list.aio() if ours(d.name))))
    finally:
        said.cancel()
    await state.put.aio("__kept_alive_at", str(time.time()))
    return read_now


# How many messages a container answers side by side: each by a control plane program of its own, as AWS's Lambda
# answers its requests (each store operation atomic in itself; the upkeep already runs in a container of its own).
SIDE_BY_SIDE = 16
# How many of them at most do what answers left for after them (see `after`): those beside are always there for a
# request. (A start holds its program while its machine comes, on some providers for half a minute. With a push that
# cancelled another, sixteen events in a few seconds, starts held every program, and GitHub, which waits ten seconds,
# gave up on two of the events.)
LEFT_TOGETHER = SIDE_BY_SIDE - 4

# The web container remembers the records it reads and writes: each read of a Dict is a call to Modal's API (a tenth of
# a second; a listing more), and a status or a job's start asks for a hundred, one after another. It may, as it is the
# one container that writes them (see `Plane.swapping_by_key`). Not while another could still be writing: one that did
# not say it was done (stopped as an update or Modal replaced it) is given `REPLACED` seconds, and until then every
# record is read from its Dict.
REPLACED = 90
# The most it remembers, in characters (then it forgets all, and reads again what it needs), and the most of one kind.
REMEMBERED, REMEMBERED_KIND = 64_000_000, 16_000_000
# The kinds a job's start and a status list, read ahead as the container starts.
READ_AHEAD = ("_", "live", "spot", "route-live", "vendor-used", "vendor-usd", "vendor-live")
# Then what the lists of jobs and runs read: their indexes and the newest jobs, this many, a few at a time. Modal takes
# some ten seconds to list a few thousand records, and its client all of the CPU meanwhile: only once nothing was asked
# for `QUIET` seconds.
READ_NEXT, NEWEST_JOBS, NEWEST_SIDE_BY_SIDE, QUIET = ("recent", "runjob"), 200, 8, 3
# The most a container that is done hands to the next one of what it remembers, in characters (see `Plane.leave`).
HANDED = 8_000_000


class Kind:
    """What is remembered of one kind's Dict: records by key (None: there is none), whether that is all of them
    (`whole`), and, while it is listed, what was written meanwhile (`since`; `missed`: a write that may not have
    been made)."""

    def __init__(self):
        self.records, self.whole, self.since, self.missed = {}, False, None, False


class Plane:
    """The control plane programs of a container, each answering one message at a time."""

    def __init__(self):
        self.free = []
        self.slots, self.left = asyncio.Semaphore(SIDE_BY_SIDE), asyncio.Semaphore(LEFT_TOGETHER)
        self.cached = ({}, 0.0)
        # A swap is a read then a write (a Dict has no write over what was read): one write of a key at a time, so two
        # programs answering side by side never both take what one read (a job claimed twice, a write of settings
        # lost). This is the one container that writes: at most one runs (`max_containers=1`), the schedule has the
        # sweep run in it (see `sweep`), and an update stops the old one as the new one starts (Modal's `recreate`
        # deploy strategy: see the dashboard's `modal::deploy_plane`). A swap reads the Dict itself all the same.
        self.swapping_by_key = weakref.WeakValueDictionary()
        self.memory, self.size = {}, 0
        self.id, self.born, self.alone, self.arriving = secrets.token_hex(8), time.time(), False, None
        self.waking, self.wakes_at, self.one_sweep = None, 0.0, asyncio.Lock()
        # How many messages it is answering, and when it last did (see `READ_NEXT`).
        self.answering, self.answered = 0, time.time()
        # Whether anything was written yet (one marked only after that does not take what another remembered).
        self.wrote = False

    def wake(self, at):
        """Has the sweep run at `at`, when that is within the minute: the schedule looks once a minute, and a job that
        waits for room would wait for that. (Should this container stop before, the schedule's look does it.)"""
        if at > time.time() + 60 or (self.waking is not None and self.wakes_at <= at):
            return
        if self.waking is not None:
            self.waking.cancel()
        self.wakes_at = at
        self.waking = asyncio.ensure_future(self.wakes(at))

    async def wakes(self, at):
        # (A little past it: a sleep may end a hair early, and the sweep is then not due yet.)
        await asyncio.sleep(max(0, at - time.time()) + 0.05)
        # (From here on another may be asked for, and this one is not stopped any more.)
        self.waking = None
        try:
            await run_sweep()
        except Exception as e:
            print(f"superci: the sweep was not run ({e}): asked again in a minute")
            await state.put.aio("__wake_at", int(time.time() * 1000))

    async def arrive(self):
        """Says this container answers now, and learns whether the one before it said it was done (`leave`), and what
        that one remembered: taken only from the very one the mark names, the last to write anything."""
        try:
            before, handed = await asyncio.gather(state.get.aio("__web"), state.get.aio("__remembered"))
            await state.put.aio("__web", self.id)
        except Exception as e:
            # (Asked again at the next message: unmarked, what it writes would not be known to the next one.)
            self.arriving = None
            print(f"superci: whether another container still answers is not known ({e})")
            return
        before = str(before or "").split(" ")
        if before[0] != "done" or self.wrote:
            return
        self.alone = True
        if handed and before[1:] == [handed["by"]]:
            try:
                self.take(handed["kinds"])
            except Exception as e:
                self.memory, self.size = {}, 0
                print(f"superci: what the container before remembered is read again ({e})")

    def take(self, kinds):
        """What the container before remembered, from here on remembered by this one."""
        for name, (whole, records) in json.loads(zlib.decompress(kinds)).items():
            k = self.kind(name)
            k.records, k.whole = records, whole
            self.grown(sum(100 + len(key) + len(v or "") for key, v in records.items()))

    def handed(self):
        """What it remembers, for the next container: the kinds it knows all of first, as many as `HANDED` lets."""
        kinds, room = {}, HANDED
        # (What Modal said is kept outside the messages, maybe after this: see `tell`.)
        for name, k in sorted(((n, k) for n, k in self.memory.items() if n != "cloud"), key=lambda of: not of[1].whole):
            size = sum(100 + len(key) + len(v or "") for key, v in k.records.items())
            if size <= room:
                kinds[name], room = (k.whole, k.records), room - size
        return {"by": self.id, "kinds": zlib.compress(json.dumps(kinds).encode(), 1)}

    async def ready(self):
        if self.arriving is None:
            self.arriving = asyncio.ensure_future(self.arrive())
        await self.arriving

    async def read_ahead(self):
        await self.ready()
        if await self.remembers():
            await asyncio.gather(*(self.whole(kind, modal_kind) for kind, modal_kind in ((k, kind_of("" if k == "_" else f"{k}:")) for k in READ_AHEAD)), return_exceptions=True)
            while self.answering or time.time() - self.answered < QUIET:
                await asyncio.sleep(QUIET / 10)
            await asyncio.gather(*(self.whole(k, kind_of(f"{k}:")) for k in READ_NEXT), return_exceptions=True)
            few = asyncio.Semaphore(NEWEST_SIDE_BY_SIDE)

            async def job(id):
                async with few:
                    await self.get(f"job:{id}")
            newest = sorted(key for key, v in self.kind("recent").records.items() if v is not None and key.count(":") >= 2)[-NEWEST_JOBS:]
            await asyncio.gather(*(job(key.split(":", 2)[2]) for key in newest), return_exceptions=True)

    async def leave(self):
        """Says this container is done: every message answered, nothing more written. Not said (one still answering,
        or stopped before it could), the next one waits (see `REPLACED`). What it remembers is kept for the next one,
        and the mark then names it: only a container that comes right after takes it."""
        try:
            async with asyncio.timeout(10):
                for _ in range(SIDE_BY_SIDE):
                    await self.slots.acquire()
                if self.arriving is not None and await state.get.aio("__web") == self.id:
                    done = "done"
                    if self.trusted():
                        try:
                            async with asyncio.timeout(5):
                                await state.put.aio("__remembered", self.handed())
                            done = f"done {self.id}"
                        except Exception as e:
                            print(f"superci: what the container remembered was not kept ({e})")
                    await state.put.aio("__web", done)
        except Exception as e:
            print(f"superci: the container's end was not kept ({e})")

    def trusted(self):
        return layout["kinds"] and (self.alone or time.time() - self.born > REPLACED)

    async def remembers(self):
        return await moved() and self.trusted()

    def kind(self, name):
        return self.memory.setdefault(name, Kind())

    def grown(self, by):
        self.size += by
        if self.size > REMEMBERED:
            self.memory, self.size = {}, 0

    def known(self, key):
        """Whether what `key` holds is remembered, and what that is."""
        if not self.trusted():
            return False, None
        k = self.kind(kind_name(key))
        return key in k.records or k.whole, k.records.get(key)

    def note(self, key, value):
        """What `key` holds now (None: nothing), as just read or written."""
        if not self.trusted():
            return
        k = self.kind(kind_name(key))
        k.records[key] = value
        if k.since is not None:
            k.since[key] = value
        self.grown(100 + len(key) + len(value or ""))

    def forget(self, key):
        """A write that failed: made or not, so what `key` holds is read again."""
        k = self.kind(kind_name(key))
        k.records.pop(key, None)
        k.whole, k.missed = False, True

    def lock(self, key):
        found = self.swapping_by_key.get(key)
        if found is None:
            found = self.swapping_by_key[key] = asyncio.Lock()
        return found

    async def whole(self, name, d):
        """Every record of a kind, remembered from here on (one too large to be is listed each time)."""
        async with self.lock(f"every {name}"):
            k = self.kind(name)
            if k.whole:
                return k.records
            k.since, k.missed = {}, False
            try:
                records = {key: v async for key, v in d.items.aio() if isinstance(key, str)}
            finally:
                since, k.since = k.since, None
            records.update(since)
            size = sum(100 + len(key) + len(v or "") for key, v in records.items())
            if not k.missed and size <= REMEMBERED_KIND and self.trusted():
                k.records, k.whole = records, True
                self.grown(size)
            return records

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
        # A dashboard key not seen yet (a new session set it a moment ago), or a move's step or an AWS account's
        # connecting (each needs what the dashboard wrote a moment ago): read again now, at most every second.
        unknown = fresh or (len(bearer) >= 16 and not any(k.startswith("DEVICE_KEY_") and v == bearer for k, v in values.items()))
        if time.time() - at > (1 if unknown else 10):
            values = await read_settings(tuple(values))
            self.cached = (values, time.time())
        return values

    async def read(self, key):
        """What `key` holds, asked of its Dict."""
        value = await kind_of(key).get.aio(key)
        if value is None and not await moved():
            value = await state.get.aio(key)
        return value

    async def get(self, key):
        if not await self.remembers():
            return await self.read(key)
        is_known, value = self.known(key)
        if is_known:
            return value
        async with self.lock(key):
            is_known, value = self.known(key)
            if not is_known:
                value = await self.read(key)
                self.note(key, value)
            return value

    async def write(self, key, value):
        """`key` written, its lock held."""
        self.wrote = True
        try:
            await kind_of(key).put.aio(key, value)
        except BaseException:
            self.forget(key)
            raise
        self.note(key, value)

    async def put(self, key, value):
        async with self.lock(key):
            await self.write(key, value)

    async def put_with_end(self, key, value, until):
        # (Written again as it is, with no end before or now: nothing to write.)
        if until is None and value is not None and self.known(key) == (True, value) and self.known(f"~e:{key}") == (True, None):
            return
        await asyncio.gather(self.put(key, value), self.end(key, until))

    async def drop(self, key):
        """A record taken out, from its kind's Dict and (until the records are moved) the old one."""
        async with self.lock(key):
            if self.known(key) == (True, None):
                return
            self.wrote = True
            for d in ([kind_of(key)] + ([] if await moved() else [state])):
                try:
                    await d.pop.aio(key)
                except KeyError:
                    pass
                except BaseException:
                    self.forget(key)
                    raise
            self.note(key, None)

    async def end(self, key, until):
        """A record's end, kept beside it as the control plane's `io::Ending` keeps one (the same records): its end
        (`~e:<key>`) and a mark that sorts by it (`~x:<until>:<key>`) for `expire`; written without one, it has none
        (an older mark then removes nothing). Written side by side: each is a call to Modal's API."""
        if until is None:
            await self.drop(f"~e:{key}")
        else:
            mark = f"~x:{int(until):013d}:{key}"
            await asyncio.gather(self.put(f"~e:{key}", str(until)), self.put(mark, ""))

    async def answer(self, q):
        op = q["op"]
        if op == "get":
            return {"value": await self.get(q["key"])}
        if op == "get_many":
            # Side by side: each is a call to Modal's API (the status a page shows asks for some 150 records).
            return {"values": list(await asyncio.gather(*(self.get(k) for k in q["keys"])))}
        if op == "put":
            await self.put_with_end(q["key"], q["value"], q.get("until"))
            return {}
        if op == "put_many":
            # Side by side, each with its end: a new job's indexes.
            await asyncio.gather(*(self.put_with_end(key, value, until) for key, value, until in q["records"]))
            return {}
        if op == "put_if_absent":
            if not await moved() and (await state.get.aio(q["key"])) is not None:
                return {"created": False}
            async with self.lock(q["key"]):
                self.wrote = True
                try:
                    created = bool(await kind_of(q["key"]).put.aio(q["key"], q["value"], skip_if_exists=True))
                except BaseException:
                    self.forget(q["key"])
                    raise
                if created:
                    self.note(q["key"], q["value"])
                elif self.known(q["key"]) == (True, None):
                    self.forget(q["key"])
            if created:
                await self.end(q["key"], None)
            return {"created": created}
        if op == "swap":
            # Read from the Dict itself, then written, nothing else writing it meanwhile (see `swapping_by_key`).
            async with self.lock(q["key"]):
                now = await self.read(q["key"])
                if now != q.get("was"):
                    self.note(q["key"], now)
                    return {"swapped": False}
                await asyncio.gather(self.write(q["key"], q["value"]), self.end(q["key"], q.get("until")))
                return {"swapped": True}
        if op == "delete":
            await asyncio.gather(self.drop(q["key"]), self.drop(f"~e:{q['key']}"))
            return {}
        if op == "expire":
            # What has passed its end, by its marks: taken out while the mark is still its end (written again since,
            # it keeps its newer one); each mark that is due goes. (Many marks: those `ended` found since the last time,
            # and it looks again. Taken out here all the same, where every write is made.)
            many = not self.kind(kind_name("~x:")).whole and await kind_of("~x:").len.aio() > ENDS_LISTED
            if many:
                marks = await state.get.aio("__ended") or []
                await ended.spawn.aio(q["now_ms"])
            else:
                marks = [mark for mark, _ in (await self.answer({"op": "list", "prefix": "~x:"}))["items"]]
            past = due_marks(marks, q["now_ms"])
            side_by_side = asyncio.Semaphore(KEEP_ALIVE_SIDE_BY_SIDE)

            async def gone(mark, until, key):
                async with side_by_side:
                    over = await self.get(f"~e:{key}") == str(until)
                    if over:
                        await asyncio.gather(self.drop(key), self.drop(f"~e:{key}"))
                    await self.drop(mark)
                    return over
            return {"gone": sum(await asyncio.gather(*(gone(*d) for d in past)))}
        if op == "list" and await self.remembers():
            name = kind_name(q["prefix"])
            k = self.kind(name)
            records = k.records if k.whole else await self.whole(name, kind_of(q["prefix"]))
            return {"items": sorted([key, v] for key, v in records.items() if v is not None and key.startswith(q["prefix"]))}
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
            asked = await state.get.aio("__wake_at")
            if asked is None or q["at_ms"] < asked:
                await state.put.aio("__wake_at", q["at_ms"])
            self.wake(q["at_ms"] / 1000)
            return {}
        if op == "woken":
            # A sweep still going takes on what the next one was asked for.
            return {"woken": await due()}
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
        self.answering += 1
        try:
            return await self.run_one(message)
        finally:
            self.answering, self.answered = self.answering - 1, time.time()

    async def run_one(self, message):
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
        fresh = message.get("url", "").split("?")[0].split("/", 3)[-1].startswith(("move/", "aws/callback"))
        message["secrets"], _ = await asyncio.gather(self.secrets(auth[7:] if auth.startswith("Bearer ") else "", fresh), self.ready())

        def write(obj):
            p.stdin.write((json.dumps(obj) + "\n").encode())
            p.stdin.flush()

        # (What the program does side by side it asks side by side: each question is answered as soon as it can be, with
        # its number.)
        answers, one_line = set(), asyncio.Lock()

        async def answered(q):
            try:
                a = await self.answer(q)
            except Exception as e:  # what Modal said goes back to the control plane as its error
                a = {"error": f"{type(e).__name__}: {e}"}
            async with one_line:
                await asyncio.to_thread(write, {**a, "n": q.get("n")})

        await asyncio.to_thread(write, message)
        try:
            while True:
                line = await asyncio.to_thread(p.stdout.readline)
                if not line:
                    raise RuntimeError("the control plane stopped")
                m = json.loads(line)
                if m.get("type") != "ask":
                    return m
                answer = asyncio.ensure_future(answered(m))
                answers.add(answer)
                answer.add_done_callback(answers.discard)
        finally:
            for answer in answers:
                answer.cancel()


plane = Plane()
told = set()


# How many of the things one answer left for after it are done at once (a run from a computer leaves a start for each
# of its jobs): fewer than the programs there are, so that requests are answered beside them.
LEFT_AT_ONCE = 4


async def after(url, what):
    """Has programs do what the control plane left for after an answer (see `later` in the program), some at once: each
    is as one GitHub event's, and those are answered side by side too."""
    few = asyncio.Semaphore(LEFT_AT_ONCE)

    async def one(left):
        async with few, plane.left:
            m = await plane.run({"kind": "later", "url": url, "what": [left]})
        if m.get("error"):
            print(f"superci: {m['error']}")

    # (One whose program stopped: the others are done all the same, then it is said.)
    said = await asyncio.gather(*(one(left) for left in what), return_exceptions=True)
    await tell()
    for e in said:
        if e is not None:
            raise e


async def sweep_key():
    """What the schedule shows the web container to have it run the sweep there (see `sweep`): made once, in the state
    Dict only this app reads."""
    await state.put.aio("__sweep_key", secrets.token_hex(24), skip_if_exists=True)
    return await state.get.aio("__sweep_key")


async def due():
    """Whether a sweep is wanted by now; its note is then taken, so that one asked for from here on is another."""
    at = await state.get.aio("__wake_at")
    if at is None or at > time.time() * 1000:
        return False
    try:
        await state.pop.aio("__wake_at")
    except KeyError:
        pass
    return True


async def run_sweep():
    """The sweep, when one is due. (One at a time: two could each start a machine for the same waiting job. Whether it is
    due is asked in its turn: the one before it may have done what it was for, see `woken`.)"""
    async with plane.one_sweep:
        if not await due():
            return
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
    kept = json.loads(await plane.get("cloud:says") or "[]")
    for s in new:
        if {"cloud": "modal", "said": s} not in kept:
            kept.append({"cloud": "modal", "said": s})
    await plane.put("cloud:says", json.dumps(kept[-10:]))
    told.update(new)


@app.function(image=image, max_containers=1, scaledown_window=300, timeout=900)
# (Each runner of a run from a computer keeps a request waiting here for its next message, some twenty seconds at a time:
# 50 at once let in no other with 50 jobs running, neither GitHub's events nor those jobs' ends, for minutes. Waiting
# costs nothing here; what works at once is `SIDE_BY_SIDE`.)
@modal.concurrent(max_inputs=1000)
@modal.asgi_app(label=NAME)
def web():
    from fastapi import FastAPI, Request
    from fastapi.responses import Response
    from starlette.background import BackgroundTask

    @contextlib.asynccontextmanager
    async def life(_):
        # (Each program answering holds a thread that reads what it says; Python's own number of threads goes by the CPUs.)
        asyncio.get_running_loop().set_default_executor(concurrent.futures.ThreadPoolExecutor(2 * SIDE_BY_SIDE))
        ahead = asyncio.ensure_future(plane.read_ahead())
        yield
        ahead.cancel()
        if plane.waking is not None:
            plane.waking.cancel()
        await plane.leave()

    api = FastAPI(docs_url=None, redoc_url=None, openapi_url=None, lifespan=life)

    # The sweep, asked by the schedule (see `sweep`): run here, beside the requests, so its swaps and theirs are made
    # one at a time (see `Plane.swapping_by_key`). Not the control plane's own: answered here, and only with the key.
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


@app.function(image=image, timeout=6 * 3600, scaledown_window=2)
async def keep():
    """Every entry read, once a day (see `keep_alive`)."""
    await keep_alive()


@app.function(image=image, timeout=3600, scaledown_window=2)
async def ended(now_ms):
    """Finds the marks that are due where there are many, for the sweep's next `expire` to take their records out. (Modal
    cuts a listing of minutes off now and then: what it gave until then is taken out all the same, and the next is shorter.)"""
    marks = []
    try:
        async for k in kind_of("~x:").keys.aio():
            marks.append(k)
    except Exception as e:
        print(f"superci: its ends were looked through as far as {len(marks)} ({e}): the rest the next time")
    await state.put.aio("__ended", [mark for mark, _, _ in due_marks(marks, now_ms)])


# Its container goes as soon as it is done (2 s): with Modal's default (a minute) a sweep every minute kept one up
# around the clock, a standing cost of about $5 a month.
@app.function(image=image, schedule=modal.Period(minutes=1), timeout=600, scaledown_window=2)
async def sweep():
    """Has the control plane's sweep run when one is due (it asks for the next one itself): in the web container, where
    every request is answered, so the sweep's writes and the requests' are never made side by side by two containers
    (a Dict has no write over what was read). Not answered there: asked again at the next minute."""
    # An idle CI still needs everything it keeps next week (see `keep_alive`).
    try:
        if await keep_alive_due():
            await keep.spawn.aio()
    except Exception as e:
        print(f"superci: its records were not kept alive ({e}): tried again in a few minutes")
    # (Its note is left there: the sweep takes it as it begins.)
    at = await state.get.aio("__wake_at")
    if at is None or at > time.time() * 1000:
        return
    url, key = await web.get_web_url.aio(), await sweep_key()
    asked = urllib.request.Request(f"{url}/.superci/sweep", method="POST", headers={"x-superci-sweep": key})
    try:
        await asyncio.to_thread(lambda: urllib.request.urlopen(asked, timeout=590).close())
    except Exception as e:
        print(f"superci: the sweep was not run ({e}): asked again in a minute")
        await state.put.aio("__wake_at", int(time.time() * 1000))
