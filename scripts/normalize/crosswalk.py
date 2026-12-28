#!/usr/bin/env python3
"""proposes measurement proxies for P1 to P5 from osm geometry only

the rule: take the last 250 m of the directed approach that ends at the named junction
walk upstream on the same continuous carriageway and clip where it gets ambiguous
at least 150 m with no ramps and no opposite direction
the 150 and 400 m alternates are recorded too
no speed value is read here and it is stdlib only

usage: crosswalk.py network.json out.csv out_segments.json
"""
import csv, json, math, sys

SPECS = [
 ("P1", 6944511691, 1235344436, (), "medium",
  "Eastbound carriageway of Sunset reaches its own signal node at Temescal Canyon Rd."),
 ("P2", 6585208323, 397521414, (), "medium",
  "Temescal Canyon Rd southbound ends at its signal on CA-1; undivided OSM way driven forward."),
 ("P3", 122923364, None, (), "medium",
  "Undivided Sunset Blvd approached from the west, ending at the Allenford Ave signal."),
 ("P4", 6585208323, None, (), "medium",
  "CA-1 approached from the north-west (Castellammare side), towards Santa Monica, ending at the Temescal signal."),
 ("P5", 123635092, 13465276, ("7th Street", "Entrada Drive"), "low",
  "In OSM Entrada Dr becomes 7th Street at Adelaide Dr, about 120 m before San Vicente Blvd; no node joins the two names. "
  "The proxy crosses that name change on one continuous carriageway. Signed NB, but the last stretch after the hairpin runs roughly south-east."),
]
WEST_APPROACH = {"P3", "P4"}
DRIVE = {"motorway","trunk","primary","secondary","tertiary","unclassified","residential","living_street"}

def dist(a, b):
    R = 6371008.8
    p1, p2 = math.radians(a["lat"]), math.radians(b["lat"])
    h = math.sin((p2-p1)/2)**2 + math.cos(p1)*math.cos(p2)*math.sin(math.radians(b["lon"]-a["lon"])/2)**2
    return 2*R*math.asin(math.sqrt(h))

def bearing(a, b):
    p1, p2, dl = math.radians(a["lat"]), math.radians(b["lat"]), math.radians(b["lon"]-a["lon"])
    return math.degrees(math.atan2(math.sin(dl)*math.cos(p2),
        math.cos(p1)*math.sin(p2)-math.sin(p1)*math.cos(p2)*math.cos(dl))) % 360

def directions(t):
    o = t.get("oneway")
    if o in ("yes","true","1") or t.get("junction") in ("roundabout","circular"): return (1,)
    if o == "-1": return (-1,)
    return (1, -1)

def main(src, out_csv, out_json):
    E = json.load(open(src))["elements"]
    N = {e["id"]: e for e in E if e["type"] == "node"}
    W = {e["id"]: e for e in E if e["type"] == "way"}
    at = {}
    for w in W.values():
        for i, n in enumerate(w["nodes"]): at.setdefault(n, []).append((w["id"], i))

    def incoming(node, names, exclude):
        """lists (way, step) pairs that let a driver arrive at node on a named carriageway"""
        r = []
        for wid, i in at[node]:
            t, nodes = W[wid]["tags"], W[wid]["nodes"]
            if wid in exclude or t.get("name") not in names or t["highway"] not in DRIVE: continue
            for d in directions(t):
                if 0 <= i-d < len(nodes): r.append((wid, d))
        return r

    def walk(jn, first, names, target):
        path, used, node, total, note = [jn], [], jn, 0.0, "target length reached"
        cur = first
        while total < target:
            if cur is None:
                c = incoming(node, names, {u[0] for u in used})
                if len(c) != 1:
                    note = "clipped: %s" % ("carriageway ends" if not c else "ambiguous upstream branch"); break
                cur = c[0]
            wid, d = cur; nodes = W[wid]["nodes"]; i = nodes.index(node); start = total
            while total < target and 0 <= i-d < len(nodes):
                total += dist(N[nodes[i]], N[nodes[i-d]]); i -= d; path.append(nodes[i])
            used.append((wid, d, round(total-start, 1))); node = nodes[i]; cur = None
        path.reverse(); used.reverse()
        excess = max(0.0, total-target)
        return dict(nodes=path, ways=used, length=min(total, target), start_offset=excess, note=note)

    rows, detail = [], {}
    for pid, jn, wid, extra, conf, reason in SPECS:
        if wid is None:
            named = "West Sunset Boulevard" if pid == "P3" else "Pacific Coast Highway"
            c = [(w, d) for w, d in incoming(jn, (named,), set())
                 if N[W[w]["nodes"][W[w]["nodes"].index(jn)-d]]["lon"] < N[jn]["lon"]]
            assert len(c) == 1, (pid, c); first = c[0]
        else:
            nodes = W[wid]["nodes"]
            ds = [d for d in directions(W[wid]["tags"]) if 0 <= nodes.index(jn)-d < len(nodes)]
            assert len(ds) == 1, (pid, ds); first = (wid, ds[0])

        names = tuple(extra) or (W[first[0]]["tags"]["name"],)
        r = {t: walk(jn, first, names, t) for t in (150, 250, 400)}
        m = r[250]; ok = m["length"] >= 150
        a, b = N[m["nodes"][0]], N[m["nodes"][-1]]
        pen = N[m["nodes"][-2]]
        rows.append(dict(id=pid,
            source_geometry="OSM ways at 2025-01-07T17:00:00Z; not a TMC definition",
            osm_way_ids=";".join(str(u[0]) for u in m["ways"]), osm_node_at_junction=jn,
            direction_check_bearing_deg=round(bearing(a, b), 1), length_m=round(m["length"], 1),
            designation="proxy" if ok else "unmatched", confidence=conf,
            reviewer="ai-assisted, unreviewed by a human", reason=reason+" ["+m["note"]+"]",
            alt_150_way_ids=";".join(str(u[0]) for u in r[150]["ways"]),
            alt_400_way_ids=";".join(str(u[0]) for u in r[400]["ways"]) if r[400]["length"] > 250.5 else ""))
        detail[pid] = {"junction_node": jn, "final_bearing_deg": round(bearing(pen, b), 1), "windows": {
            str(t): {"length_m": round(x["length"], 1), "stop": x["note"],
              "start_offset_into_first_polyline_m": round(x["start_offset"], 1),
              "ways": [{"way": w, "along_way_order": d == 1, "length_used_before_clip_m": l,
                        "name": W[w]["tags"].get("name"), "lanes": W[w]["tags"].get("lanes"),
                        "oneway": W[w]["tags"].get("oneway")} for w, d, l in x["ways"]],
              "node_path": x["nodes"], "lonlat": [[N[n]["lon"], N[n]["lat"]] for n in x["nodes"]],
              "signal_nodes_inside": [n for n in x["nodes"][:-1] if N[n].get("tags", {}).get("highway") == "traffic_signals"]}
            for t, x in r.items()}}
    with open(out_csv, "w", newline="") as f:
        w = csv.DictWriter(f, rows[0].keys(), lineterminator="\n"); w.writeheader(); w.writerows(rows)
    json.dump(detail, open(out_json, "w"), indent=1)
    for x in rows: print(x["id"], x["designation"], x["length_m"], x["direction_check_bearing_deg"],
                         detail[x["id"]]["final_bearing_deg"], x["osm_way_ids"], "| 400:", detail[x["id"]]["windows"]["400"]["length_m"], x["reason"][-45:])

if __name__ == "__main__": main(*sys.argv[1:4])
