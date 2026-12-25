
import json, zlib

# What the web container remembers of its Dicts (see `Plane` in modal_plane.py): a record read or written, and a kind
# listed, are asked of Modal once; never while another container could still be writing; and what it says is always what
# the Dict holds, whatever is written meanwhile or fails.
plane, state = ns["plane"], ns["state"]
ns["layout"]["kinds"] = True
run = asyncio.run
of = lambda key: ns["kind_of"](key)
get = lambda key: run(plane.answer({"op": "get", "key": key})).get("value")
put = lambda key, value, until=None: run(plane.answer({"op": "put", "key": key, "value": value, "until": until}))
listed = lambda prefix: run(plane.answer({"op": "list", "prefix": prefix}))["items"]


def calls(d, op):
    return [k for o, k in d.calls if o == op]


def container(before):
    """A container started after one that left `before` as its mark."""
    if before is None:
        state.d.pop("__web", None)
    else:
        run(state.put.aio("__web", before))
    p = ns["plane"] = ns["Plane"]()
    run(p.ready())
    return p


# One before it that did not say it was done may still write: each read is asked of the Dict, for a while.
for before in (None, "another"):
    plane = container(before)
    put("job:1", "one")
    of("job:1").d["job:1"] = "written elsewhere"
    assert get("job:1") == "written elsewhere" and listed("job:") == [["job:1", "written elsewhere"]], before
clock.now += ns["REPLACED"] + 1
of("job:1").calls.clear()
assert [get("job:1"), get("job:1")] == ["written elsewhere"] * 2 and len(calls(of("job:1"), "get")) == 1

# After one that did: each asked once from the start, what there is none of too.
plane = container("done")
of("job:1").calls.clear()
assert [get("job:1"), get("job:1"), get("job:2"), get("job:2")] == ["written elsewhere"] * 2 + [None] * 2
assert calls(of("job:1"), "get") == ["job:1", "job:2"], of("job:1").calls

# A status asks for each service's use: the kind is listed once, whatever is asked of it, and what is written since is
# in it (not what is taken out).
for i in range(30):
    run(of("used:").put.aio(f"used:s{i:02}:1", str(i)))
of("used:").calls.clear()
assert [listed(f"used:s{i:02}:") for i in range(30)] == [[[f"used:s{i:02}:1", str(i)]] for i in range(30)]
put("used:s01:2", "new")
run(plane.answer({"op": "delete", "key": "used:s02:1"}))
run(plane.answer({"op": "put_many", "records": [["used:s03:2", "a", None], ["used:s03:3", "b", 5000]]}))
assert listed("used:s01:") == [["used:s01:1", "1"], ["used:s01:2", "new"]] and listed("used:s02:") == []
assert listed("used:s03:") == [["used:s03:1", "3"], ["used:s03:2", "a"], ["used:s03:3", "b"]] and get("used:s02:1") is None
assert len(calls(of("used:"), "items")) == 1 and not calls(of("used:"), "get"), of("used:").calls
assert of("used:").d["used:s01:2"] == "new" and "used:s02:1" not in of("used:").d and of("~e:x").d["~e:used:s03:3"] == "5000"

# Written again as it is, with no end: nothing is written. With one: it is.
of("used:").calls.clear()
put("used:s01:2", "new")
assert not of("used:").calls
put("used:s01:2", "new", 9000)
put("used:s01:2", "new")
assert calls(of("used:"), "put") == ["used:s01:2"] * 2 and "~e:used:s01:2" not in of("~e:x").d


# Written, and taken out, while the kind is being listed: as they are then, not as the listing had them.
async def meanwhile():
    d = of("late:")
    for k in ("late:1", "late:2"):
        await d.put.aio(k, "old")
    reading, go = asyncio.Event(), asyncio.Event()

    async def items():
        had = list(d.d.items())
        reading.set()
        await go.wait()
        for kv in had:
            yield kv
    d.items = Aio(items)
    asked = asyncio.ensure_future(plane.answer({"op": "list", "prefix": "late:"}))
    await reading.wait()
    await plane.answer({"op": "put", "key": "late:1", "value": "new"})
    await plane.answer({"op": "delete", "key": "late:2"})
    await plane.answer({"op": "put", "key": "late:3", "value": "new"})
    go.set()
    return (await asked)["items"]
