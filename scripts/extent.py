#!/usr/bin/env python3
"""checks whether the edge of the map changes the predicted speeds

compiles a smaller and a larger map around the locked one then predicts arm C on both
and compares the checkpoint medians with the locked predictions
never reads an observed speed and leaves the lock and its predictions alone

  extent.py WORK_DIR --wide-osm FILE [--build-only] [--seeds 100]
  [--threads 0] [--engine target/release/lco]

the osm file is the query of scripts/fetch/osm.sh with the box 33.975,-118.657,34.145,-118.412
needs runs/palisades and writes evidence/palisades/extent.json
for revision 1 run it inside the unpacked evidence/palisades/source-r1.tar.gz
with data/palisades/raw and runs linked there
"""
import argparse, concurrent.futures as cf, hashlib, json, pathlib, random, re, statistics as st, subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
BOX = {"smaller": [-118.624, 34.0035, -118.446, 34.1165], "larger": [-118.656, 33.976, -118.414, 34.144]}
LIMIT_MPH = 1.0


def build(name, a):
    """makes a project tree that differs from the real one only in its box and road file"""
    d = a.work / name
    here, data = d / "data/palisades", ROOT / "data/palisades"
    if (d / "locked").exists():
        return d
    (here / "raw").mkdir(parents=True, exist_ok=True)
    (d / "experiments").mkdir(exist_ok=True)

    def link(src, dst):
        if not dst.is_symlink():
            dst.symlink_to(src)

    for p in data.iterdir():
        if p.name not in ("raw", "manifest.toml"):
            link(p, here / p.name)
    for p in (data / "raw").iterdir():
        if p.name != "osm":
            link(p, here / "raw" / p.name)

    m = re.sub(r"(?m)^bbox = .*$", f"bbox = {BOX[name]}", (data / "manifest.toml").read_text())
    osm = data / "raw/osm"
    if name == "larger":
        osm = here / "raw/osm"
        osm.mkdir(exist_ok=True)
        b = a.wide_osm.read_bytes()
        (osm / "network.json").write_bytes(b)
        head, rest = m.split('id = "osm_20250107"', 1)
        rest = re.sub(r'sha256 = "\w+"\nbytes = \d+', f'sha256 = "{hashlib.sha256(b).hexdigest()}"\nbytes = {len(b)}', rest, count=1)
        m = head + 'id = "osm_20250107"' + rest
    else:
        link(osm, here / "raw/osm")
    (here / "manifest.toml").write_text(m)
    link(ROOT / "experiments/crosswalk", d / "experiments/crosswalk")

    x = (ROOT / "experiments/palisades.toml").read_text()
    x = x[: x.index("[[case]]")]
    arms = x.split("[[arm]]")
    x = arms[0] + "[[arm]]" + next(t for t in arms if 'id = "C"' in t)
    x = x.replace("revision = 1", "revision = 2")
    x = re.sub(r"(?m)^(primary|extended) = \[.*$", rf"\1 = [2000, {2000 + a.seeds}]", x)
    (d / "experiments/palisades.toml").write_text(x)
    for args in (["ingest", here / "manifest.toml", "--out", d / "compiled/palisades"],
                 ["freeze", d / "experiments/palisades.toml", "--out", d / "locked"]):
        subprocess.run([a.engine, *args], check=True, stdout=subprocess.DEVNULL)
    return d


def speeds(run):
    p = json.loads((run / "predictions.json").read_text())
    return {s["checkpoint"]: s["mph"] for s in p["samples"]
            if (s["arm"], s["window"], s["extent_m"]) == ("C", p["primary_window"], p["primary_extent_m"])}


def main():
    q = argparse.ArgumentParser()
    q.add_argument("work", type=pathlib.Path)
    q.add_argument("--wide-osm", type=pathlib.Path, required=True)
    q.add_argument("--build-only", action="store_true")
    q.add_argument("--seeds", type=int, default=100)
    q.add_argument("--threads", type=int, default=0)
    q.add_argument("--engine", default=str(ROOT / "target/release/lco"))
    a = q.parse_args()
    a.work = a.work.resolve()
    with cf.ThreadPoolExecutor() as pool:
        dirs = dict(zip(BOX, pool.map(lambda n: build(n, a), BOX)))
    if a.build_only:
        return
    for d in dirs.values():
        subprocess.run([a.engine, "--threads", str(a.threads), "--resume", "predict", d / "locked", "--out", d / "run"], check=True, stdout=subprocess.DEVNULL)
    all_ = {"locked": speeds(ROOT / "runs/palisades")} | {n: speeds(d / "run") for n, d in dirs.items()}
    rng = random.Random(1)
    out = {"limit_mph": LIMIT_MPH, "arm": "C", "boxes": BOX, "points": {}}
    for c, base in all_["locked"].items():
        base_v = [v for v in base if v is not None]
        row = {"locked": {"median_mph": st.median(base_v), "valid": len(base_v), "runs": len(base)}}
        for n in BOX:
            v = [x for x in all_[n][c] if x is not None]
            diffs = sorted(st.median(rng.choices(v, k=len(v))) - st.median(rng.choices(base_v, k=len(base_v))) for _ in range(4000))
            lo, hi = diffs[100], diffs[3899]
            row[n] = {"median_mph": st.median(v), "valid": len(v), "runs": len(all_[n][c]),
                      "difference_mph": st.median(v) - st.median(base_v), "interval_95": [lo, hi],
                      "verdict": "below 1 mph" if -LIMIT_MPH < lo and hi < LIMIT_MPH
                      else "1 mph or more" if lo >= LIMIT_MPH or hi <= -LIMIT_MPH else "not resolved by these runs"}
        out["points"][c] = row
        print(c, json.dumps(row))
    f = ROOT / "evidence/palisades/extent.json"
    f.parent.mkdir(parents=True, exist_ok=True)
    f.write_text(json.dumps(out, indent=1) + "\n")


if __name__ == "__main__":
    main()
