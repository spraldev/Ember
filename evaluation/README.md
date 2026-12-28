# Evaluation targets (scorer side only)

`palisades.csv` holds the five public speed callouts. Nothing under `crates/` that builds, configures or runs a simulation may read this directory. The simulator side reads `data/palisades/observation_registry.csv`, which has no speeds.

These are known retrospective benchmarks. They were chosen by the presenters because traffic was slow there, they are correlated, and they are printed in the project brief. They are not a blind test.

## Checked against the slides

Source: RITIS User Group slides, 6 February 2025, `data/palisades/raw/ritis/slides.pdf`. Pages 49, 50, 52, 53 and 54 were rendered and read by eye (AI-assisted; no human has reviewed the reading).

| ID | Slide | Time, road, cross street, direction, speed | TMC code with sign | Free-flow mph | Congestion |
|---|---|---|---|---|---|
| P1 | 49 | matches the brief | 106+12327 matches | 34 | 25.8% |
| P2 | 50 | matches | 106-31229 matches | 37 | 29.8% |
| P3 | 52 | matches | 106+12329 matches | 34 | 30.8% |
| P4 | 53 | matches | 106-06057 matches | 45 | 28.3% |
| P5 | 54 | matches | 106+16338 matches | 24 | 29.4% |

No value differs from the brief. Slide headlines use other direction wording for P3 ("NE-bound") and P4 ("SE-bound"); the popups agree with the brief. P5's headline names the "W. Channel / Entrada corridor to Santa Monica".

## Stated on the slides

- The player reads "at 15 minute intervals" and "Using INRIX TMC data".
- Slide 55: west Sunset "stopped reporting data at 3:15 p.m."; grey "usually indicates no flow / closed hwy".

## Not stated anywhere in the 136 pages

- Whether a time marks the start, the end or the middle of its interval.
- How probe readings were averaged, how many probes there were, or whether gaps were filled.
- The shape or length of any TMC.

The brief's default therefore applies: primary window [t, t + 900 s), with preceding and centred windows reported separately.

## Inferred, not observed

- **Displayed speeds look truncated, not rounded.** Congestion times free-flow gives about 8.8 for P1 (shown 8) and 12.7 for P4 (shown 12). A one-sided error of up to 1 mph is plausible. Do not adjust the targets.
- **The TMCs look much longer than 250 m.** Colours are uniform along whole corridors on the maps. A 250 m proxy at the junction may be slower or faster than the segment average, so a proxy match is not a TMC match.

## The 15:15 gap on west Sunset

The value is missing, not zero. The two sources give different reasons: the slides suggest no flow or a closed road, while the INRIX article says speeds were too slow. Do not score it.

## Independence

The [INRIX article](https://inrix.com/blog/learning-from-the-palisades-fire-how-data-can-save-lives-in-the-next-evacuation/) repeats P1, P2, P4 and P5 from the same analysis. Count the two once. It also prints incident-day volumes and exit shares, which must not reach the model. The same applies to the incident-day column of FSRI Phase Two, Table 3.11.1.