assert run(meanwhile()) == listed("late:") == [["late:1", "new"], ["late:3", "new"]]


# A write Modal refused may have been made or not: what is there is read again.
async def refused(*_, **__):
    raise RuntimeError("Modal is away")
d = of("used:")
kept = d.put
for op in ({"op": "put", "key": "used:s05:1", "value": "x"}, {"op": "put_if_absent", "key": "used:s99:1", "value": "x"}):
    d.put = Aio(refused)
    try:
        run(plane.answer(op))
        raise AssertionError("not said")
    except RuntimeError:
        pass
    d.put = kept
    d.d[op["key"]] = "made all the same"
    assert get(op["key"]) == "made all the same" and [op["key"], "made all the same"] in listed("used:"), op

# A swap is over what the Dict itself holds, and what it finds there is what is known from then on. One at a time over a
# record; two records' side by side.
swap = lambda key, was, value: plane.answer({"op": "swap", "key": key, "was": was, "value": value})
put("job:7", "a")
of("job:7").d["job:7"] = "b"
assert run(swap("job:7", "a", "c")) == {"swapped": False} and get("job:7") == "b"
assert run(swap("job:7", "b", "c")) == {"swapped": True} and get("job:7") == of("job:7").d["job:7"] == "c"


async def both(one, two):
    return [r["swapped"] for r in await asyncio.gather(swap(*one), swap(*two))]
assert sorted(run(both(("job:7", "c", "d"), ("job:7", "c", "e")))) == [False, True]
assert run(both(("job:8", None, "d"), ("job:9", None, "e"))) == [True, True]
assert run(plane.answer({"op": "put_if_absent", "key": "job:8", "value": "x"})) == {"created": False} and get("job:8") == "d"

# Too much of one kind is listed each time, and too much in all is let go: both still said as they are.
most = ns["REMEMBERED_KIND"]
ns["REMEMBERED_KIND"] = 10
of("late:").items = Aio(of("late:")._items)
plane = container("done")
of("late:").calls.clear()
assert listed("late:") == listed("late:") and len(calls(of("late:"), "items")) == 2
ns["REMEMBERED_KIND"], ns["REMEMBERED"] = most, 250
plane = container("done")
for i in range(20):
    put(f"many:{i}", "v")
assert len(plane.memory) <= 3 and plane.size <= 250 and len(listed("many:")) == 20
ns["REMEMBERED"] = 64_000_000

# Read ahead as it starts: what a job's start lists is there before one comes.
plane = container("done")
put("live:1", "")
clock.now += ns["QUIET"]
run(plane.read_ahead())
of("live:").calls.clear()
assert listed("live:") == [["live:1", ""]] and not of("live:").calls
# And what the lists of jobs and runs read: their indexes, and the newest jobs.
newest, ns["NEWEST_JOBS"] = ns["NEWEST_JOBS"], 2
for i in range(3):
    put(f"job:2{i}", f"job {i}")
    put(f"recent:179000000000{i}:2{i}", "")
put("recent:odd", "")
put("runjob:5:1:21", "")
plane = container("done")
quiet, ns["QUIET"] = ns["QUIET"], 0.05


async def asked_meanwhile():
    """Read ahead beside a message being answered: the lists' only once it is, and nothing was asked for a while."""
    plane.answering = 1
    ahead = asyncio.ensure_future(plane.read_ahead())
    await asyncio.sleep(0.03)
    of("recent:").calls.clear()
    await asyncio.sleep(0.05)
    assert plane.kind("live").whole and not of("recent:").calls and not ahead.done()
    plane.answering, plane.answered = 0, clock.now
    await asyncio.sleep(0.03)
    assert not of("recent:").calls and not ahead.done()
    clock.now += 1
    await ahead
run(asked_meanwhile())
ns["QUIET"] = quiet
for kind in ("recent:", "runjob:", "job:"):
    of(kind).calls.clear()
assert len(listed("recent:")) == 4 and listed("runjob:5:") == [["runjob:5:1:21", ""]] and [get("job:21"), get("job:22")] == ["job 1", "job 2"]
assert not of("recent:").calls and not of("runjob:").calls and not of("job:").calls
assert get("job:20") == "job 0" and calls(of("job:"), "get") == ["job:20"]
ns["NEWEST_JOBS"] = newest

