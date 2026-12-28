#!/usr/bin/env python3
"""checks the normalised files then writes data/palisades/manifest.toml and missing_data.json

usage: python -I build_manifest.py REPO_ROOT and it only needs the stdlib
if any check fails it exits non-zero and writes nothing
"""
import csv, datetime as dt, hashlib, json, os, re, sys, tomllib

ROOT = os.path.abspath(sys.argv[1]); D = f"{ROOT}/data/palisades"; RAW, N = f"{D}/raw", f"{D}/normalized"
sha = lambda p: hashlib.file_digest(open(p, "rb"), "sha256").hexdigest()
q = lambda v: str(v).lower() if isinstance(v, bool) else str(v) if isinstance(v, int) else "["+", ".join(map(q, v))+"]" if isinstance(v, list) else json.dumps(v, ensure_ascii=False)
rows = lambda n: list(csv.DictReader(open(f"{N}/{n}")))
feats = lambda n: json.load(open(f"{N}/{n}"))["features"]
W84, NA, PST, LAC = "EPSG:4326", "not applicable", "America/Los_Angeles", "County of Los Angeles eGIS"
EGIS = "LA County eGIS terms of use (informational purposes, no warranty): https://egis-lacounty.hub.arcgis.com/pages/terms-of-use"
PD = "US Government work, public domain"; CR = "Copyright of the publisher; read and cited, not redistributed"
A = "https://services.arcgis.com/RmCCgQtiZLDCtblq/arcgis/rest/services"

