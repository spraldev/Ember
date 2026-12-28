#!/bin/sh
# traffic counts from before the fire
# caltrans 2022 workbooks and the ladot summary table
. "$(dirname "$0")/common.sh"
C="https://dot.ca.gov/-/media/dot-media/programs/traffic-operations/documents/census"
fetch "$C/2022/2022-traffic-volumes-ca-v2.xlsx" "$RAW/counts/caltrans_2022_aadt.xlsx"
fetch "$C/2022/2022-peak-hours-ca.xlsx" "$RAW/counts/caltrans_2022_peak.xlsx"
fetch 'https://data.lacity.org/resource/94wu-3ps3.csv?$limit=50000' "$RAW/counts/ladot_summary_2020.csv"
