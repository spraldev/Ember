//! bench (grid N | SCENARIO) (none|events|full) SEEDS THREADS prints one json line of measurements
//! scripts/bench.py runs each configuration in its own process and adds peak memory
use lco_core::Scenario;
use lco_core::scenario::*;
use lco_sim::{Model, Sim, Trace};
use rayon::prelude::*;
use std::sync::Arc;
use std::time::Instant;

/// two-way 120 m blocks with exits along two sides
/// everyone leaves during the first hour
fn grid(n: u32) -> Scenario {
    let side = ((f64::from(n).sqrt() / 3.2).ceil() as u32).max(8);
    let mut t = format!(
        "schema_version = 1\n[run]\nid = 'grid-{n}'\nepoch = '2025-01-07T09:00:00-08:00'\ntick_ms = 1000\nhorizon_s = 7200\nseed = 1\ncrs = 'local'\nmode = 'synthetic'\n"
    );
    let id = |x: u32, y: u32| format!("n{x}_{y}");
    let mut edge = |a: String, b: String| {
        t += &format!("[[edge]]\nid = '{a}>{b}'\nfrom = '{a}'\nto = '{b}'\nlength_m = 120.0\nlanes = 1\nv_mps = 12.5\n");
    };
    for x in 0..side {
        for y in 0..side {
            for (u, v) in [(x + 1, y), (x, y + 1)] {
                if u < side && v < side {
                    edge(id(x, y), id(u, v));
                    edge(id(u, v), id(x, y));
                }
            }
        }
        edge(id(x, side - 1), format!("out{x}"));
        edge(id(side - 1, x), format!("east{x}"));
    }
    for x in 0..side {
        for y in 0..side {
            t += &format!("[[node]]\nid = '{}'\nx_m = {}.0\ny_m = {}.0\n", id(x, y), x * 120, y * 120);
        }
        t += &format!("[[node]]\nid = 'out{x}'\nx_m = {}.0\ny_m = {}.0\n", x * 120, side * 120);
        t += &format!("[[node]]\nid = 'east{x}'\nx_m = {}.0\ny_m = {}.0\n", side * 120, x * 120);
        for (k, e) in [format!("{}>out{x}", id(x, side - 1)), format!("{}>east{x}", id(side - 1, x))].iter().enumerate() {
            t += &format!("[[portal]]\nid = 'p{k}_{x}'\nedge = '{e}'\nservice_pcu_h = 1800.0\nreceiving_id = 'D'\n");
        }
    }
    t += "[[destination]]\nid = 'D'\n[[zone]]\nid = 'Z'\n";
    for x in 0..side - 1 {
        for y in 0..side {
            t += &format!("[[building]]\nid = 'b{x}_{y}'\nzone = 'Z'\nentrance = '{}>{}'\noffset_m = 60.0\n", id(x, y), id(x + 1, y));
        }
    }
    let mut s = Scenario::from_toml(&t).unwrap();
    let places = s.building.len() as u32;
    for i in 0..n {
        let hid = format!("h{i:06}");
        s.household.push(Household {
            id: hid.as_str().into(),
            building: s.building[(i.wrapping_mul(7919) % places) as usize].id.clone(),
            vehicles: 1,
            drivers: 1,
            policy: HouseholdPolicy::SelfDrive,
            ready_s: Some(i64::from(i) * 3600 / i64::from(n)),
            vehicles_used: 1,
        });
        s.person.push(Person {
            id: hid.as_str().into(),
            household: hid.as_str().into(),
            initial_site: None,
            assistance: Assistance::None,
            care_group: None,
            kind: PersonKind::Resident,
            present: true,
        });
    }
    s
}

fn main() {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    let t = Instant::now();
    let sc = if a[0] == "grid" {
        a.remove(0);
        grid(a[0].parse().unwrap())
    } else {
        Scenario::load(a[0].as_ref()).unwrap()
    };
    let load_s = t.elapsed().as_secs_f64();
    let trace = match a[1].as_str() {
        "none" => Trace::None,
        "events" => Trace::Events,
        _ => Trace::Full,
    };
    let (seeds, threads): (u64, usize) = (a[2].parse().unwrap(), a[3].parse().unwrap());
    let t = Instant::now();
    let name = sc.run.id.clone();
    let m = Arc::new(Model::new(sc, vec![]).unwrap());
    let build_s = t.elapsed().as_secs_f64();
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
    let t = Instant::now();
    let runs: Vec<_> = pool.install(|| {
        (0..seeds)
            .into_par_iter()
            .map(|seed| {
                let mut s = Sim::new(m.clone(), seed, trace).unwrap();
                let (mut bytes, mut events) = (0u64, 0u64);
                while !s.is_finished() {
                    s.step().unwrap();
                    if s.tick().is_multiple_of(256) || s.is_finished() {
                        // the export is one json line per event
                        for e in s.drain_events() {
                            bytes += serde_json::to_vec(&e).unwrap().len() as u64 + 1;
                            events += 1;
                        }
                    }
                }
                (s.now_ms(), s.traffic.st.moves_total, s.traffic.work, bytes, events, s.summary())
            })
            .collect()
    });
    let wall_s = t.elapsed().as_secs_f64();

    let r = &runs[0];
    let sim_s: f64 = runs.iter().map(|r| r.0 as f64 / 1000.0).sum();
    let ticks = r.0 as f64 / 1000.0;
    println!(
        "{}",
        serde_json::json!({
            "scenario": name, "trace": a[1], "seeds": seeds, "threads": threads,
            "edges": m.net.edges.len(), "cells": m.net.slots.len(), "people": r.5.persons.total, "accepted": r.5.persons.accepted,
            "load_s": load_s, "build_s": build_s, "wall_s": wall_s,
            "sim_seconds_per_second": sim_s / wall_s, "seeds_per_minute": 60.0 * seeds as f64 / wall_s,
            "vehicle_updates": r.1, "vehicle_updates_per_second": runs.iter().map(|r| r.1).sum::<u64>() as f64 / wall_s,
            "active_cells_mean": r.2.active_cell_ticks as f64 / ticks, "active_cells_peak": r.2.peak_active_cells,
            "path_queries": r.2.path_queries, "trees_built": r.2.trees_built, "output_bytes": r.3, "events": r.4,
        })
    );
}
