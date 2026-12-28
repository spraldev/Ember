//! writes the scenario the desktop app would simulate with the app's own town builder
//!
//! cargo run --release --example exercise -- town OUT.toml ['{"seed":7,"vans":10}']
//! ... -- fleet OUT.toml [SETTINGS] writes only the facilities and their riders and the vans
//! ... -- cohort OUT.toml [SETTINGS] writes the fixed cohort of the clearance bound
//!
//! SETTINGS is json with the names the page uses
//! whatever is left out keeps the place's default
//! lco simulate OUT.toml then runs the same computation as the app

use ember::place;
use ember::town::{self, Settings};

fn main() -> Result<(), String> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let usage = "usage: exercise town|fleet|cohort OUT.toml [SETTINGS_JSON]";
    let (what, out) = (a.first().ok_or(usage)?, a.get(1).ok_or(usage)?);
    let mut s = serde_json::to_value(Settings::of(&*place::open(place::HOME)?)).map_err(|e| e.to_string())?;
    if let Some(change) = a.get(2) {
        let change: serde_json::Map<String, serde_json::Value> = serde_json::from_str(change).map_err(|e| e.to_string())?;
        s.as_object_mut().expect("settings are a record").extend(change);
    }
    let s: Settings = serde_json::from_value(s).map_err(|e| e.to_string())?;

    let sc = match what.as_str() {
        "town" => town::build(&s)?.0,
        "fleet" => town::build_fleet_only(&s)?,
        "cohort" => town::build_fixed_cohort(&s)?,
        _ => return Err(usage.into()),
    };
    std::fs::write(out, sc.to_toml().map_err(|e| e.message)?).map_err(|e| format!("{out}: {e}"))?;
    println!("{} people, {} households, {} requests, {} vehicles", sc.person.len(), sc.household.len(), sc.request.len(), sc.vehicle.len());
    Ok(())
}