# columns are id, file, url, publisher, vintage, licence, crs, timezone, coverage
# then fetch script, gaps, status, critical
S = [
("osm_20250107","osm/network.json","https://overpass-api.de/api/interpreter","OpenStreetMap contributors","attic state at 2025-01-07T17:00:00Z","ODbL 1.0; attribution: (c) OpenStreetMap contributors",W84,"UTC","all highway ways touching the bbox, all their nodes, restriction relations","scripts/fetch/osm.sh","Highway ways only. 15 of 1042 restriction relations have a member outside the extract. Lanes, speeds and signal timing are incomplete or absent in OSM.","ok",True),
("ritis_2025_02_06","ritis/slides.pdf","https://tetcoalition.org/wp-content/uploads/2015/03/RITIS-UG-Web-Mtg-02-06-25-Slides.pdf","RITIS User Group / The Eastern Transportation Coalition","2025-02-06",CR,NA,PST,"136 pages; printed slides 49-54 hold the five callouts","scripts/fetch/documents.sh","No statement on whether times mark bin start or end, on aggregation, or on probe coverage. No TMC geometry.","partial",False),
("inrix_blog","ritis/inrix_blog.html","https://inrix.com/blog/learning-from-the-palisades-fire-how-data-can-save-lives-in-the-next-evacuation/","INRIX","2025",CR,NA,PST,"narrative of the same analysis as ritis_2025_02_06; not an independent source","scripts/fetch/documents.sh","Contains incident-day volumes and exit shares, which must never become model inputs.","ok",False),
("auditor_2025_114","auditor/2025-114.html","https://www.auditor.ca.gov/reports/2025-114/","California State Auditor","report 2025-114","California state publication; cited, not redistributed",NA,PST,"alert chronology for the Palisades and Eaton fires","scripts/fetch/documents.sh","Figure 17 was read from its text description in the page, not from the image. Boundaries not digitised from it; alert polygons come from lac_ipaws_jan2025.","ok",True),
("lafd_aarr","timelines/lafd_aarr.pdf","https://lafd.org/sites/default/files/pdf_files/Palisades_AARR_10_08_2025_final.pdf","Los Angeles Fire Department","2025-10-08","City publication, footer says 'For Internal Department Use Only' although it is openly posted; cited only",NA,PST,"first 36 hours of the incident","scripts/fetch/documents.sh","Approximate times. Places vehicle abandonment earlier than the LAPD log.","ok",False),
("lapd_aar","timelines/lapd_aar.pdf","https://www.lapdpolicecom.lacity.org/110425/BPC_25-305x.pdf","Los Angeles Police Department","2025-11","City publication; cited only",NA,PST,"chronological log, PDF pages 50-56","scripts/fetch/documents.sh","Mostly requests; completion and release times are rarely logged.","ok",False),
("fsri_phase1","timelines/fsri_phase1.pdf","https://doi.org/10.60752/102376.29905157.v1","Fire Safety Research Institute, UL Research Institutes","2025-11-20","CC BY-SA 4.0",NA,PST,"timeline of both fires","scripts/fetch/documents.sh","No downloadable geometry.","ok",False),
("fsri_phase2","timelines/fsri_phase2.pdf","https://ndownloader.figshare.com/files/71156919","Fire Safety Research Institute, UL Research Institutes","2026-11-06","CC BY-SA 4.0",NA,PST,"analysis, evacuation section 3.11","scripts/fetch/documents.sh","Table 3.11.1 also has an incident-day column, withheld from the normalised files. FireGuard polygons are described, not released.","ok",False),
("fsri_timeline_page","timelines/fsri_timeline_page.html","https://fsri.org/research-update/southern-california-fires-timeline-report","Fire Safety Research Institute","retrieved copy",CR,NA,PST,"landing page","scripts/fetch/documents.sh","Used only to locate the report.","ok",False),
("lacounty_aar_page","timelines/lacounty_aar_page.html","https://lacounty.gov/aar/","County of Los Angeles","retrieved copy",CR,NA,PST,"landing page","scripts/fetch/documents.sh","Links only; the linked report was not normalised.","partial",False),
("lac_ipaws_jan2025","zones/ipaws_jan2025.geojson",f"{A}/IPAWS_Jan_2025_Fire_Alerts/FeatureServer/2",LAC,"alerts sent January 2025",EGIS,W84,"field 'Sent' is the PST wall clock stored as if UTC; corrected","107 alert polygons with message text","scripts/fetch/layers.sh","Target polygons, not proof of delivery. City rows are minute-rounded.","ok",True),
("lac_max_extent_zones","zones/max_extent_zones.geojson",f"{A}/Maximum_Extent_Evacuation_Zones/FeatureServer/0",LAC,"January 2025 incidents, maximum extent",EGIS,W84,NA,"368 zones","scripts/fetch/layers.sh","Final maximum extent, so not normalised: it would leak later orders into early hours.","partial",False),
("lafd_progression","perimeters/lafd_progression.geojson","https://services.arcgis.com/xsiPoFK0f7RrxF0D/arcgis/rest/services/Palisades_Fire_Progression/FeatureServer/0","Los Angeles Fire Department","layer created 2025-01-22","none stated",W84,PST,"11 growth increments; first three used","scripts/fetch/layers.sh","Nothing before 14:11 PST. Layer time labels conflict with the reports; report times used.","partial",False),
("acs2023_b08201","census/acsdt5y2023-b08201.dat","https://www2.census.gov/programs-surveys/acs/summary_file/2023/table-based-SF/data/5YRData/acsdt5y2023-b08201.dat","US Census Bureau","ACS 2019-2023 5-year",PD,NA,NA,"all US geographies; LA County tracts used","scripts/fetch/census.sh","Sampling error is large at tract level.","ok",True),
("acs2023_b18105","census/acsdt5y2023-b18105.dat","https://www2.census.gov/programs-surveys/acs/summary_file/2023/table-based-SF/data/5YRData/acsdt5y2023-b18105.dat","US Census Bureau","ACS 2019-2023 5-year",PD,NA,NA,"civilian noninstitutional population aged 5 and over","scripts/fetch/census.sh","Excludes care-home residents. Difficulty is neither wheelchair use nor transport need.","ok",True),
("acs2023_shells","census/ACS20235YR_Table_Shells.txt","https://www2.census.gov/programs-surveys/acs/summary_file/2023/table-based-SF/documentation/ACS20235YR_Table_Shells.txt","US Census Bureau","ACS 2019-2023 5-year",PD,NA,NA,"column labels","scripts/fetch/census.sh","","ok",False),
("tiger2023","census/tl_2023_06_tract.zip","https://www2.census.gov/geo/tiger/TIGER2023/TRACT/tl_2023_06_tract.zip","US Census Bureau","TIGER/Line 2023",PD,"EPSG:4269 (treated as WGS84; difference about 1 m)",NA,"California tracts","scripts/fetch/census.sh","","ok",True),
("lac_outlines_2020","buildings/outlines_2020.geojson",f"{A}/Countywide_Building_Outlines_(2020)/FeatureServer/0",LAC+" / LARIAC6","2020 imagery",EGIS,W84,NA,"96184 outlines touching the bbox","scripts/fetch/layers.sh","Misses 2020-2025 construction. A footprint is not a dwelling.","ok",True),
("assessor_roll_2024","buildings/assessor_roll_2024.geojson",f"{A}/Parcel_Data_2021_Table/FeatureServer/0","Los Angeles County Assessor","roll year 2024 (before the fire)",EGIS,W84,NA,"105301 records; address and owner fields not requested","scripts/fetch/layers.sh","11438 parcel numbers found no polygon.","ok",True),
("lac_parcels_current","buildings/parcel_polygons.geojson","https://public.gis.lacounty.gov/public/rest/services/LACounty_Cache/LACounty_Parcel/MapServer/0",LAC,"current at retrieval (after the fire)",EGIS,W84,NA,"93998 parcels, number and geometry only","scripts/fetch/layers.sh","Post-fire parcel geometry joined to the 2024 roll; lots split or merged since then do not match.","partial",False),
("caltrans_2022","counts/caltrans_2022_aadt.xlsx","https://dot.ca.gov/-/media/dot-media/programs/traffic-operations/documents/census/2022/2022-traffic-volumes-ca-v2.xlsx","Caltrans Traffic Census Program","2022","California state publication",NA,NA,"state highways; AADT and peak hour","scripts/fetch/counts.sh","Two-way totals only; no hourly profile.","partial",False),
("caltrans_2022_peak","counts/caltrans_2022_peak.xlsx","https://dot.ca.gov/-/media/dot-media/programs/traffic-operations/documents/census/2022/2022-peak-hours-ca.xlsx","Caltrans Traffic Census Program","2022","California state publication",NA,NA,"directional peak hours","scripts/fetch/counts.sh","No CA-1 row inside the bbox, so not normalised.","partial",False),
("caltrans_points","counts/caltrans_aadt_points.geojson","https://caltrans-gis.dot.ca.gov/arcgis/rest/services/CHhighway/Traffic_AADT/FeatureServer/0","Caltrans","year not stated","California state publication",W84,NA,"56 count points","scripts/fetch/layers.sh","Values differ from the 2022 workbook, so only the coordinates are used.","partial",False),
("ladot_summary_2020","counts/ladot_summary_2020.csv","https://data.lacity.org/resource/94wu-3ps3.csv","LADOT via data.lacity.org","counts dated 2010-2016 (dataset title says 2020); nearest useful ones 2014-2015","City of Los Angeles open data",NA,NA,"5953 rows citywide","scripts/fetch/counts.sh","At least nine years old near the checkpoints. Count duration not stated. No hourly values. Some 2011 rows look implausible.","partial",False),
("ladot_geocoded","counts/ladot_summary_geocoded.geojson","https://services9.arcgis.com/tuaF829zGxPzrij9/arcgis/rest/services/LADOT_Traffic_Counts_Summary_20240204/FeatureServer/0","third-party ArcGIS Online user","2024-02-04","none stated",W84,NA,"2998 geocoded rows","scripts/fetch/layers.sh","Not used; unofficial geocoding.","partial",False),
]
# looked for and not obtained as id, url, publisher, gap
M = [
("ritis_tmc_shapes","https://ritis.org/","RITIS / INRIX","TMC segment shapes and lengths for five codes; needs an account and licence"),
("ladot_hourly","https://navigatela.lacity.org/","City of Los Angeles","hourly count reports returned Access Denied to a script; not worked around"),
("pems","https://pems.dot.ca.gov/","Caltrans","needs a free account; not logged in"),
("ucla_brief","https://escholarship.org/uc/item/8xr2x7xr","UCLA","HTTP 403 to a script; not worked around. Survey figures in the contract are unverified"),
("fireguard","https://doi.org/10.60752/102376.29905157.v1","US National Guard, described by FSRI","early perimeters described in FSRI Phase Two; polygons not released"),
]
# gaps as id, source, what, impact, remedy, allowed fallback
G = [
("GAP-01","ritis_tmc_shapes","Geometry and length of TMCs 106+12327, 106-31229, 106+12329, 106-06057, 106+16338","No checkpoint can be called exact. The slides suggest segments much longer than 250 m, so a proxy speed and a TMC speed may measure different things.","With a RITIS account: Probe Data Analytics, export the TMC_Identification.csv for the five codes, map version in force on 2025-01-07. Then replace experiments/crosswalk/palisades.csv.","250 m proxy, with 150 m and 400 m reported separately"),
("GAP-02","ritis_2025_02_06","Whether 11:45 etc. mark bin start, end or a snapshot, and how probes were aggregated","A 15-minute shift is possible at every checkpoint.","Ask the presenters or RITIS support; or export the raw 1-minute data for the five TMCs.","Primary [t, t+900 s); preceding and centred bins as secondary"),
("GAP-03","ladot_hourly","Hourly counts on Sunset, Temescal, Entrada and Palisades Dr","No measured time-of-day or directional profile; background demand cannot be calibrated.","In a browser at https://navigatela.lacity.org/ turn on the Traffic Counts layer, open each report, save the PDF to data/palisades/raw/counts/manual/, then write counts.csv.","Low/base/high demand assumptions; result exploratory"),
("GAP-04","pems","Detector hourly data; also any 2024-12-03 comparison day","The RITIS reference day cannot be reproduced.","Create an account at https://pems.dot.ca.gov/, check whether any District 7 station lies on CA-1 in the bbox, export 5-minute data for ordinary Tuesdays in late 2024.","Low/base/high demand assumptions; result exploratory"),
("GAP-05","lafd_progression","Any fire perimeter observed before 14:11 PST","All five checkpoints (11:45-13:00) precede the first perimeter. Fire cannot be shown to close any road before them.","Request the FireGuard polygons from FSRI (contact on the DOI page); add them with python3 -I scripts/normalize/events.py.","Real warnings plus labelled hypothetical disruptions, and a no-disruption control"),
("GAP-06","lapd_aar","End time of every disruption; completion of requested closures; lane layout and capacity effect","'end' and 'factor' are empty in all 19 rows of disruptions.csv; treating a request as a closure would invent evidence.","California Public Records Act request to LAPD, CHP West Valley, LADOT and Caltrans District 7 for traffic control logs of 2025-01-07.","Scenario assumptions with IDs, run as sensitivity"),
("GAP-07","osm_20250107","Signal timing plans, and when signals lost power or were overridden by officers","Junction capacity at P1-P4 rests on assumed green splits.","Public records request to LADOT (ATSAC timing sheets and event log) and Caltrans for the CA-1 signals.","Assumed effective green with bounds"),
("GAP-08","lac_ipaws_jan2025","Who received or read each alert, and NotifyLA and Nixle subscriber numbers","'available' equals issue time and is an upper bound on awareness.","Ask the LA City Emergency Management Department for NotifyLA delivery statistics.","Cue diffusion assumption"),
("GAP-09","fsri_phase2","Place and time of door knocks, observed smoke and social contact, except for a few log entries","cues.csv has no door_knock, observed_sign or social rows; the few dated entries are in timeline.csv.","No public dataset known; the UCLA survey microdata would be the best lead.","Arm C cue assumptions, clearly labelled"),
("GAP-10","auditor_2025_114","Named City evacuation zones in use on the morning of 2025-01-07","zones.geojson is a computed overlay of alert polygons, not official zones.","None: the State Auditor and FSRI describe improvised boundaries. Genasys zones in raw/zones/max_extent_zones.geojson are later maximum extents.","Alert overlay cells"),
("GAP-11","ucla_brief","UCLA evacuation survey brief","The 92% and 46% figures in the contract are unverified here.","Open https://escholarship.org/uc/item/8xr2x7xr in a browser and save the PDF to data/palisades/raw/timelines/ucla_brief.pdf.","Leave out, or sensitivity only"),
("GAP-12","acs2023_b18105","Care-home residents, pupils, workers and visitors in the area at 10:30 on a Tuesday","The synthetic population covers households at home only.","Join California HHS licensed facility listings, CDE school enrolment and LEHD LODES workplace data (all open).","Explicit scenario assumption"),
("GAP-13","lac_parcels_current","Pre-fire parcel polygons; units on 1209 residential lots with no recorded count","Units are missing for those lots and must not be read as zero.","Request the 2024 parcel polygon archive from the LA County Assessor.","Scale to ACS household totals per tract"),
("GAP-14","caltrans_2022","counts.csv (hourly counts) was not created","No hourly evidence exists in any open source reached.","See GAP-03 and GAP-04.","counts_aadt.csv and baseline_trip_starts.csv"),
]
F = [
("buildings.csv",["lac_outlines_2020","assessor_roll_2024","lac_parcels_current","tiger2023","lac_ipaws_jan2025"],"estimate"),
("tracts.geojson",["tiger2023"],"observation"),
("acs_b08201.csv",["acs2023_b08201"],"estimate"),("acs_b08201_margins.csv",["acs2023_b08201"],"estimate"),("acs_b18105.csv",["acs2023_b18105"],"estimate"),
("zones.geojson",["lac_ipaws_jan2025"],"estimate"),("alert_polygons.geojson",["lac_ipaws_jan2025","auditor_2025_114"],"observation"),
("cues.csv",["lac_ipaws_jan2025","auditor_2025_114","lafd_aarr","fsri_phase2"],"observation"),
("disruptions.csv",["lapd_aar","lafd_aarr","fsri_phase1","fsri_phase2"],"observation"),
("hazards.geojson",["lafd_progression","fsri_phase1","lafd_aarr"],"observation"),
("timeline.csv",["lapd_aar","lafd_aarr","fsri_phase1","fsri_phase2","auditor_2025_114","lac_ipaws_jan2025"],"observation"),
("counts_aadt.csv",["caltrans_2022","caltrans_points","ladot_summary_2020","osm_20250107"],"observation"),
("baseline_trip_starts.csv",["fsri_phase2"],"estimate"),
]
CMD = {"buildings.csv": "people.py then events.py", "counts_aadt.csv": "counts.py", "baseline_trip_starts.csv": "counts.py"}

