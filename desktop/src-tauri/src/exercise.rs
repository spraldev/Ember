//! the two small worked exercises
//! both are the engine's own bundled scenarios and are compiled into the app
//! so they need no files and no network
//! nothing here knows their results

use lco_engine::api::*;
use lco_engine::scenario::*;
use lco_engine::{Engine, EngineError, EngineResult, ErrorCode};
use serde::{Deserialize, Serialize};

fn invalid(message: &str) -> EngineError {
    EngineError::new(ErrorCode::InvalidInput, message)
}

pub const NO_RIDE: &str = "no-ride";
pub const SHARED_VANS: &str = "shared-vans";

const RESCUE: &str = include_str!("../../../scenarios/branch.toml");

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Ask {
    pub id: String,
    /// changes to the shared fleet
    /// whatever is absent stays as shipped
    #[serde(default)]
    pub vans: Option<u32>,
    #[serde(default)]
    pub drivers: Option<u32>,
    /// minute by which every rider has to arrive
    #[serde(default)]
    pub deadline_min: Option<u32>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Loaded {
    pub info: ScenarioInfo,
    pub vans: u32,
    pub drivers: u32,
    pub deadline_min: u32,
}

pub fn load(engine: &Engine, q: &Ask) -> EngineResult<Loaded> {
    if q.id != NO_RIDE && q.id != SHARED_VANS {
        return Err(EngineError::new(ErrorCode::NotFound, format!("There is no exercise {:?}", q.id)));
    }
    let changed = q.vans.is_some() || q.drivers.is_some() || q.deadline_min.is_some();
    if changed && q.id != SHARED_VANS {
        return Err(invalid("Only the shared fleet can be changed"));
    }
    if q.vans.is_some_and(|n| n > 20) || q.drivers.is_some_and(|n| n > 20) {
        return Err(invalid("Vans and drivers go up to 20 each"));
    }
    if q.deadline_min.is_some_and(|n| !(1..=30).contains(&n)) {
        return Err(invalid("The deadline must be between 1 and 30 minutes"));
    }

    let info = engine.load_dataset(&DatasetSource::Mock { name: q.id.clone() })?;
    let mut sc = engine.scenario_definition(&info.handle)?;
    let count = |sc: &Scenario| (sc.vehicle.len() as u32, sc.crew.len() as u32);
    if !changed {
        let (vans, drivers) = count(&sc);
        return Ok(Loaded { deadline_min: minutes(&sc), info, vans, drivers });
    }
    engine.release_scenario(&info.handle)?;
    let (van, driver) = (sc.vehicle.last().cloned(), sc.crew.last().cloned());
    if let (Some(n), Some(v)) = (q.vans, van) {
        sc.vehicle.truncate(n as usize);
        while sc.vehicle.len() < n as usize {
            let id = format!("van-{}", sc.vehicle.len() + 1);
            sc.vehicle.push(Vehicle { id: id.as_str().into(), ..v.clone() });
        }
    }
    if let (Some(n), Some(c)) = (q.drivers, driver) {
        sc.crew.truncate(n as usize);
        while sc.crew.len() < n as usize {
            let id = format!("driver-{}", sc.crew.len() + 1);
            sc.crew.push(Crew { id: id.as_str().into(), ..c.clone() });
        }
    }
    if let Some(m) = q.deadline_min {
        let by = i64::from(m) * 60;
        sc.run.deadline_s = Some(by);
        sc.request.iter_mut().for_each(|r| r.latest_arrival_s = by);
    }

    let ((vans, drivers), deadline_min) = (count(&sc), minutes(&sc));
    let info = engine.create_scenario(&CreateScenario {
        base: None,
        definition: Some(sc),
        id: None,
        title: None,
        interventions: vec![],
        patch: vec![],
        horizon_s: None,
        deadline_s: None,
    })?;
    Ok(Loaded { info, vans, drivers, deadline_min })
}

fn minutes(sc: &Scenario) -> u32 {
    (sc.run.deadline_s.unwrap_or(sc.run.horizon_s) / 60) as u32
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rescue {
    pub run: RunId,
    pub at_s: u32,
}

pub fn rescue(engine: &Engine, q: &Rescue) -> EngineResult<RunInfo> {
    #[derive(Deserialize)]
    struct File {
        patch: Vec<PatchOp>,
    }
    let file: File = toml::from_str(RESCUE).map_err(|e| invalid(&e.to_string()))?;
    engine.branch_run(&BranchRun { run: q.run.clone(), at_s: q.at_s, patch: file.patch, paused: false })
}
