#!/usr/bin/env python3
# offline acceptance run for all three exercises
"""One offline acceptance run of the three exercises, through the command line and the desktop code.

Usage: scripts/acceptance.py [NEW_DIRECTORY] [--no-build]     (about a minute after the build)

Everything is computed again by this build and checked from the raw files: people, requests, trips,
schedules and bounds are recounted here in Python, not read from the engine's own totals. The second
half damages correct results on purpose; a check that does not notice is a failure.
NEW_DIRECTORY keeps the files. Needs Python 3.11 and the crates in the local cargo cache.
"""
import argparse, collections, csv, hashlib, itertools, json, os, pathlib, queue, shutil, subprocess, sys, tempfile, threading, time, tomllib
from concurrent.futures import ThreadPoolExecutor

ROOT = pathlib.Path(__file__).resolve().parent.parent
os.chdir(ROOT)
o = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
o.add_argument("dir", nargs="?", type=pathlib.Path)
o.add_argument("--no-build", action="store_true", help="use the programs as they are")
o = o.parse_args()
ENV = {**os.environ, "CARGO_NET_OFFLINE": "true", "PATH": f"{pathlib.Path.home() / '.cargo/bin'}{os.pathsep}{os.environ['PATH']}"}
os.environ["PATH"] = ENV["PATH"]
LCO = ROOT / "target/release/lco"
BRIDGE = pathlib.Path(os.environ.get("LCO_BRIDGE", ROOT / "desktop/src-tauri/target/release/examples/bridge"))
AUDIT = ROOT / "scripts/audit-demand.py"
results = []

def check(what, got, want=True):
    ok = got == want
    results.append((ok, what))
    print(f"  {'ok  ' if ok else 'FAIL'} {what}" + (f": {got}" if want is not True else "") + ("" if ok else f"   expected {want}"), flush=True)
def section(t): print("\n" + t, flush=True)
def sh(*a, code=0):
    p = subprocess.run([str(x) for x in a], capture_output=True, text=True, env=ENV)
    if code is not None and p.returncode != code: sys.exit(f"{' '.join(map(str, a))}\nexited {p.returncode}, expected {code}\n{p.stdout[-2000:]}{p.stderr[-2000:]}")
    return p
def lco(*a, code=0): return sh(LCO, "--offline", *a, code=code)
def rows(p): return list(csv.DictReader(p.open()))
def value(d): return json.loads((d / "result.json").read_text())["value"]

if not o.no_build:
    with ThreadPoolExecutor(2) as ex:
        list(ex.map(lambda a: sh(*a), [
            ["cargo", "build", "--release", "--locked", "--offline", "-p", "lco-cli"],
            ["cargo", "build", "--release", "--locked", "--offline", "--manifest-path", "desktop/src-tauri/Cargo.toml", "--example", "bridge"]]))
R = o.dir or pathlib.Path(tempfile.mkdtemp(prefix="lco-acceptance-"))
if o.dir: R.mkdir()
start = time.time()

class Desktop:
    """the desktop app commands over a pipe with the same engine and no window"""
    def __init__(self):
        self.p = subprocess.Popen([str(BRIDGE), str(R / "places")], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=ENV)
        self.n, self.box = 0, collections.defaultdict(queue.Queue)
        threading.Thread(target=lambda: [self.box[(m := json.loads(l))["id"]].put(m) for l in self.p.stdout], daemon=True).start()
    def ask(self, name, request=None, studio=False):
        self.n += 1
        self.p.stdin.write(json.dumps({"id": self.n, "command": "studio_call" if studio else "lco_call", "args": {"name": name, "request": request}}) + "\n")
        self.p.stdin.flush()
        m = self.box[self.n].get(timeout=300)
        if "error" in m: raise RuntimeError(m["error"])
        return m["ok"]
    def studio(self, name, request=None): return self.ask(name, request, True)
    def run(self, info):
        run = info["run"]
        while (s := self.ask("run_info", {"run": run})["state"]) not in ("finished", "cancelled", "failed"): time.sleep(.05)
        if s != "finished": raise RuntimeError(s)
        return run
    def job(self, request, cancel_after=None):
        j, t = self.ask("start_job", request)["job"], time.time()
        while True:
            x = self.ask("job_info", {"job": j})
            if cancel_after is not None and x["state"] == "running" and time.time() - t > cancel_after:
                self.ask("cancel_job", {"job": j}); cancel_after, asked = None, time.time()
            if x["state"] == "cancelled": return "cancelled", time.time() - asked
            if x["state"] == "failed": raise RuntimeError(x["error"])
            if x["state"] == "finished": return "finished", self.ask("job_result", {"job": j})["value"]
            time.sleep(.02)
    def export(self, run, name):
        self.ask("export_run", {"run": run, "directory": str(R / name)})
        return R / name

