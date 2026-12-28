# Comparison with public speed callouts

Research simulation • Synthetic population • Unsuitable for live evacuation decisions.

**Result: not enough points or runs to judge.** Lock status: primary. Evidence: known retrospective benchmarks, selected for congestion; proxy segments, not exact TMC matches; not blind validation.

- only 4 of 5 points scored
- P5: 393 of 500 runs valid, below 95%

Targets are this project's own: all 5 points, mean absolute error of arm C at most 5 mph and below arms A and B, worst error at most 10 mph.

| Arm | Window | Extent m | Points | MAE mph | RMSE mph | Bias mph | Worst mph (point) |
|---|---|---|---|---|---|---|---|
| A | Following | 250 | 5 of 5 | 29.9 | 30.3 | 29.9 | 36.5 (P2) |
| B | Following | 250 | 5 of 5 | 29.8 | 30.3 | 29.8 | 36.5 (P2) |
| C | Following | 250 | 4 of 5 | 18.1 | 23.0 | 14.4 | 35.8 (P4) |
| N | Following | 250 | 5 of 5 | 29.8 | 30.3 | 29.8 | 36.6 (P2) |
| constant 10 mph | Following | 250 | 5 of 5 | 1.6 | 1.9 | 0.4 | 3.0 (P5) |

The constant 10 mph row is informed by how these points were chosen. It is a diagnostic, not a forecast.

## Points

| Point | Place | Observed mph | Arm | Median mph | 5th to 95th percentile | Error mph | Valid runs | Designation |
|---|---|---|---|---|---|---|---|---|
| P1 | Sunset Blvd EB at Temescal Canyon Rd, 2025-01-07T11:45:00-08:00 | 8.0 | A | 36.1 | 36.0 to 36.1 | +28.1 | 500 of 500 | Proxy |
| P2 | Temescal Canyon Rd SB at CA-1, 2025-01-07T12:00:00-08:00 | 11.0 | A | 47.5 | 47.1 to 47.9 | +36.5 | 497 of 500 | Proxy |
| P3 | Sunset Blvd EB at Allenford Ave, 2025-01-07T12:15:00-08:00 | 10.0 | A | 35.3 | 34.7 to 35.4 | +25.3 | 500 of 500 | Proxy |
| P4 | CA-1 SB at Temescal Canyon Rd, 2025-01-07T13:00:00-08:00 | 12.0 | A | 47.9 | 47.9 to 48.0 | +35.9 | 500 of 500 | Proxy |
| P5 | Entrada Dr NB at San Vicente Blvd, 2025-01-07T13:00:00-08:00 | 7.0 | A | 30.5 | 30.4 to 30.5 | +23.5 | 498 of 500 | Proxy |
| P1 | Sunset Blvd EB at Temescal Canyon Rd, 2025-01-07T11:45:00-08:00 | 8.0 | B | 36.1 | 36.0 to 36.1 | +28.1 | 500 of 500 | Proxy |
| P2 | Temescal Canyon Rd SB at CA-1, 2025-01-07T12:00:00-08:00 | 11.0 | B | 47.5 | 47.1 to 47.9 | +36.5 | 497 of 500 | Proxy |
| P3 | Sunset Blvd EB at Allenford Ave, 2025-01-07T12:15:00-08:00 | 10.0 | B | 35.3 | 34.7 to 35.4 | +25.3 | 500 of 500 | Proxy |
| P4 | CA-1 SB at Temescal Canyon Rd, 2025-01-07T13:00:00-08:00 | 12.0 | B | 47.9 | 47.8 to 48.0 | +35.9 | 500 of 500 | Proxy |
| P5 | Entrada Dr NB at San Vicente Blvd, 2025-01-07T13:00:00-08:00 | 7.0 | B | 30.5 | 27.0 to 30.5 | +23.5 | 498 of 500 | Proxy |
| P1 | Sunset Blvd EB at Temescal Canyon Rd, 2025-01-07T11:45:00-08:00 | 8.0 | C | 35.9 | 1.2 to 36.1 | +27.9 | 500 of 500 | Proxy |
| P2 | Temescal Canyon Rd SB at CA-1, 2025-01-07T12:00:00-08:00 | 11.0 | C | 3.6 | 3.1 to 8.0 | -7.4 | 500 of 500 | Proxy |
| P3 | Sunset Blvd EB at Allenford Ave, 2025-01-07T12:15:00-08:00 | 10.0 | C | 11.4 | 6.7 to 35.2 | +1.4 | 500 of 500 | Proxy |
| P4 | CA-1 SB at Temescal Canyon Rd, 2025-01-07T13:00:00-08:00 | 12.0 | C | 47.8 | 0.0 to 48.0 | +35.8 | 500 of 500 | Proxy |
| P5 | Entrada Dr NB at San Vicente Blvd, 2025-01-07T13:00:00-08:00 | 7.0 | C | 30.3 | 11.9 to 30.5 | 393 of 500 runs valid, below 95% | 393 of 500 | Proxy |
| P1 | Sunset Blvd EB at Temescal Canyon Rd, 2025-01-07T11:45:00-08:00 | 8.0 | N | 35.7 | 35.7 to 35.8 | +27.7 | 500 of 500 | Proxy |
| P2 | Temescal Canyon Rd SB at CA-1, 2025-01-07T12:00:00-08:00 | 11.0 | N | 47.6 | 47.2 to 48.0 | +36.6 | 498 of 500 | Proxy |
| P3 | Sunset Blvd EB at Allenford Ave, 2025-01-07T12:15:00-08:00 | 10.0 | N | 35.3 | 34.6 to 35.4 | +25.3 | 500 of 500 | Proxy |
| P4 | CA-1 SB at Temescal Canyon Rd, 2025-01-07T13:00:00-08:00 | 12.0 | N | 47.9 | 47.9 to 48.0 | +35.9 | 499 of 500 | Proxy |
| P5 | Entrada Dr NB at San Vicente Blvd, 2025-01-07T13:00:00-08:00 | 7.0 | N | 30.5 | 30.4 to 30.5 | +23.5 | 498 of 500 | Proxy |

