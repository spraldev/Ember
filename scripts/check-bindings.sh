#!/bin/sh
# type checks the generated ts and the samples then compares both replay decoders
# needs deno or node and says so when a part has to be skipped
set -eu
cd "$(dirname "$0")/.."
if command -v deno >/dev/null; then
  # no dependencies here so --no-remote makes sure nothing gets fetched
  deno check --no-remote --no-config bindings/lco-engine.ts bindings/replay.ts bindings/samples.check.ts
  echo "type check: ok"
else
  echo "type check: SKIPPED (install deno)"
fi
if command -v node >/dev/null; then
  node --experimental-strip-types --no-warnings bindings/replay.check.ts
elif command -v deno >/dev/null; then
  deno run --no-remote --no-config --allow-read bindings/replay.check.ts
else
  echo "replay decoder: SKIPPED (install node 22 or deno)"
fi
