#!/usr/bin/env python3
"""builds the alert and zone and cue and disruption and hazard and timeline files

also fills zone_id in buildings.csv
usage: python -I events.py RAW_DIR OUT_DIR

times in the report tables below were read by hand from the cited pages
page numbers are the pdf page index
"""
import csv, datetime as dt, json, sys
import shapely
from shapely import STRtree
from shapely.geometry import shape, mapping, Point, box
from shapely.validation import make_valid

RAW, OUT = sys.argv[1:3]
PST = dt.timezone(dt.timedelta(hours=-8)); BBOX = box(-118.64, 33.99, -118.43, 34.13)
T = lambda hm, d=7: dt.datetime(2025, 1, d, int(hm[:2]), int(hm[3:5]), int(hm[6:8] or 0), tzinfo=PST).isoformat()
fc = lambda feats: {"type": "FeatureCollection", "features": feats}

def table(name, cols, rows):
    with open(f"{OUT}/{name}", "w", newline="") as f:
        w = csv.writer(f, lineterminator="\n"); w.writerow(cols); w.writerows(rows)
    print(name, len(rows))

# alerts
# Sent holds the local pst wall clock stored as if it were utc and rounded to the nearest minute
# checked on every row that also has an iso Effective value
# la city rows have no Effective so they use the truncated minutes from the state auditor text
# those are 11:12 and 12:07 and 1:38 pm and 7:55 pm with 60 s precision
CITY = {101: "11:12", 106: "12:07", 113: "13:38", 128: "19:55"}
alerts = []
for f in json.load(open(f"{RAW}/zones/ipaws_jan2025.geojson"))["features"]:
    p = f["properties"]; wall = dt.datetime.fromtimestamp(p["Sent"]/1000, dt.timezone.utc).replace(tzinfo=PST)
    if p["Effective"] and p["Effective"].endswith("+01:00"):
        eff = dt.datetime.fromisoformat(p["Effective"]).astimezone(PST)
        assert abs((eff-wall).total_seconds()) <= 60, (p["AlertID"], eff, wall)
        prec = 1
    else: eff, prec = wall, 60
    if not (dt.datetime(2025, 1, 7, tzinfo=PST) <= wall < dt.datetime(2025, 1, 8, tzinfo=PST)): continue
    g = make_valid(shape(f["geometry"]))
    if not g.intersects(BBOX): continue
    n = int(p["AlertID"]); msg = p["CMAMtext"] or ""
    if n in CITY:
        eff = dt.datetime.fromisoformat(T(CITY[n])); assert abs((eff-wall).total_seconds()) <= 60
    city = msg.startswith("LAFD")
    if p["Event"] == "Local Area Emergency": kind = "advisory"
    elif "ORDER" in msg or "Evacuate now" in msg: kind = "order"
    else: kind = "warning"
    alerts.append(dict(n=n, t=eff.isoformat(), prec=prec, kind=kind, city=city, msg=msg.strip(), g=g))
alerts.sort(key=lambda a: a["t"])
json.dump(fc([{"type": "Feature", "properties": {"alert_id": a["n"], "issued": a["t"], "precision_s": a["prec"], "kind": a["kind"],
    "issuer": "LA City" if a["city"] else "LA County", "message": a["msg"], "source_id": "lac_ipaws_jan2025"},
    "geometry": mapping(a["g"])} for a in alerts]), open(f"{OUT}/alert_polygons.geojson", "w"))

# zones split the working extent by the exact set of alerts that covered each place
use = [a for a in alerts if a["kind"] != "advisory"]
cells = [(BBOX.union(shapely.union_all([a["g"] for a in use])), ())]
poly = lambda g: shapely.union_all([x for x in getattr(g, "geoms", [g]) if x.geom_type in ("Polygon", "MultiPolygon")])
for a in use:
    nxt = []
    for g, s in cells:
        i, d = poly(g.intersection(a["g"])), poly(g.difference(a["g"]))
        if not i.is_empty: nxt.append((i, s+(a["n"],)))
        if not d.is_empty: nxt.append((d, s))
    cells = nxt
