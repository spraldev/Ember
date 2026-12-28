#!/usr/bin/env python3
"""line and region coverage per module from the whole test suite

uses the instrumentation built into rustc
needs llvm-profdata and llvm-cov of a matching version from rustup component add llvm-tools
usage: coverage.py [--target-dir DIR] [--out FILE]
"""
import argparse, collections, glob, json, os, pathlib, shutil, subprocess, sys

ROOT = pathlib.Path(__file__).resolve().parent.parent

ap = argparse.ArgumentParser()
ap.add_argument("--target-dir", type=pathlib.Path, default=ROOT / "target/coverage")
ap.add_argument("--out", type=pathlib.Path, default=ROOT / "evidence/coverage.json")
a = ap.parse_args()

sysroot = subprocess.run(["rustc", "--print", "sysroot"], cwd=ROOT, capture_output=True, text=True, check=True).stdout.strip()
found = glob.glob(f"{sysroot}/lib/rustlib/*/bin")
tool = lambda n: next((f"{d}/{n}" for d in found if os.path.exists(f"{d}/{n}")), None) or shutil.which(n)
if not tool("llvm-cov") or not tool("llvm-profdata"):
    print("SKIPPED: llvm-tools missing. Install with: rustup component add llvm-tools")
    sys.exit(0)
prof = a.target_dir / "prof"
shutil.rmtree(prof, ignore_errors=True)
prof.mkdir(parents=True)
env = {**os.environ, "RUSTFLAGS": "-C instrument-coverage", "CARGO_TARGET_DIR": str(a.target_dir), "LLVM_PROFILE_FILE": str(prof / "%p-%m.profraw")}
b = subprocess.run(["cargo", "test", "--workspace", "--locked", "--lib", "--bins", "--tests", "--no-run", "--message-format=json"], cwd=ROOT, env=env, capture_output=True, text=True)
if b.returncode:
    sys.exit(b.stderr[-3000:])

msgs = [json.loads(l) for l in b.stdout.splitlines()]
bins = [m["executable"] for m in msgs if m.get("executable")]
t = subprocess.run(["scripts/test-parallel.sh"], cwd=ROOT, env=env, capture_output=True, text=True)
print(t.stdout.splitlines()[-1])
if t.returncode:
    sys.exit(t.stdout[-3000:])

data = a.target_dir / "all.profdata"
subprocess.run([tool("llvm-profdata"), "merge", "-sparse", "-o", data, *glob.glob(str(prof / "*.profraw"))], check=True)
objs = [x for b in bins[1:] for x in ("-object", b)]
r = subprocess.run([tool("llvm-cov"), "export", "-summary-only", f"-instr-profile={data}", bins[0], *objs, "--ignore-filename-regex", r"(\.cargo|rustc|/tests/|/examples/|/build\.rs)"], capture_output=True, text=True, check=True)
rows, tot = [], collections.Counter()
for f in json.loads(r.stdout)["data"][0]["files"]:
    p = os.path.relpath(f["filename"], ROOT)
    s = f["summary"]
    rows.append(dict(file=p, lines=s["lines"]["count"], line_pct=round(s["lines"]["percent"], 1), region_pct=round(s["regions"]["percent"], 1)))
    for k in ["lines", "regions"]:
        tot[k] += s[k]["count"]
        tot[k + "_hit"] += s[k]["covered"]
rows.sort(key=lambda x: x["file"])

for x in rows:
    print(f"{x['file']:42} {x['lines']:6} lines {x['line_pct']:6.1f}%  regions {x['region_pct']:6.1f}%")
total = dict(lines=tot["lines"], line_pct=round(100 * tot["lines_hit"] / tot["lines"], 1), region_pct=round(100 * tot["regions_hit"] / tot["regions"], 1))
print("total", total)
a.out.write_text(json.dumps(dict(note="Unit tests inside a file count towards that file.", total=total, modules=rows), indent=1) + "\n")