ids = {s[0] for s in S}; ok = ids | {m[0] for m in M}
def need(c, *m):
    if not c: sys.exit("CHECK FAILED: "+" ".join(map(str, m)))
need(sorted(f[0] for f in F) == sorted(os.listdir(N)), "normalized/ and the list disagree", os.listdir(N))
onraw = {os.path.relpath(os.path.join(d, f), RAW) for d, _, fs in os.walk(RAW) for f in fs if not f.endswith(".meta.json")}
need(onraw == {s[1] for s in S}, "raw/ and the source list disagree", onraw ^ {s[1] for s in S})
for d, _, fs in os.walk(RAW):
    for f in fs: need(not os.stat(os.path.join(d, f)).st_mode & 0o222, "raw file is writable", f)
for g in G: need(g[1] in ok, "gap names unknown source", g[1])
tr, zn = {f["properties"]["geoid"] for f in feats("tracts.geojson")}, {f["properties"]["zone_id"] for f in feats("zones.geojson")}
need(all(len(t) == 11 for t in tr), "geoid length")
for n, _, _ in F:
    if n.endswith(".csv"):
        R = rows(n); keys = [r.get("id") for r in R]; need(not any(keys) or len(set(keys)) == len(keys), n, "duplicate ids")
        for r in R:
            need(None not in r and None not in r.values(), n, "ragged row")
            for k in ("tract_geoid", "geoid"): need(not r.get(k) or r[k] in tr, n, "unknown tract", r.get(k))
            need(not r.get("zone_id") or r["zone_id"] in zn, n, "unknown zone")
            for x in filter(None, (r.get("source_id") or "").split("+")): need(x in ids, n, "unknown source", x)
            if r.get("lon"): need(-118.70 < float(r["lon"]) < -118.38 and 33.93 < float(r["lat"]) < 34.19, n, "outside area", r)
            for k in ("issued", "available", "start", "known_at", "time"):
                if r.get(k): need(dt.datetime.fromisoformat(r[k]).utcoffset() == dt.timedelta(hours=-8), n, "bad offset", r[k])