KM2 = lambda g: shapely.transform(g, lambda x, y: (x*92.24, y*110.92), interleaved=False).area
bldg = STRtree([Point(float(r["lon"]), float(r["lat"])) for r in csv.DictReader(open(f"{OUT}/buildings.csv"))])
kept = [c for c in cells if c[1] and (KM2(c[0]) >= 0.03 or len(bldg.query(c[0], predicate="contains")))]
drop = [c for c in cells if c[1] and c not in kept]
print("dropped empty digitising slivers", len(drop), "total km2", round(sum(KM2(c[0]) for c in drop), 4))
cells = sorted(kept, key=lambda c: c[1])
zones = [(f"AZ{k+1:02d}", g, s) for k, (g, s) in enumerate(cells)]
json.dump(fc([{"type": "Feature", "properties": {"zone_id": z, "name": "Covered on Jan 7 by alerts "+", ".join(map(str, s)),
    "alert_ids": list(s), "area_km2": round(KM2(g), 4),
    "precision": "overlay of published alert target polygons; phone delivery can under- or overshoot", "source_id": "lac_ipaws_jan2025"},
    "geometry": mapping(g)} for z, g, s in zones]), open(f"{OUT}/zones.geojson", "w")); print("zones", len(zones))

rows = []
for a in use:
    for z, g, s in zones:
        if a["n"] not in s: continue
        note = a["msg"]
        if a["n"] == 101: note += " | Reads 'get set for possible evacuation'; the State Auditor calls it an evacuation warning."
        rows.append([f"W{a['n']}-{z}", z, a["kind"], "WEA", a["t"], a["t"], a["prec"], "lac_ipaws_jan2025", note, "A-CUE-AVAIL"])
        if a["n"] == 106: rows.append([f"N106-{z}", z, "order", "NotifyLA (opt-in)", T("12:09"), T("12:09"), 60, "fsri_phase2",
            "FSRI Phase Two p.306: first evacuation notice through NotifyLA at 12:09 for the entire Palisades area. Subscriber coverage unknown.", "A-CUE-NOTIFYLA-ZONE"])
        if a["n"] == 101: rows.append([f"N101-{z}", z, "warning", "NotifyLA and Nixle (opt-in)", T("11:12"), T("11:12"), 60, "lafd_aarr",
            "LAFD AARR p.25: 'Be Aware' alert at approximately 11:12 via WEA, NotifyLA and Nixle. Subscriber coverage unknown.", "A-CUE-NOTIFYLA-ZONE"])
table("cues.csv", ["id", "zone_id", "kind", "channel", "issued", "available", "precision_s", "source_id", "note", "assumption_id"], rows)

