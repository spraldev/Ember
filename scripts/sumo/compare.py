#!/usr/bin/env python3
"""compares the traffic kernel with eclipse sumo 1.26.0 on five small roads

both models get the same geometry and demand schedule and signal timing
free speed and jam spacing match too
each one reports when every scheduled car left the network
all measures come from those two columns through the same functions

a missing executable prints SKIPPED and exits 0 or 3 with --require
the tolerances are diagnostic and --strict turns a miss into exit 1
usage: compare.py [--out DIR] [--require] [--strict]
"""
import argparse, csv, io, json, math, os, pathlib, shutil, subprocess, sys, tempfile
import xml.etree.ElementTree as ET
from concurrent.futures import ThreadPoolExecutor

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
PIN = "1.26.0"
INSTALL = f"python3 -m venv .sumo && .sumo/bin/pip install eclipse-sumo=={PIN} && export SUMO_BIN=$(ls -d $PWD/.sumo/lib/python3*/site-packages/sumo/bin)"

V, SPACING, HEADWAY = 12.5, 1 / 0.14, 2.0  # m/s then m per stopped car then s at saturation or 1800/h
LENGTH, GAP = 5.0, SPACING - 5.0
TAU = HEADWAY - SPACING / V  # makes a free speed platoon discharge at 1800/h
END = 3600


def every(rate_h, seconds):
    n = int(rate_h * seconds / 3600)
    return [int(i * 3600 / rate_h) for i in range(n)]


# merge arms are offset by one second because the sumo zipper junction locks up on exact ties
# nodes map an id to (x, y) and edges map an id to (from, to, lanes)
# demand is (route, times) and signals map a node to (cycle, green from, green to)
# the bottleneck and the free time define the queue
CASES = {
    "uniform_link": dict(nodes=dict(A=(0, 0), M=(500, 0), Z=(1000, 0)), edges=dict(a=("A", "M", 1), z=("M", "Z", 1)),
                         demand=[("a z", every(900, 600))], signals={}),
    "lane_drop": dict(nodes=dict(A=(0, 0), M=(600, 0), Z=(1100, 0)), edges=dict(a=("A", "M", 2), z=("M", "Z", 1)),
                      demand=[("a z", every(2700, 600))], signals={}),
    "merge": dict(nodes=dict(A=(0, 300), B=(0, -300), M=(400, 0), Z=(1000, 0)), edges=dict(a=("A", "M", 1), b=("B", "M", 1), z=("M", "Z", 1)),
                  demand=[("a z", every(1200, 600)), ("b z", [t + 1 for t in every(1200, 600)])], signals={}, zipper=["M"]),
    "signal": dict(nodes=dict(A=(0, 0), M=(600, 0), Z=(800, 0)), edges=dict(a=("A", "M", 1), z=("M", "Z", 1)),
                   demand=[("a z", every(720, 900))], signals=dict(M=(60, 0, 30))),
    "spillback": dict(nodes=dict(A=(0, 0), M=(500, 0), Y=(1000, 0), S=(650, -150), Z=(800, -300)),
                      edges=dict(a=("A", "M", 1), y=("M", "Y", 1), s=("M", "S", 1), z=("S", "Z", 1)),
                      demand=[("a y", every(600, 900)), ("a s z", every(600, 900))], signals=dict(S=(60, 0, 10))),
}


def length(c, e):
    a, b = (c["nodes"][n] for n in c["edges"][e][:2])
    return math.hypot(a[0] - b[0], a[1] - b[1])


def cars(c):
    out = [(t, r, k) for k, (r, ts) in enumerate(c["demand"]) for t in ts]
    return [(f"c{i:04}", t, r, k) for i, (t, r, k) in enumerate(sorted(out))]


