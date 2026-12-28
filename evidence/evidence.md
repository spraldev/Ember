# Evidence

Research simulation • Synthetic population • Unsuitable for live evacuation decisions.

## 1. Historical test

[HISTORICAL COMPARISON, partial_hindcast] Predictions ac3d35fd6780a727313edce1f7ae4c89bdd8f9c63e1a67caeb8276e07fa4d3ed
were fixed under lock c5da112875d073106ace9b461c857bf21f6773f96da6b906ec1eceb3fbefe8f0 (primary)
before they were compared with five public speed callouts of 7 January 2025.

Evidence class: known retrospective benchmarks, selected for congestion; proxy segments, not exact TMC matches; not blind validation.
Window [t, t + 900 s), last 250 m of each approach. Speeds in mph, median over seeds with the 5th to 95th percentile. The spread is model randomness, not a confidence interval.

| Point | Observed | Ordinary traffic (A) | Orders only (B) | All cues (C) | C minus observed |
|---|---:|---:|---:|---:|---:|
| P1 11:45 Sunset Blvd EB at Temescal Canyon Rd | 8.0 | 36.1 (36.0 to 36.1) | 36.1 (36.0 to 36.1) | 35.9 (1.2 to 36.1) | +27.9 |
| P2 12:00 Temescal Canyon Rd SB at CA-1 | 11.0 | 47.5 (47.1 to 47.9) | 47.5 (47.1 to 47.9) | 3.6 (3.1 to 8.0) | -7.4 |
| P3 12:15 Sunset Blvd EB at Allenford Ave | 10.0 | 35.3 (34.7 to 35.4) | 35.3 (34.7 to 35.4) | 11.4 (6.7 to 35.2) | +1.4 |
| P4 13:00 CA-1 SB at Temescal Canyon Rd | 12.0 | 47.9 (47.9 to 48.0) | 47.9 (47.8 to 48.0) | 47.8 (0.0 to 48.0) | +35.8 |
| P5 13:00 Entrada Dr NB at San Vicente Blvd | 7.0 | 30.5 (30.4 to 30.5) | 30.5 (27.0 to 30.5) | 30.3 (11.9 to 30.5) | 393 of 500 runs valid, below 95% |

| | Points | Mean absolute error | Worst error |
|---|---:|---:|---:|
| A | 5 of 5 | 29.9 | 36.5 (P2) |
| B | 5 of 5 | 29.8 | 36.5 (P2) |
| C | 4 of 5 | 18.1 | 35.8 (P4) |
| N | 5 of 5 | 29.8 | 36.6 (P2) |
| constant 10 mph | 5 of 5 | 1.6 | 3.0 (P5) |

**There were not enough valid points to judge.**
- only 4 of 5 points scored
- P5: 393 of 500 runs valid, below 95%

Largest miss: P4, 35.8 mph. Inputs that could explain misses and are missing or assumed: people at home and visitors, ordinary traffic by hour, signal timing, reach of smoke and word of mouth, extent of closures, and the true length of the measured segments.

Warnings and orders differ here: P1 (11:45) and P2 (12:00) precede the first Los Angeles City order alert at 12:07, so arm B cannot explain them through evacuation.

## 2. Controlled proof

[ANALYTICAL, SYNTHETIC] Three fictional care facilities, each with a plan that works. Four shared vans, two places each, time for one trip before the deadline: 4 x 2 x 1 = 8 places for 12 riders. This shows what the solver proves under stated constraints. It says nothing about real providers.

| Facilities together | Riders | Served at most |
|---|---:|---:|
| site-A | 4 | 4 |
| site-B | 4 | 4 |
| site-C | 4 | 4 |
| site-A + site-B | 8 | 8 |
| site-A + site-C | 8 | 8 |
| site-B + site-C | 8 | 8 |
| site-A + site-B + site-C | 12 | 8 |

Left behind in the best joint schedule: req-A3, req-A4, req-C1, req-C4

Best joint schedule:

- van-1 with driver-1: starts at 0 s, collects req-A1 and req-A2, done at 720 s
- van-2 with driver-2: starts at 0 s, collects req-B1 and req-B2, done at 720 s
- van-3 with driver-3: starts at 0 s, collects req-B3 and req-B4, done at 720 s
- van-4 with driver-4: starts at 0 s, collects req-C2 and req-C3, done at 720 s

Repairs, each solved again:

- remove destination place limits: 8 of 12 served
- add 1 qualified driver(s), no vehicles: 8 of 12 served
- add 1 staffed vehicle(s) of the first type: 10 of 12 served
- add 2 staffed vehicle(s) of the first type: 12 of 12 served, resolved

## 3. Human accounting

[COUNTERFACTUAL, SYNTHETIC] The same fictional town and seed twice. At second 60 the second run gains one staffed four-seat van.

| | No van | One van |
|---|---:|---:|
| Resident cars across the boundary | 10 of 10 | 10 of 10 |
| People accepted at a receiving site | 20 of 24 | 24 of 24 |
| Last resident car across | 809 s | 809 s |
| Last person accepted | never | 869 s |

resident-1, No van:

- 0 s: at origin (start)
- 0 s: waiting (ready)
- 1800 s: unresolved (no ride available)

resident-1, One van:

- 0 s: at origin (start)
- 0 s: waiting (ready)
- 112 s: boarding (boarded)
- 172 s: traveling (departed)
- 341 s: unloading (arrived at site)
- 401 s: accepted (unloaded)

The car count is complete in both runs. Only the count of people shows who was left.
