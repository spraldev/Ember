#!/usr/bin/env python3
"""builds tracts.geojson and acs_*.csv and buildings.csv from raw census and assessor files

building outlines go in as well
usage: python -I people.py RAW_DIR OUT_DIR
events.py fills the zone ids afterwards because it owns the zone polygons
"""
import collections, csv, json, math, os, sys, zipfile, io, tempfile
import shapefile
from pyproj import Transformer
from shapely import STRtree
from shapely.geometry import shape, box, Point, mapping
import shapely
from shapely.validation import make_valid

RAW, OUT = sys.argv[1:3]
BBOX = box(-118.64, 33.99, -118.43, 34.13)
UTM = Transformer.from_crs(4326, 32611, always_xy=True).transform
JAM = -555555555  # acs annotation values are large negatives that mean "not available"

def writer(name, cols):
    f = open(os.path.join(OUT, name), "w", newline=""); w = csv.writer(f, lineterminator="\n"); w.writerow(cols); return f, w

def num(v):
    """gives the acs value or '' when it is absent or an annotation code

    never turns missing into 0
    """
    v = v.strip()
    if v in ("", "."): return ""
    x = float(v)
    return "" if x <= -100000000 else (int(x) if x == int(x) else x)

z = zipfile.ZipFile(f"{RAW}/census/tl_2023_06_tract.zip"); base = "tl_2023_06_tract"
sf = shapefile.Reader(**{e: io.BytesIO(z.read(f"{base}.{e}")) for e in ("shp", "dbf", "shx")})
tracts = {}
for sr in sf.iterShapeRecords():
    r = sr.record
    if r["COUNTYFP"] != "037": continue
    g = shape(sr.shape.__geo_interface__)
    if g.intersects(BBOX): tracts[r["GEOID"]] = (g, r["ALAND"])
json.dump({"type": "FeatureCollection", "features": [
    {"type": "Feature", "properties": {"geoid": k, "aland_m2": a, "fully_inside_bbox": BBOX.contains(g), "source_id": "tiger2023"},
     "geometry": mapping(g)} for k, (g, a) in sorted(tracts.items())]}, open(f"{OUT}/tracts.geojson", "w"))
print("tracts", len(tracts))

def acs(table):
    with open(f"{RAW}/census/acsdt5y2023-{table}.dat") as f:
        h = f.readline().rstrip("\n").split("|")
        for line in f:
            if line.startswith("1400000US06037"):
                v = line.rstrip("\n").split("|")
                if v[0][9:] in tracts: yield v[0][9:], dict(zip(h, v))
V = ["0", "1", "2", "3", "4+"]; H = ["1", "2", "3", "4+"]
f1, w1 = writer("acs_b08201.csv", ["geoid", "hh_size", "vehicles", "estimate", "moe", "source_id"])
f2, w2 = writer("acs_b08201_margins.csv", ["geoid", "margin", "category", "estimate", "moe", "source_id"])
hh = {}; n = 0
for g, r in sorted(acs("b08201")):
    c = lambda i: (num(r[f"B08201_E{i:03d}"]), num(r[f"B08201_M{i:03d}"]))
    hh[g] = c(1)[0]; n += 1
    w2.writerow([g, "total", "", *c(1), "acs2023_b08201"])
    for k, v in enumerate(V): w2.writerow([g, "vehicles", v, *c(2+k), "acs2023_b08201"])
    for s, size in enumerate(H):
        w2.writerow([g, "hh_size", size, *c(7+6*s), "acs2023_b08201"])
        for k, v in enumerate(V): w1.writerow([g, size, v, *c(8+6*s+k), "acs2023_b08201"])
    assert sum(c(8+6*s+k)[0] for s in range(4) for k in range(5)) == c(1)[0], g
f1.close(); f2.close(); print("B08201 tracts", n)

f3, w3 = writer("acs_b18105.csv", ["geoid", "sex", "age_band", "with_difficulty", "with_difficulty_moe", "total", "total_moe", "source_id"])
n = 0
for g, r in sorted(acs("b18105")):
    n += 1; c = lambda i: (num(r[f"B18105_E{i:03d}"]), num(r[f"B18105_M{i:03d}"]))
    for sex, start in (("male", 3), ("female", 19)):
        for k, band in enumerate(["5-17", "18-34", "35-64", "65-74", "75+"]):
            w3.writerow([g, sex, band, *c(start+3*k+1), *c(start+3*k), "acs2023_b18105"])
f3.close(); print("B18105 tracts", n); assert n == len(hh) == len(tracts)

roll = {f["properties"]["AIN"]: f["properties"] for f in json.load(open(f"{RAW}/buildings/assessor_roll_2024.geojson"))["features"]}
pg, pain = [], []
for f in json.load(open(f"{RAW}/buildings/parcel_polygons.geojson"))["features"]:
    pg.append(make_valid(shape(f["geometry"]))); pain.append(f["properties"]["AIN"])
