#!/bin/sh
# acs 5 year tables for 2019-2023 plus tiger 2023 tracts
# us public domain and no key needed
. "$(dirname "$0")/common.sh"
S="https://www2.census.gov/programs-surveys/acs/summary_file/2023/table-based-SF"
fetch "$S/data/5YRData/acsdt5y2023-b08201.dat" "$RAW/census/acsdt5y2023-b08201.dat"
fetch "$S/data/5YRData/acsdt5y2023-b18105.dat" "$RAW/census/acsdt5y2023-b18105.dat"
fetch "$S/documentation/ACS20235YR_Table_Shells.txt" "$RAW/census/ACS20235YR_Table_Shells.txt"
fetch "https://www2.census.gov/geo/tiger/TIGER2023/TRACT/tl_2023_06_tract.zip" "$RAW/census/tl_2023_06_tract.zip"
