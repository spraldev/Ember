//! turns a place and the studio's controls into an engine scenario
//!
//! this file only writes the engine's input
//! streets and homes and terrain are real map data from [Place]
//! so are land cover and public buildings
//! the people in them are synthetic
//! the fire comes from the engine's experimental spread raster under example rates
//! so every scenario is synthetic and every assumption carries an ASSUME-studio-* id
//!
//! everything here is a fixed function of [Settings]
//! chance enters only through the engine's seeded draws

use crate::guidance;
use crate::place::{self, CELL_M, P, Place, SECTORS, Stop, cells_inside};
use chrono::{FixedOffset, NaiveDate, SecondsFormat, TimeZone};
use lco_bounds::flow::{FlowNet, INFINITE};
use lco_core::ids::{PersonId, PortalId};
use lco_engine::scenario::*;
use lco_hazard::raster::{Raster, Spotting, SpreadParams, Weather};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub const HORIZON_S: i64 = 7200;
pub const DEADLINE_S: i64 = 5400;
const RIDE_WINDOW_S: i64 = 3000;
const FIRE_STEP_MIN: u32 = 5;
/// ASSUME-studio-walk-to-stop sends people without a car on foot to the one bus stop of their sector
/// they walk at this speed along streets this much longer than the straight line
const WALK_MPS: f64 = 1.1;
const WALK_DETOUR: f64 = 1.3;
pub const MAX_TRIPS: u32 = 40;
/// the failure catalogue closes only the largest exits because pairs grow with the square
const LOST_EXITS: usize = 6;
const MPH: f64 = 0.44704;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Facility {
    pub name: String,
    pub residents: u32,
    pub trips: u32,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub arrival: String,
    #[serde(default)]
    pub pickup: String,
    #[serde(default)]
    pub destination: String,
    pub boarding: u32,
    pub staff: u32,
}
impl Facility {
    fn seated(&self) -> u32 {
        2 * self.trips
    }
    /// cars for the residents who need no accessible trip
    fn cars(&self) -> u32 {
        self.residents.saturating_sub(self.seated()).div_ceil(5)
    }
    pub fn staff_needed(&self) -> u32 {
        self.trips + self.cars()
    }
    fn check(&self) -> Result<(), String> {
        let name = &self.name;
        if self.seated() > self.residents {
            return Err(format!(
                "{name}: {} accessible trips would carry {} residents, two on each, but it has {}. Lower the trips or correct the residents.",
                self.trips,
                self.seated(),
                self.residents
            ));
        }
        if self.staff < self.staff_needed() {
            return Err(format!(
                "{name} needs at least {} staff: one with each of its {} accessible trips and a driver for each of {} cars, five residents to a car. It lists {}.",
                self.staff_needed(),
                self.trips,
                self.cars(),
                self.staff
            ));
        }
        Ok(())
    }
}

/// a vehicle placed on the staging map in map metres
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Staged {
    pub bus: bool,
    pub x: f64,
    pub y: f64,
}

/// from this minute on the wind comes from angle degrees
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindShift {
    pub min: u32,
    pub angle: f64,
}
/// a compass bearing in [0, 360)
pub fn bearing(degrees: f64) -> f64 {
    let b = degrees.rem_euclid(360.0);
    if b < 360.0 { b } else { 0.0 }
}
fn same_wind(a: f64, b: f64) -> bool {
    let d = bearing(a - b);
    d.min(360.0 - d) < 1.0
}

/// everything the studio lets people change
/// the field names are the ui's
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Settings {
    /// id of the place for [place::open]
    pub place: String,
    pub title: String,
    pub date: String,
    /// 0 is 2 am and 1 is 2 pm and 2 is 5 pm
    pub time: u8,
    /// miles per hour
    pub wind: f64,
    /// compass eighth the wind comes from counted clockwise from 0 at north
    pub dir: u8,
    /// dead fuel moisture in percent
    pub fuel: f64,
    /// 0 is sparse and 2 is dense
    pub vegetation: f64,
    pub spot: bool,
    /// minute of a wind shift or 0 for none
    pub shift: u32,
    /// where the wind comes from after the shift in degrees
    /// any full turn more or less is the same
    pub shift_angle: f64,
    /// shifts added while a run was shown
    /// they leave the first one in place
    pub later_shifts: Vec<WindShift>,
    /// ignitions in map metres and the first is the main fire
    pub points: Vec<[f64; 2]>,
    /// hand-drawn perimeter in map metres that counts from three points on
    pub poly: Vec<[f64; 2]>,
    pub people: u32,
    /// households without a driver
    pub need: u32,
    /// typical preparation in minutes
    pub prep: u32,
    pub school: bool,
    pub seed: u64,
    pub buses: u32,
    pub vans: u32,
    pub drivers: u32,
    /// van 3 waits at the park instead of the depot
    pub staged: bool,
    pub saved: Vec<Staged>,
    pub imports: Vec<Facility>,
    /// minutes by which every departure is held back
    pub order_delay: u32,
    pub strategy: u8,
    pub traffic_staff: u32,
    pub signals: u32,
    pub costs: [i64; 6],
    pub chosen: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            place: place::HOME.into(),
            title: "Wildland fire".into(),
            date: "2025-01-07".into(),
            time: 1,
            wind: 38.0,
            dir: 1,
            fuel: 6.0,
            vegetation: 1.0,
            spot: false,
            shift: 0,
            shift_angle: 135.0,
            later_shifts: vec![],
            points: vec![],
            poly: vec![],
            people: 40_000,
            need: 1800,
            prep: 15,
            school: true,
            seed: 1842,
            buses: 6,
            vans: 8,
            drivers: 11,
            staged: false,
            saved: vec![],
            imports: vec![],
            order_delay: 0,
            strategy: 0,
            traffic_staff: 0,
            signals: 0,
            costs: [40_000, 75_000, 90_000, 120_000, 200_000, 450_000],
            chosen: 13,
        }
    }
}

impl Settings {
    pub fn of(p: &Place) -> Self {
        let residents = (p.dwellings() * PEOPLE_PER_HOME / 100.0).round() * 100.0;
        let people = (residents as u32).clamp(100, MAX_PEOPLE);
        Self {
            place: p.source.id.clone(),
            title: if p.ignition_name == "Ignition" { format!("Wildfire near {}", p.name()) } else { format!("{} fire", p.ignition_name) },
            dir: p.wind_from,
            // a quarter turn clockwise so that switching the shift on changes something
            shift_angle: bearing(f64::from(p.wind_from) * 45.0 + 90.0),
            points: vec![p.ignition],
            people,
            need: (f64::from(people) * 0.045).round() as u32,
            ..Self::default()
        }
    }

    /// every wind shift in the order it happens with bearings normalized
    /// of two in the same minute the one added later counts
    fn shifts(&self) -> Vec<WindShift> {
        let first = (self.shift > 0).then_some(WindShift { min: self.shift, angle: self.shift_angle });
        let mut by: BTreeMap<u32, f64> = first.map(|x| (x.min, bearing(x.angle))).into_iter().collect();
        by.extend(self.later_shifts.iter().map(|x| (x.min, bearing(x.angle))));
        by.into_iter().map(|(min, angle)| WindShift { min, angle }).collect()
    }

    /// the wind shifts that change the wind of the simulated period and why each other one does not
    /// both come from here so the fire never sees a shift that is reported as idle
    fn sorted_shifts(&self) -> (Vec<WindShift>, Vec<String>) {
        let mut from = f64::from(self.dir) * 45.0;
        let (mut real, mut idle) = (vec![], vec![]);
        for x in self.shifts() {
            if i64::from(x.min) * 60 >= HORIZON_S {
                idle.push(format!("The wind shift at {} min is after the simulated period and has no effect.", x.min));
            } else if self.wind == 0.0 {
                idle.push(format!("Wind speed is 0 mph, so the wind shift at {} min has no effect.", x.min));
            } else if same_wind(from, x.angle) {
                idle.push(format!("The wind already comes from {}° at {} min, so this shift has no effect.", x.angle.round(), x.min));
            } else {
                from = x.angle;
                real.push(x);
            }
        }
        (real, idle)
    }

    /// why each wind shift that changes nothing does so
    pub fn idle_shifts(&self) -> Vec<String> {
        self.sorted_shifts().1
    }