## Other windows, extents and assumptions

Reported for transparency. None of them was used to choose anything.

| Arm | Window | Extent m | Points | MAE mph | RMSE mph | Bias mph | Worst mph (point) |
|---|---|---|---|---|---|---|---|
| A | Following | 150 | 5 of 5 | 30.2 | 30.7 | 30.2 | 37.4 (P2) |
| A | Following | 400 | 5 of 5 | 29.4 | 29.7 | 29.4 | 35.3 (P2) |
| A | Preceding | 150 | 5 of 5 | 30.3 | 30.8 | 30.3 | 37.5 (P2) |
| A | Preceding | 250 | 5 of 5 | 29.8 | 30.3 | 29.8 | 36.5 (P2) |
| A | Preceding | 400 | 5 of 5 | 29.4 | 29.8 | 29.4 | 35.3 (P2) |
| A | Centred | 150 | 5 of 5 | 30.3 | 30.8 | 30.3 | 37.5 (P2) |
| A | Centred | 250 | 5 of 5 | 29.8 | 30.3 | 29.8 | 36.6 (P2) |
| A | Centred | 400 | 5 of 5 | 29.4 | 29.8 | 29.4 | 35.3 (P2) |
| B | Following | 150 | 5 of 5 | 30.2 | 30.7 | 30.2 | 37.4 (P2) |
| B | Following | 400 | 5 of 5 | 29.4 | 29.7 | 29.4 | 35.3 (P2) |
| B | Preceding | 150 | 5 of 5 | 30.2 | 30.7 | 30.2 | 37.5 (P2) |
| B | Preceding | 250 | 5 of 5 | 29.8 | 30.3 | 29.8 | 36.5 (P2) |
| B | Preceding | 400 | 5 of 5 | 29.4 | 29.8 | 29.4 | 35.3 (P2) |
| B | Centred | 150 | 5 of 5 | 30.2 | 30.7 | 30.2 | 37.5 (P2) |
| B | Centred | 250 | 5 of 5 | 29.8 | 30.3 | 29.8 | 36.6 (P2) |
| B | Centred | 400 | 5 of 5 | 29.4 | 29.8 | 29.4 | 35.3 (P2) |
| C | Following | 150 | 3 of 5 | 11.4 | 16.2 | 7.1 | 27.4 (P1) |
| C | Following | 400 | 4 of 5 | 17.9 | 22.2 | 13.7 | 34.3 (P4) |
| C | Preceding | 150 | 3 of 5 | 12.6 | 16.5 | 8.3 | 27.5 (P1) |
| C | Preceding | 250 | 4 of 5 | 19.2 | 23.2 | 15.4 | 35.9 (P4) |
| C | Preceding | 400 | 4 of 5 | 19.5 | 22.7 | 15.4 | 34.3 (P4) |
| C | Centred | 150 | 3 of 5 | 11.3 | 16.3 | 7.0 | 27.4 (P1) |
| C | Centred | 250 | 4 of 5 | 18.1 | 23.0 | 14.3 | 35.9 (P4) |
| C | Centred | 400 | 4 of 5 | 17.9 | 22.3 | 13.8 | 34.3 (P4) |
| N | Following | 150 | 5 of 5 | 30.3 | 30.8 | 30.3 | 37.5 (P2) |
| N | Following | 400 | 5 of 5 | 29.4 | 29.8 | 29.4 | 35.3 (P2) |
| N | Preceding | 150 | 5 of 5 | 30.3 | 30.8 | 30.3 | 37.5 (P2) |
| N | Preceding | 250 | 5 of 5 | 29.8 | 30.3 | 29.8 | 36.6 (P2) |
| N | Preceding | 400 | 5 of 5 | 29.4 | 29.8 | 29.4 | 35.3 (P2) |
| N | Centred | 150 | 5 of 5 | 30.3 | 30.8 | 30.3 | 37.6 (P2) |
| N | Centred | 250 | 5 of 5 | 29.8 | 30.3 | 29.8 | 36.7 (P2) |
| N | Centred | 400 | 5 of 5 | 29.4 | 29.8 | 29.4 | 35.3 (P2) |
| C:ordinary_low | Following | 250 | 5 of 5 | 19.3 | 23.1 | 16.3 | 35.9 (P4) |
| C:ordinary_high | Following | 250 | 4 of 5 | 17.5 | 21.9 | 12.5 | 35.8 (P4) |
| C:capacity_low | Following | 250 | 4 of 5 | 19.2 | 22.5 | 11.2 | 35.7 (P4) |
| C:capacity_high | Following | 250 | 4 of 5 | 18.9 | 23.2 | 15.3 | 35.9 (P4) |
| C:reach_low | Following | 250 | 5 of 5 | 21.8 | 24.0 | 19.3 | 35.9 (P4) |
| C:slower | Following | 250 | 5 of 5 | 23.4 | 25.3 | 20.8 | 35.9 (P4) |
| C:faster | Following | 250 | 3 of 5 | 7.5 | 7.7 | 2.7 | 9.9 (P1) |
| C:recorded_cues | Following | 250 | 5 of 5 | 23.4 | 25.2 | 20.5 | 35.9 (P4) |
| C:no_factor_closures | Following | 250 | 4 of 5 | 17.8 | 23.0 | 14.0 | 35.9 (P4) |
| C:even_signals | Following | 250 | 4 of 5 | 5.7 | 7.4 | -5.6 | 12.0 (P4) |
| C:all_exits | Following | 250 | 5 of 5 | 22.6 | 25.1 | 21.4 | 35.9 (P4) |
