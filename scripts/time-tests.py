"""times every test in one compiled test binary with ten running at once

usage: time-tests.py BINARY
"""
import subprocess, sys, time
from concurrent.futures import ThreadPoolExecutor

b = sys.argv[1]
names = [l[:-6] for l in subprocess.run([b, "--list"], capture_output=True, text=True).stdout.splitlines() if l.endswith(": test")]

def run(n):
    t = time.time()
    r = subprocess.run([b, "--exact", n], capture_output=True)
    return time.time() - t, n, "ok" if r.returncode == 0 else "FAILED"

with ThreadPoolExecutor(10) as ex:
    for t, n, s in sorted(ex.map(run, names), reverse=True)[:10]:
        print(f"{t:7.2f} s  {s:6} {n}")