def walk(b): return [os.path.join(d, f) for d, _, fs in os.walk(b) for f in fs]
for p in walk(N)+[f"{D}/observation_registry.csv"]+walk(f"{ROOT}/experiments/crosswalk"): need(not re.search(r"\bmph\b|observed_mph", open(p).read(), re.I), "target speed text outside evaluation/", p)

def when(p):
    m = p+".meta.json"
    return json.load(open(m))["retrieved_at"] if os.path.exists(m) else dt.datetime.fromtimestamp(os.path.getmtime(p), dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
o = ["# Written by scripts/normalize/build_manifest.py. Do not edit by hand.", "schema_version = 1", 'dataset = "palisades"',
     "bbox = [-118.64, 33.99, -118.43, 34.13]  # west, south, east, north", 'snapshot_time = "2025-01-07T17:00:00Z"', 'timezone = "America/Los_Angeles"',
     'notice = "Research simulation • Synthetic population • Unsuitable for live evacuation decisions."']
def tab(table, **k): o.extend(["", f"[[{table}]]"]+[f"{a} = {q(v)}" for a, v in k.items()])
for i, f, u, pub, vin, lic, crs, tz, cov, cmd, gaps, st, cr in S:
    p = f"{RAW}/{f}"; tab("source", id=i, url=u, publisher=pub, vintage=vin, retrieved_at=when(p), license=lic, local_path=f"data/palisades/raw/{f}", sha256=sha(p),
        bytes=os.path.getsize(p), crs=crs, timezone=tz, coverage=cov, processing_command=cmd, gaps=gaps, status=st, critical=cr)
for i, u, pub, gap in M:
    tab("source", id=i, url=u, publisher=pub, vintage="", retrieved_at="", license="", local_path="", sha256="", bytes=0, crs="", timezone="", coverage="", processing_command="", gaps=gap, status="missing", critical=False)
for n, src, role in F:
    p = f"{N}/{n}"; c = CMD.get(n) or ("people.py" if n[:3] in ("tra", "acs") else "events.py")
    tab("normalized", name=n.split(".")[0], path=f"data/palisades/normalized/{n}", sha256=sha(p), rows=len(rows(n)) if n.endswith(".csv") else len(feats(n)), sources=src, role=role, processing_command="scripts/normalize/"+c)
t = "\n".join(o)+"\n"; tomllib.loads(t); open(f"{D}/manifest.toml", "w").write(t)
json.dump([{"id": i, "source": s, "what": w, "impact": im, "critical": False, "remedy": r, "fallback": fb} for i, s, w, im, r, fb in G], open(f"{D}/missing_data.json", "w"), indent=1, ensure_ascii=False)
print("sources", len(S)+len(M), "normalized", len(F), "gaps", len(G), "- all checks passed")
