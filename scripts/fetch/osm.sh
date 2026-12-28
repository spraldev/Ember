#!/bin/sh
# osm attic snapshot at 2025-01-07T17:00:00Z for the working bbox
# data is under the ODbL
. "$(dirname "$0")/common.sh"
Q='[out:json][timeout:300][maxsize:1073741824][date:"2025-01-07T17:00:00Z"][bbox:33.99,-118.64,34.13,-118.43];
way[highway]->.w;
node(w.w)->.n;
rel(bw.w)[type=restriction]->.r1;
rel(bn.n)[type=restriction]->.r2;
(.n;.w;.r1;.r2;);
out body qt;'

# main instance first then a public mirror that also keeps attic data
fetch "https://overpass-api.de/api/interpreter" "$RAW/osm/network.json" --data-urlencode "data=$Q" \
 || fetch "https://overpass.kumi.systems/api/interpreter" "$RAW/osm/network.json" --data-urlencode "data=$Q"
