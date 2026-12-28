# Predicted speeds

Research simulation • Synthetic population • Unsuitable for live evacuation decisions.

Mode: partial_hindcast. Lock c5da112875d0 (primary). Seeds 2000..2500, extended by the locked rule. No observed value was read.

Median Edie speed in mph (5th to 95th percentile over seeds). The spread shows model randomness only; it is not a calibrated confidence interval.

| Arm | P1 | P2 | P3 | P4 | P5 |
|---|---|---|---|---|---|
| A: ordinary traffic only | 36.1 (36.0 to 36.1) | 47.5 (47.1 to 47.9) | 35.3 (34.7 to 35.4) | 47.9 (47.9 to 48.0) | 30.5 (30.4 to 30.5) |
| B: evacuation triggered by orders only | 36.1 (36.0 to 36.1) | 47.5 (47.1 to 47.9) | 35.3 (34.7 to 35.4) | 47.9 (47.8 to 48.0) | 30.5 (27.0 to 30.5) |
| C: all cues | 35.9 (1.2 to 36.1) | 3.6 (3.1 to 8.0) | 11.4 (6.7 to 35.2) | 47.8 (0.0 to 48.0) | 30.3 (11.9 to 30.5) |
| N: normal day, no fire and no closures | 35.7 (35.7 to 35.8) | 47.6 (47.2 to 48.0) | 35.3 (34.6 to 35.4) | 47.9 (47.9 to 48.0) | 30.5 (30.4 to 30.5) |

## One assumption varied

| Case | P1 | P2 | P3 | P4 | P5 |
|---|---|---|---|---|---|
| C:ordinary_low: ordinary traffic x 0.75 | 35.9 (33.9 to 36.0) | 3.5 (3.4 to 6.4) | 11.8 (6.2 to 35.4) | 47.9 (45.4 to 47.9) | 30.4 (29.9 to 30.5) |
| C:ordinary_high: ordinary traffic x 1.25 | 0.4 (0.0 to 36.1) | 8.6 (0.4 to 46.9) | 34.0 (6.2 to 35.2) | 47.8 (0.0 to 49.9) | 30.2 (30.1 to 31.6) |
| C:capacity_low: road capacity x 0.8 | 0.3 (0.0 to 36.2) | 2.7 (0.0 to 46.6) | 35.1 (4.0 to 35.2) | 47.7 (0.0 to 48.0) | 30.2 (30.2 to 30.4) |
| C:capacity_high: road capacity x 1.2 (bounded by the flow relation) | 36.0 (0.0 to 36.1) | 3.8 (3.6 to 46.6) | 14.6 (7.4 to 35.2) | 47.9 (0.0 to 48.0) | 30.4 (29.0 to 30.6) |
| C:reach_low: cue reach x 0.5 | 36.0 (35.9 to 36.1) | 4.8 (3.5 to 12.2) | 25.3 (9.2 to 35.3) | 47.9 (45.4 to 48.0) | 30.4 (29.6 to 30.5) |
| C:slower: decision and preparation x 2 | 36.0 (35.9 to 36.1) | 4.5 (3.8 to 7.6) | 34.3 (11.5 to 35.3) | 47.9 (47.8 to 48.0) | 29.3 (12.3 to 30.4) |
| C:faster: decision and preparation x 0.5 | 17.9 (2.6 to 36.0) | 3.9 (0.0 to 11.5) | 15.4 (9.0 to 35.1) | 47.7 (0.0 to 47.9) | 30.4 (30.1 to 30.5) |
| C:recorded_cues: without the assumed smoke, door and social cues | 35.9 (35.7 to 36.0) | 3.7 (3.5 to 12.4) | 32.5 (13.1 to 35.3) | 47.9 (45.4 to 47.9) | 30.5 (23.4 to 30.5) |
| C:no_factor_closures: without the two partial closures of assumed strength | 35.8 (0.1 to 36.2) | 3.5 (3.3 to 10.8) | 9.8 (6.7 to 35.2) | 47.9 (0.0 to 48.0) | 30.4 (23.9 to 30.5) |
| C:even_signals: equal green for both phases | 5.9 (2.1 to 23.5) | 2.5 (0.0 to 46.3) | 10.2 (4.4 to 30.7) | 0.0 (0.0 to 49.9) | 30.2 (29.6 to 30.3) |
| C:all_exits: evacuees may leave on every side of the map | 36.0 (0.2 to 36.1) | 7.9 (4.0 to 47.1) | 32.7 (8.3 to 35.2) | 47.9 (47.7 to 48.3) | 30.5 (30.1 to 30.5) |

## Paired differences, same seeds

