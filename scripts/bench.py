#!/usr/bin/env python3
"""measures the engine on this machine with one process per configuration

usage: bench.py [--out FILE] [--scenario compiled/palisades/scenario.toml] [--skip-grids]
"""
import argparse, json, os, pathlib, platform, re, subprocess, sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
ap = argparse.ArgumentParser()
ap.add_argument("--out", type=pathlib.Path, default=ROOT / "evidence/benchmarks.json")
ap.add_argument("--scenario", type=pathlib.Path)
ap.add_argument("--skip-grids", action="store_true")
a = ap.parse_args()
cores = os.cpu_count()
subprocess.run(["cargo", "build", "--release", "--locked", "-q", "-p", "lco-sim", "--example", "bench"], cwd=ROOT, check=True)
exe = str(ROOT / "target/release/examples/bench")
mac = sys.platform == "darwin"


def one(*args):
    r = subprocess.run(["/usr/bin/time", "-l" if mac else "-v", exe, *map(str, args)], capture_output=True, text=True)
    if r.returncode:
        sys.exit(r.stderr[-2000:])
    m = re.search(r"(\d+)\s+maximum resident set size", r.stderr) if mac else re.search(r"Maximum resident set size \(kbytes\): (\d+)", r.stderr)

    d = json.loads(r.stdout)
    d["peak_rss_mb"] = round(int(m[1]) / 2**20 if mac else int(m[1]) / 1024, 1)
    print(f"{d['scenario']:14} trace {d['trace']:6} seeds {d['seeds']:3} threads {d['threads']:2}: {d['wall_s']:8.2f} s  {d['sim_seconds_per_second']:10.0f} sim s/s  {d['seeds_per_minute']:8.1f} seeds/min  {d['peak_rss_mb']:7.0f} MB", flush=True)
    return {k: round(v, 3) if isinstance(v, float) else v for k, v in d.items()}


rows = []
for n in [] if a.skip_grids else [1000, 10000, 50000]:
    many = {1000: 280, 10000: 56, 50000: 28}[n]
    rows += [one("grid", n, "none", 3, 1), one("grid", n, "events", 1, 1), one("grid", n, "full", 1, 1), one("grid", n, "none", many, cores)]
if a.scenario:
    rows += [one(a.scenario, "none", 1, 1), one(a.scenario, "full", 1, 1), one(a.scenario, "none", cores, cores)]

sysctl = lambda k: subprocess.run(["sysctl", "-n", k], capture_output=True, text=True).stdout.strip()
hw = f"{sysctl('machdep.cpu.brand_string')}, {int(sysctl('hw.memsize')) >> 30} GB" if mac else platform.processor()
rustc = subprocess.run(["rustc", "--version"], cwd=ROOT, capture_output=True, text=True).stdout.strip()
profile = re.search(r"\[profile\.release\]\n(.*?)(?:\n\[|\Z)", (ROOT / "Cargo.toml").read_text(), re.S)
a.out.parent.mkdir(exist_ok=True)
# with --skip-grids the earlier runs stay unless this one measured them again
old = json.loads(a.out.read_text())["runs"] if a.skip_grids and a.out.exists() else []
a.out.write_text(json.dumps(dict(hardware=hw, cores=cores, os=platform.platform(), rustc=rustc, release_profile=profile[1].strip().splitlines() if profile else "cargo defaults", rustflags=os.environ.get("RUSTFLAGS", ""),
    note="Wall time excludes loading and compiling the scenario. Output bytes are uncompressed JSON lines of the event log.", runs=[r for r in old if r["scenario"] not in {x["scenario"] for x in rows}] + rows), indent=1) + "\n")
