#!/usr/bin/env bash
# checks the historical comparison without judging it
# a miss is a valid result and only broken evidence fails
# usage: verify-historical.sh [--full]
# default: build the locked sources then recompile and freeze the dataset again
#   also scores the stored predictions again and compares it all with evidence/palisades
# --full repeats every prediction too and wants identical bytes
#   that takes about 30 processor hours
# the engine may have moved on since the lock so everything here runs on the archived sources
# parts whose inputs are missing here print SKIPPED and how to fix it
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD; E=$ROOT/evidence/palisades; T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fail() { echo "FAILED: $1"; exit 1; }
skip() { echo "SKIPPED: $1"; }
sha() { shasum -a 256 "$1" | cut -d' ' -f1; }

mkdir "$T/src"; tar -xzf "$E/source-r1.tar.gz" -C "$T/src"
(cd "$T/src" && CARGO_TARGET_DIR="$ROOT/target/revision-1" cargo build --release --locked -q -p lco-cli)
L=$ROOT/target/revision-1/release/lco

if [[ -f data/palisades/raw/osm/network.json ]]; then
  ln -s "$ROOT/data/palisades/raw" "$T/src/data/palisades/raw"
  $L ingest "$T/src/data/palisades/manifest.toml" --out "$T/src/compiled/palisades" >"$T/log" 2>&1 || { cat "$T/log"; fail "ingest"; }
  $L audit "$T/src/compiled/palisades" >"$T/log" 2>&1 || { cat "$T/log"; fail "audit"; }
  $L freeze "$T/src/experiments/palisades.toml" --out "$T/again" >"$T/log" 2>&1 || { cat "$T/log"; fail "freeze"; }
  python3 -I - "$E/lock.json" "$T/again/lock.json" <<'PY' || fail "sources, data and design do not reproduce the lock"
import json, sys
a, b = (json.load(open(p)) for p in sys.argv[1:])
diff = [k for k in a if k != "created_at" and a[k] != b.get(k)]
print("differs:", diff) if diff else None
sys.exit(bool(diff))
PY
  echo "ok: archived sources and raw data reproduce the lock, apart from its date"
else
  skip "raw downloads are not here; run: for s in osm documents census counts layers; do sh scripts/fetch/\$s.sh; done"
fi

if [[ -d locked/palisades && -d runs/palisades ]]; then
  [[ $(cat locked/palisades/lock.sha256) == $(cat "$E/lock.sha256") ]] || fail "local lock is not the recorded one"
  [[ $(sha runs/palisades/predictions.json) == $(cat "$E/predictions.sha256") ]] || fail "predictions changed since they were recorded"
  echo "ok: lock and predictions match their recorded digests"
  # exit code 14 means scored but incomplete and that still counts as finished
  score() { local c=0; $L score runs/palisades "$1" --out "$2" >"$T/log" 2>&1 || c=$?; [[ $c == 0 || $c == 14 ]] || { cat "$T/log"; fail "score exited $c"; }; }
  score evaluation/palisades.csv "$T/score"
  for n in score.json report.md; do cmp -s "$T/score/$n" "$E/score/$n" || fail "score/$n differs from the recorded one"; done
  echo "ok: scoring again gives the recorded report"

  sed 's/,\([0-9]*\),\([0-9]*\)$/,99,\2/' evaluation/palisades.csv >"$T/other.csv"
  score "$T/other.csv" "$T/other"
  ! cmp -s "$T/other/score.json" "$E/score/score.json" || fail "the score ignores its targets"
  [[ $(sha runs/palisades/predictions.json) == $(cat "$E/predictions.sha256") ]] || fail "scoring altered the predictions"
  echo "ok: altered targets leave the predictions byte-identical"
else
  skip "no local predictions; unpack evidence/palisades/source-r1.tar.gz and run lco ingest, freeze and predict there"
fi

if [[ ${1:-} == --full ]]; then
  [[ -d locked/palisades && -d runs/palisades ]] || fail "--full needs locked/palisades and runs/palisades"
  $L predict locked/palisades --out "$T/repeat" >/dev/null || fail "predict"
  cmp "$T/repeat/predictions.json" runs/palisades/predictions.json || fail "a repeated prediction differs"
  echo "ok: every prediction repeated byte for byte"
fi
sed -n '1,30p' "$E/score/report.md"
