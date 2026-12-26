# What the control plane's program does side by side (jobs that wait, started some at once) it asks side by side: each
# question is answered as soon as it can be, by its number, and not in the order they were asked; one that fails keeps
# none of the others from its answer. The program here is a stand-in that asks and reads as the real one does (see
# `Bridge` in crates/plane-modal).
import subprocess

program = """
import json, sys
def say(m): print(json.dumps(m), flush=True)
def hear(): return json.loads(sys.stdin.readline())
hear()
for n, key in enumerate(["slow", "broken", "quick"]): say({"type": "ask", "op": "get", "key": key, "n": n})
answers = [hear() for _ in range(3)]
hear_nothing = {"type": "ask", "op": "get", "key": "never", "n": 3}
say(hear_nothing)
say({"type": "done", "answers": answers})
"""
plane, asked, left = ns["Plane"](), [], []


async def answer(q):
    asked.append(q["key"])
    if q["key"] == "slow":
        while "quick" not in asked:
            await asyncio.sleep(0.001)
        await asyncio.sleep(0.05)
    if q["key"] == "broken":
        raise KeyError("no such record")
    if q["key"] == "never":
        try:
            await asyncio.sleep(60)
        except asyncio.CancelledError:
            left.append(q["key"])
            raise
    return {"value": q["key"]}


async def nothing(*_):
    return {}


async def main():
    plane.answer, plane.secrets, plane.ready = answer, nothing, nothing
    p = subprocess.Popen([sys.executable, "-I", "-c", program], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    try:
        m = await asyncio.wait_for(plane.exchange(p, {"kind": "alarm"}), 20)
        await asyncio.sleep(0)
    finally:
        p.kill()
        p.wait()
    return m


answers = asyncio.run(main())["answers"]
assert {a["n"]: a.get("value", a.get("error")) for a in answers} == {0: "slow", 1: "KeyError: 'no such record'", 2: "quick"}, answers
assert answers[-1]["n"] == 0, ("the slow one held the others up", answers)
assert asked == ["slow", "broken", "quick", "never"] and left == ["never"], (asked, left)
print("ok side by side")
