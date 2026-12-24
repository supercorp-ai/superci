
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
run(plane.read_ahead())
of("live:").calls.clear()
assert listed("live:") == [["live:1", ""]] and not of("live:").calls

# Done, it says so, unless another has started since.
run(plane.leave())
assert state.d["__web"] == "done"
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
