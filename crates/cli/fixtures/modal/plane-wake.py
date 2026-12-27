
# A sweep asked for within the minute (see `Plane.wake` in modal_plane.py) runs when asked for, in the web container;
# the schedule, which looks once a minute, does the rest. (The clock runs here: these waits are real, tenths of a
# second.)
import time as real

began = real.monotonic()
type(clock).now = property(lambda _: 1_800_000_000.0 + real.monotonic() - began)
plane, state = ns["plane"], ns["state"]
ns["layout"]["kinds"] = True
swept, going, most, fails = [], 0, 0, False


async def run_one(message):
    global going, most
    assert message == {"kind": "alarm"}, message
    if fails:
        raise RuntimeError("the control plane stopped")
    going += 1
    most = max(most, going)
    await asyncio.sleep(0.1)
    going -= 1
    swept.append(clock.time())
    return {}


plane.run = run_one
said = []
ns["print"] = said.append


async def ask(seconds):
    await plane.answer({"op": "wake", "at_ms": int((clock.time() + seconds) * 1000)})


async def all_of_it():
    global fails
    # Asked for in a moment: run then, its note taken.
    at = clock.time()
    await ask(0.2)
    await asyncio.sleep(0.6)
    assert len(swept) == 1 and swept[0] - at >= 0.2 and await state.get.aio("__wake_at") is None, (swept, at)
    # Two asked for: once, at the sooner, whichever came first.
    for seconds in ((0.6, 0.1), (0.1, 0.6)):
        swept.clear()
        for s in seconds:
            await ask(s)
        await asyncio.sleep(0.4)
        assert len(swept) == 1, (seconds, swept)
        await asyncio.sleep(0.5)
        assert len(swept) == 1, (seconds, swept)
    # Later than the minute: left to the schedule, its note kept.
    await ask(120)
    assert plane.waking is None and await state.get.aio("__wake_at") > clock.time() * 1000
    await state.pop.aio("__wake_at")
    # Taken by the schedule meanwhile: not run again here.
    swept.clear()
    await ask(0.2)
    await state.pop.aio("__wake_at")
    await asyncio.sleep(0.5)
    assert swept == [] and plane.waking is None
    # One asked for while a sweep goes (the schedule's): after it, never beside it, and once.
    now = lambda: int(clock.time() * 1000)
    await state.put.aio("__wake_at", now())
    first = asyncio.ensure_future(ns["run_sweep"]())
    await asyncio.sleep(0.05)
    await asyncio.gather(first, ask(0.0), ns["run_sweep"]())
    await asyncio.sleep(0.5)
    assert len(swept) == 2 and most == 1, (swept, most)
    # Unless the one that goes takes it on, with starts still to wait for: nothing is left for another.
    swept.clear()
    await state.put.aio("__wake_at", now())
    first = asyncio.ensure_future(ns["run_sweep"]())
    await asyncio.sleep(0.03)
    assert await plane.answer({"op": "woken"}) == {"woken": False}
    await ask(0.0)
    assert await plane.answer({"op": "woken"}) == {"woken": True} and await plane.answer({"op": "woken"}) == {"woken": False}
    await first
    await asyncio.sleep(0.3)
    assert len(swept) == 1 and plane.waking is None, swept
    # A program that stopped: said, and asked for again.
    fails = True
    await ask(0.0)
    await asyncio.sleep(0.2)
    assert len(said) == 1 and "the control plane stopped" in said[0] and await state.get.aio("__wake_at") <= clock.time() * 1000, said


asyncio.run(all_of_it())
print("ok plane wake")