    pub fn check(&self, p: &Place) -> Result<(), String> {
        let within = |what: &str, v: f64, lo: f64, hi: f64| {
            if (lo..=hi).contains(&v) { Ok(()) } else { Err(format!("{what} must be between {lo} and {hi}")) }
        };
        within("Residents", self.people.into(), 100.0, MAX_PEOPLE.into())?;
        within("Preparation", self.prep.into(), 1.0, 60.0)?;
        within("Wind speed", self.wind, 0.0, 80.0)?;
        within("Fuel moisture", self.fuel, 1.0, 25.0)?;
        within("Vegetation", self.vegetation, 0.0, 2.0)?;
        within("Added wind shifts", self.later_shifts.len() as f64, 0.0, 20.0)?;
        for x in std::iter::once(WindShift { min: self.shift, angle: self.shift_angle }).chain(self.later_shifts.iter().copied()) {
            within("Wind direction", x.angle, -3600.0, 3600.0)?;
            within("Wind shift", x.min.into(), 0.0, (HORIZON_S / 60) as f64)?;
        }
        within("Strategy", self.strategy.into(), 0.0, 9.0)?;
        within("Order delay", self.order_delay.into(), 0.0, 90.0)?;
        within("Buses", self.buses.into(), 0.0, 100.0)?;
        within("Accessible vans", self.vans.into(), 0.0, 100.0)?;
        within("Drivers", self.drivers.into(), 0.0, 200.0)?;
        within("Start time", self.time.into(), 0.0, 2.0)?;
        within("Fires", self.points.len() as f64, 1.0, 12.0)?;
        within("Perimeter points", self.poly.len() as f64, 0.0, 5000.0)?;
        within("Staged vehicles", self.saved.len() as f64, 0.0, 100.0)?;
        within("Imported facilities", self.imports.len() as f64, 0.0, 20.0)?;
        let trips: u32 = FACILITIES.iter().map(|f| f.1).sum::<u32>() + self.imports.iter().map(|f| f.trips.min(1000)).sum::<u32>();
        within("Accessible trips of all facilities together", trips.into(), 0.0, MAX_TRIPS.into())?;
        for f in &self.imports {
            within("Facility residents", f.residents.into(), 0.0, 2000.0)?;
            within("Facility trips", f.trips.into(), 0.0, 60.0)?;
            within("Boarding minutes", f.boarding.into(), 0.0, 120.0)?;
            f.check()?;
        }
        if self.points.iter().any(|q| !p.frame.holds(*q)) {
            return Err("Place fires inside the area.".into());
        }
        let xy = self.poly.iter().flatten().copied().chain(self.saved.iter().flat_map(|s| [s.x, s.y]));
        for v in xy {
            within("Map position", v, -50_000.0, 50_000.0)?;
        }
        if self.costs.iter().any(|c| !(1..=9_999_999).contains(c)) {
            return Err("Project costs must be between $1 and $9,999,999".into());
        }
        if self.seed >= 1 << 53 {
            return Err("Seed is too large".into());
        }
        self.epoch(p).map(|_| ())
    }

    fn start_min(&self) -> i64 {
        [120, 840, 1020][usize::from(self.time.min(2))]
    }

    /// second 0 is the evacuation order
    /// only places in california have their legal time zone
    /// elsewhere the clock is the zone time of the longitude which may be off by an hour or two
    fn epoch(&self, p: &Place) -> Result<String, String> {
        let bad = || format!("{:?} is not a date", self.date);
        let day = NaiveDate::parse_from_str(&self.date, "%Y-%m-%d").map_err(|_| bad())?;
        let m = self.start_min() as u32;
        let at = day.and_hms_opt(m / 60, m % 60, 0).ok_or_else(bad)?;
        let iso = |t: chrono::DateTime<FixedOffset>| t.to_rfc3339_opts(SecondsFormat::Secs, false);
        if p.source.hit.country == "us" && p.source.hit.detail.contains("California") {
            let t = chrono_tz::America::Los_Angeles.from_local_datetime(&at).earliest();
            return Ok(iso(t.ok_or("that local time does not exist on this date (clock change)")?.fixed_offset()));
        }
        let hours = (p.source.hit.lon / 15.0).round() as i32;
        let zone = FixedOffset::east_opt(hours * 3600).ok_or_else(bad)?;
        Ok(iso(zone.from_local_datetime(&at).single().ok_or_else(bad)?))
    }

    /// seconds after the order of a wall-clock HH:MM within the next twelve hours or else 0
    fn after_order(&self, hhmm: &str) -> i64 {
        let parse = || {
            let (h, m) = hhmm.split_once(':')?;
            let (h, m) = (h.trim().parse::<i64>().ok()?, m.trim().parse::<i64>().ok()?);
            ((0..24).contains(&h) && (0..60).contains(&m)).then_some(h * 60 + m)
        };
        parse().map(|t| (t - self.start_min()).rem_euclid(1440)).filter(|d| *d < 720).unwrap_or(0) * 60
    }
}

// the plan catalogue

const PEOPLE_PER_HOME: f64 = 2.5; // residents per home where nobody has typed a number
/// only for weighing exits against each other when sectors are assigned to them
const PEOPLE_PER_CAR: f64 = 3.0;
pub const MAX_PEOPLE: u32 = 120_000;

pub type Words = (&'static str, String);

fn listed(names: &[String]) -> String {
    match names {
        [] => "Nothing".into(),
        [a] => a.clone(),
        [a @ .., z] => format!("{} and {z}", a.join(", ")),
    }
}

pub struct Plans {
    /// exits on ordinary streets by falling capacity or all exits if there are only motorways
    pub surface: Vec<usize>,
    /// exit with a lane kept clear in the emergency access strategy
    /// this is the widest street with two lanes
    pub reserved: Option<usize>,
    pub widened: Vec<String>,
}
impl Plans {
    pub fn of(p: &Place) -> Self {
        let class = |e: usize| p.net.class[p.net.edges[e].id.as_str()].as_str();
        let mut surface: Vec<usize> = (0..p.exits.len()).filter(|i| !matches!(class(p.exits[*i].edges[0]), "motorway" | "trunk")).collect();
        if surface.is_empty() {
            surface = (0..p.exits.len()).collect();
        }
        let reserved = surface.iter().copied().find(|i| p.exits[*i].edges.iter().any(|e| p.net.edges[*e].lanes > 1));
        let mut length: BTreeMap<&str, f64> = BTreeMap::new();
        for (i, e) in p.net.edges.iter().enumerate() {
            if e.lanes == 1 && matches!(class(i), "primary" | "secondary" | "tertiary") && !e.name.starts_with("Unnamed") {
                *length.entry(&e.name).or_default() += e.length_m;
            }
        }
        let mut longest: Vec<_> = length.into_iter().collect();
        longest.sort_by(|a, b| b.1.total_cmp(&a.1));
        Self { surface, reserved, widened: longest.into_iter().take(3).map(|x| x.0.to_string()).collect() }
    }
    /// exits that get backup signals
    /// the busiest one belongs to the redesign
    fn powered(&self) -> Vec<usize> {
        self.surface.iter().copied().skip(1).take(3).collect()
    }
    pub fn projects(&self, p: &Place) -> [Words; 6] {
        let exit = |i: &usize| p.exits[*i].name.clone();
        [
            ("Accessible transport agreement", "Four more accessible vans with drivers".into()),
            (
                "Backup traffic signals",
                match &self.powered()[..] {
                    [] => "No further exit is available".into(),
                    some => format!("20% more capacity at {}", listed(&some.iter().map(exit).collect::<Vec<_>>())),
                },
            ),
            (
                "Vehicle staging area",
                format!("Configured vans and buses wait at {}. Vehicles from other interventions are not included", p.park.name),
            ),
            ("School transport expansion", "Four more buses with drivers; no school-run delay".into()),
            ("Intersection redesign", format!("45% more capacity at the {} exit", exit(&self.surface[0]))),
            (
                "Secondary road upgrade",
                if self.widened.is_empty() {
                    "No suitable single-lane street in this area".into()
                } else {
                    format!("Second lane on {}", listed(&self.widened))
                },
            ),
        ]
    }
    pub fn strategies(&self, p: &Place) -> [Words; 10] {
        [
            ("Simultaneous", "All zones depart with the order".into()),
            ("Existing zones", "Each sector uses its two nearest exits that the fire does not reach by the deadline".into()),
            ("Phased alerts", "The half of the area farther from the fire leaves 15 minutes later".into()),
            (
                "Fixed sector exits",
                "Three exits per sector by map distance. Nine in ten drivers follow traffic information. Routes can cross and congest each other".into(),
            ),
            ("Higher occupancy", "One car per household".into()),
            (
                "Emergency access",
                self.reserved.map_or_else(
                    || "No exit has a spare lane, so this has no effect".into(),
                    |i| format!("One lane of the {} exit is kept clear for responders", p.exits[i].name),
                ),
            ),
            ("Traffic control", "Officers at every exit, each with 15% more capacity".into()),
            ("School buses", "Schools leave by bus convoy without waiting for parents".into()),
            ("Pre-positioning", format!("Vans and buses wait at {}", p.park.name)),
            (
                "Coordinated routes",
                "Each sector is told the exits it reaches soonest by road, counting the queue there. Uses only what is known when the order is given".into(),
            ),
        ]
    }
}

pub fn idle_projects(sc: &Scenario) -> Vec<(usize, &'static str)> {
    let plain = |s: &Scenario| {
        let mut s = s.clone();
        (s.intervention, s.plan) = (vec![], vec![]);
        s
    };
    // projects change vehicles and crews plus exits and streets and release times
    // without the people the comparison is quick enough to run at every touch of a slider
    let sc = &Scenario { person: vec![], household: vec![], request: vec![], hazard: vec![], ..sc.clone() };
    let base = plain(sc);
    (0..6)
        .filter_map(|i| {
            let x = sc.intervention.iter().find(|x| x.id.as_str() == project(i))?;
            if x.patch.is_empty() {
                return Some((i, "There is nothing here that this could improve."));
            }
            let with = sc.with_interventions(std::slice::from_ref(&x.id)).ok()?;
            (plain(&with) == base).then_some((i, "The current settings already include this."))
        })
        .collect()
}

pub const FACILITIES: [(u32, u32); 3] = [(84, 7), (46, 6), (58, 6)];

pub const FOLLOWED: [&str; 3] = ["household-1842", "household-0417", "household-2290"];

const SCHOOL_ZONE: &str = "schools";
fn sector_id(i: usize) -> String {
    format!("sector-{}", i + 1)
}
pub fn zone_names() -> BTreeMap<String, &'static str> {
    let mut m: BTreeMap<String, &'static str> = SECTORS.iter().enumerate().map(|(i, n)| (sector_id(i), *n)).collect();
    m.insert(SCHOOL_ZONE.into(), "School pickup");
    m
}
fn dist(a: P, b: P) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// a fire outline at one moment in map metres
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FireShape {
    pub t_s: i64,
    pub rings: Vec<Vec<[f64; 2]>>,
}

