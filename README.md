# Ember

A desktop app that simulates a wildfire evacuation of a town and shows what a car count hides: who is still waiting when the last car has left. It follows every person, car, van and bus, proves how many riders a shared fleet can serve, and compares plans on the same random draws. The engine is written in Rust; the same code runs behind the app and the command line.

**Research simulation. Synthetic population. Unsuitable for live evacuation decisions.**

## Start the app

Built and tested on macOS 15.6 with Apple silicon. The app is not signed, so macOS may refuse a copy you downloaded; building it yourself avoids that. Windows, Linux and Intel Macs are untested.

You need [Rust](https://rustup.rs), Node 22 and the Xcode command line tools. The first build downloads its packages; after that everything works without a network.

```sh
cd desktop
npm install
npm run build -- --bundles app
open "src-tauri/target/release/bundle/macos/Ember.app"
```

The Scenario page has three exercises:

| | Exercise | What it shows |
|---|---|---|
| A | Every car left. Who is waiting? | 10 of 10 cars get out in both versions. Without a van 20 of 24 people do; one staffed van brings the other four. |
| B | Three plans, one fleet | Three care homes each have a van plan that works alone. Together, at most 8 of 12 riders can be served. The app proves it, and shows that two more vans with drivers are enough and that drivers alone change nothing. |
| C | Town planning | 30,611 invented people on the real streets of Altadena, California. Change the fire, fleet and projects; follow one household through two plans; see what limits a late order. |

A and B are fictional. C uses real streets, but its people, fleet, costs and fire are made up, and it is not a reconstruction of the 2025 Eaton fire. You can add other towns while online.

## Check it

One command recomputes all three exercises offline, recounts the results from the raw files, compares the app with the command line, and makes sure damaged results are noticed. It needs Python 3.11 and takes under a minute after the build:

```sh
scripts/acceptance.py
```

**Compared with a real fire, the engine fails so far.** Against five public speed readings from the 2025 Palisades fire, the locked prediction misses by 18.1 mph on average over the four points that could be scored. Always guessing 10 mph misses by 1.6. The three exercises make no such claim.

## Where things are

How the app works, where its data come from and what is assumed is in [desktop/README.md](desktop/README.md). The engine is in `crates/`, and the small example towns are in `scenarios/`.

## Known limits

- Nothing here is calibrated to a real evacuation. Differences between plans are properties of the model.
- Cars that block each other in a circle never get free, and merging traffic loses no capacity. Compared with SUMO, clearance behind a merge is too fast.
- The vehicle bound is an upper limit: it can rule a plan out, never show that it works.
- The fire is an experimental spread model with example rates.

## Use as a library

```toml
lco-engine = { path = "crates/engine" }
```

```rust
use lco_engine::{Engine, api::*};

let engine = Engine::new(EngineConfig::default());
let sc = engine.load_dataset(&DatasetSource::Mock { name: "no-ride".into() })?;
let run = engine.start_run(&StartRun { scenario: sc.handle, seed: Some(7), paused: false,
    frame_interval_s: None, trace: Default::default(), checkpoint_every_s: None })?;
let events = engine.subscribe(&run.run)?;   // bounded; runs compute on worker threads
```

`lco-engine` has no Tauri dependency. TypeScript types are in `bindings/`, sample responses in `mocks/`. Batch functions for the historical protocol (`historical`, `evidence`, `report`) are Rust-only and not part of the frontend contract.

## Command line

Build it with `cargo build --release --locked -p lco-cli`. `lco` only calls the library. `lco help` lists all commands.

```sh
L=target/release/lco
$L simulate scenarios/no-ride.toml --seed 7 --out runs/no-ride
$L branch runs/no-ride --at-s 300 --patch scenarios/branch.toml --out runs/branch
$L conflicts scenarios/shared-vans.toml --exact --out runs/conflict
$L bound scenarios/cut.toml --verify --out runs/cut
$L compare scenarios/shared-vans.toml --plans base,repair --seeds 0..100 --out runs/pair
$L stress scenarios/compound.toml --max-order 3 --out runs/stress
$L optimize scenarios/shared-vans.toml --budget 2 --out runs/plan
```

Outputs appear complete or not at all, and existing directories are never overwritten. Exit codes: 0 success (a scientific miss is a success), 2 usage, 3 invalid input, 4 unsupported schema, 5 not found, 6 already exists, 7 stale lock, 8 corrupt data, 9 missing data, 10 budget exceeded, 11 cancelled, 12 I/O, 13 wrong state, 14 incomplete.

## Checks

```sh
scripts/acceptance.py              # the three exercises, app against command line, damaged results
scripts/demo-offline.sh            # every synthetic command-line result
cargo test --release --locked --manifest-path desktop/src-tauri/Cargo.toml
cargo build --release --locked --manifest-path desktop/src-tauri/Cargo.toml --example bridge
node --test desktop/ui-tests/*.test.mjs      # the app's real pages against the real engine
scripts/test-parallel.sh           # same tests as `cargo test --workspace`, side by side
scripts/check-test-matrix.sh       # the matrix matches the source and recorded outcomes
scripts/check-bindings.sh          # TypeScript types, samples and replay decoder (deno or node)
scripts/mutants.py                 # seeds known bugs; the tests must catch each
scripts/coverage.py                # per module; needs `rustup component add llvm-tools`
scripts/sumo/compare.py            # against Eclipse SUMO, if installed
scripts/bench.py                   # speed and memory on this machine
scripts/verify-historical.sh       # Palisades evidence, on the archived sources of revision 1
LCO_FUZZ_CASES=20000 cargo test --release -p lco-engine --test fuzz
```

## Licences

- **This code:** MIT or Apache-2.0 is proposed and awaits the owner's decision. Until licence files are added, no licence is granted.
- **Maps:** © OpenStreetMap contributors, [ODbL 1.0](https://www.openstreetmap.org/copyright). Terrain: Terrain Tiles by Mapzen, from public elevation data. See [desktop/src-tauri/NOTICE.txt](desktop/src-tauri/NOTICE.txt).
- **Rust packages in the app:** [desktop/src-tauri/THIRD-PARTY-LICENSES.txt](desktop/src-tauri/THIRD-PARTY-LICENSES.txt), written by `scripts/third-party.py` and bundled with the app.
# Ember