# recounts that do not use the engine
def people(d):
    """[cars out, cars, people accepted, people] from the files of a run"""
    sc, who = tomllib.loads((d / "scenario.toml").read_text()), rows(d / "persons.csv")
    drives = {h["id"]: h["vehicles"] for h in sc["household"] if h.get("policy", "self_drive") == "self_drive" and h["vehicles"] and h["drivers"]}
    crossed = {r["household"] for r in who if r["crossed_s"] and not r["request"]}
    return [sum(drives.get(h, 0) for h in crossed), sum(drives.values()), sum(r["accepted_s"] != "" for r in who), len(who)]
def audit(d): return sh(sys.executable, AUDIT, d, "--strict", code=None).returncode
def dir_ok(d):
    """checks every file of a result directory against its SHA256SUMS"""
    want = dict(reversed(l.split(maxsplit=1)) for l in (d / "SHA256SUMS").read_text().splitlines())
    return bool(want) and all((d / n.strip("* ")).exists() and hashlib.sha256((d / n.strip("* ")).read_bytes()).hexdigest() == h for n, h in want.items())
def most_riders(sc):
    """best possible for the small fleet from its own numbers

    each van with a driver makes whole rounds of one site
    so only the number of rounds and the places per round matter
    """
    vans, drivers, end = len(sc["vehicle"]), len(sc["crew"]), min([sc["run"]["deadline_s"], *(r["latest_arrival_s"] for r in sc["request"])])
    round_s, places = 12 * 60, 2  # 4 min out and 2 boarding then 4 back and 2 unloading
    trips = min(vans, drivers) * (end // round_s)
    sites = collections.Counter(r["pickup"] for r in sc["request"])

    best = 0
    for split in itertools.product(range(trips + 1), repeat=len(sites)):
        if sum(split) <= trips: best = max(best, sum(min(n, k * places) for n, k in zip(sites.values(), split)))
    return best
def schedule_problems(d, sc):
    """applies the rules of the small exercise to schedule.csv"""
    bad, end = [], sc["run"]["deadline_s"]
    use, seen = collections.defaultdict(list), collections.Counter()
    site = {r["id"]: r["pickup"] for r in sc["request"]}
    for _, stops in itertools.groupby(rows(d / "schedule.csv"), lambda r: r["trip"]):
        a, b = list(stops)
        got = a["requests"].split()
        if a["requests"] != b["requests"] or not 0 < len(got) <= 2: bad.append("load")
        if {site[q] for q in got} != {a["site"]}: bad.append("site")
        dep, t = int(a["trip_departs_s"]), [int(a["arrive_s"]), int(a["start_s"]), int(a["end_s"]), int(b["arrive_s"]), int(b["start_s"]), int(b["end_s"])]
        if not (t[0] >= dep + 240 and t[1] >= t[0] and t[2] >= t[1] + 120 and t[3] >= t[2] + 240 and t[4] >= t[3] and t[5] >= t[4] + 120): bad.append("times")
        if t[5] > end: bad.append("late")
        for k in (a["vehicle"], a["crew"]): use[k].append((dep, t[5]))
        seen.update(got)

    if any(n > 1 for n in seen.values()): bad.append("served twice")
    if set(use) - {x["id"] for x in sc["vehicle"] + sc["crew"]}: bad.append("unknown van or driver")
    if any(b[0] < a[1] for v in use.values() for a, b in zip(sorted(v), sorted(v)[1:])): bad.append("two places at once")
    return len(seen), sorted(set(bad))
def max_flow(cut):
    """vehicles that can reach a sink by the deadline

    augmenting paths over the graph copied once per tick
    """
    cap, T = collections.defaultdict(int), cut["deadline_tick"]
    for s in cut["sources"]: cap["S", (s["node"], s["release_tick"])] += s["vehicles"]
    nodes = {a[k] for a in cut["arcs"] for k in ("from", "to")}
    for t in range(T + 1):
        for n in nodes:
            if t < T: cap[(n, t), (n, t + 1)] = 10**9
        for a in cut["arcs"]:
            if t + a["transit_ticks"] <= T: cap[(a["from"], t), (a["to"], t + a["transit_ticks"])] += a["capacity_per_tick"]
        for s in cut["sinks"]: cap[(s["node"], t), ("sink", s["node"])] = 10**9
    for s in cut["sinks"]: cap[("sink", s["node"]), "T"] = s.get("capacity") or 10**9

    near, total = collections.defaultdict(set), 0
    for a, b in list(cap): near[a].add(b); near[b].add(a)
    while True:
        prev, q = {"S": None}, collections.deque(["S"])
        while q and "T" not in prev:
            x = q.popleft()
            for y in near[x]:
                if y not in prev and cap[x, y] > 0: prev[y] = x; q.append(y)
        if "T" not in prev: return total
        path, y = [], "T"
        while prev[y] is not None: path.append((prev[y], y)); y = prev[y]
        f = min(cap[e] for e in path); total += f
        for a, b in path: cap[a, b] -= f; cap[b, a] += f

try:
    app = Desktop()
    section("A. Every car left. Who is waiting?  (scenarios/no-ride.toml, seed 7, branch at second 300)")
    lco("simulate", "scenarios/no-ride.toml", "--seed", 7, "--out", R / "a")
    lco("branch", R / "a", "--at-s", 300, "--patch", "scenarios/branch.toml", "--out", R / "a-van")
    a, b = R / "a", R / "a-van"
    check("no van: cars out, cars, people arrived, people", people(a), [10, 10, 20, 24])
    check("one staffed van: the same", people(b), [10, 10, 24, 24])
    pa, pb = ({r["person"]: r for r in rows(d / "persons.csv")} for d in (a, b))
    changed = sorted(p for p in pa if pa[p]["accepted_s"] != pb[p]["accepted_s"])
    check("people whose outcome differs", changed, [f"resident-{i}" for i in range(1, 5)])
    check("they left and arrived after the van came", all(300 <= float(pb[p]["departed_s"]) < float(pb[p]["accepted_s"]) <= 1500 for p in changed))
    check("everyone, every request and every trip join up", [audit(a), audit(b)], [0, 0])
    x = app.studio("exercise", {"id": "no-ride"})
    run = app.run(app.ask("start_run", {"scenario": x["info"]["handle"], "checkpoint_every_s": 60}))
    van = app.run(app.studio("rescue", {"run": run, "atS": 300}))
    da, db = app.export(run, "a-desktop"), app.export(van, "a-van-desktop")
    for what, c, d in (("no van", a, da), ("van", b, db)):
        check(f"desktop and command line, {what}: identical people, requests and trips", [(c / f).read_bytes() == (d / f).read_bytes() for f in ("persons.csv", "requests.csv", "trips.json")], [True] * 3)

    section("B. Three plans, one fleet  (scenarios/shared-vans.toml)")
    text = pathlib.Path("scenarios/shared-vans.toml").read_text()
    base = tomllib.loads(text)
    def fleet(name, vans, drivers, minutes):
        """the same file with other vans or drivers or deadline then solved by the command line"""
        block = {k: text.split(f"[[{k}]]")[1].split("[[")[0].split("\n# ")[0] for k in ("vehicle", "crew")}
        t = text.replace("deadline_s = 900", f"deadline_s = {minutes * 60}").replace("latest_arrival_s = 900", f"latest_arrival_s = {minutes * 60}")
        for i in range(5, vans + 1): t += f"\n[[vehicle]]{block['vehicle']}".replace('"van-1"', f'"van-{i}"')
        for i in range(5, drivers + 1): t += f"\n[[crew]]{block['crew']}".replace('"driver-1"', f'"driver-{i}"')
        f = R / f"{name}.toml"; f.write_text(t)
        lco("conflicts", f, "--exact", "--out", R / name)
        return R / name, tomllib.loads(t)
    cases = {"b": (4, 4, 15), "b-5": (5, 5, 15), "b-6": (6, 6, 15), "b-drivers": (4, 6, 15), "b-23": (4, 4, 23), "b-24": (4, 4, 24)}
    with ThreadPoolExecutor(6) as ex: solved = dict(zip(cases, ex.map(lambda k: fleet(k, *cases[k]), cases)))
    for (k, (d, sc)), want in zip(solved.items(), (8, 10, 12, 8, 8, 12)):
        v, (n, bad) = value(d), schedule_problems(d, sc)
        label = "{} vans, {} drivers, {} min".format(*cases[k])
        check(f"{label}: riders served, recounted, best possible by hand", [v["joint_schedule"]["persons_served"], n, most_riders(sc)], [want] * 3)
        check(f"{label}: schedule keeps every rule", bad, [])
        check(f"{label}: proof", v["joint_answer"]["kind"], "feasible" if want == 12 else "infeasible")
    v = value(R / "b")
    check("alone and in pairs, served", [s["persons_served"] for s in v["subsets"]], [4, 4, 4, 8, 8, 8, 8])
    r = rows(R / "b/repairs.csv")
    check("two staffed vans are the smallest addition that works", [(q["added"], q["persons_served"]) for q in r if q["cause"] == "fleet" and q["resolves"] == "true" and q["least"] == "true"], [("2", "12")])
    for k in ("b", "b-6", "b-24"):
        vans, drivers, minutes = cases[k]
        x = app.studio("exercise", {"id": "shared-vans", "vans": vans, "drivers": drivers, "deadlineMin": minutes})
        _, d = app.job({"kind": "conflicts", "scenario": x["info"]["handle"], "node_limit": 1000000, "replay": False})
        check(f"desktop and command line, {vans} vans, {minutes} min: same schedule and proof", [d["joint_schedule"], d["joint_answer"], d["joint_proof"]] == [value(R / k)[f] for f in ("joint_schedule", "joint_answer", "joint_proof")])

    section("Bound  (scenarios/cut.toml)")
    lco("bound", "scenarios/cut.toml", "--verify", "--out", R / "cut")
    cut = tomllib.loads(pathlib.Path("scenarios/cut.toml").read_text())["cut"]
    check("verified bound, sum of the cut, maximum flow by hand", [value(R / "cut")["certificate"]["cut_value"], sum(int(r["capacity"]) for r in rows(R / "cut/cut_witness.csv")), max_flow(cut)], [8] * 3)

    section("C. Town planning exercise  (bundled Altadena map, synthetic people)")
    s = app.studio("place", {"id": app.studio("catalogue")["home"]})["defaults"]
    town = app.studio("load", s)["info"]["handle"]
    projects = [f"project-{i + 1}" for i in range(6) if s["chosen"] >> i & 1]
    plan = app.ask("create_scenario", {"base": town, "interventions": projects})["handle"]
    runs = [app.run(app.ask("start_run", {"scenario": h, "frame_interval_s": 600, "trace": "none"})) for h in (town, plan)]
    dirs = [app.export(r, n) for r, n in zip(runs, ("c-desktop", "c-plan-desktop"))]
    def again(d):
        lco("simulate", d / "scenario.toml", "--seed", s["seed"], "--trace", "none", "--out", R / (d.name + "-cli")); return R / (d.name + "-cli")
    with ThreadPoolExecutor(2) as ex: cli = list(ex.map(again, dirs))
    for what, d, c in zip(("as set", "with the selected projects"), dirs, cli):
        check(f"desktop and command line, {what}: identical people, requests, trips and totals", [(c / f).read_bytes() == (d / f).read_bytes() for f in ("persons.csv", "requests.csv", "trips.json", "summary.json")], [True] * 4)
        check(f"{what}: everyone, every request and every trip join up", audit(d), 0)
        t = json.loads((d / "summary.json").read_text())
        print(f"       {t['persons']['accepted_by_deadline']:,} of {t['persons']['total']:,} people out by the deadline, {t['civilian_cars_crossed']:,} of {t['civilian_cars']:,} cars out")
    pa, pb = ({r["person"]: r for r in rows(d / "persons.csv")} for d in dirs)
    at = {h["id"]: h["building"] for h in tomllib.loads((dirs[0] / "scenario.toml").read_text())["household"]}
    moved = collections.Counter((at[pa[p]["household"]].startswith("school-"), round(float(pb[p]["ready_s"]) - float(pa[p]["ready_s"]))) for p in pa if pa[p]["ready_s"])
    check("both plans have the same people", pa.keys() == pb.keys())
    check("same random draws: only families at a school are ready earlier, by the ten minutes the school project removes", set(moved), {(False, 0), (True, -600)})

    section("Same answer with one thread and with all")
    for n in (1, 0): lco("--threads", n, "compare", "scenarios/shared-vans.toml", "--plans", "base,repair", "--seeds", "0..100", "--out", R / f"threads-{n}")
    check("100 paired runs", (R / "threads-1/result.json").read_bytes() == (R / "threads-0/result.json").read_bytes())
    many = app.ask("create_scenario", {"base": town, "interventions": []})["handle"]
    state, took = app.job({"kind": "ensemble", "scenario": many, "seeds": {"start": 0, "end": 400}}, cancel_after=1.0)
    check("a long job is cancelled within two seconds", (state, took < 2), ("cancelled", True))
    hard = app.studio("fleet", {**s, "vans": 14, "drivers": 14, "orderDelay": 0})
    try:
        state, took = app.job({"kind": "conflicts", "scenario": (hard.get("info") or hard)["handle"], "node_limit": 50_000_000, "replay": False}, cancel_after=.05)
        check("a cancelled search ends as cancelled, or was already complete", state in ("cancelled", "finished"))
    except RuntimeError as e: check(f"a cancelled search ends as cancelled ({e})", False)

    section("Damaged results are noticed")
    def damaged(src, name, change):
        d = R / name; shutil.copytree(src, d); change(d); return d
    def edit(f, change):
        def go(d):
            t = (d / f).read_text(); n = change(t); assert n != t, f"{f}: the damage changed nothing"; (d / f).write_text(n)
        return go
    def drop_request(t):
        i = t.index("[[request]]"); j = t.find("[[", i + 5); return t[:i] + (t[j:] if j > 0 else "")
    def total_less(t): j = json.loads(t); j["persons"]["total"] -= 4; return json.dumps(j)
    check("the audit finds a person without their request (truncated demand)", audit(damaged(a, "x1", edit("scenario.toml", drop_request))) != 0)
    check("the audit finds a wrong denominator", audit(damaged(a, "x2", edit("summary.json", total_less))) != 0)
    check("the audit finds a removed person", audit(damaged(b, "x3", edit("persons.csv", lambda t: "\n".join(t.splitlines()[:-1]) + "\n"))) != 0)
    check("the audit finds a passenger delivered twice", audit(damaged(b, "x4", edit("trips.json", lambda t: json.dumps(json.loads(t) * 2)))) != 0)
    check("checksums find an edited file", [dir_ok(b), dir_ok(R / "x3")], [True, False])
    check("a branch from an edited run is refused", lco("branch", damaged(a, "x5", edit("scenario.toml", lambda t: t.replace("seed = 7", "seed = 8", 1) if "seed = 7" in t else t + "\n")), "--at-s", 300, "--patch", "scenarios/branch.toml", "--out", R / "x5-out", code=None).returncode, 8)
    check("a schedule for six vans is not accepted for four", schedule_problems(R / "b-6", base)[1], ["unknown van or driver"])
    check("a schedule for 24 minutes is not accepted for 15", "late" in schedule_problems(R / "b-24", base)[1])
    check("a finished result is not reused for other input", lco("--resume", "conflicts", R / "b-5.toml", "--exact", "--out", R / "b", code=None).returncode != 0)
    check("nor overwritten", lco("conflicts", R / "b.toml", "--exact", "--out", R / "b", code=None).returncode, 6)
    p = sh("cargo", "test", "--release", "--offline", "--locked", "-p", "lco-bounds", "-p", "lco-fleet", "--", "of_other_inputs", code=None)
    check("the engine's verifiers refuse a proof or schedule of other inputs", [p.returncode, sum("... ok" in l for l in p.stdout.splitlines())], [0, 2])
finally:
    app.p.stdin.close(); app.p.wait(10)
    if not o.dir: shutil.rmtree(R)
bad = [w for ok, w in results if not ok]
print(f"\n{len(results) - len(bad)} of {len(results)} checks passed in {time.time() - start:.0f} s." + (f" Files: {R}" if o.dir else ""))
for w in bad: print("FAILED: " + w)
sys.exit(bool(bad))
