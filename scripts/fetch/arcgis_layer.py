#!/usr/bin/env python3
"""downloads one whole arcgis layer by listing object ids first then paging through them

exits 5 when the feature count differs from the id list
so a truncated page cannot slip through
stdlib only

usage: arcgis_layer.py LAYER_URL OUT.geojson [--where SQL] [--bbox W S E N]
       [--fields a,b] [--page 500] [--no-geometry] [--offline DIR]
also writes OUT.meta.json with the layer metadata plus id count and query
"""
import argparse, json, os, shutil, sys, time, urllib.error, urllib.parse, urllib.request

UA = {"User-Agent": "research-data-fetch/1.0"}

def call(url, params, tries=6):
    data = urllib.parse.urlencode(params).encode()
    for k in range(tries):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, data=data, headers=UA), timeout=180) as r:
                d = json.load(r)
            if "error" not in d: return d
            err = d["error"]
        except (urllib.error.URLError, TimeoutError, ConnectionError, json.JSONDecodeError) as e:
            err = e
        print("retry", k+1, str(err)[:200], file=sys.stderr); time.sleep(2**k)
    raise SystemExit(f"giving up on {url}: {err}")

def main():
    a = argparse.ArgumentParser(); a.add_argument("layer"); a.add_argument("out")
    a.add_argument("--where", default="1=1"); a.add_argument("--bbox", nargs=4, type=float)
    a.add_argument("--fields", default="*"); a.add_argument("--page", type=int, default=500)
    a.add_argument("--no-geometry", action="store_true"); a.add_argument("--offline")
    o = a.parse_args(); meta_out = o.out + ".meta.json"
    if os.path.exists(o.out): print("cached", o.out); return
    os.makedirs(os.path.dirname(o.out), exist_ok=True)
    if o.offline:
        for p in (o.out, meta_out):
            shutil.copy(os.path.join(o.offline, os.path.basename(p)), p); os.chmod(p, 0o444)
        return
    meta = call(o.layer, {"f": "json"}); oid = meta.get("objectIdField") or next(
        f["name"] for f in meta["fields"] if f["type"] == "esriFieldTypeOID")
    q = {"where": o.where, "f": "json"}
    if o.bbox:
        q |= {"geometry": ",".join(map(str, o.bbox)), "geometryType": "esriGeometryEnvelope",
              "inSR": 4326, "spatialRel": "esriSpatialRelIntersects"}

    ids = sorted(call(o.layer + "/query", q | {"returnIdsOnly": "true"}).get("objectIds") or [])
    n = call(o.layer + "/query", q | {"returnCountOnly": "true"})["count"]
    if n != len(ids): raise SystemExit(f"count {n} != ids {len(ids)}")
    feats, size = [], min(o.page, meta.get("maxRecordCount") or o.page)
    for i in range(0, len(ids), size):
        part = ids[i:i+size]
        d = call(o.layer + "/query", {"objectIds": ",".join(map(str, part)), "outFields": o.fields, "outSR": 4326,
             "returnGeometry": "false" if o.no_geometry else "true", "f": "geojson" if not o.no_geometry else "json"})
        got = d["features"]
        if len(got) != len(part): sys.exit(f"page {i}: asked {len(part)} got {len(got)}")
        feats += got if not o.no_geometry else [{"type": "Feature", "geometry": None, "properties": g["attributes"]} for g in got]
        print(f"{len(feats)}/{len(ids)}", file=sys.stderr); time.sleep(0.4)
    if len(feats) != len(ids): sys.exit(5)
    json.dump({"type": "FeatureCollection", "features": feats}, open(o.out + ".part", "w")); os.replace(o.out + ".part", o.out)
    json.dump({"layer": o.layer, "query": q, "id_count": len(ids), "retrieved_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
               "metadata": meta}, open(meta_out, "w"), indent=1)
    os.chmod(o.out, 0o444); os.chmod(meta_out, 0o444); print("wrote", o.out, len(feats))

if __name__ == "__main__": main()
