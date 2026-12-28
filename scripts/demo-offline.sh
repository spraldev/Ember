#!/usr/bin/env bash
# runs the synthetic demo from a clean checkout with no network
# usage: demo-offline.sh [NEW_DIRECTORY] and without one it uses a temp dir and removes it
# run cargo fetch --locked once beforehand so the crates are cached
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_NET_OFFLINE=true

cargo build --release --locked --offline -p lco-cli
L=target/release/lco
if [[ $# -gt 0 ]]; then R=$1; mkdir "$R"; else R=$(mktemp -d); trap 'rm -rf "$R"' EXIT; fi

run() { local n=$1; shift; echo "\$ lco $*"; "$L" --offline "$@" >"$R/$n.txt" 2>"$R/$n.err" || { cat "$R/$n.txt" "$R/$n.err"; echo "FAILED: $n"; exit 1; }; }

run validate validate scenarios/shared-vans.toml
pids=()
run conflict conflicts scenarios/shared-vans.toml --exact --out "$R/conflict" & pids+=($!)
run cut bound scenarios/cut.toml --verify --out "$R/cut" & pids+=($!)
run stress stress scenarios/compound.toml --max-order 3 --out "$R/stress" & pids+=($!)
run plan optimize scenarios/shared-vans.toml --budget 2 --out "$R/plan" & pids+=($!)
run pair compare scenarios/shared-vans.toml --plans base,repair --seeds 0..100 --out "$R/pair" & pids+=($!)
run pair1 --threads 1 compare scenarios/shared-vans.toml --plans base,repair --seeds 0..100 --out "$R/pair1" & pids+=($!)
run no-ride simulate scenarios/no-ride.toml --seed 7 --out "$R/no-ride" & pids+=($!)
run again simulate scenarios/no-ride.toml --seed 7 --out "$R/again" & pids+=($!)
for p in "${pids[@]}"; do wait "$p"; done
run branch branch "$R/no-ride" --at-s 60 --patch scenarios/branch.toml --out "$R/branch"
run evidence evidence --out "$R/evidence"

# each kind of refusal has its own exit code
code() { local want=$1 got=0; shift; "$L" "$@" >/dev/null 2>&1 || got=$?; [[ $got == "$want" ]] || { echo "FAILED: lco $* exited $got, expected $want"; exit 1; }; }
code 6 simulate scenarios/no-ride.toml --seed 7 --out "$R/no-ride"
code 5 validate scenarios/absent.toml
code 2 simulate

python3 -I - "$R" <<'PY'
import json, pathlib, sys
R = pathlib.Path(sys.argv[1])
j = lambda p: json.loads((R / p).read_text())
bad = []
def check(what, got, want):
    print(f"  {'ok  ' if got == want else 'FAIL'} {what}: {got}")
    if got != want: bad.append(what)
s = j("no-ride/summary.json")
check("no-ride: people out, people, cars out, cars", [s["persons"]["accepted"], s["persons"]["total"], s["civilian_cars_crossed"], s["civilian_cars"]], [20, 24, 10, 10])
check("no-ride: unresolved", s["unresolved"], {"no_ride_available": 4})
check("branch with one more staffed van", j("branch/summary.json")["persons"]["accepted"], 24)
c = j("conflict/result.json")["value"]
check("shared vans: served together, requested", [c["conflict"]["available"], c["conflict"]["requested"]], [8, 12])
check("shared vans: facilities that fail alone", c["infeasible_alone"], [])
b = j("cut/result.json")["value"]
check("cut: demand, bound, verified", [b["certificate"]["demand"], b["certificate"]["cut_value"], b["independently_verified"]], [12, 8, True])
check("compound failures: smallest failing set", j("stress/result.json")["value"]["minimum_cardinality"], 2)
p = j("pair/result.json")["value"]["deltas"][0]
check("repair against base over 100 paired seeds", [p["wins"], p["losses"]], [100, 0])
h = lambda d: j(f"{d}/manifest.json")["result_sha256"]
check("same seed, same result", h("again") == h("no-ride"), True)
check("1 thread and all threads, same result", h("pair1") == h("pair"), True)
sys.exit(f"{len(bad)} checks failed" if bad else 0)
PY
sed -n '1,200p' "$R/evidence.txt"
echo "Offline demonstration complete."