# disruptions
# start is the time logged and known_at is the same time because responders knew by then
# when the public learned of it is not documented
# status requested means asked for on the radio with no record of completion
# started means begun with no record of completion
# the others are implemented and observed and declined
D = [
 ("D01","Soft closure of Topanga Canyon Blvd at PCH, residents only","Topanga Canyon Blvd","CA-1","","NB","03:40","","entry_ban","","03:40","official_closure",600,"fsri_phase1 p.89","implemented"),
 ("D02","LAPD asked for westbound Sunset to be stopped at Palisades Dr ('shortly after' 11:25)","Sunset Blvd","Palisades Dr","","WB","11:25","","entry_ban","","11:25","official_closure",600,"fsri_phase2 p.309","requested"),
 ("D03","Eastbound and westbound Sunset held at Bienveneda so Bienveneda could empty; FSRI says two officers did hold the traffic. Release time not recorded","Sunset Blvd","Bienveneda Ave","Bienveneda Ave","both","11:45","","capacity_factor","","11:45","official_closure",600,"lapd_aar p.51; fsri_phase2 p.311","implemented"),
 ("D04","Eastbound Las Pulgas reported blocked, cause not stated","Las Pulgas Rd","","","EB","11:52","","hard_block","","11:52","",300,"lapd_aar p.51","observed"),
 ("D05","LAFD asked for PCH and Temescal to be shut in both directions","CA-1","Temescal Canyon Rd","Temescal Canyon Rd","both","11:52","","entry_ban","","11:52","official_closure",300,"lapd_aar p.51","requested"),
 ("D06","LAFD asked for a hard closure from PCH to the Highlands, 'do not let anyone through'","Palisades Dr","Sunset Blvd","Palisades Highlands","NB","11:54","","entry_ban","","11:54","official_closure",300,"lapd_aar p.51; lafd_aarr p.30 (11:52)","requested"),
 ("D07","CHP asked LAPD to shut southbound PCH at Coastline; LAPD answered that PCH had to stay open as an exit","CA-1","Coastline Dr","","SB","12:28","","","","12:28","official_closure",60,"lapd_aar p.52","declined"),
 ("D08","CHP began the process of shutting down PCH at Temescal Canyon Rd; direction and completion not stated","CA-1","Temescal Canyon Rd","","","12:39","","entry_ban","","12:39","official_closure",300,"fsri_phase2 p.317","started"),
 ("D09","CHP contraflow plan on PCH between Topanga Canyon and the McClure Tunnel. 12:28 is the earliest mention of efforts to initiate it; the CHP lieutenant estimated 1 to 1.5 h to full activation, and LAPD was still asking for the Topanga plan at 13:04. Activation time and lane layout not published","CA-1","Topanga Canyon Blvd","McClure Tunnel","","12:28","","capacity_factor","","12:28","official_closure",5400,"fsri_phase2 p.316-318; lapd_aar p.53","started"),
 ("D10","Abandoned cars in both directions on Palisades Dr seen in video at 12:42; impassable with about 100 vehicles by 14:03; bulldozer arrived 15:00, clearance time not recorded","Palisades Dr","Sunset Blvd","Palisades Cir","both","12:42","","hard_block","","12:42","abandoned_vehicles",1800,"fsri_phase2 p.317; fsri_phase1 p.248; lapd_aar p.55","observed"),
 ("D11","Fire jumped the road and drivers were told to leave their cars and walk","Sunset Blvd","Palisades Dr","Palisades Dr","both","13:05","","hard_block","","13:05","fire",300,"lapd_aar p.53; fsri_phase2 p.318","observed"),
 ("D12","PCH and Sunset: smoke and near-zero visibility, LAPD asked for the junction to be cleared","CA-1","Sunset Blvd","Sunset Blvd","both","13:02","","capacity_factor","","13:02","smoke",300,"lapd_aar p.53","observed"),
 ("D13","Caltrans hard closure of PCH at Las Flores Canyon Rd","CA-1","Las Flores Canyon Rd","","","13:15","","entry_ban","","13:15","official_closure",300,"fsri_phase2 p.317","implemented"),
 ("D14","Westbound Sunset from Palisades Dr blocked by fire engines; evacuees redirected east","Sunset Blvd","Palisades Dr","Los Liones Dr","WB","13:36","","hard_block","","13:36","",300,"lapd_aar p.54","observed"),
 ("D15","Roads west of Marquez completely blocked by citizen and LAFD vehicles","Sunset Blvd","Marquez Ave","Palisades Dr","both","14:27","","hard_block","","14:27","abandoned_vehicles",600,"lapd_aar p.55","observed"),
 ("D16","Southbound PCH lane closed near Coastline in a 14:33 photograph; LASD assisted a hard closure at 14:55","CA-1","Coastline Dr","","SB","14:33","","entry_ban","","14:33","official_closure",1300,"fsri_phase2 p.317; fsri_phase1 p.285","observed"),
 ("D17","No visibility on westbound Sunset from PCH","Sunset Blvd","CA-1","","WB","16:10","","capacity_factor","","16:10","smoke",300,"lapd_aar p.56","observed"),
 ("D18","Request to open Bluffside and PCH refused because of vehicles and active firefighting, so it was already shut by 14:00; start not recorded","Bluffside Dr","CA-1","","","14:00","","entry_ban","","14:00","official_closure",60,"lapd_aar p.54-55","observed"),
 ("D19","CHP asked LAPD to shut traffic at PCH and Coastline, having no units free","CA-1","Coastline Dr","","","13:43","","entry_ban","","13:43","official_closure",60,"lapd_aar p.54","requested"),
]
table("disruptions.csv", ["id","description","road","from_cross","to_cross","direction","start","end","mode","factor","known_at","evidence_kind","precision_s","source_id","assumption_id","status","source_ref"],
 [[i, d, r, a, b, x, T(s), "", m, k, T(kn), ev, pr, src.split()[0] if ";" not in src else "+".join(y.split()[0] for y in src.split("; ")),
   "" if not m else "A-DIS-REQUESTED+A-DIS-MODE" if st in ("requested", "started") else "A-DIS-MODE", st, src] for i,d,r,a,b,x,s,_,m,k,kn,ev,pr,src,st in D])

