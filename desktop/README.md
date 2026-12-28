# Ember, desktop app

A native app (Tauri 2, Rust) that simulates a wildfire evacuation in any town. Search for a place, and the app downloads its streets, houses, terrain and land cover, then runs the simulation on your own computer.

It is a research simulation with a synthetic population. Never use it for live evacuation decisions.

## Run and build

You need Rust, Node and the Xcode command line tools.

```sh
cd desktop
npm install
npm run dev      # run it
npm run build    # app and disk image in src-tauri/target/release/bundle/
```

```sh
cd desktop/src-tauri
cargo test --release   # needs no network
cargo run --release --example strategies -- 0,1,3,9 0-39                # routing strategies on paired seeds
cargo run --release --example exercise -- town town.toml '{"seed":7}'   # the town as a file for `lco simulate`
cargo run --release --example place -- 39.7596 -121.6219 8 Paradise   # inspect a place
```

```sh
cargo build --release --example bridge && node --test ../ui-tests/*.test.mjs   # from desktop/src-tauri
```

⌘+ and ⌘− change the text size.

## How it works

| Part | What it does |
| --- | --- |
| `ui/` | The pages. They draw; they do not compute results. |
| `src-tauri/src/fetch.rs` | Place search and downloads |
| `src-tauri/src/place.rs` | Turns a downloaded map into streets, exits, homes, public buildings and burnable land |
| `src-tauri/src/town.rs` | Turns a place and the settings into a scenario for the engine |
| `src-tauri/src/studio.rs` | The operations the pages call |
| `src-tauri/src/exercise.rs` | The two example scenarios, from the same files as the command line |
| `src-tauri/src/guidance.rs` | Which exit each part of town is sent to |
| `src-tauri/src/awake.rs` | Keeps macOS from slowing the app down while it computes something you asked for |
| `ui/explain.js` | Turns proofs and limits into words. Has no numbers of its own |
| `ui-tests/` | The real pages, run in Node against the real engine |
| `../crates/` | The engine, used as it is: fire spread, traffic, people, vans, bounds, plan search |

Downloaded places are saved in the app's data folder and work offline. Maps of Altadena and other California towns come with the app, so those need no download.

Each included area opens with a fire placed by the same rule as for any other place, in open country near many homes. It is named after the nearest canyon, peak or creek on the map. These are planning scenarios and do not reconstruct past fires. `cargo run --release --example place -- bundle malibu` in `src-tauri` renews one map, `-- index` then writes the list.

## Where the data comes from

| Data | Source | When |
| --- | --- | --- |
| Place search | Nominatim (OpenStreetMap) | When you search |
| Streets, buildings, land cover, schools, care homes | OpenStreetMap through Overpass | When you add a place |
| Elevation | Terrain Tiles on AWS | When you add a place |

The app sends these servers the text you search for and the area you pick, and nothing else. OpenStreetMap data is © OpenStreetMap contributors, under the ODbL. Keep that credit on the map and in reports.

## What is real and what is assumed

Real, as far as OpenStreetMap is complete: street layout, names, one-way streets, turn restrictions, buildings, terrain, water and land cover.

Assumed:

- **People.** Residents are synthetic, in households of one to five in a fixed pattern, not from census data. They are spread over the mapped homes. Where no homes are mapped, they are placed along the streets. "Model information" (the i in the header) gives the numbers for the place on screen.
- **Lanes and speeds** come from the map's tags. Where a tag is missing, a typical value for that kind of road is used.
- **Fire.** The engine's experimental spread model with example rates, not calibrated to any real fire.
- **Missing sites.** If the map has no care home, school or shelter, a stand-in is placed.
- **Fleet, costs and project effects** are examples to edit.
- **Local time** outside California follows the longitude, without daylight saving.

## Known limits

- An area is 5 to 14 km wide. Smoke, spotting beyond the embers you add, and traffic outside the area are not simulated.
- Disruptions take effect on whole minutes, and those in the same minute are applied together. The engine keeps no checkpoint at the first second of a branched run, so branching it again there would replay the past under the changed conditions.
- The plan search ranks bundles on two random seeds and then checks the best one on four others. The ranking is provisional, and "best found" is not a proof that nothing is better.
- Project effects from four runs are marked preliminary. "Check with 40 paired runs" gives a mean with a 95% interval, and the runs can be saved as CSV.
- Results are kept in memory only, one per page, and only for the settings they were computed from. Nothing computed earlier is loaded from disk.
- Cars that block each other in a circle never get free. Routing advice that crosses streams can cause this; the app counts such runs.
