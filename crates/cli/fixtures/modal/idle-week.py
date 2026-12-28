
# A Modal control plane left alone for eight days (no job, no request, nobody at the dashboard): only Modal's schedule
# runs its sweep, every minute, with nothing due. Everything it keeps must still be there after, though Modal drops a
# Dict entry after seven days with no point read or write. Without a keep-alive this lost the settings Dict (sign-ins,
# device keys), the settings record (the order, accounts, runners), the signing identity, a moved control plane's
# standby mark and every record with months left before its end.
import asyncio

# The stand-in keeps Modal's rule: an untouched entry goes after seven days; a touched one stays.
probe = from_name("probe")
asyncio.run(probe.put.aio("untouched", "x"))
asyncio.run(probe.put.aio("touched", "y"))
clock.now += 6 * DAY
asyncio.run(probe.get.aio("touched"))
clock.now += DAY + 1
assert probe.alive() == {"touched": "y"}, probe.alive()
del dicts["probe"]

plane = ns["plane"]
ns["layout"]["kinds"] = True
settings = from_name(f"{NAME}-settings")
for k, v in {"GITHUB_APP": "app", "GITHUB_SECRET": "hook", "DEVICE_KEY_laptop": "k" * 32, "ROUTING": "{}"}.items():
    asyncio.run(settings.put.aio(k, v))
far = (clock.now + 80 * DAY) * 1000
kept = {
    "settings": '{"version":3}',                 # the order, launchers, accounts and runners
    "identity": '{"signing":"key"}',             # the OpenID key AWS and launchers trust
    "standby": "1",                              # a control plane moved away: not in use
    "day:2026-11-07": '{"jobs":4}',              # a day's totals, kept for months
    "spend:2026-11:aws": "12.5",                 # this month's spend, which limits count
    "cloud:says": "[]",
}
for k, v in kept.items():
    asyncio.run(plane.answer({"op": "put", "key": k, "value": v, "until": far if ":" in k else None}))

minutes = 8 * 24 * 60
for _ in range(minutes):
    clock.now += 60
    asyncio.run(ns["sweep"]())

def alive():
    out = {}
    for d in dicts.values():
        out.update({(d.name, k): v for k, v in d.alive().items()})
    return out

left = alive()
lost = [k for k, v in kept.items() if ns["kind_of"](k).alive().get(k) != v]
gone = [k for k in ("GITHUB_APP", "GITHUB_SECRET", "DEVICE_KEY_laptop", "ROUTING") if (settings.name, k) not in left]
assert not lost and not gone, f"lost after eight idle days: records {lost}, the settings Dict's {gone}"
for k, v in kept.items():
    assert asyncio.run(plane.answer({"op": "get", "key": k})) == {"value": v}, k
assert asyncio.run(plane.secrets(fresh=True))["DEVICE_KEY_laptop"] == "k" * 32

# What it cost: each entry read once a day, not once a minute; beside that, the sweep's two small reads a minute (whether
# a sweep is due, and when the entries were last read).
reads = sum(1 for d in dicts.values() for op, _ in d.calls if op == "get")
entries = len(left)
assert reads <= entries * 9 + 2 * minutes + 50, f"{reads} reads for {entries} entries in eight days"
assert sum(1 for d in dicts.values() for op, k in d.calls if op == "put" and k not in ("__kept_alive_at", "__keeping_alive")) <= len(kept) * 3 + 2, "kept alive by reading, never by writing back"

# More entries than one run has time for (Modal stops it after ten minutes; a CI with tens of thousands of records had
# twelve runs a night stopped, one beside another): each run stops in time, the next goes on where it stopped, no other
# reads beside it, and the sweep a job waits for is asked for meanwhile.
many = from_name(f"{NAME}-k-many")
for i in range(5000):
    asyncio.run(many.put.aio(f"many:{i}", "x"))
clock.now += DAY
for d in dicts.values():
    d.calls.clear()
slow = many._get
async def takes_a_while(k, default=None):
    clock.now += 0.2
    return await slow(k, default)
many.get.aio = takes_a_while
state, asked = ns["state"], []
async def address():
    return "https://plane.modal.run"
ns["web"].get_web_url = Aio(address)
ns["urllib"].request.urlopen = lambda r, timeout: asked.append(r) or mock.MagicMock()
asyncio.run(state.put.aio("__wake_at", int(clock.now * 1000)))
runs, last = [], state.d["__kept_alive_at"]
while state.d["__kept_alive_at"] == last:
    began = clock.now
    asyncio.run(ns["sweep"]())
    assert len(asked) == len(runs) + 1, "the sweep that is due is asked for by each run"
    runs.append(clock.now - began)
    assert len(runs) < 20, "it comes to its end"
assert len(runs) > 3 and max(runs) < 400, f"each run ends well before it is stopped: {runs}"
assert sorted(k for op, k in many.calls if op == "get") == sorted(many.d), "each read, and once"

# While one reads, another run of the schedule does not; one that was stopped midway is taken over once its time is over.
clock.now += DAY
state.d["__keeping_alive"] = (state.d["__kept_alive_at"], clock.now + 100, ("", ""))
assert asyncio.run(ns["keep_alive"]()) == 0
clock.now += 101
assert asyncio.run(ns["keep_alive"]()) > 0
print("ok idle week")