# hazards
# the lafd layer stores growth increments
# it labels the first three 13:00 (Jan 7) and 15:23 (Jan 7) and 11:00 (Jan 8)
# acreage shows they are the firis perimeters timed in FSRI Phase One (p.97-118) and LAFD AARR (p.33, 35)
# those reports say 14:11 for 771 ac and 15:17 for 1261 ac and 18:17 for 2920 ac
# we use the report times and keep the layer label
inc = sorted(json.load(open(f"{RAW}/perimeters/lafd_progression.geojson"))["features"], key=lambda f: f["properties"]["FILENAME"])[:3]
feats, cum = [], None
for f, (hm, ac, conf) in zip(inc, [("14:11", 771, "high"), ("15:17", 1261, "high"), ("18:17", 2920, "medium")]):
    p = f["properties"]; assert abs(p["PROG_TOTAL_ACRES"]-ac) < 10
    g = poly(make_valid(shape(f["geometry"]))); cum = g if cum is None else poly(cum.union(g))
    assert cum.is_valid
    feats.append({"type": "Feature", "properties": {"id": "H-FIRIS-"+hm.replace(":", ""), "kind": "fire_perimeter", "observed": T(hm),
        "available": "2025-01-22T09:33:58-08:00", "confidence": conf, "source_id": "lafd_progression", "assumption_id": "A-HAZ-TIME+A-HAZ-AVAIL",
        "layer_label": p["FILENAME"], "layer_total_acres": p["PROG_TOTAL_ACRES"], "report_acres": ac,
        "note": "Cumulative extent. 'available' is when this public layer was created, not when incident command had the perimeter."},
        "geometry": mapping(cum)})
json.dump(fc(feats), open(f"{OUT}/hazards.geojson", "w")); print("hazards", len(feats))

