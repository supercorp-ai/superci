# How modal_plane.py keeps a record's end beside it, as the control plane's io::Ending does (the same records: its end
# `~e:<key>`, a mark `~x:<until>:<key>`), each write with its end one question, the Dict's calls made side by side; and
# takes out what has passed its end. Run by `modal::tests` with the file's source on stdin, against stand-ins for
# Modal's Dicts (each call taking a while) and FastAPI: nothing reaches Modal.
import asyncio, sys, types
from unittest import mock

modal = mock.MagicMock()
fastapi = types.ModuleType("fastapi")
fastapi.FastAPI, fastapi.Request, fastapi.Response = mock.MagicMock, object, object
sys.modules["modal"], sys.modules["fastapi"] = modal, fastapi
same = lambda *_, **__: (lambda f: f)
modal.App.return_value.function, modal.concurrent, modal.asgi_app = same, same, same
ns = {"__name__": "superci_plane"}
exec(compile(sys.stdin.read(), "plane", "exec"), ns)


class Dict:
    """A Modal Dict as its client answers: each call a while."""
    def __init__(self):
        self.d = {}
        self.get, self.put, self.pop = mock.MagicMock(), mock.MagicMock(), mock.MagicMock()
        self.get.aio, self.put.aio, self.pop.aio, self.items.aio = self._get, self._put, self._pop, self._items
        self.len, self.keys, self.listed = mock.MagicMock(), mock.MagicMock(), 0
        self.len.aio, self.keys.aio = self._len, self._keys

    async def _get(self, k):
        await asyncio.sleep(0.05)
        return self.d.get(k)

    async def _put(self, k, v, skip_if_exists=False):
        await asyncio.sleep(0.05)
        if skip_if_exists and k in self.d:
            return False
        self.d[k] = v
        return True

    async def _pop(self, k):
        await asyncio.sleep(0.05)
        return self.d.pop(k)

    async def _len(self):
        return len(self.d)

    async def _keys(self):
        for k in list(self.d):
            yield k

    async def _items(self):
        self.listed += 1
        for kv in list(self.d.items()):
            yield kv

    items = mock.MagicMock()


dicts = {}
modal.Dict.from_name = lambda name, **_: dicts.setdefault(name, Dict())
ns["kinds"].clear()
ns["layout"]["kinds"] = True
plane = ns["plane"]
every = lambda: {k: v for d in dicts.values() for k, v in d.d.items()}


def asked(q):
    async def timed():
        began = asyncio.get_running_loop().time()
        said = await plane.answer(q)
        return said, asyncio.get_running_loop().time() - began
    return asyncio.run(timed())

# A record with an end: the record, its end and its mark, written side by side.
said, took = asked({"op": "put", "key": "job:1", "value": "one", "until": 5000})
assert said == {} and took < 0.09, took
assert every() == {"job:1": "one", "~e:job:1": "5000", "~x:0000000005000:job:1": ""}, every()
# Written again without one: none (its mark is left, and removes nothing).
asked({"op": "put", "key": "job:1", "value": "uno"})
assert "~e:job:1" not in every() and every()["job:1"] == "uno", every()
# A swap over what was read: refused when it is not what is there; written with its end when it is.
assert asked({"op": "swap", "key": "job:1", "was": "one", "value": "x"})[0] == {"swapped": False}
assert asked({"op": "swap", "key": "job:1", "was": "uno", "value": "dos", "until": 7000})[0] == {"swapped": True}
assert every()["job:1"] == "dos" and every()["~e:job:1"] == "7000", every()
assert asked({"op": "swap", "key": "job:2", "was": None, "value": "new"})[0] == {"swapped": True}
# Two swaps over the same record at once (two programs answering side by side): one takes it, the other is refused.
async def both():
    return await asyncio.gather(plane.answer({"op": "swap", "key": "job:2", "was": "new", "value": "a"}), plane.answer({"op": "swap", "key": "job:2", "was": "new", "value": "b"}))
assert sorted(r["swapped"] for r in asyncio.run(both())) == [False, True]
asked({"op": "put", "key": "job:2", "value": "new"})
# Made only when absent: then with no end left from before.
asked({"op": "put", "key": "~e:job:3", "value": "1"})
assert asked({"op": "put_if_absent", "key": "job:3", "value": "three"})[0] == {"created": True}
assert "~e:job:3" not in every() and asked({"op": "put_if_absent", "key": "job:3", "value": "again"})[0] == {"created": False}
# Taken out with its end.
asked({"op": "put", "key": "job:4", "value": "four", "until": 6000})
asked({"op": "delete", "key": "job:4"})
assert "job:4" not in every() and "~e:job:4" not in every(), every()
# What has passed its end (by now 7000): job:1 (its end is 7000), not job:2 (none); a mark of an older end (5000)
# goes alone, one not due stays, one that is not a mark is left as it is.
asked({"op": "put", "key": "job:5", "value": "five", "until": 9000})
asked({"op": "put", "key": "~x:soon:job:2", "value": ""})
said, took = asked({"op": "expire", "now_ms": 7000})
assert said == {"gone": 1}, said
assert "job:1" not in every() and "~e:job:1" not in every() and every()["job:2"] == "new" and every()["job:5"] == "five", every()
assert not any(k.startswith("~x:0000000005000") or k.startswith("~x:0000000007000") for k in every()) and "~x:0000000009000:job:5" in every() and "~x:soon:job:2" in every(), every()

# Where there are many ends, listing them takes minutes (Modal gives some 120 a second), and jobs wait for the sweep: the
# sweep has them looked through beside it, and takes out what was found the next time. One written again meanwhile stays.
spawned = []
async def spawn(now_ms):
    spawned.append(now_ms)
ns["ended"].spawn = mock.MagicMock()
ns["ended"].spawn.aio = spawn
ns["ENDS_LISTED"] = 3
for i in range(6, 12):
    asked({"op": "put", "key": f"job:{i}", "value": "x", "until": 8000 if i < 9 else 20000})
marks = ns["kind_of"]("~x:")
ns["state"] = Dict()
marks.listed = 0
assert asked({"op": "expire", "now_ms": 8000})[0] == {"gone": 0} and spawned == [8000] and marks.listed == 0
asyncio.run(ns["ended"](8000))
asked({"op": "put", "key": "job:6", "value": "again", "until": 30000})
assert asked({"op": "expire", "now_ms": 8001})[0] == {"gone": 2} and spawned == [8000, 8001] and marks.listed == 0
assert "job:7" not in every() and "job:8" not in every() and every()["job:6"] == "again" and every()["job:9"] == "x", every()
assert not any(k.startswith("~x:0000000008000") for k in every()), every()
# Found again, by one that had looked before they went: nothing more to take out.
assert asked({"op": "expire", "now_ms": 8002})[0] == {"gone": 0} and every()["job:6"] == "again"
# Modal cuts the listing off midway: what it gave until then is taken out, and the rest the next time.
for i in (20, 21):
    asked({"op": "put", "key": f"job:{i}", "value": "x", "until": 9500})
async def cut():
    yield "~x:0000000009500:job:20"
    raise RuntimeError("Cancelling all calls")
whole, marks.keys = marks.keys, mock.MagicMock()
marks.keys.aio = cut
asyncio.run(ns["ended"](9500))
assert asked({"op": "expire", "now_ms": 9500})[0] == {"gone": 1} and "job:20" not in every() and "job:21" in every(), every()
marks.keys = whole
asyncio.run(ns["ended"](9501))
asked({"op": "expire", "now_ms": 9501})
assert "job:21" not in every() and every()["job:9"] == "x", every()
print("ok plane ends")