# Done, it says so and by its name, and the next one remembers what it did: no record asked for, no kind listed again.
put("cloud:says", "[]")
first = plane
run(plane.leave())
assert state.d["__web"] == f"done {first.id}" and state.d["__remembered"]["by"] == first.id
after_leave = lambda: container(state.d["__web"])
plane = after_leave()
for kind in ("recent:", "runjob:", "job:", "live:", "cloud:"):
    of(kind).calls.clear()
assert plane.alone and len(listed("recent:")) == 4 and get("job:20") == "job 0" and get("job:21") == "job 1" and listed("live:") == [["live:1", ""]]
assert not of("recent:").calls and not of("job:").calls and not of("live:").calls
assert plane.size == sum(100 + len(k) + len(v or "") for kind in plane.memory.values() for k, v in kind.records.items())
# (What Modal said may be kept after it is done: asked of its Dict.)
assert get("cloud:says") == "[]" and calls(of("cloud:"), "get") == ["cloud:says"]
# What is written is known to the next one as it is now.
put("job:20", "again")
run(plane.answer({"op": "delete", "key": "job:21"}))
run(plane.leave())
plane = after_leave()
of("job:").calls.clear()
assert get("job:20") == "again" and get("job:21") is None and not of("job:").calls

# Not taken when it is not the last one's: one of an earlier version between them (its mark names nobody), one that was
# stopped before it said it was done, one that could not keep what it remembered, and one that cannot be read.
run(plane.leave())
of("job:").d["job:20"] = "written by another"
for before in ("done", "done another", "another", None):
    plane = container(before)
    assert get("job:20") == "written by another" and plane.alone == str(before).startswith("done"), before
of("job:").d["job:20"] = "again"
plane = container("done")
assert get("job:20") == "again"
keep = state.put
async def not_kept(k, v, **kw):
    if k == "__remembered":
        raise RuntimeError("too large")
    return await keep.aio(k, v, **kw)
state.put = Aio(not_kept)
run(plane.leave())
state.put = keep
assert state.d["__web"] == "done"
state.d["__remembered"] = {"by": "x", "kinds": b"not what was kept"}
plane = container("done x")
of("job:").calls.clear()
assert plane.alone and get("job:20") == "again" and calls(of("job:"), "get") == ["job:20"]

# As much of it as is let, the kinds known whole first; none before it may trust what it read.
most, ns["HANDED"] = ns["HANDED"], 250
plane = container("done")
get("job:20")
listed("live:")
assert list(json.loads(zlib.decompress(plane.handed()["kinds"]))) == ["live", "job"], plane.memory
ns["HANDED"] = 150
assert list(json.loads(zlib.decompress(plane.handed()["kinds"]))) == ["live"]
ns["HANDED"] = most
plane = container("another")
run(plane.leave())
assert state.d["__web"] == "done"

# Whether another still answers could not be asked: asked at the next message, and what the one before remembered is
# taken then, unless something was written meanwhile.
async def fails(*_, **__):
    raise RuntimeError("Modal does not answer")
for writes in (False, True):
    plane = container("done")
    get("job:20")
    run(plane.leave())
    keep, state.put = state.put, Aio(fails)
    p = plane = ns["plane"] = ns["Plane"]()
    run(p.ready())
    assert not p.alone and p.arriving is None
    if writes:
        put("job:30", "x")
    state.put = keep
    run(p.ready())
    assert p.alone != writes and state.d["__web"] == p.id and bool(p.memory) != writes

# Done, it says so, unless another has started since.
plane = container("done")
run(plane.leave())
assert state.d["__web"] == f"done {plane.id}"
plane = container("done")
state.d["__web"] = "another"
run(plane.leave())
assert state.d["__web"] == "another"

# The settings known from the last time are read beside the listing; a new one is read, one taken out is not said.
settings = ns["settings"]
run(settings.put.aio("A", "1"))
run(settings.put.aio("B", "2"))
assert run(ns["read_settings"]()) == {"A": "1", "B": "2"}
run(settings.pop.aio("A"))
run(settings.put.aio("C", "3"))
assert run(ns["read_settings"](("A", "B"))) == {"B": "2", "C": "3"}
print("ok plane memory")
