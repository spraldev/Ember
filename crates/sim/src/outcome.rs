//! outcomes of one run
//! people and civilian cars and background traffic never share a denominator

use crate::sim::{RequestRt, Sim, state_name};
use lco_core::event::{PersonState, Reason, RideSearch, Standing};
use lco_core::scenario::{Assistance, PersonKind, RunMode};
use lco_core::stats::quantile;
use lco_core::{DISCLAIMER, OUTPUT_SCHEMA_VERSION, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

/// how many of one group reached safety
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct GroupCount {
    pub total: u32,
    pub accepted: u32,
    pub accepted_by_deadline: u32,
}

/// people at risk by where they stood
/// each table counts everybody exactly once
/// the two are taken at different times and must not be added together
/// empty until that second is reached
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct StandingTable {
    pub at_deadline: BTreeMap<Standing, u32>,
    pub at_horizon: BTreeMap<Standing, u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct RunSummary {
    pub schema_version: u32,
    pub disclaimer: String,
    pub scenario_id: String,
    pub scenario_sha256: String,
    pub mode: RunMode,
    pub seed: u64,
    pub t_s: i64,
    pub finished: bool,
    pub persons: GroupCount,
    pub by_assistance: BTreeMap<Assistance, GroupCount>,
    /// people by current state which sum to persons.total
    pub states: BTreeMap<PersonState, u32>,
    /// people not accepted by reason once finished
    pub unresolved: BTreeMap<Reason, u32>,
    /// listed but not present and outside every rate
    pub persons_absent: u32,
    /// crossed the boundary whether accepted or not
    pub persons_crossed: u32,
    pub persons_late: u32,
    /// on a road or at a site inside an observed perimeter
    /// not an injury estimate
    pub persons_possibly_exposed: u32,
    /// household cars that will take part according to decisions made so far
    pub civilian_cars: u32,
    pub civilian_cars_crossed: u32,
    pub background_vehicles: u32,
    pub background_vehicles_crossed: u32,
    /// second the last civilian car crossed or null while any is still inside or none ran
    pub civilian_clearance_s: Option<f64>,
    /// second the last at-risk person was accepted or null unless everyone was
    pub full_acceptance_s: Option<f64>,
    /// acceptance-time quantiles over everyone at risk
    /// null when that share was never accepted so survivors alone never define a percentile
    pub p50_accept_s: Option<f64>,
    pub p95_accept_s: Option<f64>,
    pub requests_total: u32,
    pub requests_done: u32,
    #[serde(default)]
    pub standing: StandingTable,
    #[serde(default)]
    pub persons_in_requests: u32,
    pub trips: u32,
    pub reroutes: u64,
    pub vehicle_moves: u64,
    /// second of the last movement before a network-wide standstill if one occurred
    pub gridlock_s: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct PersonOutcome {
    pub person: String,
    pub household: String,
    pub assistance: Assistance,
    pub state: PersonState,
    pub last_state: PersonState,
    pub reason: Reason,
    pub informed_s: Option<f64>,
    pub ready_s: Option<f64>,
    pub departed_s: Option<f64>,
    pub crossed_s: Option<f64>,
    pub accepted_s: Option<f64>,
    pub destination: Option<String>,
    pub missed_deadline: bool,
    pub possible_exposure: bool,
    #[serde(default)]
    pub request: Option<String>,
    #[serde(default)]
    pub at_deadline: Option<Standing>,
    #[serde(default)]
    pub at_horizon: Option<Standing>,
}

/// one row of the request ledger
/// every request of the scenario has one whether or not a search ever reached it
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct RequestOutcome {
    pub request: String,
    pub pickup: String,
    pub people: u32,
    pub wheelchairs: u32,
    /// asked for when the party was ready rather than booked ahead
    pub on_ready: bool,
    pub status: String,
    /// what the dispatcher last found out about it
    pub search: RideSearch,
    pub searched_s: Option<f64>,
    pub possible_at_first: Option<bool>,
    pub considered: u32,
    /// dispatch decisions in a row that did not get to it
    pub deferred: u32,
    pub opened_s: Option<f64>,
    pub assigned_s: Option<f64>,
    pub boarded_s: Option<f64>,
    pub delivered_s: Option<f64>,
    pub vehicle: Option<String>,
}

fn s(ms: i64) -> f64 {
    ms as f64 / 1000.0
}

fn tally(x: &[Option<Standing>]) -> BTreeMap<Standing, u32> {
    x.iter().flatten().fold(BTreeMap::new(), |mut n, s| {
        *n.entry(*s).or_default() += 1;
        n
    })
}

/// value at share q of all n where people missing from times never arrived
pub fn censored_quantile(times: &mut [f64], n: usize, q: f64) -> Option<f64> {
    if n == 0 {
        return None;
    }
    times.sort_by(f64::total_cmp);
    let k = ((q * n as f64).ceil() as usize).max(1);
    times.get(k - 1).copied()
}

impl Sim {
    pub fn summary(&self) -> RunSummary {
        let m = &self.model;
        let deadline = m.deadline_ms();
        let mut persons = GroupCount::default();
        let mut by: BTreeMap<Assistance, GroupCount> = BTreeMap::new();
        let mut unresolved: BTreeMap<Reason, u32> = BTreeMap::new();
        let mut times = vec![];
        let (mut crossed, mut late, mut exposed) = (0, 0, 0);
        for (p, x) in self.st.persons.iter().enumerate().filter(|(p, _)| m.at_risk[*p]) {
            let g = by.entry(m.sc.person[p].assistance).or_default();
            for c in [&mut persons, g] {
                c.total += 1;
                c.accepted += u32::from(x.accepted_ms.is_some());
                c.accepted_by_deadline += u32::from(x.accepted_ms.is_some_and(|t| t <= deadline));
            }
            crossed += u32::from(x.crossed_ms.is_some());
            late += u32::from(x.accepted_ms.is_some_and(|t| t > deadline));
            exposed += u32::from(x.possible_exposure);
            times.extend(x.accepted_ms.map(s));
            if x.state == PersonState::Unresolved {
                *unresolved.entry(x.reason).or_default() += 1;
            }
        }

        let n = persons.total as usize;
        let cars: u32 = self.st.houses.iter().map(|h| h.cars.len() as u32).sum();
        let bg = |f: &dyn Fn(&crate::sim::BackgroundRt) -> u32| self.st.background.iter().map(f).sum();
        RunSummary {
            schema_version: OUTPUT_SCHEMA_VERSION,
            disclaimer: DISCLAIMER.into(),
            scenario_id: m.sc.run.id.clone(),
            scenario_sha256: m.hash.clone(),
            mode: m.sc.run.mode,
            seed: self.st.seed,
            t_s: self.now_ms() / 1000,
            finished: self.st.finished,
            states: PersonState::ALL.into_iter().map(|x| (x, self.st.counts[x as usize])).collect(),
            unresolved,
            persons_absent: m.sc.person.iter().filter(|p| !p.present && p.kind != PersonKind::Background).count() as u32,
            persons_crossed: crossed,
            persons_late: late,
            persons_possibly_exposed: exposed,
            civilian_cars: cars,
            civilian_cars_crossed: self.st.cars_crossed,
            background_vehicles: bg(&|b| b.entered),
            background_vehicles_crossed: bg(&|b| b.crossed),
            civilian_clearance_s: self.st.last_car_crossed_ms.filter(|_| cars > 0 && self.st.cars_crossed == cars).map(s),
            full_acceptance_s: if n > 0 && times.len() == n { quantile(&times, 1.0) } else { None },
            p50_accept_s: censored_quantile(&mut times, n, 0.5),
            p95_accept_s: censored_quantile(&mut times, n, 0.95),
            persons,
            by_assistance: by,
            requests_total: self.st.requests.len() as u32,
            standing: StandingTable { at_deadline: tally(&self.st.at_deadline), at_horizon: tally(&self.st.at_horizon) },
            persons_in_requests: (0..m.sc.person.len()).filter(|p| m.at_risk[*p] && m.person_request[*p].is_some()).count() as u32,
            requests_done: self.st.requests.iter().filter(|r| **r == RequestRt::Done).count() as u32,
            trips: self.st.trips.len() as u32,
            reroutes: self.traffic.st.reroutes,
            vehicle_moves: self.traffic.st.moves_total,
            gridlock_s: self.st.gridlock_ms.map(s),
        }
    }

    pub fn person_outcome(&self, p: usize) -> PersonOutcome {
        let m = &self.model;
        let (x, info) = (&self.st.persons[p], &m.sc.person[p]);
        let house = &self.st.houses[m.person_house[p] as usize];
        let now = self.now_ms();
        let deadline = m.deadline_ms();
        PersonOutcome {
            person: info.id.0.clone(),
            household: info.household.0.clone(),
            assistance: info.assistance,
            state: x.state,
            last_state: if x.state == PersonState::Unresolved { x.last_state } else { x.state },
            reason: x.reason,
            informed_s: house.informed_ms.map(s),
            ready_s: house.ready_ms.filter(|_| house.ready).map(s),
            departed_s: x.departed_ms.map(s),
            crossed_s: x.crossed_ms.map(s),
            accepted_s: x.accepted_ms.map(s),
            destination: x.destination.map(|d| m.sc.destination[d as usize].id.0.clone()),
            missed_deadline: x.accepted_ms.unwrap_or(now.max(if self.st.finished { deadline + 1 } else { 0 })) > deadline,
            possible_exposure: x.possible_exposure,
            request: m.person_request[p].map(|r| m.sc.request[r as usize].id.0.clone()),
            at_deadline: self.st.at_deadline.get(p).copied().flatten(),
            at_horizon: self.st.at_horizon.get(p).copied().flatten(),
        }
    }

    /// the whole ledger in the order of the scenario
    pub fn request_table(&self) -> Vec<RequestOutcome> {
        let m = &self.model;
        let row = |(r, l): (usize, &crate::dispatch::RequestLog)| {
            let q = &m.sc.request[r];
            let wheelchair = |p: &&u32| m.sc.person[**p as usize].assistance == Assistance::Wheelchair;
            RequestOutcome {
                request: q.id.0.clone(),
                pickup: q.pickup.0.clone(),
                people: m.request_people[r].len() as u32,
                wheelchairs: m.request_people[r].iter().filter(wheelchair).count() as u32,
                on_ready: q.on_ready,
                status: match self.st.requests[r] {
                    RequestRt::Pending => "pending",
                    RequestRt::Open => "open",
                    RequestRt::Assigned(_) => "assigned",
                    RequestRt::Aboard(_) => "aboard",
                    RequestRt::Done => "done",
                }
                .into(),
                search: l.search,
                searched_s: l.searched_ms.map(s),
                possible_at_first: l.possible_at_first,
                considered: l.considered,
                deferred: l.deferred,
                opened_s: l.opened_ms.map(s),
                assigned_s: l.assigned_ms.map(s),
                boarded_s: l.boarded_ms.map(s),
                delivered_s: l.delivered_ms.map(s),
                vehicle: l.vehicle.map(|v| m.sc.vehicle[v as usize].id.0.clone()),
            }
        };
        self.st.ledger.iter().enumerate().map(row).collect()
    }

    pub fn person_table(&self) -> Vec<PersonOutcome> {
        (0..self.st.persons.len()).filter(|p| self.model.at_risk[*p]).map(|p| self.person_outcome(p)).collect()
    }

    /// hash of every outcome
    /// independent of trace level and threads and wall-clock time
    pub fn result_hash(&self) -> Result<String> {
        let bytes = serde_json::to_vec(&(self.summary(), self.person_table(), &self.st.trips, self.traffic.measurements()))
            .map_err(|e| lco_core::LcoError::invariant(e.to_string()))?;
        Ok(lco_core::hash::sha256_hex(&bytes))
    }
}

pub fn state_label(x: PersonState) -> &'static str {
    state_name(x)
}
