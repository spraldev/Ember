//! compares evacuation strategies of the studio on paired seeds with one csv row per run
//! cargo run --release --example strategies -- 0,1,3,3@0.5 1842,7,8 > runs.csv
//! 3@0.5 is strategy 3 with half of the drivers following current traffic news

use ember::town::Settings;
use ember::{engine, place, studio};
use lco_engine::Engine;
use lco_engine::api::*;

fn numbers(s: &str) -> Vec<u64> {
    s.split(',')
        .flat_map(|p| match p.split_once('-') {
            Some((a, b)) => (a.parse().unwrap_or(1)..=b.parse().unwrap_or(0)).collect(),
            None => p.parse().into_iter().collect::<Vec<u64>>(),
        })
        .collect()
}

fn row(engine: &Engine, strategy: &str, seed: u64) -> Result<String, Box<dyn std::error::Error>> {
    let (number, follow) = strategy.split_once('@').map_or((strategy, None), |(a, b)| (a, Some(b)));
    let s = Settings { strategy: number.parse()?, seed, ..Settings::of(&*place::open(place::HOME)?) };
    let mut info = studio::load(engine, &s)?.info;
    if let Some(value) = follow {
        let patch = serde_json::json!([{ "op": "compliance", "value": value.parse::<f64>()? }]);
        let changed = serde_json::from_value(serde_json::json!({ "base": info.handle, "patch": patch }))?;
        let next = engine.create_scenario(&changed)?;
        engine.release_scenario(&info.handle)?;
        info = next;
    }
    let run = engine.start_run(&StartRun {
        scenario: info.handle.clone(),
        seed: None,
        paused: false,
        frame_interval_s: Some(600),
        trace: lco_sim::Trace::None,
        checkpoint_every_s: None,
    })?;
    let summary = engine
        .subscribe(&run.run)?
        .into_iter()
        .find_map(|e| match e {
            RunEvent::Finished { summary, .. } => Some(Ok(summary)),
            RunEvent::Failed { error, .. } => Some(Err(error)),
            _ => None,
        })
        .ok_or("the run ended without a result")??;

    let left = |r| summary.unresolved.get(r).copied().unwrap_or(0);
    let p = &summary.persons;
    let out = format!(
        "{strategy},{seed},{},{},{},{},{},{},{},{}",
        p.total,
        p.accepted_by_deadline,
        p.accepted,
        summary.civilian_cars,
        summary.civilian_cars_crossed,
        left(&lco_core::event::Reason::HorizonReached),
        left(&lco_core::event::Reason::NoRoute),
        left(&lco_core::event::Reason::Gridlock),
    );
    engine.release_run(&run.run)?;
    engine.release_scenario(&info.handle)?;
    Ok(out)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let strategies: Vec<String> = args.next().unwrap_or_else(|| "0,1,3".into()).split(',').map(Into::into).collect();
    let seeds = numbers(&args.next().unwrap_or_else(|| "1842,7,8".into()));
    let engine = engine();
    println!("strategy,seed,people,by_deadline,by_horizon,cars,cars_crossed,still_on_the_way,no_route,gridlock");
    let jobs: Vec<_> = seeds.iter().flat_map(|x| strategies.iter().map(|y| (y.as_str(), *x))).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|t| {
        for _ in 0..4 {
            t.spawn(|| {
                while let Some((y, x)) = jobs.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    match row(&engine, y, *x) {
                        Ok(r) => println!("{r}"),
                        Err(e) => eprintln!("strategy {y}, seed {x}: {e}"),
                    }
                }
            });
        }
    });
    Ok(())
}
