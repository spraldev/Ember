//! normalised logistics instance and schedule types
//! all times are integer seconds

use lco_core::scenario::{Assistance, Scenario, SeatLayout, VehicleClass};
use lco_core::{BuildingId, LcoError, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FVehicle {
    pub id: String,
    /// canonical provider id after alias resolution
    pub provider: String,
    pub start: usize,
    pub depot: usize,
    pub free_at: i64,
    pub shift_end: i64,
    pub layouts: Vec<SeatLayout>,
    /// empty means any crew member may drive it
    pub qualification: String,
    /// which travel times apply since a bus and a van are not always allowed on the same roads
    /// 0 is FleetProblem::travel and k is FleetProblem::other_travel[k - 1]
    #[serde(default)]
    pub roads: usize,
}

/// seconds between sites by site index where None means no route
pub type Travel = Vec<Vec<Option<i64>>>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FCrew {
    pub id: String,
    pub qualifications: Vec<String>,
    pub start: i64,
    pub end: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FRequest {
    pub id: String,
    /// people by assistance type in Assistance order
    pub need: [u32; 3],
    pub pickup: usize,
    pub dests: Vec<usize>,
    pub earliest: i64,
    /// boarding must start by this second
    pub latest_board: i64,
    /// unloading must finish by this second and landing exactly on it is fine
    pub latest_arrival: i64,
    pub board: i64,
    pub unload: i64,
    /// None means any provider
    pub providers: Option<Vec<String>>,
}
impl FRequest {
    pub fn people(&self) -> u32 {
        self.need.iter().sum()
    }
    /// ordinary seats then wheelchair positions
    pub fn places(&self) -> (u32, u32) {
        (self.need[0] + self.need[1], self.need[2])
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FDest {
    pub id: String,
    pub site: usize,
    pub capacity: [Option<u32>; 3],
    pub open: Vec<[i64; 2]>,
    pub bays: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FleetProblem {
    pub sites: Vec<String>,
    /// seconds or None for no route
    pub travel: Travel,
    /// travel times of further vehicle classes as picked by [FVehicle::roads]
    #[serde(default)]
    pub other_travel: Vec<Travel>,
    pub vehicles: Vec<FVehicle>,
    pub crews: Vec<FCrew>,
    pub requests: Vec<FRequest>,
    pub dests: Vec<FDest>,
    pub single_pickup: bool,
    pub return_to_depot: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum StopKind {
    Pickup,
    Dropoff,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Stop {
    pub kind: StopKind,
    pub site: String,
    pub destination: Option<String>,
    pub requests: Vec<String>,
    pub arrive_s: i64,
    pub start_s: i64,
    pub end_s: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Trip {
    pub vehicle: String,
    pub crew: String,
    pub layout: u32,
    pub depart_s: i64,
    pub stops: Vec<Stop>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Schedule {
    pub trips: Vec<Trip>,
    pub served: Vec<String>,
    pub unserved: Vec<String>,
    pub persons_served: u32,
    pub persons_total: u32,
}

pub fn fits(l: &SeatLayout, places: (u32, u32)) -> bool {
    places.0 <= l.seats && places.1 <= l.wheelchairs
}

impl FleetProblem {
    pub fn drive(&self, v: usize, from: usize, to: usize) -> Option<i64> {
        match self.vehicles[v].roads {
            0 => self.travel[from][to],
            k => self.other_travel[k - 1][from][to],
        }
    }
    /// true when the provider of v may serve r and one layout holds the whole party
    /// and some driver may drive it
    /// says nothing about time or roads
    pub fn compatible(&self, v: usize, r: usize) -> bool {
        self.may_serve(v, r)
            && self.vehicles[v].layouts.iter().any(|l| fits(l, self.requests[r].places()))
            && (0..self.crews.len()).any(|c| self.qualified(v, c))
    }
    pub fn open_start(&self, d: usize, from: i64, duration: i64) -> Option<i64> {
        let o = &self.dests[d].open;
        if o.is_empty() {
            return Some(from);
        }
        o.iter().map(|&[a, b]| (from.max(a), b)).filter(|&(s, b)| s < b && s + duration <= b).map(|(s, _)| s).min()
    }
    pub fn may_serve(&self, v: usize, r: usize) -> bool {
        self.requests[r].providers.as_ref().is_none_or(|p| p.contains(&self.vehicles[v].provider))
    }
    pub fn qualified(&self, v: usize, c: usize) -> bool {
        let q = &self.vehicles[v].qualification;
        q.is_empty() || self.crews[c].qualifications.contains(q)
    }
    pub fn restrict(&self, keep: impl Fn(&FRequest) -> bool) -> Self {
        Self { requests: self.requests.iter().filter(|r| keep(r)).cloned().collect(), ..self.clone() }
    }
    pub fn people(&self) -> u32 {
        self.requests.iter().map(FRequest::people).sum()
    }

    /// vehicle classes in the order of their travel times so the k-th belongs to roads == k
    /// only one entry when the scenario fixes the times because those hold for every vehicle
    pub fn road_classes(sc: &Scenario) -> Vec<VehicleClass> {
        let mut classes: Vec<_> = sc.vehicle.iter().map(|v| v.class).collect();
        classes.sort_unstable();
        classes.dedup();
        if !sc.dispatch.travel.is_empty() {
            classes.truncate(1);
        }
        classes
    }

    /// build from a validated scenario
    /// road supplies travel seconds between buildings for a class of vehicle
    /// but only when the scenario does not fix them
    pub fn from_scenario(sc: &Scenario, road: &mut dyn FnMut(VehicleClass, &BuildingId, &BuildingId) -> Option<i64>) -> Result<Self> {
        let mut names: BTreeSet<&BuildingId> = BTreeSet::new();
        names.extend(sc.vehicle.iter().map(|v| &v.depot));
        names.extend(sc.request.iter().map(|r| &r.pickup));
        names.extend(sc.destination.iter().filter_map(|d| d.site.as_ref()));
        let names: Vec<&BuildingId> = names.into_iter().collect();
        let ix: BTreeMap<&BuildingId, usize> = names.iter().enumerate().map(|(i, n)| (*n, i)).collect();
        let fixed: BTreeMap<(&BuildingId, &BuildingId), i64> = sc.dispatch.travel.iter().map(|t| ((&t.from, &t.to), t.seconds)).collect();
        let classes = Self::road_classes(sc);
        let mut matrices: Vec<Travel> = classes
            .iter()
            .map(|class| {
                let time = |i: usize, j: usize, road: &mut dyn FnMut(VehicleClass, &BuildingId, &BuildingId) -> Option<i64>| {
                    if i == j {
                        Some(0)
                    } else if fixed.is_empty() {
                        road(*class, names[i], names[j])
                    } else {
                        fixed.get(&(names[i], names[j])).copied()
                    }
                };
                (0..names.len()).map(|i| (0..names.len()).map(|j| time(i, j, road)).collect()).collect()
            })
            .collect();
        let travel = if matrices.is_empty() { vec![vec![None; names.len()]; names.len()] } else { matrices.remove(0) };

        let provider =
            |n: &str| sc.resolve_provider(n).map(|p| p.id.0.clone()).ok_or_else(|| LcoError::not_found(format!("provider {n:?}")));
        let people: BTreeMap<_, _> = sc.person.iter().map(|p| (&p.id, p)).collect();
        let dests: Vec<_> = sc.destination.iter().filter(|d| d.site.is_some()).collect();
        let dest_ix: BTreeMap<_, _> = dests.iter().enumerate().map(|(i, d)| (&d.id, i)).collect();

        Ok(Self {
            sites: names.iter().map(|n| n.0.clone()).collect(),
            travel,
            other_travel: matrices,
            vehicles: sc
                .vehicle
                .iter()
                .map(|v| {
                    Ok(FVehicle {
                        id: v.id.0.clone(),
                        provider: provider(&v.provider)?,
                        start: ix[&v.depot],
                        depot: ix[&v.depot],
                        free_at: v.shift_start_s,
                        shift_end: v.shift_end_s,
                        layouts: v.seat_layouts.clone(),
                        qualification: v.required_qualification.clone(),
                        roads: classes.iter().position(|c| *c == v.class).unwrap_or(0),
                    })
                })
                .collect::<Result<_>>()?,
            crews: sc
                .crew
                .iter()
                .map(|c| FCrew { id: c.id.0.clone(), qualifications: c.qualifications.clone(), start: c.shift_start_s, end: c.shift_end_s })
                .collect(),
            requests: sc
                .request
                .iter()
                .map(|r| {
                    let mut need = [0; 3];
                    for p in &r.party {
                        need[people[p].assistance as usize] += 1;
                    }
                    let booked: Vec<String> =
                        sc.contract.iter().filter(|c| c.facility == r.pickup).map(|c| provider(&c.provider)).collect::<Result<_>>()?;
                    Ok(FRequest {
                        id: r.id.0.clone(),
                        need,
                        pickup: ix[&r.pickup],
                        dests: r.eligible_destinations.iter().filter_map(|d| dest_ix.get(d).copied()).collect(),
                        earliest: r.earliest_s,
                        latest_board: r.latest_board_s.unwrap_or(i64::MAX / 4),
                        latest_arrival: r.latest_arrival_s,
                        board: r.board_s,
                        unload: r.unload_s,
                        providers: (!booked.is_empty()).then_some(booked),
                    })
                })
                .collect::<Result<_>>()?,
            dests: dests
                .iter()
                .map(|d| FDest {
                    id: d.id.0.clone(),
                    site: ix[d.site.as_ref().expect("filtered")],
                    capacity: [Assistance::None, Assistance::Ride, Assistance::Wheelchair]
                        .map(|a| (!d.capacity_by_type.is_empty()).then(|| d.capacity_by_type.get(&a).copied().unwrap_or(0))),
                    open: d.open_intervals.clone(),
                    bays: d.loading_bays,
                })
                .collect(),
            single_pickup: sc.dispatch.single_pickup,
            return_to_depot: sc.dispatch.return_to_depot,
        })
    }

    pub fn schedule(&self, trips: Vec<Trip>) -> Schedule {
        let served: BTreeSet<&str> = trips
            .iter()
            .flat_map(|t| &t.stops)
            .filter(|s| s.kind == StopKind::Dropoff)
            .flat_map(|s| s.requests.iter().map(String::as_str))
            .collect();
        let persons_served = self.requests.iter().filter(|r| served.contains(r.id.as_str())).map(FRequest::people).sum();
        Schedule {
            served: served.iter().map(|s| (*s).to_string()).collect(),
            unserved: self.requests.iter().map(|r| r.id.clone()).filter(|r| !served.contains(r.as_str())).collect(),
            persons_served,
            persons_total: self.people(),
            trips,
        }
    }
}