def run_lco(name, c, tmp):
    t = [f'schema_version = 1\n[run]\nid = "{name}"\nepoch = "2025-01-07T09:00:00-08:00"\ntick_ms = 1000\nhorizon_s = {END}\nseed = 1\ncrs = "local"\nmode = "synthetic"\n']
    t += [f'[[node]]\nid = "{n}"\nx_m = {float(x)}\ny_m = {float(y)}\n' for n, (x, y) in c["nodes"].items()]
    t += [f'[[edge]]\nid = "{e}"\nfrom = "{a}"\nto = "{b}"\nlength_m = {length(c, e)}\nlanes = {n}\nv_mps = {V}\nw_mps = 5.0\njam_pcu_per_m_lane = 0.14\nq_pcu_h_lane = 1800.0\n' for e, (a, b, n) in c["edges"].items()]
    for n, (cyc, g0, g1) in c["signals"].items():
        t.append(f'[[signal]]\nnode = "{n}"\ncycle_s = {float(cyc)}\ngreen = [{{ phase = 0, start_s = {float(g0)}, end_s = {float(g1)} }}]\n')
        for e, (_, b, _) in c["edges"].items():
            for f, (a, _, _) in c["edges"].items():
                if b == n and a == n:
                    t.append(f'[[movement]]\nfrom_edge = "{e}"\nto_edge = "{f}"\nphase = 0\n')
    for k, (r, _) in enumerate(c["demand"]):
        first, last = r.split()[0], r.split()[-1]
        t.append(f'[[destination]]\nid = "D{k}"\n[[portal]]\nid = "P{k}"\nedge = "{last}"\nservice_pcu_h = 1.0e6\nreceiving_id = "D{k}"\n' if last not in [x[0].split()[-1] for x in c["demand"][:k]] else "")
        p = [x[0].split()[-1] for x in c["demand"]].index(last)
        t.append(f'[[zone]]\nid = "z{k}"\nportals = ["P{p}"]\n[[building]]\nid = "h{k}"\nzone = "z{k}"\nentrance = "{first}"\n')
    for i, s, _, k in cars(c):
        t.append(f'[[household]]\nid = "{i}"\nbuilding = "h{k}"\nvehicles = 1\ndrivers = 1\npolicy = "self_drive"\nready_s = {s}\n[[person]]\nid = "{i}"\nhousehold = "{i}"\n')

    p = tmp / f"{name}.toml"
    p.write_text("\n".join(t))
    exe = ROOT / "target/release/examples/crossings"
    r = subprocess.run([str(exe), str(p)], capture_output=True, text=True, timeout=120)
    if r.returncode:
        sys.exit(f"{name}: {r.stderr[-1500:]}")
    return {x["id"]: float(x["exit_s"]) if x["exit_s"] else None for x in csv.DictReader(io.StringIO(r.stdout))}


def run_sumo(name, c, tmp, bin):
    d = tmp / name
    d.mkdir()
    kind = lambda n: "traffic_light" if n in c["signals"] else "zipper" if n in c.get("zipper", []) else "priority"
    (d / "n.xml").write_text("<nodes>" + "".join(f'<node id="{n}" x="{x}" y="{y}" type="{kind(n)}"/>' for n, (x, y) in c["nodes"].items()) + "</nodes>")
    (d / "e.xml").write_text("<edges>" + "".join(f'<edge id="{e}" from="{a}" to="{b}" numLanes="{n}" speed="{V}" length="{length(c, e)}"/>' for e, (a, b, n) in c["edges"].items()) + "</edges>")
    call = lambda *a: subprocess.run([str(x) for x in a], cwd=d, check=True, capture_output=True, text=True, timeout=300)
    call(bin / "netconvert", "-n", "n.xml", "-e", "e.xml", "-o", "net.xml", "--no-turnarounds", "true", "--no-warnings", "true")
    add = "<additional>"
    for n, (cyc, g0, g1) in c["signals"].items():
        links = [x for x in ET.parse(d / "net.xml").getroot().iter("connection") if x.get("tl") == n]
        add += f'<tlLogic id="{n}" type="static" programID="x" offset="{g0}"><phase duration="{g1 - g0}" state="{"G" * len(links)}"/><phase duration="{cyc - g1 + g0}" state="{"r" * len(links)}"/></tlLogic>'
    (d / "add.xml").write_text(add + "</additional>")
    rou = f'<routes><vType id="car" length="{LENGTH}" minGap="{GAP}" maxSpeed="60" tau="{TAU}" sigma="0" speedDev="0" speedFactor="1" accel="2.6" decel="4.5"/>'
    rou += "".join(f'<vehicle id="{i}" type="car" depart="{s}" departSpeed="max" departLane="free" departPos="0"><route edges="{r}"/></vehicle>' for i, s, r, _ in cars(c))
    (d / "r.xml").write_text(rou + "</routes>")
    call(bin / "sumo", "-n", "net.xml", "-r", "r.xml", "-a", "add.xml", "--tripinfo-output", "t.xml", "--step-length", "0.2", "--end", END,
         "--time-to-teleport", "-1", "--no-step-log", "true", "--no-warnings", "true", "--seed", "1")
    got = {t.get("id"): float(t.get("arrival")) for t in ET.parse(d / "t.xml").getroot().iter("tripinfo")}
    return {i: got.get(i) for i, *_ in cars(c)}


def measures(c, exits):
    """works out every measure from scheduled and exit times

    treats it as a point queue in front of the exit
    """
    free = {r: sum(length(c, e) for e in r.split()) / V for r, _ in c["demand"]}
    rows = [(s + free[r], exits[i], s) for i, s, r, _ in cars(c)]
    done = sorted(x for _, x, _ in rows if x is not None)
    due = sorted(d for d, _, _ in rows)
    late = [sum(d <= t for d in due) - sum(x <= t for x in done) for t in range(END)]

    lo, hi = len(done) // 4, 3 * len(done) // 4
    return dict(vehicles=len(rows), arrived=len(done), mean_travel_s=sum(x - s for _, x, s in rows if x is not None) / len(done), clearance_s=done[-1],
                outflow_veh_h=3600 * (hi - lo) / (done[hi] - done[lo]), onset_s=next((t for t, q in enumerate(late) if q >= 5), None), peak_queue=max(late)), done


