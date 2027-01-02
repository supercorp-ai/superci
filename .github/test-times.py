#!/usr/bin/env python3
"""Each test's time, kept to deal tests into parts of about the same length, and the dealing.

  test-times.py merge OLD.json JUNIT.xml...   each test's time (seconds) from nextest's JUnit reports, over OLD's
  test-times.py e2e TIMES.json TESTS.txt BROWSER.txt   eight CLI shards, keeping Chrome on x64
  test-times.py scale TIMES.json PARTS/ TOOK/   each part's tests' times scaled by how long the part took (TOOK/<n>.json,
                                              {"seconds": S}) over what they said it would (PARTS/<n>.txt), halfway
  test-times.py deal TIMES.json TESTS.txt N [ARM [VM]]   TESTS (a line each: its program, a tab, its name) dealt into N parts,
                                              longest first, each to the part with the least time so far, every part
                                              with a test of each compatible program. ARM parts come last.

A test's name is the one `cargo test -- --list` says (`dashboard::tests::x`, or `x` in an integration test); one in
several programs counts its longest time. A test not timed yet counts the average, so a new one is dealt somewhere
and timed by the next run. The x64 parts split the fault sweeps, including the Docker machine sweep.
"""
import json, pathlib, re, sys, xml.etree.ElementTree as ET

def merge(old_path, reports):
    try: times = json.load(open(old_path))
    except (OSError, ValueError): times = {}
    fresh = {}
    for r in reports:
        try: root = ET.parse(r).getroot()
        except (OSError, ET.ParseError): continue
        for case in root.iter("testcase"):
            name, t = case.get("name", ""), float(case.get("time", "0") or 0)
            if name: fresh[name] = max(fresh.get(name, 0.0), t)
    times.update({k: round(v, 1) for k, v in fresh.items()})
    json.dump(dict(sorted(times.items())), sys.stdout, indent=0)

def scale(times_path, parts_dir, took_dir):
    """Coverage's parts run with no time for each test (libtest says none on stable Rust): each part's own time says
    how far its tests' times were off. Each test's time is moved halfway to what would have made its part's prediction
    right (the square root of the ratio: a part on a slow machine, or one test's bad run, moves it only so far), and a
    test in several parts takes the mean of their ratios. Parts dealt by these times come closer each run."""
    import glob, math, os
    try: times = json.load(open(times_path))
    except (OSError, ValueError): times = {}
    ratios = {}
    for f in sorted(glob.glob(os.path.join(took_dir, "*.json"))):
        n = os.path.basename(f)[:-5]
        try: took = float(json.load(open(f))["seconds"]); names = open(os.path.join(parts_dir, f"{n}.txt")).read().split()
        except (OSError, ValueError, KeyError): continue
        cost = costs(names, times)
        predicted = sum(cost.values())
        if took <= 0 or predicted <= 0: continue
        for x in names: ratios.setdefault(x, []).append(took / predicted)
    for x, rs in ratios.items():
        base = costs([x], times)[x] if x in times else costs(list(ratios), times)[x]
        times[x] = round(base * math.sqrt(sum(rs) / len(rs)), 1)
    print(f"{len(ratios)} tests' times scaled by their parts' own", file=sys.stderr)
    json.dump(dict(sorted(times.items())), sys.stdout, indent=0)

def costs(names, times):
    known = [times[x] for x in names if x in times]
    average = sum(known) / len(known) if known else 1.0
    # (A tenth of a second at least: the quick tests, most of them unit tests that take nothing, are spread over the
    # parts as they come, not all dealt to whichever part is shortest when they come, as nothing would change it.)
    return {x: max(times.get(x, average), 0.1) for x in names}

def spread(names, cost, n, x64_only=(), arm=0, vm_only=(), vm=0):
    parts, totals = [[] for _ in range(n)], [0.0] * n
    for x in sorted(names, key=lambda x: (-cost[x], x)):
        eligible = totals[:vm] if x in vm_only else totals[:n-arm] if x in x64_only else totals
        i = totals.index(min(eligible))
        parts[i].append(x)
        totals[i] += cost[x]
    return parts, totals

def e2e(times_path, tests_path, browser_path):
    names, browser = (set(open(path).read().split()) for path in (tests_path, browser_path))
    if not browser or not browser <= names:
        sys.exit("Missing browser tests in the CLI list")
    # Cargo filters every binary by exact name. A name also in the browser suite must go to x64.
    portable = names - browser
    times = json.load(open(times_path))
    cost = costs(sorted(names), times)
    # Share the eight machines by measured time, then put each test on the least busy compatible one.
    slots = min(8, len(names))
    share = round(slots * sum(cost[x] for x in sorted(browser)) / sum(cost.values()))
    # At least one machine per nonempty group, never more machines than tests.
    least = max(1, slots - len(portable))
    most = min(len(browser), slots - int(bool(portable)))
    chrome = min(most, max(least, share))
    shards = []
    for group, count, arch in [(browser, chrome, "x64"), (portable, slots - chrome, "arm64")]:
        parts, _ = spread(group, cost, count)
        for i, part in enumerate(parts):
            shards.append(dict(shard=len(shards) + 1, arch=arch, leg=i, tests=" ".join(part), save=i == 0))
    print(f"{len(browser)} browser names on {chrome} x64 shards, {len(portable)} other names on {slots - chrome} arm64 shards", file=sys.stderr)
    json.dump(shards, sys.stdout)