/// the order comes this long after the first ignition and further fires start a little later
const BURNING_BEFORE_S: f64 = 3600.0;
const LATER_FIRES_S: f64 = 2400.0;
const RATE_MPS: f64 = 0.15; // windless rate of spread over dry average fuel
/// example gains that double the rate in a wind of 20 m/s or up a slope of 50%
const SPREAD: SpreadParams = SpreadParams { wind_gain: 0.05, slope_gain: 2.0, extinction: 0.3, max_mps: 2.0 };

/// smooth patches of faster and slower burning between 0 and 1 on top of the mapped land cover
/// a fixed pattern and not data
fn patch(x: f64, y: f64) -> f64 {
    let wave = |a: f64, b: f64, c: f64| (a * x + b * y + c).sin();
    let v = wave(0.31, 0.17, 0.4) + 0.7 * wave(-0.23, 0.52, 1.9) + 0.6 * wave(0.71, -0.44, 3.1) + 0.4 * wave(1.1, 0.93, 5.2);
    0.5 + v / 5.4
}

/// when fire reaches each cell in seconds after the order and negative before it
struct Arrival {
    s: Vec<f64>,
    /// the second of each wind shift and what the arrivals would have been without it
    /// a front between two cells advances with the wind of the moment
    /// so its position at any time must not depend on a shift that is still to come
    until: Vec<(f64, Vec<f64>)>,
    cols: usize,
    rows: usize,
}
impl Arrival {
    /// how far the front has come at t from a cell burning since va towards cell b
    /// b is not burning yet and the result goes from 0 to 1 and never back
    fn progress(&self, va: f64, b: usize, t: f64) -> f64 {
        let (mut from, mut done, mut shown) = (va, 0.0, 0.0_f64);
        let epochs = self.until.iter().map(|(at, a)| (*at, a)).chain([(f64::INFINITY, &self.s)]);
        for (end, arrival) in epochs.filter(|(end, _)| *end > va) {
            // where the front would get to
            // one that never arrives stops half-way on the line between the two
            let to = t.min(end);
            shown = shown.max(if arrival[b].is_infinite() { 0.5 } else { done + (1.0 - done) * (to - from) / (arrival[b] - from) });
            if t <= end {
                break;
            }
            if arrival[b].is_finite() {
                done += (1.0 - done) * (end - from) / (arrival[b] - from);
            }
            from = end;
        }
        shown
    }
    fn at(&self, p: P) -> f64 {
        let c = |v: f64, n: usize| (v / CELL_M).floor().clamp(0.0, (n - 1) as f64) as usize;
        self.s[c(p[1], self.rows) * self.cols + c(p[0], self.cols)]
    }
}

/// the engine's experimental spread raster over the real terrain and land cover
///
/// wind and slope and moisture and ember spotting are the raster's own model
/// the rates and gains are exercise assumptions so this is a plausible fire and not a forecast
fn arrival(s: &Settings, p: &Place) -> Result<Arrival, String> {
    let (cols, rows) = (p.fuel.cols, p.fuel.rows);
    let cell = |q: P| {
        let at = |v: f64, n: usize| (v / CELL_M).floor().clamp(0.0, (n - 1) as f64) as usize;
        at(q[1], rows) * cols + at(q[0], cols)
    };
    let mut raster = Raster::uniform(cols, rows, CELL_M, 0.0);
    raster.elevation_m.clone_from(&p.fuel.elevation_m);
    for (c, rate) in raster.base_mps.iter_mut().enumerate() {
        *rate = RATE_MPS * p.fuel.rate[c] * (0.6 + 0.4 * s.vegetation) * (0.5 + patch((c % cols) as f64, (c / cols) as f64));
    }
    let burns = |c: usize| p.fuel.rate[c] > 0.0;

    let mut ignitions: Vec<(usize, f64)> =
        s.points.iter().enumerate().map(|(i, q)| (cell(*q), if i == 0 { 0.0 } else { LATER_FIRES_S })).collect();
    if s.poly.len() >= 3 {
        // the drawn area replaces the main fire and all of it burns when the order comes
        ignitions.remove(0);
        cells_inside(std::slice::from_ref(&s.poly), CELL_M, cols, rows, |x, y| {
            if burns(y * cols + x) {
                ignitions.push((y * cols + x, BURNING_BEFORE_S));
            }
        });
        if ignitions.is_empty() {
            return Err("The drawn area is too small, or nothing in it burns.".into());
        }
    } else if ignitions.iter().any(|i| !burns(i.0)) {
        return Err("Nothing burns there: the map shows water, sand or rock.".into());
    }

    let wind = |start_s: f64, wind_from_deg: f64| Weather { start_s, wind_mps: s.wind * MPH, wind_from_deg, moisture: s.fuel / 100.0 };
    let mut weather = vec![wind(0.0, f64::from(s.dir) * 45.0)];
    let (shifts, _) = s.sorted_shifts();
    weather.extend(shifts.iter().map(|x| wind(BURNING_BEFORE_S + f64::from(x.min) * 60.0, x.angle)));
    let embers = Spotting { seed: s.seed, probability: 0.03, max_distance_m: 900.0, min_delay_s: 300.0, max_delay_s: 1200.0 };
    let end = BURNING_BEFORE_S + HORIZON_S as f64;
    let spread = |weather: &[Weather]| -> Result<Vec<f64>, String> {
        let out = raster.spread(&ignitions, weather, &SPREAD, s.spot.then_some(&embers), end).map_err(|e| e.message)?;
        Ok(out.arrival_s.into_iter().map(|t| t - BURNING_BEFORE_S).collect())
    };

    let until =
        shifts.iter().enumerate().map(|(i, x)| Ok((f64::from(x.min) * 60.0, spread(&weather[..=i])?))).collect::<Result<_, String>>()?;
    Ok(Arrival { s: spread(&weather)?, until, cols, rows })
}

/// fire outlines every five minutes
fn shapes(a: &Arrival) -> Vec<FireShape> {
    (0..=HORIZON_S).step_by(FIRE_STEP_MIN as usize * 60).map(|t_s| FireShape { t_s, rings: outlines(a, t_s as f64, CELL_M) }).collect()
}
pub fn fire(s: &Settings) -> Result<Vec<FireShape>, String> {
    let p = place::open(&s.place)?;
    s.check(&p)?;
    Ok(shapes(&arrival(s, &p)?))
}

