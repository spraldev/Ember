#!/usr/bin/env python3
"""builds counts_aadt.csv and baseline_trip_starts.csv from data before the fire only

the counts are caltrans 2022 plus ladot daily totals
usage: python -I counts.py RAW_DIR OUT_DIR
"""
import csv, json, re, sys
import openpyxl

RAW, OUT = sys.argv[1:3]; W, S, E, N = -118.64, 33.99, -118.43, 34.13
rows = []

# caltrans values come from the dated 2022 workbook
# the undated gis layer only gives coordinates and is matched on postmile
pts = {}
for f in json.load(open(f"{RAW}/counts/caltrans_aadt_points.geojson"))["features"]:
    p = f["properties"]; pts[(p["RTE"].zfill(3), (p["PM_PFX"] or "").strip(), round(float(p["PM"]), 3))] = f["geometry"]["coordinates"][:2]
ws = openpyxl.load_workbook(f"{RAW}/counts/caltrans_2022_aadt.xlsx", read_only=True)["2022 AADT DATA"]
for r in ws.iter_rows(min_row=2, values_only=True):
    if r[3] != "LA" or r[5] is None: continue
    k = (str(r[1]).zfill(3), (r[4] or "").strip(), round(float(r[5]), 3))
    if k not in pts: continue
    lon, lat = pts[k]
    for leg, ph, aadt in (("back", r[8], r[10]), ("ahead", r[11], r[13])):
        for per, v, u in (("annual_average_day", aadt, "veh/day both directions"), ("peak_hour", ph, "veh/h both directions")):
            if v is not None: rows.append([f"CT-{k[0]}-{k[1]}{k[2]}-{leg}", round(lon, 6), round(lat, 6), "CA-"+k[0].lstrip("0") if k[0] == "001" else "Route "+k[0].lstrip("0"),
                f"{leg} of {r[7]}", "both", "2022", "", per, v, u, "ok", "caltrans_2022", "A-CNT-COORD-CT"])

# ladot is the official summary
# located by matching both street names to a shared osm node in the snapshot
net = json.load(open(f"{RAW}/osm/network.json"))["elements"]; node = {e["id"]: e for e in net if e["type"] == "node"}
AB = {"BL": "BOULEVARD", "AV": "AVENUE", "ST": "STREET", "DR": "DRIVE", "RD": "ROAD", "HWY": "HIGHWAY", "LN": "LANE", "PL": "PLACE", "WY": "WAY", "CT": "COURT", "TER": "TERRACE", "CIR": "CIRCLE"}
def norm(s):
    s = re.sub(r"\(.*?\)|SOUTH I/S|NORTH I/S", " ", s.upper()); t = [AB.get(x, x) for x in re.findall(r"[A-Z0-9]+", s)]
    if len(t) > 2 and t[0] in ("W", "E", "N", "S", "WEST", "EAST", "NORTH", "SOUTH"): t = t[1:]
    return " ".join(t)
at = {}
for e in net:
    if e["type"] == "way" and e["tags"].get("name"):
        for n in e["nodes"]: at.setdefault(norm(e["tags"]["name"]), set()).add(n)
seen = tot = 0
for r in csv.DictReader(open(f"{RAW}/counts/ladot_summary_2020.csv")):
    tot += 1; a = at.get(norm(r["primary_street"]), set())
    c = next((x for x in (a & at.get(norm(y), set()) for y in r["cross_street"].split("/")) if x), None)
    if not c: continue
    seen += 1; lon = sum(node[n]["lon"] for n in c)/len(c); lat = sum(node[n]["lat"] for n in c)/len(c)
    span = max(abs(node[n]["lat"]-lat)+abs(node[n]["lon"]-lon) for n in c)
    v = {d: r[k] for d, k in (("WB", "w_b"), ("EB", "e_b"), ("NB", "n_b"), ("SB", "s_b"))}; x = {d: int(q) for d, q in v.items() if q}
    q = [f for f, bad in (("sum_mismatch", r["total"] and sum(x.values()) != int(r["total"])), ("weekend", r["day"] in ("SAT", "SUN")),
        ("pre_2013", r["count_date"][:4] < "2013"), ("ambiguous_location", span > 0.002)) if bad]
    for d, n in x.items():
        if n == 0: continue  # the table writes 0 for approaches nobody counted
        rows.append([f"LADOT-N{min(c)}", round(lon, 6), round(lat, 6), r["primary_street"].strip(), f"{r['dir'].strip()} {r['cross_street'].strip()}", d,
            r["count_date"][:10], "", "count_total_"+r["type"].lower(), n, "veh per count period (duration not stated)", "|".join(q) or "ok", "ladot_summary_2020", "A-CNT-COORD-OSM"])
with open(f"{OUT}/counts_aadt.csv", "w", newline="") as f:
    w = csv.writer(f, lineterminator="\n"); w.writerow("station_id,lon,lat,road,location,direction,date,hour_start,period,volume,units,quality,source_id,assumption_id".split(",")); w.writerows(rows)
print("counts_aadt", len(rows), "LADOT located", seen, "of", tot)

# baseline column only from FSRI Phase Two Table 3.11.1 for an ordinary day on 8 Jan 2024
# the incident day column is withheld
B = [20322, 20864, 20615, 20980, 26792, 24945, 21140, 20169, 13287, 9669, 7154, 3592]
with open(f"{OUT}/baseline_trip_starts.csv", "w", newline="") as f:
    w = csv.writer(f, lineterminator="\n"); w.writerow("area,date,hour_start,trip_starts,units,source_id".split(","))
    for i, b in enumerate(B): w.writerow(["FSRI Palisades study area", "2024-01-08", f"{10+i:02d}:00", b, "vehicle trip starts per hour", "fsri_phase2"])
for r in rows:
    if re.search("SUNSET|PACIFIC|ENTRADA|TEMESCAL|PALISADES|CHAUT|CA-1", r[3]) and -118.57 < r[1] < -118.49: print(r[1:11], r[11])
