#!/bin/sh
# shared helpers for the palisades raw data fetch scripts
# source it with . "$(dirname "$0")/common.sh"
# --offline [DIR] copies files from there instead of downloading
# without a dir it uses $LCO_OFFLINE_DIR and checksums still get printed
set -eu
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
RAW="$ROOT/data/palisades/raw"
UA="research-data-fetch/1.0"
OFFLINE=0
OFFDIR="${LCO_OFFLINE_DIR:-}"
if [ "${1:-}" = "--offline" ]; then OFFLINE=1; [ -n "${2:-}" ] && OFFDIR="$2"; fi

# fetch URL DEST [extra curl args...] caches and retries then leaves a read-only file
fetch() {
  url=$1; dest=$2; shift 2
  if [ -s "$dest" ]; then echo "cached  $dest"; return 0; fi
  mkdir -p "$(dirname "$dest")"
  if [ "$OFFLINE" = 1 ]; then
    rel=${dest#"$RAW"/}
    [ -n "$OFFDIR" ] && [ -s "$OFFDIR/$rel" ] || { echo "offline copy missing: $OFFDIR/$rel" >&2; return 3; }
    cp "$OFFDIR/$rel" "$dest"
  else
    curl -fsSL --compressed -A "$UA" --retry 5 --retry-delay 5 --retry-all-errors \
      --connect-timeout 30 --max-time 900 "$@" -o "$dest.part" "$url" || { rm -f "$dest.part"; echo "FAILED $url" >&2; return 4; }
    mv "$dest.part" "$dest"
    sleep 1
  fi
  chmod a-w "$dest"
  shasum -a 256 "$dest"
}