| Checkpoint | Arm C minus | Mean mph | 5th to 95th percentile | Seeds |
|---|---|---|---|---|
| P1 | A | -3.0 | -34.7 to 0.0 | 500 |
| P2 | A | -42.4 | -44.6 to -40.5 | 497 |
| P3 | A | -18.3 | -28.6 to 0.0 | 500 |
| P4 | A | -12.4 | -47.9 to 0.2 | 500 |
| P5 | A | -2.4 | -18.6 to 0.0 | 393 |
| P1 | B | -3.0 | -34.7 to 0.0 | 500 |
| P2 | B | -42.4 | -44.6 to -40.5 | 497 |
| P3 | B | -18.3 | -28.6 to 0.0 | 500 |
| P4 | B | -12.5 | -47.9 to 0.1 | 500 |
| P5 | B | -1.7 | -17.4 to 3.1 | 393 |
| P1 | N | -2.7 | -34.3 to 0.3 | 500 |
| P2 | N | -42.4 | -44.7 to -40.4 | 498 |
| P3 | N | -18.3 | -28.6 to 0.0 | 500 |
| P4 | N | -12.6 | -48.0 to 0.1 | 499 |
| P5 | N | -2.4 | -18.6 to 0.0 | 393 |

## Trips by the horizon

| Arm | Residents across an exit (of at risk) | Resident cars started | Ordinary vehicles arrived (of entered or waiting) |
|---|---|---|---|
| A | 0.0 of 12315 | 0.0 | 153573.0 of 170020.5 |
| B | 5244.0 of 12315 | 4114.0 | 145044.5 of 170020.5 |
| C | 6979.5 of 12315 | 6144.0 | 127782.5 of 170020.5 |
| N | 0.0 of 12315 | 0.0 | 162887.0 of 177879.0 |

Extended to 54000 s: median 7014.5 of 12315 residents across an exit; 0 of 20 runs cleared every car. No ordinary traffic enters after the main horizon.

## Checkpoints

- P1: Sunset Blvd EB at Temescal Canyon Rd, 2025-01-07T11:45:00-08:00. Proxy, confidence medium. Eastbound carriageway of Sunset reaches its own signal node at Temescal Canyon Rd. [target length reached] stated node chain (an independent walk agrees)
- P2: Temescal Canyon Rd SB at CA-1, 2025-01-07T12:00:00-08:00. Proxy, confidence medium. Temescal Canyon Rd southbound ends at its signal on CA-1; undivided OSM way driven forward. [target length reached] stated node chain (an independent walk agrees)
- P3: Sunset Blvd EB at Allenford Ave, 2025-01-07T12:15:00-08:00. Proxy, confidence medium. Undivided Sunset Blvd approached from the west, ending at the Allenford Ave signal. [target length reached] stated node chain (an independent walk agrees)
- P4: CA-1 SB at Temescal Canyon Rd, 2025-01-07T13:00:00-08:00. Proxy, confidence medium. CA-1 approached from the north-west (Castellammare side), towards Santa Monica, ending at the Temescal signal. [target length reached] stated node chain (an independent walk agrees)
- P5: Entrada Dr NB at San Vicente Blvd, 2025-01-07T13:00:00-08:00. Proxy, confidence low. In OSM Entrada Dr becomes 7th Street at Adelaide Dr, about 120 m before San Vicente Blvd; no node joins the two names. The proxy crosses that name change on one continuous carriageway. Signed NB, but the last stretch after the hairpin runs roughly south-east. [target length reached] stated node chain (NOT confirmed by the independent walk)

## Missing evidence

- GAP-01: MISSING: Geometry and length of TMCs 106+12327, 106-31229, 106+12329, 106-06057, 106+16338. 250 m proxy, with 150 m and 400 m reported separately
- GAP-02: MISSING: Whether 11:45 etc. mark bin start, end or a snapshot, and how probes were aggregated. Primary [t, t+900 s); preceding and centred bins as secondary
- GAP-03: MISSING: Hourly counts on Sunset, Temescal, Entrada and Palisades Dr. Low/base/high demand assumptions; result exploratory
- GAP-04: MISSING: Detector hourly data; also any 2024-12-03 comparison day. Low/base/high demand assumptions; result exploratory
- GAP-05: MISSING: Any fire perimeter observed before 14:11 PST. Real warnings plus labelled hypothetical disruptions, and a no-disruption control
- GAP-06: MISSING: End time of every disruption; completion of requested closures; lane layout and capacity effect. Scenario assumptions with IDs, run as sensitivity
- GAP-07: MISSING: Signal timing plans, and when signals lost power or were overridden by officers. Assumed effective green with bounds
- GAP-08: MISSING: Who received or read each alert, and NotifyLA and Nixle subscriber numbers. Cue diffusion assumption
- GAP-09: MISSING: Place and time of door knocks, observed smoke and social contact, except for a few log entries. Arm C cue assumptions, clearly labelled
- GAP-10: MISSING: Named City evacuation zones in use on the morning of 2025-01-07. Alert overlay cells
- GAP-11: MISSING: UCLA evacuation survey brief. Leave out, or sensitivity only
- GAP-12: MISSING: Care-home residents, pupils, workers and visitors in the area at 10:30 on a Tuesday. Explicit scenario assumption
- GAP-13: MISSING: Pre-fire parcel polygons; units on 1209 residential lots with no recorded count. Scale to ACS household totals per tract
- GAP-14: MISSING: counts.csv (hourly counts) was not created. counts_aadt.csv and baseline_trip_starts.csv
