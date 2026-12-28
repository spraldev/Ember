#!/usr/bin/env python3
"""writes the licence notices of every rust package compiled into the desktop app

usage: scripts/third-party.py [TARGET_TRIPLE] and the default is whatever rustc builds for here
reads the local cargo cache so it needs no network
the app bundles the result at desktop/src-tauri/THIRD-PARTY-LICENSES.txt
fails if a package names no licence
"""
import collections, json, pathlib, re, subprocess, sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
M = ROOT / "desktop/src-tauri/Cargo.toml"
run = lambda *a: subprocess.run(a, cwd=M.parent, capture_output=True, text=True, check=True).stdout
target = sys.argv[1] if len(sys.argv) > 1 else re.search(r"host: (\S+)", run("rustc", "-vV"))[1]
meta = json.loads(run("cargo", "metadata", "--format-version", "1", "--locked", "--offline", "--filter-platform", target))
package, node = {p["id"]: p for p in meta["packages"]}, {n["id"]: n for n in meta["resolve"]["nodes"]}
seen, todo = set(), [meta["resolve"]["root"]]
# only what gets linked so build script and test dependencies are out
while todo:
    if (i := todo.pop()) in seen: continue
    seen.add(i)
    todo += [d["pkg"] for d in node[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
used = sorted((package[i] for i in seen if package[i]["source"]), key=lambda p: (p["name"], p["version"]))

texts, lines, bad = collections.defaultdict(list), [], []
for p in used:
    here, label = pathlib.Path(p["manifest_path"]).parent, f"{p['name']} {p['version']}"
    if not p["license"] and not p["license_file"]: bad.append(label)
    files = [f for f in sorted(here.iterdir()) if f.is_file() and re.match(r"(licen[sc]e|copying|notice|unlicense)", f.name, re.I)]
    lines.append(f"{label}: {p['license'] or p['license_file']}" + ("" if files else "   (no licence file in the package; see " + (p["repository"] or "crates.io") + ")"))
    for f in files: texts[f.read_text(errors="replace").strip()].append(f"{label} ({f.name})")

if bad: sys.exit("no licence named: " + ", ".join(bad))
out = [f"Rust packages in Ember for {target}, {len(used)} in all.\n", *lines]
for t, who in sorted(texts.items(), key=lambda x: x[1][0]): out += ["", "=" * 100, *who, "-" * 100, t]
(M.parent / "THIRD-PARTY-LICENSES.txt").write_text("\n".join(out) + "\n")
kinds = collections.Counter(p["license"] for p in used)
print(f"{len(used)} packages, {len(texts)} texts")
for k, n in kinds.most_common(): print(f"{n:4} {k}")
