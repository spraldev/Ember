#!/usr/bin/env python3
"""seeds known bugs into a throwaway copy of the source and expects the tests to notice

each mutant is one exact replacement
one that no longer matches is an error and not a pass
the working tree is never modified
usage: mutants.py [--jobs N] [--out report.json] [NAME...]
"""
import argparse, json, os, pathlib, re, shutil, subprocess, sys, tempfile, threading, time, queue

ROOT = pathlib.Path(__file__).resolve().parent.parent
# each row is name, file, original, replacement, packages
# the tests of those packages have to catch it
M = [
    ("deadline_le_to_lt", "crates/sim/src/outcome.rs", "is_some_and(|t| t <= deadline)", "is_some_and(|t| t < deadline)", ["lco-sim"]),
    ("deadline_lt_in_fleet", "crates/fleet/src/model.rs", "s + duration <= b", "s + duration < b", ["lco-fleet"]),
    ("erase_blocked_occupant", "crates/traffic/src/kernel.rs", "        if !open {\n            self.st.send[s] = self.st.send[s].min(0);",
     "        if self.st.control[self.net.slots[s].edge.idx()].block {\n            self.st.queues[s].pop_front();\n            return;\n        }\n        if !open {\n            self.st.send[s] = self.st.send[s].min(0);", ["lco-traffic", "lco-sim"]),
    ("double_a_seat", "crates/fleet/src/model.rs", "places.0 <= l.seats &&", "places.0 <= 2 * l.seats &&", ["lco-fleet", "lco-sim"]),
    ("double_a_wheelchair_place", "crates/fleet/src/model.rs", "places.1 <= l.wheelchairs", "places.1 <= 2 * l.wheelchairs", ["lco-fleet", "lco-sim"]),
    ("reverse_a_direction", "crates/ingest/src/network.rs", 'Some("-1" | "reverse") => (false, true)', 'Some("-1" | "reverse") => (true, false)', ["lco-ingest"]),
    ("leak_future_closure", "crates/sim/src/sim.rs", "if closes && d.known_ms <= now && now < d.end_ms", "if closes && now < d.end_ms", ["lco-sim"]),
    ("drop_queued_seconds", "crates/traffic/src/detector.rs", "        each(arrive, d.exit_ms, false);", "        let _ = arrive;", ["lco-traffic", "lco-evaluator"]),
    ("reset_a_credit", "crates/traffic/src/kernel.rs", "self.st.send[s as usize] -= pcu.credit().0;", "self.st.send[s as usize] = 0;", ["lco-traffic"]),
    ("reuse_a_driver", "crates/fleet/src/heuristic.rs", "used[c] = true;", "used[c] = false;", ["lco-fleet", "lco-sim"]),
    ("reuse_a_driver_exact", "crates/fleet/src/exact.rs", "used[c] = true;\n", "used[c] = false;\n", ["lco-fleet"]),
    ("duplicate_a_source", "crates/bounds/src/relax.rs", "p.sources.iter().map(|s| s.vehicles).sum()", "p.sources.iter().chain(p.sources.first()).map(|s| s.vehicles).sum()", ["lco-bounds"]),
    ("duplicate_a_page", "crates/ingest/src/pages.rs", "cut || out.len() != expected", "cut || out.len() > expected", ["lco-ingest"]),
]

ap = argparse.ArgumentParser()
ap.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 4) // 4))
ap.add_argument("--out", type=pathlib.Path)
ap.add_argument("names", nargs="*")
a = ap.parse_args()

todo = [m for m in M if not a.names or m[0] in a.names]
for n, f, old, _, _ in todo:
    c = (ROOT / f).read_text().count(old)
    if c != 1:
        sys.exit(f"mutant {n}: expected one match in {f}, found {c}")

tmp = pathlib.Path(tempfile.mkdtemp(prefix="lco-mutants-"))
clone = ["cp", "-Rc"] if sys.platform == "darwin" else ["cp", "-R", "--reflink=auto"]
work, results, lock = queue.Queue(), [], threading.Lock()
for m in todo:
    work.put(m)


def run(cwd, pkgs):
    cmd = ["cargo", "test", "--offline", "--locked", "--no-fail-fast", "--lib", "--tests", "-j", "4"] + [x for p in pkgs for x in ("-p", p)]
    r = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, timeout=900, env={**os.environ, "CARGO_TARGET_DIR": str(cwd / "target"), "PROPTEST_FAILURE_PERSISTENCE": "off"})
    built = "error: could not compile" not in r.stderr and re.search(r"^running \d+ tests?", r.stdout, re.M)
    return built, r.returncode, sorted(set(re.findall(r"^test (\S+) \.\.\. FAILED", r.stdout, re.M))), r.stderr[-1500:]


def worker(i):
    d = tmp / str(i)
    d.mkdir()
    for x in ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "rustfmt.toml", "crates", "scenarios", "mocks", "bindings", "experiments", "evaluation"]:
        if (ROOT / x).exists():
            subprocess.run(clone + [str(ROOT / x), str(d / x)], check=True)

    pkgs = sorted({p for m in todo for p in m[4]})
    built, rc, failed, err = run(d, pkgs)
    if not built or rc:
        with lock:
            print(f"baseline is not green: {failed or err}", flush=True)
        return
    while True:
        try:
            n, f, old, new, pkgs = work.get_nowait()
        except queue.Empty:
            return
        p, t = d / f, time.time()
        src = p.read_text()
        p.write_text(src.replace(old, new))
        built, rc, failed, err = run(d, pkgs)
        p.write_text(src)
        status = "caught" if built and rc and failed else "DOES NOT BUILD" if not built else "SURVIVED"
        with lock:
            results.append({"mutant": n, "file": f, "status": status, "tests": failed, "seconds": round(time.time() - t, 1)})
            print(f"{status:14} {n:26} {len(failed):3} tests, e.g. {', '.join(failed[:3])}", flush=True)
            if not built:
                print(err)


try:
    ts = [threading.Thread(target=worker, args=(i,)) for i in range(min(a.jobs, len(todo)))]
    [t.start() for t in ts]
    [t.join() for t in ts]
finally:
    shutil.rmtree(tmp, ignore_errors=True)
results.sort(key=lambda r: r["mutant"])
if a.out:
    a.out.parent.mkdir(parents=True, exist_ok=True)
    a.out.write_text(json.dumps(results, indent=1) + "\n")
bad = [r["mutant"] for r in results if r["status"] != "caught"]
print(f"{len(results) - len(bad)} of {len(todo)} mutants caught")
sys.exit(1 if bad or len(results) != len(todo) else 0)
