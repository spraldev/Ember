//! what the studio needs beyond the engine's own operations
//! no tauri in here so all of it can be tested without a window

use crate::exercise;
use crate::fetch::{self, Hit};
use crate::place::{self, P, Place, Saved};
use crate::town::{self, Counts, FireShape, Plans, Settings, Words};
use lco_bounds::Status;
use lco_bounds::relax::{CutElement, CutKind, Limiting};
use lco_core::event::Reason;
use lco_engine::api::*;
use lco_engine::scenario::*;
use lco_engine::{Engine, EngineError, EngineResult, ErrorCode, Scenario};
use lco_sim::PersonOutcome;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

fn invalid(message: String) -> EngineError {
    EngineError::new(ErrorCode::InvalidInput, message)
}

/// something outside this mac did not work
fn offline(message: String) -> EngineError {
    EngineError::new(ErrorCode::Io, message)
}

#[derive(Debug, Serialize)]
pub struct Named {
    pub name: &'static str,
    pub detail: String,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FacilityInfo {
    pub name: String,
    pub residents: u32,
    pub trips: u32,
    pub building: String,
    /// the map names this building and otherwise it is a stand-in
    pub mapped: bool,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExitInfo {
    pub id: String,
    pub name: String,
    pub at: P,
    pub pcu_h: f64,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteInfo {
    pub name: String,
    pub at: P,
    pub mapped: bool,
}

/// constants the ui must not repeat
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Catalogue {
    pub home: &'static str,
    pub bundled: Vec<Saved>,
    pub widths_km: Vec<f64>,
    pub followed: [&'static str; 3],
    pub max_people: u32,
    pub max_trips: u32,
    pub horizon_s: i64,
    pub deadline_s: i64,
    pub curve_max_min: u32,
    pub curve_step_min: usize,
}

pub fn catalogue() -> Catalogue {
    Catalogue {
        home: place::HOME,
        bundled: place::bundled(),
        widths_km: place::WIDTHS_KM.to_vec(),
        followed: town::FOLLOWED,
        max_people: town::MAX_PEOPLE,
        max_trips: town::MAX_TRIPS,
        horizon_s: town::HORIZON_S,
        deadline_s: town::DEADLINE_S,
        curve_max_min: CURVE_MAX_MIN,
        curve_step_min: CURVE_STEP_MIN,
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceInfo {
    #[serde(flatten)]
    pub saved: Saved,
    pub defaults: Settings,
    pub ignition_name: String,
    pub second: P,
    /// metres from west to east and from north to south
    pub size: P,
    pub corner: P,
    pub crs: String,
    pub left: bool,
    pub projects: Vec<Named>,
    pub strategies: Vec<Named>,
    pub facilities: Vec<FacilityInfo>,
    pub exits: Vec<ExitInfo>,
    pub shelter: SiteInfo,
    pub park: SiteInfo,
    pub depot: SiteInfo,
    pub schools: Vec<SiteInfo>,
    pub homes: u32,
    /// see [Place::homes_left_out] and [Place::homes_invented]
    pub homes_left_out: u32,
    pub homes_invented: bool,
}

/// countries that drive on the left
/// only the drawing depends on it
#[rustfmt::skip]
const LEFT: [&str; 33] = ["gb", "ie", "au", "nz", "jp", "in", "za", "my", "sg", "th", "id", "ke", "tz", "ug", "zm", "zw", "bw", "na",
    "mz", "mw", "lk", "bd", "np", "pk", "cy", "mt", "hk", "jm", "tt", "bs", "bb", "fj", "mu"];

fn describe(p: &Place) -> PlaceInfo {
    let named = |v: &[Words]| v.iter().map(|(name, detail)| Named { name, detail: detail.clone() }).collect();
    let site = |s: &place::Site| SiteInfo { name: s.name.clone(), at: s.stop.at, mapped: s.mapped };
    let plans = Plans::of(p);
    PlaceInfo {
        saved: Saved::of(&p.source),
        defaults: Settings::of(p),
        ignition_name: p.ignition_name.clone(),
        second: p.second,
        size: [p.frame.w, p.frame.h],
        corner: p.frame.to_world([0.0, 0.0]),
        crs: p.frame.crs(),
        left: LEFT.contains(&p.source.hit.country.as_str()),
        projects: named(&plans.projects(p)),
        strategies: named(&plans.strategies(p)),
        facilities: town::FACILITIES
            .iter()
            .zip(&p.care)
            .enumerate()
            .map(|(i, (&(residents, trips), s))| FacilityInfo {
                // the numbers are made up so the building stays anonymous
                name: format!("Care home {}", char::from(b'A' + i as u8)),
                residents,
                trips,
                building: format!("facility-{}", i + 1),
                mapped: s.mapped,
            })
            .collect(),
        exits: p.exits.iter().map(|x| ExitInfo { id: x.id.clone(), name: x.name.clone(), at: x.at, pcu_h: x.capacity() }).collect(),
        shelter: site(&p.shelter),
        park: site(&p.park),
        depot: site(&p.depot),
        schools: p.schools.iter().map(site).collect(),
        homes: p.dwellings() as u32,
        homes_left_out: p.homes_left_out.round() as u32,
        homes_invented: p.homes_invented,
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub counts: Counts,
    pub idle_projects: BTreeMap<usize, &'static str>,
    /// notes in words on settings that are accepted but change nothing
    pub notes: Vec<String>,
    pub fire: Vec<FireShape>,
}

pub fn preview(s: &Settings) -> EngineResult<Preview> {
    let (sc, counts) = town::build(s).map_err(invalid)?;
    Ok(Preview {
        counts,
        idle_projects: town::idle_projects(&sc).into_iter().collect(),
        notes: s.idle_shifts(),
        fire: town::fire(s).map_err(invalid)?,
    })
}

fn register(engine: &Engine, definition: Scenario) -> EngineResult<ScenarioInfo> {
    engine.create_scenario(&CreateScenario {
        base: None,
        definition: Some(definition),
        id: None,
        title: None,
        interventions: vec![],
        patch: vec![],
        horizon_s: None,
        deadline_s: None,
    })
}

#[derive(Debug, Serialize)]
pub struct LoadedStudio {
    pub info: ScenarioInfo,
    pub counts: Counts,
}

pub fn load(engine: &Engine, s: &Settings) -> EngineResult<LoadedStudio> {
    let (sc, counts) = town::build(s).map_err(invalid)?;
    Ok(LoadedStudio { info: register(engine, sc)?, counts })
}

/// facilities and riders and vans only for the exact conflict analysis
pub fn load_fleet(engine: &Engine, s: &Settings) -> EngineResult<ScenarioInfo> {
    register(engine, town::build_fleet_only(s).map_err(invalid)?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Claim {
    Shortfall,
    /// the bound does not rule out that every car makes it
    /// it does not show that they do
    Open,
    /// no car has to leave
    Empty,
    /// the certificate failed its check so nothing follows from the numbers
    Unverified,
}

/// the tightest cut by what it consists of
/// every car that can cross in time has to use up one unit of one part
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CutPart {
    /// ready for cars counted when they become ready
    /// otherwise street or exit or waiting
    pub kind: &'static str,
    pub cars: u64,
    /// roads or exits or places of this kind in the cut
    pub places: usize,
    /// first and last minute after the order at which this part counts
    pub from_min: Option<u32>,
    pub to_min: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurvePoint {
    pub delay_min: u32,
    pub demand: u64,
    pub most: u64,
    pub verified: bool,
    pub claim: Claim,
    pub limiting: Limiting,
    pub parts: Vec<CutPart>,
    /// cars whose household is not ready before the deadline
    pub ready_too_late: u64,
    /// exits and streets of the tightest cut by name
    /// only what is really in it
    pub cut: Vec<String>,
    pub exits: Vec<usize>,
    pub step_s: u32,
    pub deadline_s: i64,
}

/// longest order delay the capacity curve looks at
pub const CURVE_MAX_MIN: u32 = 80;
pub const CURVE_STEP_MIN: usize = 5;
const CURVE_TICK_S: u32 = 60;

/// vehicle bound for one order delay
pub fn curve_point(engine: &Engine, s: &Settings, delay: u32) -> EngineResult<CurvePoint> {
    let place = place::open(&s.place).map_err(invalid)?;
    s.check(&place).map_err(invalid)?;
    if delay > CURVE_MAX_MIN {
        return Err(invalid(format!("The order delay must be at most {CURVE_MAX_MIN} minutes")));
    }
    let sc = town::build_fixed_cohort(&Settings { order_delay: delay, ..s.clone() }).map_err(invalid)?;
    let streets: HashMap<String, String> = sc.edge.iter().map(|e| (e.id.as_str().to_owned(), e.name.clone())).collect();
    let gates: HashMap<String, usize> = (place.exits.iter().enumerate())
        .flat_map(|(i, x)| (0..x.edges.len()).map(move |k| (format!("portal:{}", town::portal(&x.id, k)), i)))
        .collect();
    let info = register(engine, sc)?;
    let problem = CertificateProblem::Cohort { step_s: CURVE_TICK_S, deadline_s: town::DEADLINE_S as u32 };
    let r = engine.feasibility_certificate(&CertificateRequest { scenario: info.handle.clone(), problem });
    engine.release_scenario(&info.handle)?;
    let r = r?;
    let c = r.certificate;
    let kind = |x: &CutElement| match x.kind {
        CutKind::Supply => "ready",
        CutKind::Road if gates.contains_key(&x.id) => "exit",
        CutKind::Road => "street",
        CutKind::Exit | CutKind::Destination => "exit",
        CutKind::Wait => "waiting",
    };

    let mut parts = vec![];
    for k in ["ready", "street", "exit", "waiting"] {
        let of: Vec<&CutElement> = c.cut.iter().filter(|x| kind(x) == k && x.capacity > 0).collect();
        let ticks = || of.iter().filter_map(|x| x.tick);
        let minute = |t: u32| t * CURVE_TICK_S / 60;
        if !of.is_empty() {
            parts.push(CutPart {
                kind: k,
                cars: of.iter().map(|x| x.capacity).sum(),
                places: of.iter().map(|x| &x.id).collect::<BTreeSet<_>>().len(),
                from_min: ticks().min().map(minute),
                to_min: ticks().max().map(minute),
            });
        }
    }
    let exits: BTreeSet<usize> = c.cut.iter().filter_map(|x| gates.get(&x.id).copied()).collect();
    let mut cut: BTreeSet<String> = exits.iter().map(|i| format!("{} exit", place.exits[*i].name)).collect();
    cut.extend(c.cut.iter().filter(|x| x.kind == CutKind::Road).filter_map(|x| streets.get(&x.id).cloned()));

    let claim = match &c.status {
        _ if !r.independently_verified => Claim::Unverified,
        Status::Unverified { .. } => Claim::Unverified,
        _ if c.demand == 0 => Claim::Empty,
        Status::CertifiedShortfall { .. } => Claim::Shortfall,
        Status::RelaxedPassInconclusive => Claim::Open,
    };
    Ok(CurvePoint {
        delay_min: delay,
        demand: c.demand,
        most: c.max_flow,
        verified: claim != Claim::Unverified,
        claim,
        limiting: c.limiting,
        parts,
        ready_too_late: r.released_too_late,
        cut: cut.into_iter().filter(|n| !n.is_empty()).collect(),
        exits: exits.into_iter().collect(),
        step_s: CURVE_TICK_S,
        deadline_s: town::DEADLINE_S,
    })
}

/// vehicle bound for a range of order delays with one certificate each
/// the page asks for the points one by one so it can show progress and stop
pub fn capacity_curve(engine: &Engine, s: &Settings) -> EngineResult<Vec<CurvePoint>> {
    let delays: Vec<u32> = (0..=CURVE_MAX_MIN).step_by(CURVE_STEP_MIN).collect();
    // only a few threads because the window and a running simulation keep the other cores
    let (next, out) = (AtomicUsize::new(0), Mutex::new(vec![None; delays.len()]));
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(d) = delays.get(i) else { break };
                    let p = curve_point(engine, s, *d);
                    out.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(p);
                }
            });
        }
    });
    out.into_inner().unwrap_or_else(|e| e.into_inner()).into_iter().flatten().collect()
}

fn all_people(engine: &Engine, run: &RunId) -> EngineResult<Vec<PersonOutcome>> {
    let mut out: Vec<PersonOutcome> = vec![];
    loop {
        let page = engine.person_outcomes(&PersonQuery { run: run.clone(), offset: out.len() as u32, limit: 10_000 })?;
        let end = page.items.is_empty();
        out.extend(page.items);
        if end || out.len() as u32 >= page.total {
            return Ok(out);
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoneClearance {
    pub name: &'static str,
    pub people: u32,
    pub on_time: u32,
    pub no_route: u32,
    pub no_ride: u32,
}

pub fn zones(engine: &Engine, run: &RunId) -> EngineResult<Vec<ZoneClearance>> {
    let sc = engine.scenario_definition(&engine.run_info(run)?.scenario)?;
    let zone: HashMap<_, _> = sc.building.iter().map(|b| (&b.id, b.zone.as_str())).collect();
    let home: HashMap<&str, &str> = sc.household.iter().map(|h| (h.id.as_str(), zone[&h.building])).collect();
    let names = town::zone_names();
    let mut by: BTreeMap<&str, ZoneClearance> = BTreeMap::new();
    for p in all_people(engine, run)? {
        let Some(z) = home.get(p.household.as_str()) else { continue };
        let x = by.entry(z).or_default();
        x.name = names.get(*z).copied().unwrap_or("Elsewhere");
        x.people += 1;
        x.on_time += u32::from(p.accepted_s.is_some() && !p.missed_deadline);
        x.no_route += u32::from(p.reason == Reason::NoRoute);
        x.no_ride += u32::from(p.reason == Reason::NoRideAvailable);
    }
    let mut out: Vec<_> = by.into_values().collect();
    let share = |z: &ZoneClearance| f64::from(z.on_time) / f64::from(z.people.max(1));
    out.sort_by(|a, b| share(a).total_cmp(&share(b)));
    Ok(out)
}

/// when household cars left the area so they can be counted beside the people
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CarExits {
    /// household cars that take part in this run whether or not they get out
    pub cars: u32,
    /// seconds after the order in ascending order with one entry per car that is out
    pub crossed_s: Vec<f64>,
}
pub fn car_exits(engine: &Engine, run: &RunId) -> EngineResult<CarExits> {
    let mut crossed_s = vec![];
    let mut offset = 0;
    loop {
        let q = TrajectoryQuery { run: run.clone(), households: vec![], offset, limit: 1000 };
        let page = engine.household_trajectories(&q)?;
        for h in &page.items {
            let when = |rider: &String| h.persons.iter().find(|p| p.person == *rider).and_then(|p| p.crossed_s);
            crossed_s.extend(h.vehicles.iter().filter_map(|v| v.riders.iter().find_map(when)));
        }
        offset += page.items.len() as u32;
        if page.items.is_empty() || offset >= page.total {
            break;
        }
    }
    crossed_s.sort_by(f64::total_cmp);
    let summary = engine.run_summary(run)?;
    Ok(CarExits { cars: summary.civilian_cars, crossed_s })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Change {
    /// more of its people are out by the deadline
    /// if that is equal then more are out by the end
    /// if that is equal too then the last is at least a minute earlier
    Improved,
    Worsened,
    /// no difference by that measure and somebody is not out by the end in either run
    StillUnserved,
    /// no difference by that measure and everybody is out in both runs
    Unchanged,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeGroup {
    pub change: Change,
    pub households: u32,
    pub people: u32,
    /// the first of them in order of their number and at most [CHANGE_SAMPLE]
    pub ids: Vec<String>,
}
pub const CHANGE_SAMPLE: usize = 200;

#[derive(Default, Clone, Copy)]
struct Fate {
    people: u32,
    on_time: u32,
    out: u32,
    last_s: f64,
}
fn fates(people: &[PersonOutcome]) -> BTreeMap<&str, Fate> {
    let mut by: BTreeMap<&str, Fate> = BTreeMap::new();
    for p in people {
        let x = by.entry(&p.household).or_default();
        x.people += 1;
        x.on_time += u32::from(p.accepted_s.is_some() && !p.missed_deadline);
        x.out += u32::from(p.accepted_s.is_some());
        x.last_s = x.last_s.max(p.accepted_s.unwrap_or_default());
    }
    by
}

/// every household of the town in one of four groups from two finished runs with the same seed
pub fn households(engine: &Engine, base: &RunId, plan: &RunId) -> EngineResult<Vec<ChangeGroup>> {
    let (first, second) = (engine.run_info(base)?, engine.run_info(plan)?);
    if first.seed != second.seed {
        return Err(invalid(format!("the runs have the seeds {} and {}", first.seed, second.seed)));
    }
    let (a, b) = (all_people(engine, base)?, all_people(engine, plan)?);
    let (a, b) = (fates(&a), fates(&b));
    if a.len() != b.len() || a.iter().any(|(h, x)| b.get(h).is_none_or(|y| y.people != x.people)) {
        return Err(invalid("the runs do not have the same households".into()));
    }
    let mut groups = [Change::Improved, Change::Worsened, Change::StillUnserved, Change::Unchanged].map(|change| ChangeGroup {
        change,
        households: 0,
        people: 0,
        ids: vec![],
    });
    for (id, x) in &a {
        let y = b[id];
        let more = (y.on_time, y.out).cmp(&(x.on_time, x.out));
        let earlier = x.last_s - y.last_s;
        let i = match more {
            std::cmp::Ordering::Greater => 0,
            std::cmp::Ordering::Less => 1,
            // a later last arrival counts only when the same number are out
            _ if x.out > 0 && earlier >= 60.0 => 0,
            _ if x.out > 0 && earlier <= -60.0 => 1,
            _ if x.out < x.people => 2,
            _ => 3,
        };
        groups[i].households += 1;
        groups[i].people += x.people;
        if groups[i].ids.len() < CHANGE_SAMPLE {
            groups[i].ids.push((*id).to_owned());
        }
    }
    Ok(groups.into())
}

/// the household whose car or ride has this vehicle number
/// None for through traffic and for fleet vehicles that have not carried anybody
pub fn vehicle_household(engine: &Engine, run: &RunId, vehicle: u32) -> EngineResult<Option<HouseholdTrajectory>> {
    let mut offset = 0;
    loop {
        let q = TrajectoryQuery { run: run.clone(), households: vec![], offset, limit: 1000 };
        let page = engine.household_trajectories(&q)?;
        let n = page.items.len() as u32;
        if let Some(h) = page.items.into_iter().find(|h| h.vehicles.iter().any(|v| v.vehicle == vehicle)) {
            return Ok(Some(h));
        }
        offset += n;
        if n == 0 || offset >= page.total {
            return Ok(None);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case", rename_all_fields = "camelCase", tag = "kind", deny_unknown_fields)]
pub enum Trouble {
    VanOut {
        nth: usize,
    },
    /// the nth bus is out of service for the next 15 minutes
    BusLate {
        nth: usize,
    },
    RoadBlocked {
        road: usize,
    },
    ExitClosed {
        exit: usize,
    },
    /// everybody not yet ready to leave is held back by another ten minutes for the nth time
    NoticeLate {
        nth: i64,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Disrupt {
    pub run: RunId,
    pub place: String,
    pub at_s: u32,
    pub troubles: Vec<Trouble>,
}

#[derive(Debug, Serialize)]
pub struct Disrupted {
    pub run: RunInfo,
    pub names: Vec<String>,
}

const CHECKPOINT_S: u32 = 60;
const BUS_LATE_S: i64 = 900;
const NOTICE_LATE_S: i64 = 600;

pub fn disrupt(engine: &Engine, d: &Disrupt) -> EngineResult<Disrupted> {
    let parent = engine.run_info(&d.run)?;
    if d.troubles.is_empty() {
        return Err(invalid("Nothing was asked to go wrong".into()));
    }
    // a branch of a branch needs a checkpoint of its own to start from
    // otherwise it would replay the past under the parent's changed conditions
    if parent.parent.is_some() && f64::from(d.at_s) < parent.start_s + f64::from(CHECKPOINT_S) {
        return Err(invalid("Disruptions in the same minute must be applied together".into()));
    }
    let sc = engine.scenario_definition(&parent.scenario)?;
    let at = i64::from(d.at_s);
    let nth = |class: VehicleClass, n: usize| {
        let v = sc.vehicle.iter().filter(|v| v.class == class).nth(n);
        v.ok_or_else(|| invalid(format!("No {} left to take away", if class == VehicleClass::Bus { "bus" } else { "van" })))
    };
    let block = |edges: Vec<&Edge>, reason: &str| -> Vec<PatchOp> {
        let one = |e: &Edge| PatchOp::AddDisruption {
            disruption: Disruption {
                id: format!("block-{at}-{}", e.id.as_str()).as_str().into(),
                edge: e.id.clone(),
                start_s: at,
                end_s: None,
                mode: DisruptionMode::HardBlock,
                factor: 1.0,
                reason: reason.into(),
                known_at_s: at,
                assumption_id: Some("ASSUME-studio-disruption".into()),
            },
        };
        edges.into_iter().map(one).collect()
    };
    let one = |trouble: &Trouble| -> EngineResult<(Vec<PatchOp>, String)> {
        Ok(match trouble {
            Trouble::VanOut { nth: n } => {
                let id = nth(VehicleClass::Van, *n)?.id.clone();
                let name = format!("Van {} unavailable", id.as_str().trim_start_matches("van-").trim_start_matches('0'));
                (vec![PatchOp::RemoveVehicle { id }], name)
            }
            Trouble::BusLate { nth: n } => {
                let bus = nth(VehicleClass::Bus, *n)?;
                let back =
                    Vehicle { id: format!("{}-back", bus.id.as_str()).as_str().into(), shift_start_s: at + BUS_LATE_S, ..bus.clone() };
                let name = format!("Bus {} late", bus.id.as_str().trim_start_matches("bus-"));
                (vec![PatchOp::RemoveVehicle { id: bus.id.clone() }, PatchOp::AddVehicle { vehicle: back }], name)
            }
            Trouble::RoadBlocked { road } => {
                let e = sc.edge.get(*road).ok_or_else(|| invalid(format!("There is no road {road}")))?;
                let both = sc.edge.iter().filter(|x| (x.from == e.from && x.to == e.to) || (x.from == e.to && x.to == e.from));
                (block(both.collect(), "Road blocked"), format!("{} blocked", e.name))
            }
            Trouble::ExitClosed { exit } => {
                let place = place::open(&d.place).map_err(invalid)?;
                let x = place.exits.get(*exit).ok_or_else(|| invalid(format!("There is no exit {exit}")))?;
                (block(x.edges.iter().map(|e| &sc.edge[*e]).collect(), "Exit closed"), format!("{} exit closed", x.name))
            }
            Trouble::NoticeLate { nth } => {
                let hold = |z: &Zone| PatchOp::ReleaseOffset { zone: z.id.clone(), offset_s: z.release_offset_s + NOTICE_LATE_S * nth };
                (sc.zone.iter().map(hold).collect(), "Notice 10 min late".into())
            }
        })
    };

    let (mut patch, mut names) = (vec![], vec![]);
    let mut blocked = BTreeSet::new();
    for trouble in &d.troubles {
        let (ops, name) = one(trouble)?;
        // a road can lie in a closed exit and be blocked by itself in the same minute
        patch.extend(ops.into_iter().filter(|o| match o {
            PatchOp::AddDisruption { disruption } => blocked.insert(disruption.id.clone()),
            _ => true,
        }));
        names.push(name);
    }
    let run = engine.branch_run(&BranchRun { run: d.run.clone(), at_s: d.at_s, patch, paused: false })?;
    Ok(Disrupted { run, names })
}

#[derive(Debug, Serialize)]
pub struct Variant {
    pub name: String,
    pub scenario: ScenarioHandle,
}

pub fn variants(engine: &Engine, s: &Settings) -> EngineResult<Vec<Variant>> {
    let place = place::open(&s.place).map_err(invalid)?;
    let exit = &place.exits[Plans::of(&place).surface[0]];
    let mut out = vec![];
    for (name, crowd, closed, buses) in [
        ("None".to_string(), false, false, false),
        ("10% more people".into(), true, false, false),
        (format!("{} exit closed", exit.name), false, true, false),
        ("Two buses lost".into(), false, false, true),
        ("Combined".into(), true, true, true),
    ] {
        let s = Settings {
            people: if crowd { (s.people + s.people / 10).min(town::MAX_PEOPLE) } else { s.people },
            // only a staffed bus is a loss and vans are staffed first
            buses: if buses { s.buses.min(s.drivers.saturating_sub(s.vans)).saturating_sub(2) } else { s.buses },
            ..s.clone()
        };
        let (mut sc, _) = town::build(&s).map_err(invalid)?;
        for e in exit.edges.iter().filter(|_| closed) {
            let edge = sc.edge[*e].id.clone();
            sc.disruption.push(Disruption {
                id: format!("closed-{}", edge.as_str()).as_str().into(),
                edge,
                start_s: 0,
                end_s: None,
                mode: DisruptionMode::HardBlock,
                factor: 1.0,
                reason: "Exit closed".into(),
                known_at_s: 0,
                assumption_id: Some("ASSUME-studio-disruption".into()),
            });
        }
        out.push(Variant { name, scenario: register(engine, sc)?.handle });
    }
    Ok(out)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OfPlace {
    id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
    text: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Add {
    hit: Hit,
    width_km: f64,
}
/// map metres of a place
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Points {
    id: String,
    points: Vec<P>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OfRun {
    run: RunId,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OfPair {
    base: RunId,
    plan: RunId,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OfVehicle {
    run: RunId,
    vehicle: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AtDelay {
    settings: Settings,
    delay_min: u32,
}

/// any studio operation by name and the counterpart of [Engine::call]
pub fn call(engine: &Engine, name: &str, request: Value) -> EngineResult<Value> {
    fn read<T: serde::de::DeserializeOwned>(v: Value) -> EngineResult<T> {
        serde_json::from_value(v).map_err(|e| invalid(e.to_string()))
    }
    fn write<T: Serialize>(v: T) -> EngineResult<Value> {
        serde_json::to_value(v).map_err(|e| EngineError::new(ErrorCode::InvariantViolation, e.to_string()))
    }
    match name {
        "catalogue" => write(catalogue()),
        "search" => write(fetch::search(&read::<Search>(request)?.text).map_err(offline)?),
        "places" => write(place::saved()),
        "place" => write(describe(&*place::open(&read::<OfPlace>(request)?.id).map_err(invalid)?)),
        "add_place" => {
            let q: Add = read(request)?;
            let today = chrono::Local::now().format("%Y-%m-%d").to_string();
            write(describe(&*place::add(&q.hit, q.width_km, &today).map_err(offline)?))
        }
        "add_step" => write(fetch::step()),
        "forget_place" => write(place::forget(&read::<OfPlace>(request)?.id).map_err(invalid)?),
        "picture" => write(place::open(&read::<OfPlace>(request)?.id).map_err(invalid)?.picture()),
        "lon_lat" => {
            let q: Points = read(request)?;
            let p = place::open(&q.id).map_err(invalid)?;
            write(q.points.iter().map(|x| p.frame.lon_lat(*x)).collect::<Vec<_>>())
        }
        "preview" => write(preview(&read(request)?)?),
        "load" => write(load(engine, &read(request)?)?),
        "fleet" => write(load_fleet(engine, &read(request)?)?),
        "curve" => write(capacity_curve(engine, &read(request)?)?),
        "curve_point" => {
            let q: AtDelay = read(request)?;
            write(curve_point(engine, &q.settings, q.delay_min)?)
        }
        "exercise" => write(exercise::load(engine, &read(request)?)?),
        "rescue" => write(exercise::rescue(engine, &read(request)?)?),
        "variants" => write(variants(engine, &read(request)?)?),
        "zones" => write(zones(engine, &read::<OfRun>(request)?.run)?),
        "car_exits" => write(car_exits(engine, &read::<OfRun>(request)?.run)?),
        "households" => {
            let q: OfPair = read(request)?;
            write(households(engine, &q.base, &q.plan)?)
        }
        "vehicle" => {
            let q: OfVehicle = read(request)?;
            write(vehicle_household(engine, &q.run, q.vehicle)?)
        }
        "disrupt" => write(disrupt(engine, &read(request)?)?),
        _ => Err(EngineError::new(ErrorCode::NotFound, format!("no studio operation {name:?}"))),
    }
}
