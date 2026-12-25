
# What one answer leaves for after it (a run from a computer: a start for each of its jobs, see `after` in
# modal_plane.py): each is done, some at once and never all the programs' worth, whatever becomes of another.
plane, going, most, done = ns["plane"], 0, 0, []


async def run_one(message):
    global going, most
    assert message["kind"] == "later" and message["url"] == "https://p/runs" and len(message["what"]) == 1, message
    going += 1
    most = max(most, going)
    await asyncio.sleep(0.01)
    going -= 1
    what = message["what"][0]
    if what == "start job:3":
        raise RuntimeError("the control plane stopped")
    done.append(what)
    return {"error": "no room"} if what == "start job:5" else {}


plane.run = run_one
said = []
ns["print"] = said.append
left = [f"start job:{i}" for i in range(12)]
try:
    asyncio.run(ns["after"]("https://p/runs", left))
    raise AssertionError("a program that stopped is not said")
except RuntimeError as e:
    assert str(e) == "the control plane stopped"
assert sorted(done) == sorted(w for w in left if w != "start job:3") and said == ["superci: no room"], (done, said)
assert 1 < most == ns["LEFT_AT_ONCE"] < ns["SIDE_BY_SIDE"], most

# One thing left, as each GitHub event leaves: done, nothing to say.
done.clear()
asyncio.run(ns["after"]("https://p/runs", ["start job:20"]))
assert done == ["start job:20"] and len(said) == 1

# Many events at once, each with its start: never all the programs' worth, so that a request is always answered.
done.clear()
most = 0


async def many():
    await asyncio.gather(*(ns["after"]("https://p/runs", [f"start job:{i}"]) for i in range(20, 60)))
asyncio.run(many())
assert len(done) == 40 and most == ns["LEFT_TOGETHER"] == ns["SIDE_BY_SIDE"] - 4 > ns["LEFT_AT_ONCE"], most
print("ok left after")
