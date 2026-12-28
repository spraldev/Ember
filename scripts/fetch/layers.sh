#!/bin/sh
# every arcgis layer we use
# address and owner fields are left out on purpose
# offline: layers.sh --offline DIR where the dir mirrors data/palisades/raw
set -eu
ROOT=$(cd "$(dirname "$0")/../.." && pwd); RAW="$ROOT/data/palisades/raw"
L="python3 -I $ROOT/scripts/fetch/arcgis_layer.py"
B="https://services.arcgis.com/RmCCgQtiZLDCtblq/arcgis/rest/services"
BBOX="-118.64 33.99 -118.43 34.13"

get() { d=$1; o=$2; shift 2; if [ -n "$OFF" ]; then $L "$d" "$RAW/$o" "$@" --offline "$OFF/$(dirname "$o")"; else $L "$d" "$RAW/$o" "$@"; fi; }
OFF=""; if [ "${1:-}" = "--offline" ]; then OFF="${2:?dir}"; fi

get "$B/IPAWS_Jan_2025_Fire_Alerts/FeatureServer/2" zones/ipaws_jan2025.geojson
get "$B/Maximum_Extent_Evacuation_Zones/FeatureServer/0" zones/max_extent_zones.geojson
get "https://services.arcgis.com/xsiPoFK0f7RrxF0D/arcgis/rest/services/Palisades_Fire_Progression/FeatureServer/0" perimeters/lafd_progression.geojson
get "$B/Countywide_Building_Outlines_(2020)/FeatureServer/0" buildings/outlines_2020.geojson --bbox $BBOX --page 1000
get "$B/Parcel_Data_2021_Table/FeatureServer/0" buildings/assessor_roll_2024.geojson --no-geometry --page 2000 \
  --where "RollYear='2024' AND CENTER_LAT>=33.985 AND CENTER_LAT<=34.135 AND CENTER_LON>=-118.645 AND CENTER_LON<=-118.425" \
  --fields AIN,RollYear,UseType,UseCode,UseCodeDescChar1,UseCodeDescChar2,totBuildingDataLines,YearBuilt,SQFTmain,Units,CENTER_LAT,CENTER_LON
get "https://public.gis.lacounty.gov/public/rest/services/LACounty_Cache/LACounty_Parcel/MapServer/0" buildings/parcel_polygons.geojson --bbox $BBOX --page 1000 --fields AIN
get "https://services9.arcgis.com/tuaF829zGxPzrij9/arcgis/rest/services/LADOT_Traffic_Counts_Summary_20240204/FeatureServer/0" counts/ladot_summary_geocoded.geojson
get "https://caltrans-gis.dot.ca.gov/arcgis/rest/services/CHhighway/Traffic_AADT/FeatureServer/0" counts/caltrans_aadt_points.geojson --bbox $BBOX