ptree = STRtree(pg)
attached = collections.defaultdict(set)
for i, a in enumerate(pain):
    if a in roll: attached[i].add(a)
have = set(pain); orphan = unmatched = 0  # condo units often have no polygon of their own
for a, p in roll.items():
    if a in have or p["CENTER_LAT"] is None: continue
    hit = ptree.query(Point(p["CENTER_LON"], p["CENTER_LAT"]), predicate="within")
    if len(hit): attached[int(hit[0])].add(a); orphan += 1
    else: unmatched += 1
print("roll AINs", len(roll), "attached by centroid", orphan, "no polygon", unmatched)

tk = sorted(tracts); ttree = STRtree([tracts[k][0] for k in tk])
rows, lots = [], collections.defaultdict(list)
for f in json.load(open(f"{RAW}/buildings/outlines_2020.geojson"))["features"]:
    p = f["properties"]
    if p["CODE"] != "Building": continue  # courtyards are holes and solar canopies are not dwellings
    g = make_valid(shape(f["geometry"])); pt = g.representative_point()
    if not BBOX.contains(pt): continue
    t = ttree.query(pt, predicate="within"); hits = [int(i) for i in ptree.query(pt, predicate="within")]
    ains = frozenset(a for i in hits for a in attached[i])
    i = len(rows); rows.append(dict(id=f"LARIAC6-{p['OBJECTID']}", lon=round(pt.x, 7), lat=round(pt.y, 7),
        area=round(shapely.transform(g, UTM, interleaved=False).area, 1), tract=tk[int(t[0])] if len(t) else "", ains=ains, hit=bool(hits)))
    if ains: lots[ains].append(i)

placed = 0; status = collections.Counter()
for ains, members in lots.items():
    rec = [roll[a] for a in ains]; res = [r for r in rec if r["UseCodeDescChar1"] == "Residential"]
    known = [r for r in rec if r["UseCodeDescChar1"] not in (None, " ", "", "(missing)")]
    use = "+".join(sorted({(r["UseCode"] or "").strip() for r in rec}))[:40]
    ev = f"assessor_roll_2024;records={len(rec)};use_codes={use}"
    for i in members: rows[i].update(res="true" if res else ("false" if known else "unknown"), units="", ev=ev, asm="")
    if not res: continue
    total = sum(r["Units"] or 0 for r in res); ev += f";lot_units={total}"
    if total == 0:
        for i in members: rows[i].update(ev=ev+";units_not_recorded")
        status["residential lots with footprint but zero recorded units"] += 1; continue

    # split the lot by floor area among footprints of at least 40 m2 using largest remainder
    # the biggest footprint always qualifies
    big = sorted(members, key=lambda i: (-rows[i]["area"], rows[i]["id"]))
    cand = [i for i in big if rows[i]["area"] >= 40] or big[:1]
    if total <= len(cand): share = {i: 1 for i in cand[:total]}
    else:
        A = sum(rows[i]["area"] for i in cand); q = {i: total*rows[i]["area"]/A for i in cand}
        share = {i: math.floor(q[i]) for i in cand}
        for i in sorted(cand, key=lambda i: (share[i]-q[i], rows[i]["id"]))[:total-sum(share.values())]: share[i] += 1

    assert sum(share.values()) == total
    for i in members: rows[i].update(units=share.get(i, 0), ev=ev, asm="A-BLD-UNITS")
    placed += total

f, w = writer("buildings.csv", ["id", "lon", "lat", "area_m2", "tract_geoid", "residential", "units", "units_evidence", "zone_id", "source_id", "assumption_id"])
for r in rows:
    if "res" not in r: r.update(res="unknown", units="", ev="no_roll_record" if r["hit"] else "no_parcel", asm="")
    w.writerow([r["id"], r["lon"], r["lat"], r["area"], r["tract"], r["res"], r["units"], r["ev"], "", "lac_outlines_2020+assessor_roll_2024", r["asm"]])
f.close()
inb = [r for r in roll.values() if r["UseCodeDescChar1"] == "Residential" and r["CENTER_LAT"] and BBOX.contains(Point(r["CENTER_LON"], r["CENTER_LAT"]))]
print("buildings", len(rows), collections.Counter(r["res"] for r in rows), "units placed", placed, "roll residential units in bbox", sum(r["Units"] or 0 for r in inb), dict(status))
by = collections.Counter()
for r in rows: by[r["tract"]] += r["units"] or 0
full = [g for g in tk if BBOX.contains(tracts[g][0])]
print("fully covered tracts", len(full), "units", sum(by[g] for g in full), "ACS households", sum(hh[g] for g in full))
bad = [(g, by[g], hh[g]) for g in full if hh[g] and not .7 < by[g]/hh[g] < 1.5]; print("ratio outliers", len(bad), bad[:14])