ap = argparse.ArgumentParser()
ap.add_argument("--out", type=pathlib.Path, default=ROOT / "evidence/sumo")
ap.add_argument("--require", action="store_true", help="exit 3 when SUMO is missing")
ap.add_argument("--strict", action="store_true", help="exit 1 when a measure is outside its tolerance")
a = ap.parse_args()

tol = json.loads((HERE / "tolerances.json").read_text())
where = os.environ.get("SUMO_BIN") or (os.path.dirname(shutil.which("sumo") or "") or None)
version = None
if where and (pathlib.Path(where) / "sumo").exists():
    r = subprocess.run([f"{where}/sumo", "--version"], capture_output=True, text=True)
    version = r.stdout.split("\n")[0].rsplit(" ", 1)[-1] if r.returncode == 0 else None
if version is None:
    print(f"SKIPPED: no working SUMO executable. Install the pinned version with:\n  {INSTALL}")
    sys.exit(3 if a.require else 0)
if version != PIN:
    print(f"note: found SUMO {version}, the recorded comparison used {PIN}")
subprocess.run(["cargo", "build", "--release", "--locked", "-q", "-p", "lco-sim", "--example", "crossings"], cwd=ROOT, check=True)

with tempfile.TemporaryDirectory(prefix="lco-sumo-") as t:
    tmp = pathlib.Path(t)
    with ThreadPoolExecutor(5) as ex:
        runs = {n: (ex.submit(run_lco, n, c, tmp), ex.submit(run_sumo, n, c, tmp, pathlib.Path(where))) for n, c in CASES.items()}
        runs = {n: (x.result(), y.result()) for n, (x, y) in runs.items()}

rows, curves = [], []
for n, c in CASES.items():
    if any(all(v is None for v in r.values()) for r in runs[n]):
        sys.exit(f"{n}: one model delivered no vehicle at all: {[sum(v is not None for v in r.values()) for r in runs[n]]}")
    (l, ld), (s, sd) = measures(c, runs[n][0]), measures(c, runs[n][1])
    N = l["vehicles"]
    gap = max(abs(sum(x <= t for x in ld) - sum(x <= t for x in sd)) for t in range(0, END, 5))
    rel = lambda k: abs(l[k] - s[k]) / s[k]
    onset = 0 if l["onset_s"] == s["onset_s"] else math.inf if None in (l["onset_s"], s["onset_s"]) else abs(l["onset_s"] - s["onset_s"])
    checks = {
        "all_arrived": l["arrived"] == s["arrived"] == N,
        "mean_travel_s": rel("mean_travel_s") <= tol["mean_travel_time_rel"],
        "clearance_s": rel("clearance_s") <= tol["clearance_rel"],
        "outflow_veh_h": rel("outflow_veh_h") <= tol["sustained_outflow_rel"],
        "cumulative_gap": gap <= max(tol["cumulative_max_vehicles"], tol["cumulative_max_rel"] * N),
        "onset_s": onset <= tol["onset_s"],
        "peak_queue": abs(l["peak_queue"] - s["peak_queue"]) <= max(tol["peak_queue_vehicles"], tol["peak_queue_rel"] * s["peak_queue"]),
    }
    for k in ["arrived", "mean_travel_s", "clearance_s", "outflow_veh_h", "onset_s", "peak_queue"]:
        f = lambda v: "" if v is None else round(v, 1)
        rows.append(dict(case=n, measure=k, lco=f(l[k]), sumo=f(s[k]), within_tolerance=checks["all_arrived" if k == "arrived" else k]))
    rows.append(dict(case=n, measure="cumulative_gap", lco=gap, sumo="", within_tolerance=checks["cumulative_gap"]))
    curves += [dict(case=n, time_s=t, lco=sum(x <= t for x in ld), sumo=sum(x <= t for x in sd)) for t in range(0, int(max(ld[-1], sd[-1])) + 11, 10)]

a.out.mkdir(parents=True, exist_ok=True)
for f, r in [("comparison.csv", rows), ("cumulative.csv", curves)]:
    with open(a.out / f, "w", newline="") as h:
        w = csv.DictWriter(h, r[0].keys(), lineterminator="\n")
        w.writeheader()
        w.writerows(r)
out = [r for r in rows if not r["within_tolerance"]]
(a.out / "summary.json").write_text(json.dumps(dict(sumo_version=version, tolerances=tol, checks=len(rows), outside_tolerance=out), indent=1) + "\n")
for r in rows:
    print(f"{r['case']:13} {r['measure']:15} lco {r['lco']!s:>8}  sumo {r['sumo']!s:>8}  {'ok' if r['within_tolerance'] else 'OUTSIDE'}")
print(f"SUMO {version}: {len(rows) - len(out)} of {len(rows)} measures within the declared tolerances")
sys.exit(1 if out and a.strict else 0)
