#!/usr/bin/env bash
# builds every test binary once then runs them side by side
# same thing as cargo test except that one goes binary by binary
# usage: test-parallel.sh [--release] [-p crate]...
set -uo pipefail
cd "$(dirname "$0")/.."
sel=("$@"); [[ " $* " == *" -p "* ]] || sel+=(--workspace)
logs=$(mktemp -d); trap 'rm -rf "$logs"' EXIT
cargo test --locked --no-run --lib --bins --tests --message-format=json "${sel[@]}" 2>"$logs/build" >"$logs/json" \
  || { grep -E '^(error|warning: unused)' -A12 "$logs/build" | head -120; python3 -c '
import json,sys
for l in open(sys.argv[1]):
    m=json.loads(l)
    if m.get("reason")=="compiler-message" and m["message"]["level"]=="error": print(m["message"]["rendered"])' "$logs/json" | head -${LINES_MAX:-160}; exit 101; }
python3 -c '
import json,sys
for l in open(sys.argv[1]):
    m=json.loads(l)
    if m.get("executable") and m.get("profile",{}).get("test"):
        print(m["executable"], m["manifest_path"].rsplit("/",1)[0], m["target"]["name"], sep="\t")' "$logs/json" >"$logs/bins"

fail=0; pids=()
while IFS=$'\t' read -r exe dir name; do
  ( cd "$dir" && CARGO_MANIFEST_DIR="$dir" "$exe" ${TEST_ARGS:-} >"$logs/$name.out" 2>&1; echo $? >"$logs/$name.rc" ) & pids+=($!)
done <"$logs/bins"
wait "${pids[@]}" 2>/dev/null

total=0
for rc in "$logs"/*.rc; do
  o=${rc%.rc}.out; n=$(basename "${rc%.rc}")
  line=$(grep -E '^test result' "$o" | tail -1); p=$(sed -nE 's/.* ([0-9]+) passed.*/\1/p' <<<"$line"); total=$((total+${p:-0}))
  printf '%-28s %s\n' "$n" "${line:-no result}"
  if [[ $(cat "$rc") != 0 ]]; then fail=1; sed -n '/^failures:/,$p' "$o" | head -80; fi
  [[ -n ${TEST_LOG:-} ]] && grep -E '^test ' "$o" | sed "s|^test |$n |" >>"$TEST_LOG"
done
echo "passed: $total"; exit $fail
