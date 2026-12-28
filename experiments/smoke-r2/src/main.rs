//! EXPLORATORY. What do the corrected windows change, and what do the corrected inputs change?
//!
//! Every simulation carries two sets of passive detectors: the windows as first locked and the
//! windows as compiled now. Detectors never touch traffic, so within one run their difference is
//! the measurement alone; between scenarios, read with the same windows, it is behaviour alone.
//! All scenarios are arm C (all cues), which is the scenario as compiled. No published speed is
//! read, compared or needed here.
//!
//! Usage: smoke-r2 FIRST_SEED END_SEED OLD_WINDOWS.json NEW_WINDOWS.json NAME=SCENARIO.toml...
//! In the stored CSV, `revision1` is compiled/palisades, `revision2` is compiled/palisades-r2, and
//! `local-cues-only` is the latter compiled with `unknown_units = "leave_out"`.
//! Prints one CSV row per scenario, seed, window set and checkpoint: 250 m, [t, t + 900 s).

use lco_core::Scenario;
use lco_core::error::Result;
use lco_sim::DetectorSpec;
use lco_sim::experiments::{Control, SeedRange, detector_runs};
use std::path::Path;

fn windows(file: &str, set: &'static str, det: &mut Vec<DetectorSpec>, key: &mut Vec<(String, &'static str, usize)>) {
    let w: serde_json::Value = serde_json::from_slice(&std::fs::read(file).expect("windows")).expect("JSON");
    for c in w.as_array().expect("checkpoints") {
        let id = c["id"].as_str().expect("id").to_string();
        let m = |p: &serde_json::Value, k: &str| p[k].as_f64().expect("metres");
        let pieces = c["windows"]["250"]["pieces"].as_array().expect("pieces");
        let spans = pieces.iter().map(|p| (p["edge"].as_str().expect("edge").into(), m(p, "from_m"), m(p, "to_m"))).collect();
        det.push(DetectorSpec { id: format!("{id}-{set}"), spans });
        key.push((id, set, usize::try_from(c["t_s"].as_i64().expect("time") / 450).expect("after the epoch")));
    }
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let seed = |i: usize| a[i].parse::<u64>().expect("seed");
    let seeds = SeedRange::new(seed(0), seed(1))?;
    let (mut det, mut key) = (vec![], vec![]);
    windows(&a[2], "old", &mut det, &mut key);
    windows(&a[3], "new", &mut det, &mut key);
    println!("inputs,seed,windows,checkpoint,distance_m,vehicle_s,mph,persons_crossed,persons_total,civilian_cars");
    for x in &a[4..] {
        let (name, file) = x.split_once('=').expect("NAME=SCENARIO.toml");
        let sc = Scenario::load(Path::new(file))?;
        for (s, (sum, bins)) in (seeds.start..).zip(detector_runs(&sc, &det, seeds, Control::none())?) {
            for (d, (id, set, k)) in key.iter().enumerate() {
                let e = bins[d][*k].merge(bins[d][*k + 1]);
                let mph = e.speed_mps().map_or(String::new(), |v| format!("{:.3}", v / 0.44704));
                println!(
                    "{name},{s},{set},{id},{:.3},{:.3},{mph},{},{},{}",
                    e.distance_mm as f64 / 1000.0,
                    e.time_ms as f64 / 1000.0,
                    sum.persons_crossed,
                    sum.persons.total,
                    sum.civilian_cars
                );
            }
        }
    }
    Ok(())
}