/// outer outlines of the cells reached by t in map metres
/// marching squares between cell centres with unburnt islands counted as burnt
fn outlines(a: &Arrival, t: f64, unit: f64) -> Vec<Vec<[f64; 2]>> {
    // one ring of never-reached cells around the raster closes every outline
    let (cols, rows) = (a.cols, a.rows);
    let (w, h) = (cols + 2, rows + 2);
    let cell = |x: usize, y: usize| (y - 1) * cols + x - 1;
    let at = |x: usize, y: usize| {
        if x == 0 || y == 0 || x == w - 1 || y == h - 1 { f64::INFINITY } else { a.s[cell(x, y)] }
    };
    let edge = |q: (usize, usize)| q.0 == 0 || q.1 == 0 || q.0 == w - 1 || q.1 == h - 1;
    // where the front lies between a burnt and an unburnt centre
    // strictly between so outlines never touch
    let between = |p: (usize, usize), q: (usize, usize)| {
        let (p, q) = if at(p.0, p.1) <= t { (p, q) } else { (q, p) };
        let f = if edge(q) { 0.5 } else { a.progress(at(p.0, p.1), cell(q.0, q.1), t).clamp(0.05, 0.95) };
        let mix = |p: usize, q: usize| (p as f64 + (q as f64 - p as f64) * f - 0.5) * unit;
        [mix(p.0, q.0), mix(p.1, q.1)]
    };
    type Side = ((usize, usize), (usize, usize));
    let mut next: BTreeMap<Side, Side> = BTreeMap::new();
    for y in 0..h - 1 {
        for x in 0..w - 1 {
            let corner = [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)];
            let burnt = corner.map(|c| at(c.0, c.1) <= t);
            let side = |i: usize| (corner[i].min(corner[(i + 1) % 4]), corner[i].max(corner[(i + 1) % 4]));
            for i in (0..4).filter(|i| burnt[*i] && !burnt[(i + 1) % 4]) {
                // walk back over the burnt corners to where this patch begins
                // patches that touch only at a corner stay separate
                let mut j = i;
                while burnt[(j + 3) % 4] {
                    j = (j + 3) % 4;
                }
                next.insert(side(i), side((j + 3) % 4));
            }
        }
    }

    let mut rings = vec![];
    while let Some((&start, _)) = next.iter().next() {
        let (mut ring, mut e) = (vec![], start);
        while let Some(n) = next.remove(&e) {
            ring.push(between(e.0, e.1));
            e = n;
        }
        let area: f64 = (0..ring.len())
            .map(|i| {
                let (a, b): ([f64; 2], [f64; 2]) = (ring[i], ring[(i + 1) % ring.len()]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum();
        rings.push((area, ring));
    }
    let turn = rings.iter().map(|r| r.0).max_by(|a, b| a.abs().total_cmp(&b.abs())).unwrap_or(0.0).signum();
    rings.into_iter().filter(|r| r.0 * turn > 0.0).map(|r| r.1).collect()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub residents: u32,
    pub in_area: u32,
    pub at_school: u32,
    pub households: u32,
    pub cars: u32,
    pub no_driver: u32,
    /// accessible trips asked for by the facilities and the followed household
    /// a trip is a booking and not a person or a vehicle
    pub trips: u32,
    /// people who wait for a bus or a van and each is named in exactly one request
    pub ride_people: u32,
    /// those of them at a neighbourhood stop
    /// the rest are at a facility or the followed home
    pub bus_people: u32,
    pub bus_requests: u32,
    pub guests: u32,
    /// residents and staff of the care homes
    /// staff are counted in in_area and never as residents
    pub facility_residents: u32,
    pub facility_staff: u32,
    /// vehicles left out because nobody on duty may drive them
    pub undriven_vans: u32,
    pub undriven_buses: u32,
    /// longest assumed walk to a stop
    pub walk_max_s: u32,
}

/// golden-ratio sequence that spreads evenly without random numbers
fn spread(i: u32, salt: u32) -> f64 {
    (f64::from(i) * 0.618_033_988_749_895 + f64::from(salt) * 0.754_877_666).fract()
}

struct Builder<'a> {
    s: &'a Settings,
    p: Arc<Place>,
    plans: Plans,
    sc: Scenario,
    share: Vec<f64>,
    lived_in: BTreeSet<usize>,
    /// exits that the fire has not reached by the deadline or all of them if none is left
    open_exits: Vec<usize>,
    /// whether each exit is clear of the fire when the order is given
    clear_now: Vec<bool>,
    schools: Vec<String>,
    zone_of_building: BTreeMap<String, String>,
    counts: Counts,
}

pub fn build(s: &Settings) -> Result<(Scenario, Counts), String> {
    let mut b = Builder::new(s, "studio")?;
    b.population();
    b.riders(true);
    b.fleet();
    // a vehicle nobody can drive changes nothing
    // but an idle one makes the dispatcher replan the whole thing at every update
    for (class, of) in [(VehicleClass::Van, "van"), (VehicleClass::Bus, "bus")] {
        let mut crews = b.sc.crew.iter().filter(|c| c.qualifications.iter().any(|q| q == of)).count();
        let before = b.sc.vehicle.len();
        b.sc.vehicle.retain(|v| {
            let keep = v.class != class || crews > 0;
            crews -= usize::from(v.class == class && crews > 0);
            keep
        });
        let gone = (before - b.sc.vehicle.len()) as u32;
        if class == VehicleClass::Van { b.counts.undriven_vans = gone } else { b.counts.undriven_buses = gone }
    }
    b.projects();
    b.exit_losses();
    Ok((b.sc, b.counts))
}

/// only the facilities with their riders and the vans which is what the exact fleet search looks at
pub fn build_fleet_only(s: &Settings) -> Result<Scenario, String> {
    let mut b = Builder::new(s, "studio-fleet")?;
    b.riders(false);
    b.fleet();
    // buses serve neighbourhood stops and not facilities
    b.sc.vehicle.retain(|v| v.class == VehicleClass::Van);
    b.sc.crew.retain(|c| c.qualifications.iter().any(|q| q == "van"));
    b.sc.hazard.clear();
    b.sc.hazard_rule.clear();
    Ok(b.sc)
}

/// the town with fixed departure times as the feasibility bound requires
/// each household leaves at its typical time
/// whoever does not own a car is outside the vehicle bound
pub fn build_fixed_cohort(s: &Settings) -> Result<Scenario, String> {
    let (mut sc, _) = build(s)?;
    let prep = f64::from(s.prep) * 60.0;
    for (i, h) in sc.household.iter_mut().enumerate() {
        // between half and one and a half times the typical preparation plus two minutes to react
        h.ready_s = Some((120.0 + prep * (0.5 + spread(i as u32, 9))) as i64);
    }
    sc.run.id = "studio-bound".into();
    sc.intervention.clear();
    sc.plan.clear();
    sc.stress = None;
    sc.hazard.clear();
    sc.hazard_rule.clear();
    Ok(sc)
}

impl<'a> Builder<'a> {
    fn new(s: &'a Settings, id: &str) -> Result<Self, String> {
        let p = place::open(&s.place)?;
        s.check(&p)?;
        let mut sc = Scenario {
            schema_version: 1,
            run: RunConfig {
                id: id.into(),
                epoch: s.epoch(&p)?,
                tick_ms: 2000,
                horizon_s: HORIZON_S,
                seed: s.seed,
                crs: p.frame.crs(),
                mode: RunMode::Synthetic,
                evidence_manifest: None,
                title: format!("{} (exercise)", s.title),
                deadline_s: Some(DEADLINE_S),
            },
            tables: BTreeMap::new(),
            behavior: Self::behaviour(s),
            routing: RoutingConfig {
                update_s: 300,
                information_lag_s: 300,
                compliance: if s.strategy == 3 { 0.9 } else { 0.5 },
                cooldown_s: 600,
                hysteresis: 0.1,
            },
            dispatch: DispatchConfig {
                replan_s: 60,
                single_pickup: true,
                local_search_moves: 10,
                travel: vec![],
                return_to_depot: false,
                ..Default::default()
            },
            node: vec![],
            edge: vec![],
            movement: vec![],
            turn_ban: vec![],
            signal: vec![],
            junction: vec![],
            contraflow: vec![],
            portal: vec![],
            zone: vec![],
            building: vec![],
            household: vec![],
            person: vec![],
            cue: vec![],
            outage: vec![],
            background: vec![],
            hazard: vec![],
            hazard_rule: vec![],
            disruption: vec![],
            provider: vec![],
            contract: vec![],
            vehicle: vec![],
            crew: vec![],
            request: vec![],
            destination: vec![],
            intervention: vec![],
            plan: vec![],
            cut: None,
            stress: None,
        };
        sc.run.title = sc.run.title.chars().take(120).collect();

        let mut sum = 0.0;
        let total = p.dwellings();
        let share = p.homes.iter().map(|h| {
            sum += h.dwellings / total;
            sum
        });
        let share = share.collect();
        let burning = arrival(s, &p)?;
        let mut open_exits: Vec<usize> = (0..p.exits.len()).filter(|i| burning.at(p.exits[*i].at) > DEADLINE_S as f64).collect();
        let clear_now = p.exits.iter().map(|x| burning.at(x.at) > 0.0).collect();
        if open_exits.is_empty() {
            open_exits = (0..p.exits.len()).collect();
        }
        let plans = Plans::of(&p);
        let (lived_in, zone_of_building, counts) = Default::default();
        let mut b = Self { s, p, plans, sc, share, lived_in, open_exits, clear_now, schools: vec![], zone_of_building, counts };
        b.streets();
        b.places();
        b.alerts();
        b.fire(&burning);
        Ok(b)
    }

    fn behaviour(s: &Settings) -> BehaviorConfig {
        let prep = f64::from(s.prep) * 60.0;
        let heard = |channel, p_receive, delay, p_act| ChannelModel { channel, p_receive, delay, p_comprehend: 0.98, p_act };
        BehaviorConfig {
            channels: vec![
                heard(Channel::Cellular, 0.85, Triangular::new(0.0, 60.0, 600.0), 0.95),
                heard(Channel::Broadcast, 0.5, Triangular::new(0.0, 300.0, 1200.0), 0.9),
                heard(Channel::InPerson, 0.9, Triangular::new(0.0, 600.0, 1800.0), 0.97),
            ],
            decision: Triangular::new(0.0, 60.0, 600.0),
            preparation: Triangular::new(prep * 0.4, prep, prep * 2.0),
            second_vehicle: Triangular::new(0.0, 60.0, 300.0),
            enabled_kinds: vec![CueKind::Warning, CueKind::Order, CueKind::DoorKnock],
            background_scale: 1.0,
            boarding_s: 60.0,
            assumption_id: "ASSUME-studio-behaviour".into(),
        }
    }

    fn streets(&mut self) {
        let net = &self.p.net;
        self.sc.node.clone_from(&net.nodes);
        self.sc.edge.clone_from(&net.edges);
        self.sc.movement.clone_from(&net.movements);
        self.sc.turn_ban.clone_from(&net.turn_bans);
        self.sc.signal.clone_from(&net.signals);
        self.sc.junction.clone_from(&net.junctions);
        for (i, x) in self.p.exits.iter().enumerate() {
            for (k, e) in x.edges.iter().enumerate() {
                self.sc.portal.push(Portal {
                    id: portal(&x.id, k).as_str().into(),
                    edge: net.edges[*e].id.clone(),
                    service_pcu_h: self.exit_service(i, k),
                    receiving_id: "outside".into(),
                });
            }
        }
        if let Some(x) = self.reserved() {
            for e in &self.p.exits[x].edges {
                // the engine keeps edges in the order of their ids as the place does
                self.sc.edge[*e].lanes = (self.sc.edge[*e].lanes - 1).max(1);
            }
        }
    }
    fn reserved(&self) -> Option<usize> {
        self.plans.reserved.filter(|_| self.s.strategy == 5)
    }
    fn portals(&self, exit: usize) -> impl Iterator<Item = PortalId> + '_ {
        let x = &self.p.exits[exit];
        (0..x.edges.len()).map(|k| portal(&x.id, k).as_str().into())
    }

    /// capacity of one road of an exit before any project
    /// resources go to the widest exits first
    fn exit_service(&self, i: usize, k: usize) -> f64 {
        let (s, x) = (self.s, &self.p.exits[i]);
        let lanes = f64::from(self.p.net.edges[x.edges[k]].lanes);
        let kept = if self.reserved() == Some(i) && lanes > 1.0 { (lanes - 1.0) / lanes } else { 1.0 };
        let staffed = s.strategy == 6 || (s.traffic_staff / 3) as usize > i;
        let powered = s.signals as usize > i;
        x.pcu_h[k] * kept * if staffed { 1.15 } else { 1.0 } * if powered { 1.1 } else { 1.0 }
    }

    fn building(&mut self, id: &str, at: &Stop, zone: Option<&str>) {
        let zone = zone.map_or_else(|| sector_id(self.p.sector(at.at)), Into::into);
        let w = self.p.frame.to_world(at.at);
        self.sc.building.push(Building {
            id: id.into(),
            zone: zone.as_str().into(),
            units: 1,
            entrance: self.p.net.edges[at.edge].id.clone(),
            offset_m: at.offset_m,
            weight: 1.0,
            x_m: Some(w[0]),
            y_m: Some(w[1]),
        });
        self.zone_of_building.insert(id.into(), zone);
    }

    /// exits each sector is told to use where empty means any
    fn guidance(&self, middle: &[Option<P>], people: &[f64]) -> Vec<Vec<PortalId>> {
        let p = &self.p;
        let km = |m: &Option<P>, x: usize| dist(p.exits[x].at, m.unwrap_or_default()) / 1000.0;
        let use_exits: Vec<Vec<usize>> = match self.s.strategy {
            1 => middle
                .iter()
                .map(|m| {
                    let mut near = if m.is_some() { self.open_exits.clone() } else { vec![] };
                    near.sort_by(|a, b| km(m, *a).total_cmp(&km(m, *b)));
                    near.truncate(2);
                    near
                })
                .collect(),
            3 => {
                let share: Vec<_> = middle.iter().zip(people).map(|(m, n)| m.map(|_| *n)).collect();
                let km: Vec<Vec<f64>> = middle.iter().map(|m| (0..p.exits.len()).map(|x| km(m, x)).collect()).collect();
                let capacity: Vec<f64> = p.exits.iter().map(|x| x.capacity()).collect();
                guidance::by_distance(&share, &km, &capacity, &self.open_exits)
            }
            9 => {
                let (minutes, capacity) = self.by_road();
                let cars = f64::from(self.s.people) / PEOPLE_PER_CAR;
                let areas: Vec<_> =
                    minutes.into_iter().zip(people).map(|(minutes, n)| guidance::Demand { cars: n * cars, minutes }).collect();
                guidance::by_road(&areas, &capacity)
            }
            _ => vec![vec![]; middle.len()],
        };
        use_exits.into_iter().map(|v| v.into_iter().flat_map(|x| self.portals(x).collect::<Vec<_>>()).collect()).collect()
    }

    /// mean free-flow minutes from each sector to each exit with None where most homes have no way there
    /// the second part is what can both reach an exit from the homes and pass it in cars an hour
    /// exits that burn when the order is given count as closed
    /// what the fire does later is not known then and not used
    fn by_road(&self) -> (Vec<Vec<Option<f64>>>, Vec<f64>) {
        let p = &self.p;
        let node: BTreeMap<&str, usize> = p.net.nodes.iter().enumerate().map(|(i, n)| (n.id.as_str(), i)).collect();
        let ends: Vec<(usize, usize)> = p.net.edges.iter().map(|e| (node[e.from.as_str()], node[e.to.as_str()])).collect();
        let seconds: Vec<f64> = p.net.edges.iter().map(|e| e.length_m / e.v_mps).collect();
        let mut into: Vec<Vec<usize>> = vec![vec![]; node.len()];
        for (e, (_, to)) in ends.iter().enumerate() {
            into[*to].push(e);
        }

        let mut minutes = vec![vec![None; p.exits.len()]; SECTORS.len()];
        let mut capacity = vec![0.0; p.exits.len()];
        for (x, exit) in p.exits.iter().enumerate().filter(|(x, _)| self.clear_now[*x]) {
            let mut from = vec![f64::INFINITY; p.net.edges.len()];
            let mut heap: BTreeSet<(u64, usize)> = exit.edges.iter().map(|e| (0, *e)).collect();
            exit.edges.iter().for_each(|e| from[*e] = 0.0);
            while let Some((_, e)) = heap.pop_first() {
                for b in &into[ends[e].0] {
                    let t = from[e] + seconds[e];
                    if t < from[*b] {
                        heap.remove(&(from[*b].to_bits(), *b));
                        from[*b] = t;
                        heap.insert((t.to_bits(), *b));
                    }
                }
            }
            let mut sum = vec![[0.0; 3]; SECTORS.len()];
            for h in &p.homes {
                let (e, s) = (h.stop.edge, &mut sum[h.sector]);
                s[2] += h.dwellings;
                if from[e].is_finite() {
                    let rest = (p.net.edges[e].length_m - h.stop.offset_m).max(0.0) / p.net.edges[e].v_mps;
                    (s[0], s[1]) = (s[0] + h.dwellings * (from[e] + rest) / 60.0, s[1] + h.dwellings);
                }
            }
            for (i, s) in sum.iter().enumerate() {
                minutes[i][x] = (2.0 * s[1] > s[2]).then(|| s[0] / s[1]);
            }
            capacity[x] = self.way_to(x, &ends, node.len());
        }
        (minutes, capacity)
    }
    fn way_to(&self, x: usize, ends: &[(usize, usize)], nodes: usize) -> f64 {
        let (p, exit) = (&self.p, &self.p.exits[x]);
        let (source, sink) = (nodes, nodes + 1);
        let mut net = FlowNet::new(nodes + 2);
        let per_hour = |e: usize| (p.net.edges[e].q_pcu_h_lane * f64::from(p.net.edges[e].lanes)) as u64;
        let starts: BTreeSet<usize> = p.homes.iter().map(|h| ends[h.stop.edge].1).collect();
        let arcs = starts
            .into_iter()
            .map(|n| (source, n, INFINITE))
            .chain(ends.iter().enumerate().filter(|(e, _)| !exit.edges.contains(e)).map(|(e, (a, b))| (*a, *b, per_hour(e))));
        let out = exit.edges.iter().enumerate().map(|(k, e)| (ends[*e].0, sink, self.exit_service(x, k) as u64));
        let built = arcs.chain(out).try_for_each(|(a, b, c)| net.add(a, b, c).map(|_| ()));
        built.and_then(|()| net.max_flow(source, sink)).map_or_else(|_| exit.capacity(), |f| f as f64)
    }

    fn places(&mut self) {
        let p = self.p.clone();
        let mut sum = [[0.0; 3]; 9];
        for h in &p.homes {
            let x = &mut sum[h.sector];
            *x = [x[0] + h.stop.at[0] * h.dwellings, x[1] + h.stop.at[1] * h.dwellings, x[2] + h.dwellings];
        }
        let middle: Vec<Option<P>> = sum.iter().map(|x| (x[2] > 0.0).then(|| [x[0] / x[2], x[1] / x[2]])).collect();
        let part: Vec<f64> = sum.iter().map(|x| x[2] / p.dwellings()).collect();
        let guidance = self.guidance(&middle, &part);
        let fire = self.s.points[0];
        let mut far: Vec<f64> = middle.iter().flatten().map(|m| dist(*m, fire)).collect();
        far.sort_by(f64::total_cmp);
        let half_way = far[far.len() / 2];
        let base = i64::from(self.s.order_delay) * 60;
        for i in 0..9 {
            let later = self.s.strategy == 2 && middle[i].is_some_and(|m| dist(m, fire) >= half_way);
            self.sc.zone.push(Zone {
                id: sector_id(i).as_str().into(),
                geometry: vec![],
                name: SECTORS[i].into(),
                portals: guidance[i].clone(),
                release_offset_s: base + if later { 900 } else { 0 },
            });
        }
        let hold = base + if self.s.strategy == 7 { 0 } else { 600 };
        self.sc.zone.push(Zone {
            id: SCHOOL_ZONE.into(),
            geometry: vec![],
            name: "School pickup".into(),
            portals: vec![],
            release_offset_s: hold,
        });

        for (i, x) in p.schools.iter().enumerate() {
            let id = format!("school-{}", i + 1);
            self.building(&id, &x.stop, Some(SCHOOL_ZONE));
            self.schools.push(id);
        }
        for (i, x) in p.care.iter().enumerate() {
            self.building(&format!("facility-{}", i + 1), &x.stop, None);
        }
        let town =
            middle.iter().flatten().zip(part.iter().filter(|x| **x > 0.0)).fold([0.0, 0.0], |a, (m, k)| [a[0] + m[0] * k, a[1] + m[1] * k]);
        for (id, f) in [("home-1842", 0.3), ("home-0417", 0.5), ("home-2290", 0.7)] {
            let at = [p.ignition[0] + (town[0] - p.ignition[0]) * f, p.ignition[1] + (town[1] - p.ignition[1]) * f];
            let h = p.homes.iter().min_by(|a, b| dist(a.stop.at, at).total_cmp(&dist(b.stop.at, at))).expect("a place has homes");
            self.building(id, &h.stop, None);
        }
        for (id, x) in [("depot", &p.depot), ("park", &p.park), ("shelter", &p.shelter), ("evacuation-centre", &p.centre)] {
            self.building(id, &x.stop, None);
        }
        let place = |id: &str, name: &str, site: Option<&str>, capacity: &[(Assistance, u32)], unload_s| Destination {
            id: id.into(),
            name: name.into(),
            site: site.map(Into::into),
            capacity_by_type: capacity.iter().copied().collect(),
            open_intervals: vec![],
            loading_bays: None,
            unload_s,
        };
        let beds = [(Assistance::None, 180), (Assistance::Ride, 120), (Assistance::Wheelchair, 60)];
        self.sc.destination = vec![
            place("outside", "Outside the area", None, &[], 0),
            place("civic-shelter", &p.shelter.name, Some("shelter"), &beds, 0),
            place("evacuation-centre", "Evacuation centre", Some("evacuation-centre"), &[], 0),
        ];
        for (id, name) in [("shared", "Shared accessible fleet"), ("transit", "Neighbourhood buses")] {
            self.sc.provider.push(Provider { id: id.into(), name: name.into(), aliases: vec![] });
        }
        let busy = [0.1, 1.0, 1.8][usize::from(self.s.time.min(2))];
        for (i, (from, to, per_h)) in p.through.iter().enumerate() {
            self.sc.background.push(BackgroundDemand {
                id: format!("through-{}", i + 1).as_str().into(),
                from_edge: p.net.edges[*from].id.clone(),
                to_portal: portal(&p.exits[*to].id, 0).as_str().into(),
                start_s: 0,
                end_s: 3600,
                vehicles_per_h: per_h * busy,
                assumption_id: Some("ASSUME-studio-through-traffic".into()),
            });
        }
    }

    fn alerts(&mut self) {
        let zones: Vec<_> = self.sc.zone.iter().map(|z| z.id.clone()).collect();
        for zone in zones {
            for (kind, channel, at) in [
                (CueKind::Order, Channel::Cellular, 0),
                (CueKind::Order, Channel::Broadcast, 300),
                (CueKind::DoorKnock, Channel::InPerson, 900),
            ] {
                self.sc.cue.push(Cue {
                    id: format!("{}-{at}", zone.as_str()).as_str().into(),
                    zone: zone.clone(),
                    kind,
                    channel,
                    issued_s: at,
                    available_s: at,
                    source: "exercise".into(),
                    assumption_id: Some("ASSUME-studio-alerts".into()),
                    p_receive: None,
                });
            }
        }
    }

    fn fire(&mut self, a: &Arrival) {
        for f in shapes(a) {
            self.sc.hazard.push(Hazard {
                id: format!("fire-{:03}", f.t_s / 60).as_str().into(),
                geometry: f.rings.iter().map(|r| vec![r.iter().map(|q| self.p.frame.to_world(*q)).collect()]).collect(),
                observed_s: f.t_s,
                available_s: f.t_s + 120,
                kind: HazardKind::FirePerimeter,
                confidence: Confidence::Unknown,
                source_id: None,
            });
        }
        self.sc.hazard_rule.push(HazardRule {
            id: "fire-closes-road".into(),
            kind: HazardKind::FirePerimeter,
            mode: DisruptionMode::EntryBan,
            factor: 1.0,
            buffer_m: 0.0,
            lag_s: 0,
            duration_s: None,
            assumption_id: "ASSUME-studio-fire-closes-roads".into(),
        });
    }

    fn household(&mut self, id: &str, building: &str, cars: u32, drivers: u32, people: &[Assistance], kind: PersonKind) {
        let used = if self.s.strategy == 4 { cars.min(1) } else { cars.min(2) };
        self.sc.household.push(Household {
            id: id.into(),
            building: building.into(),
            vehicles: cars,
            drivers,
            policy: if cars > 0 && drivers > 0 { HouseholdPolicy::SelfDrive } else { HouseholdPolicy::AwaitRide },
            ready_s: None,
            vehicles_used: used.max(1),
        });
        for (i, a) in people.iter().enumerate() {
            self.sc.person.push(Person {
                id: format!("{id}-{i}").as_str().into(),
                household: id.into(),
                initial_site: None,
                assistance: *a,
                care_group: None,
                kind,
                present: true,
            });
        }
        if cars > 0 && drivers > 0 {
            self.counts.cars += used.min(drivers).min(people.len() as u32);
        }
        self.counts.households += 1;
        self.counts.in_area += people.len() as u32;
    }

    fn home(&mut self, f: f64) -> String {
        let i = self.share.partition_point(|h| *h < f).min(self.share.len() - 1);
        let id = format!("building-{i:06}");
        if self.lived_in.insert(i) {
            let stop = self.p.homes[i].stop.clone();
            self.building(&id, &stop, None);
        }
        id
    }

    fn population(&mut self) {
        const SIZES: [u32; 10] = [2, 3, 1, 4, 2, 5, 3, 2, 4, 3];
        let s = self.s;
        self.counts.residents = s.people;
        let t = usize::from(s.time.min(2));
        let at_home = (f64::from(s.people) * [0.92, 0.41, 0.58][t]) as u32;
        let children = if s.time == 1 && s.school { (f64::from(s.people) * 0.0904) as u32 } else { 0 };
        self.counts.at_school = children;

        let family = if children > 0 { self.schools[0].clone() } else { "home-0417".into() };
        self.household(FOLLOWED[1], &family, 1, 2, &[Assistance::None; 4], PersonKind::Resident);

        let (mut left, mut i) = (children.saturating_sub(1), 0);
        let mut parents = 0;
        while left > 0 {
            let kids = (1 + u32::from(i % 5 < 3)).min(left);
            let people = vec![Assistance::None; 1 + kids as usize];
            let school = self.schools[i as usize % self.schools.len()].clone();
            self.household(&format!("family-{i:05}"), &school, 1, 1, &people, PersonKind::Resident);
            left -= kids;
            parents += 1;
            i += 1;
        }

        let mut left = at_home.saturating_sub(parents + 7);
        let quota = s.need.min(left / 2);
        let mut guests = vec![];
        for i in 0..quota {
            let people = vec![Assistance::Ride; if i % 5 < 3 { 2 } else { 1 }.min(left as usize)];
            left -= people.len() as u32;
            // ASSUME-studio-neighbour-rides lets four in five ride with a neighbour who has a car
            if i % 5 != 0 {
                guests.push((i, people.len()));
                continue;
            }
            let home = self.home(spread(i, 3));
            self.household(&format!("carless-{i:05}"), &home, 0, 0, &people, PersonKind::Resident);
        }
        let mut i = 0;
        while left > 0 {
            let own = SIZES[i as usize % 10].min(left);
            let guest = if own <= 3 { guests.pop() } else { None };
            let second = own > 1 && spread(i, 5) < [0.45, 0.2, 0.35][t];
            let home = self.home(spread(i, 1));
            let (cars, drivers) = if second { (2, 2) } else { (1, own.min(2)) };
            let id = format!("home-{i:05}");
            self.household(&id, &home, cars, drivers, &vec![Assistance::None; own as usize], PersonKind::Resident);
            if let Some((k, n)) = guest {
                self.guests(&id, k, n);
            }
            left -= own;
            i += 1;
        }
        for (i, (k, n)) in guests.into_iter().enumerate() {
            let home = self.home(spread(i as u32, 4));
            self.household(&format!("carless-guest-{k:05}"), &home, 0, 0, &vec![Assistance::Ride; n], PersonKind::Resident);
        }
        self.household(FOLLOWED[2], "home-2290", 0, 0, &[Assistance::Ride], PersonKind::Resident);
        self.counts.no_driver = quota + 2;
    }

    /// people without a car who leave with this household
    /// they keep their own names and their need for a ride and stay together
    /// a host has at most three people of its own and a car seven seats so nobody loses a seat to them
    fn guests(&mut self, host: &str, k: u32, n: usize) {
        for i in 0..n {
            self.sc.person.push(Person {
                id: format!("guest-{k:05}-{i}").as_str().into(),
                household: host.into(),
                initial_site: None,
                assistance: Assistance::Ride,
                care_group: Some(format!("guest-{k:05}")),
                kind: PersonKind::Resident,
                present: true,
            });
        }
        self.counts.guests += n as u32;
        self.counts.in_area += n as u32;
    }

    #[allow(clippy::too_many_arguments)]
    fn request(&mut self, id: String, party: Vec<PersonId>, pickup: &str, to: &str, earliest: i64, latest: i64, board: i64, unload: i64) {
        let hold = i64::from(self.s.order_delay) * 60;
        self.counts.ride_people += party.len() as u32;
        self.sc.request.push(Request {
            id: id.as_str().into(),
            party,
            pickup: pickup.into(),
            eligible_destinations: vec![to.into()],
            earliest_s: earliest + hold,
            latest_board_s: None,
            latest_arrival_s: latest,
            board_s: board,
            unload_s: unload,
            on_ready: false,
            access_s: 0,
        });
    }

    fn riders(&mut self, town: bool) {
        use Assistance::{Ride, Wheelchair};
        let s = self.s;
        let mut all: Vec<Facility> = FACILITIES
            .iter()
            .zip(&self.p.care)
            .map(|((residents, trips), site)| {
                let mut f = Facility {
                    name: site.name.clone(),
                    residents: *residents,
                    trips: *trips,
                    provider: String::new(),
                    arrival: String::new(),
                    pickup: String::new(),
                    destination: String::new(),
                    boarding: 9,
                    staff: 0,
                };
                f.staff = f.staff_needed();
                f
            })
            .collect();
        all.extend(s.imports.iter().cloned());
        for (i, f) in all.iter().enumerate() {
            let site = format!("facility-{}", i + 1);
            if i >= FACILITIES.len() {
                // the template has no address so imported facilities stand at evenly spread homes
                let at = self.share.partition_point(|h| *h < spread(i as u32, 7)).min(self.share.len() - 1);
                let stop = self.p.homes[at].stop.clone();
                self.building(&site, &stop, None);
            }
            self.sc.contract.push(Contract { facility: site.as_str().into(), provider: "shared".into() });
            let earliest = if f.arrival.is_empty() { 600 } else { s.after_order(&f.arrival) };
            for k in 0..f.trips {
                let h = format!("{site}-trip-{:02}", k + 1);
                self.household(&h, &site, 0, 0, &[Wheelchair, Wheelchair, Ride], PersonKind::Institutional);
                let party = (0..3).map(|p| format!("{h}-{p}").as_str().into()).collect();
                let latest = (earliest + RIDE_WINDOW_S - 600).min(HORIZON_S);
                self.request(format!("trip-{h}"), party, &site, "civic-shelter", earliest, latest, i64::from(f.boarding) * 60, 300);
            }
            self.counts.trips += f.trips;
            self.counts.facility_residents += f.residents;
            self.counts.facility_staff += f.staff_needed();
            let others = f.residents - f.seated();
            for k in 0..f.cars() {
                if town {
                    let n = 1 + (others - 5 * k).min(5) as usize;
                    self.household(&format!("{site}-car-{:03}", k + 1), &site, 1, 1, &vec![Assistance::None; n], PersonKind::Institutional);
                }
            }
        }

        // followed by name as two seniors who share the same vans
        // one of them is in a wheelchair
        self.household(FOLLOWED[0], "home-1842", 0, 0, &[Ride, Wheelchair], PersonKind::Resident);
        self.sc.contract.push(Contract { facility: "home-1842".into(), provider: "shared".into() });
        let party = (0..2).map(|p| format!("{}-{p}", FOLLOWED[0]).as_str().into()).collect();
        self.request("trip-household-1842".into(), party, "home-1842", "civic-shelter", 900, RIDE_WINDOW_S, 540, 300);
        self.counts.trips += 1;
        if town {
            self.bus_stops();
        }
    }

    /// people without a driver walk to the one stop of their sector when ready and ask for a ride there
    /// every such household has a request of its own and the dispatcher decides who travels together
    /// so no household is split and none is left out of the ledger
    fn bus_stops(&mut self) {
        let at: BTreeMap<&str, [f64; 2]> = self.sc.building.iter().filter_map(|b| Some((b.id.as_str(), [b.x_m?, b.y_m?]))).collect();
        let mut party: BTreeMap<&str, Vec<PersonId>> = BTreeMap::new();
        for p in &self.sc.person {
            party.entry(p.household.as_str()).or_default().push(p.id.clone());
        }
        let mut waiting: BTreeMap<String, Vec<(String, Vec<PersonId>, P)>> = BTreeMap::new();
        for h in &self.sc.household {
            let id = h.id.as_str();
            if id.starts_with("carless-") || id == FOLLOWED[2] {
                let zone = self.zone_of_building[h.building.as_str()].clone();
                waiting.entry(zone).or_default().push((id.into(), party.remove(id).unwrap_or_default(), at[h.building.as_str()]));
            }
        }

        for (z, households) in waiting {
            let stop = format!("stop-{z}");
            let homes: Vec<&Stop> = self.p.homes.iter().filter(|h| sector_id(h.sector) == z).map(|h| &h.stop).collect();
            let n = homes.len() as f64;
            let middle = homes.iter().fold([0.0, 0.0], |a, h| [a[0] + h.at[0] / n, a[1] + h.at[1] / n]);
            let best = homes.into_iter().min_by(|a, b| dist(a.at, middle).total_cmp(&dist(b.at, middle)));
            let best = best.expect("people wait only where homes are").clone();
            self.building(&stop, &best, None);
            self.sc.contract.push(Contract { facility: stop.as_str().into(), provider: "transit".into() });
            let there = self.p.frame.to_world(best.at);
            for (id, party, home) in households {
                let walk = (dist(home, there) * WALK_DETOUR / WALK_MPS).ceil() as i64;
                self.counts.walk_max_s = self.counts.walk_max_s.max(walk as u32);
                self.counts.bus_people += party.len() as u32;
                self.counts.bus_requests += 1;
                self.request(format!("ride-{id}"), party, &stop, "evacuation-centre", 0, HORIZON_S, 240, 120);
                let r = self.sc.request.last_mut().expect("just added");
                (r.on_ready, r.access_s) = (true, walk);
            }
        }
    }

    fn van(id: String, depot: &str, i: u32) -> Vehicle {
        let (seats, wheelchairs) = if i == 2 { (4, 3) } else { (6, 2) };
        Vehicle {
            id: id.as_str().into(),
            provider: "shared".into(),
            depot: depot.into(),
            class: VehicleClass::Van,
            pcu: 1.5,
            seat_layouts: vec![SeatLayout { seats, wheelchairs }],
            shift_start_s: 300,
            shift_end_s: HORIZON_S + 3600,
            required_qualification: "van".into(),
            fictional: true,
        }
    }
    fn bus(id: String, depot: &str) -> Vehicle {
        Vehicle {
            id: id.as_str().into(),
            provider: "transit".into(),
            depot: depot.into(),
            class: VehicleClass::Bus,
            // the engine guarantees this much room on the shortest road section
            // a larger vehicle could never enter one
            pcu: 2.0,
            seat_layouts: vec![SeatLayout { seats: 50, wheelchairs: 0 }],
            shift_start_s: 300,
            shift_end_s: HORIZON_S + 3600,
            required_qualification: "bus".into(),
            fictional: true,
        }
    }
    fn driver(id: String, of: &str, from_s: i64) -> Crew {
        Crew {
            id: id.as_str().into(),
            qualifications: vec![of.into()],
            shift_start_s: from_s,
            shift_end_s: HORIZON_S + 3600,
            fictional: true,
        }
    }

    fn fleet(&mut self) {
        let s = self.s;
        let forward = s.strategy == 8;
        let mut spots = [vec![], vec![]];
        for (i, p) in s.saved.iter().enumerate() {
            let id = format!("staging-{}", i + 1);
            let stop = self.p.nearest_street([p.x, p.y]);
            self.building(&id, &stop, None);
            spots[usize::from(p.bus)].push(id);
        }
        let at = |i: u32, n: u32, spots: &[String]| -> String {
            let k = (n - i) as usize;
            if k <= spots.len() {
                spots[spots.len() - k].clone()
            } else if forward {
                "park".into()
            } else {
                "depot".into()
            }
        };
        for i in 0..s.vans {
            let depot = if s.staged && i == 2 { "park".into() } else { at(i, s.vans, &spots[0]) };
            self.sc.vehicle.push(Self::van(format!("van-{:02}", i + 1), &depot, i));
        }
        for i in 0..s.buses {
            let depot = at(i, s.buses, &spots[1]);
            self.sc.vehicle.push(Self::bus(format!("bus-{}", i + 12), &depot));
        }
        for i in 0..s.drivers {
            let of = if i < s.vans { "van" } else { "bus" };
            let from = if i % 8 == 3 { 1260 } else { 300 };
            self.sc.crew.push(Self::driver(format!("driver-{:03}", i + 1), of, from));
        }
    }

    fn projects(&mut self) {
        let s = self.s;
        let mut patch: [Vec<PatchOp>; 6] = Default::default();
        for i in 0..4 {
            patch[0].push(PatchOp::AddVehicle { vehicle: Self::van(format!("van-extra-{}", i + 1), "depot", 0) });
            patch[0].push(PatchOp::AddCrew { crew: Self::driver(format!("driver-extra-van-{}", i + 1), "van", 300) });
            patch[3].push(PatchOp::AddVehicle { vehicle: Self::bus(format!("bus-extra-{}", i + 1), "school-1") });
            patch[3].push(PatchOp::AddCrew { crew: Self::driver(format!("driver-extra-bus-{}", i + 1), "bus", 300) });
        }
        let better = |i: usize, by: f64| -> Vec<PatchOp> {
            let x = &self.p.exits[i];
            let one = |k| PatchOp::PortalService { id: portal(&x.id, k).as_str().into(), service_pcu_h: self.exit_service(i, k) * by };
            (0..x.edges.len()).map(one).collect()
        };
        patch[1] = self.plans.powered().into_iter().flat_map(|i| better(i, 1.2)).collect();
        patch[2] = self.sc.vehicle.iter().map(|v| PatchOp::StageVehicle { id: v.id.clone(), depot: "park".into() }).collect();
        patch[3].push(PatchOp::ReleaseOffset { zone: "schools".into(), offset_s: i64::from(s.order_delay) * 60 });
        patch[4] = better(self.plans.surface[0], 1.45);
        for e in &self.sc.edge {
            if e.lanes == 1 && self.plans.widened.contains(&e.name) {
                patch[5].push(PatchOp::EdgeLanes { id: e.id.clone(), lanes: 2 });
            }
        }

        let titles = self.plans.projects(&self.p);
        for (i, patch) in patch.into_iter().enumerate() {
            self.sc.intervention.push(Intervention {
                id: project(i).as_str().into(),
                cost: s.costs[i],
                requires: vec![],
                excludes: vec![],
                patch,
                title: titles[i].0.into(),
            });
            self.sc.plan.push(Plan { name: project(i), interventions: vec![project(i).as_str().into()] });
        }
        let chosen = (0..6).filter(|i| s.chosen >> i & 1 == 1).map(|i| project(i).as_str().into()).collect();
        self.sc.plan.push(Plan { name: "selected".into(), interventions: chosen });
    }

    /// catalogue for the failure search
    /// every household car against what the exits can pass between typical readiness and the deadline
    fn exit_losses(&mut self) {
        let ready = 120.0 + f64::from(self.s.prep) * 60.0 + f64::from(self.s.order_delay) * 60.0;
        let hours = (DEADLINE_S as f64 - ready).max(0.0) / 3600.0;
        let exits = &self.p.exits;
        let service: Vec<f64> = (0..exits.len()).map(|i| (0..exits[i].edges.len()).map(|k| self.exit_service(i, k)).sum()).collect();
        let demand = u64::from(self.counts.cars);
        let all: f64 = service.iter().sum();
        let lose = |id: &str, removes: Vec<String>, extra_demand: f64| StressFailure {
            id: id.into(),
            removes,
            extra_demand: extra_demand as u64,
            patch: vec![],
        };
        let mut failures: Vec<StressFailure> =
            exits.iter().take(LOST_EXITS).map(|x| lose(&format!("{} exit closed", x.name), vec![x.id.clone()], 0.0)).collect();
        failures.push(lose("10% more cars", vec![], demand as f64 * 0.1));
        // time lost at the exits is worth the cars they would have passed
        failures.push(lose("Order 10 min late", vec![], all / 6.0));
        self.sc.stress = Some(StressProblem {
            demand,
            links: service.iter().enumerate().map(|(i, q)| StressLink { id: exits[i].id.clone(), capacity: (q * hours) as u64 }).collect(),
            failures,
        });
    }
}

pub fn portal(exit: &str, k: usize) -> String {
    format!("{exit}-{}", k + 1)
}
pub fn project(i: usize) -> String {
    format!("project-{}", i + 1)
}