def chrome_tests(root=pathlib.Path(__file__).resolve().parent.parent):
    """Tests that open Chrome in a program that is not the browser suite: by their code, so that one written anywhere
    is never dealt to ARM, whose runners have no Chrome."""
    found = set()
    for path in sorted(root.glob("crates/*/tests/*.rs")):
        for body in path.read_text().split("#[test]")[1:]:
            name = re.search(r"^(?:pub )?fn (\w+)", body, re.M)
            if name and "Browser::open(" in body: found.add(name.group(1))
    return found

def deal(times_path, tests_path, n, arm=0, vm=0):
    try: times = json.load(open(times_path))
    except (OSError, ValueError): times = {}
    # Each line: the test program, a tab, the test's name (or the name alone).
    rows = [l.rstrip("\n").split("\t") for l in open(tests_path) if l.strip()]
    rows = [(r[0], r[1]) if len(r) > 1 else ("", r[0]) for r in rows]
    names = sorted({x for _, x in rows})
    cost = costs(names, times)
    if not 0 <= arm < n:
        sys.exit("At least one x64 part must run the VM tests and fault sweeps")
    # The first `vm` parts run on machines with KVM (GitHub's x64 runners): the VM tests go there alone. The other x64
    # parts may run where x64 is emulated, with no KVM (a Mac's x64 jobs). None: every x64 part runs them.
    if not 0 <= vm <= n - arm:
        sys.exit("More parts for the VM tests than x64 parts")
    # Cargo prints a program as (target/debug/deps/browser-<hash>). An exact name selects
    # every test of that name, even in a different binary. Pin the whole name to x64.
    def binary(path):
        return path.rsplit("/", 1)[-1].rsplit("-", 1)[0]
    special = {"vm", "browser", "machine"}
    if arm and not special <= {binary(prog) for prog, _ in rows}:
        sys.exit("Could not identify all x64 test programs")
    x64 = {x for prog, x in rows if binary(prog) in special}
    x64.add("a_layer_from_the_store_is_served_and_mounted_again_after_a_restart")
    # (The test kit's own check that a measured run has Chrome: ARM's runners have none.)
    x64.add("tests::a_run_that_skips_nothing_has_chrome_and_the_cloudflare_control_plane")
    # (The test kit's own tests of its browser driver: Chrome's, so x64's. One was dealt to ARM as its program's quickest.)
    x64 |= {x for _, x in rows if x.startswith("browser::tests::")}
    # (And those of the other programs that open it.)
    x64 |= {x for _, x in rows} & chrome_tests()
    # (And the layers store's machine tests: Docker in a privileged container, whose own containers' network hook runs
    # /proc/PID/exe, Rosetta's file on a Mac's x64 VM, so a build step with a network failed there. x64 as it is.)
    vms = {x for prog, x in rows if binary(prog) in ("vm", "machine")} if vm else set()
    parts, totals = spread(names, cost, n, x64, arm, vms, vm)
    # Keep one test per compatible program so each part measures the same sources.
    programs = {}
    for prog, x in rows: programs.setdefault(prog, []).append(x)
    # (Every test under no program, or one: the programs were not read from cargo's list, and the parts would measure
    # different code. Stopped here, not found out when their runs will not merge.)
    if len(programs) < 2 or "" in programs: sys.exit(f"the tests' programs were not read ({len(programs)} found): list them with `cargo test --color never -- --list`")
    added = 0
    for prog, tests in sorted(programs.items()):
        compatible = [x for x in tests if x not in x64]
        anywhere = [x for x in tests if x not in vms]
        for i, part in enumerate(parts):
            choices = compatible if i >= n - arm else anywhere if vm and i >= vm else tests
            if not choices: continue
            quickest = min(choices, key=lambda x: (cost[x], x))
            if not any(x in part for x in tests): part.append(quickest); totals[i] += cost[quickest]; added += 1
    if any(not p for p in parts) or set().union(*parts) != set(names):
        sys.exit("Empty part or missing test")
    if any(x64.intersection(p) for p in parts[n-arm:]):
        sys.exit("An x64 test was assigned to ARM")
    if vm and any(vms.intersection(p) for p in parts[vm:]):
        sys.exit("A VM test was assigned to a part without KVM")
    print(f"dealt {len(names)} tests ({sum(x in times for x in names)} timed) into {n} parts of {min(totals):.0f}–{max(totals):.0f} s ({added} quickest tests again, for each compatible program)", file=sys.stderr)
    json.dump(parts, sys.stdout)

if __name__ == "__main__":
    if sys.argv[1:2] == ["merge"]: merge(sys.argv[2], sys.argv[3:])
    elif sys.argv[1:2] == ["e2e"]: e2e(*sys.argv[2:])
    elif sys.argv[1:2] == ["scale"]: scale(*sys.argv[2:5])
    elif sys.argv[1:2] == ["deal"]: deal(sys.argv[2], sys.argv[3], *map(int, sys.argv[4:]))
    else: sys.exit(__doc__)