# timeline holds evidence that fits no other table
L = [
 ("10:23","ignition","LAPD log: first fire-related radio call, Palisades Highlands. Conflicts with LAFD's 10:29 first 911 call","lapd_aar p.50",60),
 ("10:29","ignition","First 911 call, received at approximately 10:29","lafd_aarr p.17",60),
 ("10:30","ignition","Fire first reported; ALERTCalifornia camera records the smoke plume at 10:30","fsri_phase1 p.97, p.103; auditor_2025_114",60),
 ("10:40","door_to_door","LAPD officer at The Summit; door-to-door notification begins","fsri_phase2 p.309",300),
 ("10:43","door_to_door","LF69 asked to conduct door-to-door evacuation near Charmel Ln","lafd_aarr p.21",60),
 ("10:59","advisory","County Local Area Emergency 'be aware' WEA for a Topanga area; neither a warning nor an order","lac_ipaws_jan2025 alert 100",1),
 ("11:05","door_to_door","LAPD supervisor asks for units for evacuations at Via Floresta and Floresta Pl","lapd_aar p.50",60),
 ("11:17","congestion","Video shows standstill southbound traffic on Bienveneda Ave","fsri_phase2 p.310",60),
 ("11:19","traffic_control","Units requested at PCH/Sunset to block north/south traffic, and at Palisades/Sunset","lapd_aar p.50",60),
 ("11:21","congestion","Resident calls 911: traffic stopped at Bienveneda and Sunset","fsri_phase2 p.309",60),
 ("11:22","fire","Vegetation burning on the hillside behind Lachman Ln (photograph)","fsri_phase1 p.106",60),
 ("11:25","fire","Fire has jumped to the west side of Palisades Dr (LAFD: 11:24 at the staging area)","fsri_phase1 p.106; lafd_aarr p.28",120),
 ("11:27","fire","First structures reported burning, Lachman Ln","fsri_phase1 p.106",60),
 ("11:29","decision","LAFD asks for an evacuation order down to PCH; the WEA follows at 12:07","fsri_phase2 p.305; lafd_aarr p.29 (11:32)",180),
 ("11:30","congestion","Queue on Bienveneda reported almost a mile long (logged at 11:40)","lapd_aar p.15, p.51",600),
 ("11:30","traffic_control","LAPD units assigned 11:30-11:38 to Sunset at Palisades Dr, PCH, Castellammare and Bienveneda; LADOT officers, asked for at 11:25, arrived after 13:00","fsri_phase2 p.309",480),
 ("11:42","congestion","Officers sent to gridlock at Marquez and Sunset","fsri_phase2 p.309",60),
 ("11:48","school","Marquez Charter Elementary and Paul Revere students bussed out (log entry time)","lapd_aar p.51",600),
 ("11:59","congestion","Gridlock on Palisades Dr near Calvary Christian School, fire on both sides","lapd_aar p.52",60),
 ("12:08","fire","Video: fire established west of Palisades Dr while cars leave southbound","fsri_phase1 p.108",60),
 ("12:10","traffic_control","LAPD asks for PCH and Sunset to be open to all exit traffic","lapd_aar p.52",60),
 ("12:23","order","Order boundaries posted on the LAFD website","fsri_phase2 p.306",60),
 ("12:43","congestion","Photograph from a car stuck on Temescal Canyon Rd","fsri_phase2 p.307",60),
 ("12:45","fire","911 caller: queued vehicles burning on Palisades Dr","fsri_phase2 p.317",60),
 ("12:55","traffic_control","Officers told to push traffic downhill towards PCH; a unit replies LAFD is not allowing it","lapd_aar p.52",60),
 ("13:03","traffic_control","Santa Monica PD to send two units to PCH and the California Incline","lapd_aar p.53",60),
 ("13:42","congestion","Gridlock reported at Sunset and Chautauqua with no officers present","lapd_aar p.54",60),
 ("14:15","clearance","Decision to clear cars with a County bulldozer","lafd_aarr p.34",300),
 ("15:00","clearance","Bulldozer arrives at Palisades Dr and Sunset","lapd_aar p.55",60),
 ("15:44","fire","Fire near Temescal and Sunset","lapd_aar p.56",60),
]
table("timeline.csv", ["id","time","category","event","source_ref","precision_s"], [[f"E{i+1:02d}", T(t), c, e, s, p] for i, (t, c, e, s, p) in enumerate(L)])

bf = f"{OUT}/buildings.csv"; B = list(csv.DictReader(open(bf))); tree = STRtree([z[1] for z in zones]); k = 0
for r in B:
    h = tree.query(Point(float(r["lon"]), float(r["lat"])), predicate="within"); r["zone_id"] = zones[int(h[0])][0] if len(h) else ""; k += bool(len(h))
with open(bf, "w", newline="") as f:
    w = csv.DictWriter(f, B[0].keys(), lineterminator="\n"); w.writeheader(); w.writerows(B)
print("buildings in an alert zone", k, "units", sum(int(r["units"] or 0) for r in B if r["zone_id"]))
