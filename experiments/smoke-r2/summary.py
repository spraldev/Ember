#!/usr/bin/env python3
"""Tables from the stored smoke runs. EXPLORATORY: ten seeds, arm C only, targets known beforehand.

The published speeds are read here, after the simulations, and nowhere else.
"""
import collections, csv, json, pathlib, statistics as st
HERE = pathlib.Path(__file__).resolve().parent
SEEN = {"P1": 8, "P2": 11, "P3": 10, "P4": 12, "P5": 7}   # evaluation/, mph
rows = list(csv.DictReader((HERE / "arm-c-seeds-2000-2010.csv").open()))
v = collections.defaultdict(list)
for r in rows: v[r["inputs"], r["windows"], r["checkpoint"]].append(float(r["mph"]) if r["mph"] else None)
sets = sorted({k[:2] for k in v})
print("| Inputs | Windows | " + " | ".join(f"{p} (seen {o})" for p, o in SEEN.items()) + " | Mean error | RMS error | Worst |\n|---|---|" + "---:|" * 8)
for i, w in sets:
    cells, err = [], []
    for p, o in SEEN.items():
        x = [a for a in v[i, w, p] if a is not None]
        m = st.median(x) if x else None
        cells.append("none" if m is None else f"{m:.1f} ({len(x)}/{len(v[i, w, p])})")
        if m is not None and len(x) >= .95 * len(v[i, w, p]): err.append((p, m - o))
    worst = max(err, key=lambda e: abs(e[1]))
    print(f"| {i} | {w} | " + " | ".join(cells) + f" | {st.mean(abs(e) for _, e in err):.1f} on {len(err)} | {st.mean(e * e for _, e in err) ** .5:.1f} | {worst[0]} {worst[1]:+.1f} |")
