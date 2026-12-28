//! ride requests from the moment somebody needs one until they are received
//!
//! every request stays in the ledger whatever the search does
//! one solve looks at a bounded number of loads and the rest wait as a backlog
//! they move up each time they are passed over and are looked at again after replan_s
//! or as soon as a vehicle or a road or a request changes

use crate::model::FleetBase;
use crate::sim::{Action, RequestRt, Sim, StopRt, VanStatus};
use lco_core::event::{PersonState, Reason, RideSearch, Standing, SubjectKind};
use lco_core::scenario::{Assistance, HouseholdPolicy, Scenario, VehicleClass};
use lco_core::{LcoError, Result};
use lco_fleet::{FRequest, FleetProblem, Travel, Trip, fits, improve};
use lco_traffic::Dest;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RequestLog {
    /// when the dispatcher learned that the party is ready
    pub opened_ms: Option<i64>,
    pub search: RideSearch,
    pub searched_ms: Option<i64>,
    pub possible_at_first: Option<bool>,
    pub considered: u32,
    pub deferred: u32,
    pub assigned_ms: Option<i64>,
    pub boarded_ms: Option<i64>,
    pub delivered_ms: Option<i64>,
    pub vehicle: Option<u32>,
}

/// head start per round of being passed over in seconds of deadline
const AGING_S: i64 = 600;

/// requests that travel as one because a vehicle can hold them all
struct Load {
    request: FRequest,
    members: Vec<usize>,
}

impl Sim {
    /// a walk-up party is ready
    /// it reaches the stop after its walk and asks for a ride there
    pub(crate) fn announce_requests(&mut self, house: usize, ready_ms: i64) {
        let m = self.model.clone();
        let asks: BTreeSet<u32> = m.members[house].iter().filter_map(|p| m.person_request[*p as usize]).collect();
        for r in asks {
            let q = &m.sc.request[r as usize];
            if q.on_ready && self.st.requests[r as usize] == RequestRt::Pending {
                let t = (ready_ms + q.access_s * 1000).max(q.earliest_s * 1000).max(self.now_ms());
                self.st.agenda.insert((t, Action::RequestOpen { request: r }));
            }
        }
    }

    pub(crate) fn open_request(&mut self, r: u32, t: i64) {
        let m = self.model.clone();
        self.st.ledger[r as usize].opened_ms = Some(t);
        for p in m.request_people[r as usize].iter().copied() {
            if self.st.persons[p as usize].state == PersonState::AtOrigin {
                self.set_state(p, PersonState::Waiting, Reason::Ready, t);
            }
        }
        if self.st.requests[r as usize] == RequestRt::Pending {
            self.st.requests[r as usize] = RequestRt::Open;
            if m.fleet.is_some() {
                let every = m.sc.dispatch.replan_s * 1000;
                self.st.plan_dirty = true;
                self.st.agenda.insert(((t + every - 1).div_euclid(every) * every, Action::Replan));
            }
        }
    }

    /// assign idle vehicles from what is known now
    /// that means true positions and announced closures and requests made so far
    /// plus measured travel times for each class of vehicle
    pub(crate) fn replan(&mut self, now: i64) -> Result<()> {
        let m = self.model.clone();
        let Some(base) = &m.fleet else { return Ok(()) };
        let idle: Vec<usize> = (0..self.st.vans.len()).filter(|v| self.st.vans[*v].status == VanStatus::Idle).collect();
        let open: Vec<usize> = (0..self.st.requests.len()).filter(|r| self.st.requests[*r] == RequestRt::Open).collect();
        if !self.st.plan_dirty {
            return Ok(());
        }
        if open.is_empty() {
            if !idle.is_empty() {
                self.st.plan_dirty = false;
                self.send_home(&idle, now);
            }
            return Ok(());
        }
        let roads = self.fleet_roads(base);
        let now_s = (now + 999) / 1000;
        let whole = self.fleet_problem(base, &roads, now_s)?;
        let hopeful = self.assess(&whole, &open, now);
        if idle.is_empty() {
            return Ok(());
        }
        self.st.plan_dirty = false;
        let window = m.sc.dispatch.window as usize;
        let mut sent: BTreeSet<usize> = BTreeSet::new();
        if open.len() <= window {
            let p = whole.restrict(|r| self.st.requests[m.request_ix[r.id.as_str()] as usize] == RequestRt::Open);
            self.note_considered(&open.iter().copied().filter(|r| hopeful.contains(r)).collect::<Vec<_>>(), now);
            let plan = improve(&p, m.sc.dispatch.local_search_moves, self.st.seed);
            self.commit(plan.trips, &BTreeMap::new(), &idle, &mut sent, now);
        } else {
            self.dispatch_backlog(base, &roads, &whole, &hopeful, &idle, &mut sent, now)?;
        }

        let rest: Vec<usize> = idle.into_iter().filter(|v| !sent.contains(v)).collect();
        self.send_home(&rest, now);
        Ok(())
    }

    /// more open requests than one solve may look at
    /// pack them into loads and work through the most urgent ones
    /// one group of providers after another
    #[allow(clippy::too_many_arguments)]
    fn dispatch_backlog(
        &mut self,
        base: &FleetBase,
        roads: &[Travel],
        whole: &FleetProblem,
        hopeful: &BTreeSet<usize>,
        idle: &[usize],
        sent: &mut BTreeSet<usize>,
        now: i64,
    ) -> Result<()> {
        let m = self.model.clone();
        let now_s = (now + 999) / 1000;
        let window = m.sc.dispatch.window as usize;
        let mut more = false;
        for group in provider_groups(whole, hopeful) {
            let mut passed_over = false;
            let mut looked_at: BTreeSet<usize> = BTreeSet::new();
            for round in 0..m.sc.dispatch.max_solves {
                let left: Vec<usize> = group.iter().copied().filter(|r| self.st.requests[*r] == RequestRt::Open).collect();
                let free: Vec<usize> = idle.iter().copied().filter(|v| !sent.contains(v) && self.can_leave(whole, *v, now_s)).collect();
                let useful = free.iter().any(|v| left.iter().any(|r| whole.compatible(*v, *r)));
                if left.is_empty() || !useful {
                    // nobody left or nothing left to send
                    // the next vehicle back looks again
                    passed_over = false;
                    break;
                }
                let mut loads = self.pack(whole, &left, &free, now_s);
                loads.sort_by_key(|l| {
                    let aged = l.members.iter().map(|r| i64::from(self.st.ledger[*r].deferred)).max().unwrap_or(0) * AGING_S;
                    let seen = l.members.iter().all(|r| looked_at.contains(r));
                    (seen, l.request.latest_arrival - aged, Reverse(l.request.people()), l.members[0])
                });
                let waiting = loads.split_off(loads.len().min(window));
                if round == 0 {
                    for r in waiting.iter().flat_map(|l| &l.members) {
                        self.st.ledger[*r].deferred += 1;
                    }
                }
                let chosen: Vec<usize> = loads.iter().flat_map(|l| l.members.iter().copied()).collect();
                looked_at.extend(&chosen);
                self.note_considered(&chosen, now);
                let mut p = self.fleet_problem(base, roads, now_s)?;
                p.requests = loads.iter().map(|l| l.request.clone()).collect();
                for (v, x) in p.vehicles.iter_mut().enumerate() {
                    if !left.iter().any(|r| whole.compatible(v, *r)) {
                        x.shift_end = x.free_at;
                    }
                }
                let names: BTreeMap<String, Vec<usize>> = loads.into_iter().map(|l| (l.request.id, l.members)).collect();
                let plan = improve(&p, m.sc.dispatch.local_search_moves, self.st.seed);
                let before = sent.len();
                self.commit(plan.trips, &names, &free, sent, now);
                if sent.len() == before && waiting.is_empty() {
                    break;
                }
                passed_over = !waiting.is_empty();
            }
            more |= passed_over;
        }
        if more {
            self.st.plan_dirty = true;
            self.st.agenda.insert((now + m.sc.dispatch.replan_s * 1000, Action::Replan));
        }
        Ok(())
    }

    fn fleet_roads(&mut self, base: &FleetBase) -> Vec<Travel> {
        if base.fixed {
            return vec![];
        }
        let classes = FleetProblem::road_classes(&self.model.sc);
        let n = base.sites.len();
        classes
            .into_iter()
            .map(|c| (0..n).map(|i| (0..n).map(|j| self.road_seconds(base.sites[i], base.sites[j], c)).collect()).collect())
            .collect()
    }

    /// the instance as it stands with vehicles where they are or will next be free
    /// places already promised are taken off
    /// every request of the scenario is in it by scenario index
    fn fleet_problem(&self, base: &FleetBase, roads: &[Travel], now_s: i64) -> Result<FleetProblem> {
        let mut p = base.problem.clone();
        if let Some((first, rest)) = roads.split_first() {
            p.travel.clone_from(first);
            p.other_travel = rest.to_vec();
        }
        for (v, van) in self.st.vans.iter().enumerate() {
            let x = &mut p.vehicles[v];
            x.free_at = x.free_at.max(now_s).max((van.free_ms + 999) / 1000);
            let end = if van.status == VanStatus::Idle { van.site } else { van.stops.last().map_or(van.site, |s| s.site) };
            x.start = base.sites.iter().position(|s| *s == end).ok_or_else(|| LcoError::invariant("vehicle at an unlisted site"))?;
            x.qualification = match van.crew {
                Some(_) => format!("@{v}"),
                None if x.qualification.is_empty() => "@any".into(),
                None => std::mem::take(&mut x.qualification),
            };
        }
        for (c, crew) in p.crews.iter_mut().enumerate() {
            match self.st.vans.iter().position(|v| v.crew == Some(c as u32)) {
                Some(v) => crew.qualifications = vec![format!("@{v}")],
                None => crew.qualifications.push("@any".into()),
            }
        }
        for (d, dest) in p.dests.iter_mut().enumerate() {
            let used = self.promised(base.dests[d]);
            for (cap, u) in dest.capacity.iter_mut().zip(used) {
                *cap = cap.map(|c| c.saturating_sub(u));
            }
        }
        for r in &mut p.requests {
            r.earliest = r.earliest.max(now_s);
        }
        Ok(p)
    }

    /// people by assistance who were received at a destination
    /// or are on their way there in a fleet vehicle
    pub(crate) fn promised(&self, dest: u32) -> [u32; 3] {
        let m = &self.model;
        let mut used = self.st.dests[dest as usize].used;
        for van in &self.st.vans {
            for s in van.stops.iter().skip(van.next as usize).filter(|s| s.dest == Some(dest)) {
                for p in s.requests.iter().flat_map(|r| &m.request_people[*r as usize]) {
                    used[m.sc.person[*p as usize].assistance as usize] += 1;
                }
            }
        }
        used
    }

    fn can_leave(&self, p: &FleetProblem, v: usize, now_s: i64) -> bool {
        let x = &p.vehicles[v];
        x.free_at <= now_s && x.shift_end > now_s && (0..p.crews.len()).any(|c| p.qualified(v, c) && p.crews[c].end > now_s)
    }

    /// say about every open request what can be said without a search
    /// returns those that some vehicle could still serve on its own
    /// a verdict here covers all vehicles whether idle or not
    fn assess(&mut self, p: &FleetProblem, open: &[usize], now: i64) -> BTreeSet<usize> {
        let mut hopeful = BTreeSet::new();
        let idle: Vec<bool> = self.st.vans.iter().map(|v| v.status == VanStatus::Idle).collect();
        for &r in open {
            let q = &p.requests[r];
            let (mut fit, mut road, mut time, mut free) = (false, false, false, false);
            for v in (0..p.vehicles.len()).filter(|v| p.compatible(*v, r)) {
                fit = true;
                let x = &p.vehicles[v];
                let Some(there) = p.drive(v, x.start, q.pickup) else { continue };
                let shift = (0..p.crews.len()).filter(|c| p.qualified(v, *c)).map(|c| (p.crews[c].start, p.crews[c].end));
                for &d in &q.dests {
                    let Some(on) = p.drive(v, q.pickup, p.dests[d].site) else { continue };
                    road = true;
                    for (from, until) in shift.clone() {
                        let board = (x.free_at.max(from) + there).max(q.earliest);
                        let done = p.open_start(d, board + q.board + on, q.unload).map(|s| s + q.unload);
                        let ok = board <= q.latest_board && done.is_some_and(|t| t <= q.latest_arrival && t <= until.min(x.shift_end));
                        time |= ok;
                        free |= ok && idle[v];
                    }
                }
            }
            let l = &mut self.st.ledger[r];
            l.possible_at_first.get_or_insert(time);
            let verdict = match (fit, road, time, free) {
                (false, ..) => Some(RideSearch::Incompatible),
                (_, false, ..) => Some(RideSearch::Unreachable),
                (_, _, false, _) => Some(RideSearch::TooLate),
                (_, _, _, false) => Some(RideSearch::AllBusy),
                _ => None,
            };
            if let Some(x) = verdict {
                (l.search, l.searched_ms) = (x, Some(now));
            } else if matches!(l.search, RideSearch::Incompatible | RideSearch::Unreachable | RideSearch::TooLate | RideSearch::AllBusy) {
                l.search = RideSearch::NotSearched;
            }
            if time {
                hopeful.insert(r);
            }
        }
        hopeful
    }

    fn note_considered(&mut self, requests: &[usize], now: i64) {
        for r in requests {
            let l = &mut self.st.ledger[*r];
            l.considered += 1;
            l.deferred = 0;
            l.searched_ms = Some(now);
            if l.search != RideSearch::AllBusy {
                l.search = RideSearch::NotFound;
            }
        }
    }

    /// first-fit loads of parties that wait at the same place under the same terms
    /// first come first served and parties are never split
    /// no load is larger than what a vehicle that is free holds
    fn pack(&self, p: &FleetProblem, open: &[usize], free: &[usize], now_s: i64) -> Vec<Load> {
        let mut by_place: BTreeMap<_, Vec<usize>> = BTreeMap::new();
        for &r in open {
            let q = &p.requests[r];
            let terms = (q.pickup, q.dests.clone(), q.earliest.max(now_s), q.latest_board, q.latest_arrival, q.board, q.unload);
            by_place.entry(terms).or_default().push(r);
        }
        let mut out = vec![];
        for (_, mut group) in by_place {
            group.sort_by_key(|r| (self.st.ledger[*r].opened_ms.unwrap_or(i64::MAX), *r));
            let mut here: Vec<Load> = vec![];
            for r in group {
                let q = &p.requests[r];
                let holds = |n: (u32, u32)| free.iter().any(|v| p.compatible(*v, r) && p.vehicles[*v].layouts.iter().any(|l| fits(l, n)));
                if !holds(q.places()) {
                    continue;
                }
                let add = |a: &FRequest| (a.places().0 + q.places().0, a.places().1 + q.places().1);
                match here.iter_mut().find(|l| holds(add(&l.request))) {
                    Some(l) => {
                        for (a, b) in l.request.need.iter_mut().zip(q.need) {
                            *a += b;
                        }
                        l.members.push(r);
                    }
                    None => here.push(Load { request: q.clone(), members: vec![r] }),
                }
            }
            out.extend(here);
        }
        out
    }

    fn commit(&mut self, trips: Vec<Trip>, loads: &BTreeMap<String, Vec<usize>>, idle: &[usize], sent: &mut BTreeSet<usize>, now: i64) {
        let m = self.model.clone();
        let members = |id: &String| loads.get(id).cloned().unwrap_or_else(|| vec![m.request_ix[id.as_str()] as usize]);
        for mut trip in trips {
            for s in &mut trip.stops {
                s.requests = s.requests.iter().flat_map(members).map(|r| m.sc.request[r].id.0.clone()).collect();
            }
            for r in trip.stops.iter().flat_map(|s| &s.requests) {
                self.st.ledger[m.request_ix[r.as_str()] as usize].search = RideSearch::Planned;
            }
            let v = m.sc.vehicle.iter().position(|x| x.id.as_str() == trip.vehicle).expect("known vehicle");
            if !idle.contains(&v) || sent.contains(&v) {
                continue;
            }
            sent.insert(v);
            if trip.depart_s * 1000 > now {
                // not yet on shift
                // decide again then with whatever is known by that time
                self.st.plan_dirty = true;
                self.st.agenda.insert((trip.depart_s * 1000, Action::Replan));
                continue;
            }
            self.start_trip(v, trip, now);
        }
    }

    /// people who turned up at the stop after the vehicle was sent get in if there is room
    /// they must be going the same way and nobody already booked may be delayed
    /// returns the requests that board
    pub(crate) fn walk_ons(&mut self, v: usize, stop: &StopRt, booked: &[u32], dur: i64, t: i64) -> Vec<u32> {
        let m = self.model.clone();
        let Some(base) = &m.fleet else { return vec![] };
        let next = self.st.vans[v].next as usize;
        let Some(drop) = self.st.vans[v].stops[next..].iter().find(|s| s.dest.is_some()).cloned() else { return vec![] };
        let dest = drop.dest.expect("drop-off");
        let mut waiting: Vec<u32> = (0..m.sc.request.len() as u32)
            .filter(|r| {
                let q = &m.sc.request[*r as usize];
                self.st.requests[*r as usize] == RequestRt::Open
                    && q.on_ready
                    && m.building_ix[&q.pickup] == stop.site
                    && base.problem.may_serve(v, *r as usize)
                    && q.eligible_destinations.iter().any(|d| m.destination_ix[d] == dest)
            })
            .collect();
        if waiting.is_empty() {
            return vec![];
        }
        waiting.sort_by_key(|r| (self.st.ledger[*r as usize].opened_ms, *r));
        let drive = if base.fixed {
            let at = |b: u32| base.sites.iter().position(|s| *s == b).expect("listed site");
            base.problem.drive(v, at(stop.site), at(drop.site)).map(|s| s * 1000)
        } else {
            self.road_seconds(stop.site, drop.site, m.sc.vehicle[v].class).map(|s| s * 1000)
        };
        let Some(drive) = drive else { return vec![] };
        let unload = booked.iter().map(|r| m.sc.request[*r as usize].unload_s).max().unwrap_or(0);
        let capacity = &m.sc.destination[dest as usize].capacity_by_type;
        let mut taken = self.promised(dest);
        let people = |rs: &[u32]| {
            rs.iter().flat_map(|r| &m.request_people[*r as usize]).fold([0u32; 3], |mut n, p| {
                n[m.sc.person[*p as usize].assistance as usize] += 1;
                n
            })
        };
        let mut need =
            people(&drop.requests.iter().copied().filter(|r| self.st.requests[*r as usize] != RequestRt::Open).collect::<Vec<_>>());
        let mut on = vec![];
        for r in waiting {
            let (q, n) = (&m.sc.request[r as usize], people(&[r]));
            let all: [u32; 3] = std::array::from_fn(|k| need[k] + n[k]);
            let room = m.sc.vehicle[v].seat_layouts.iter().any(|l| fits(l, (all[0] + all[1], all[2])));
            let kinds = [Assistance::None, Assistance::Ride, Assistance::Wheelchair];
            let places =
                capacity.is_empty() || (0..3).all(|k| n[k] == 0 || taken[k] + n[k] <= capacity.get(&kinds[k]).copied().unwrap_or(0));
            let in_time = q.latest_board_s.is_none_or(|l| t <= l * 1000)
                && t + dur + drive + q.unload_s * 1000 <= q.latest_arrival_s * 1000
                && q.board_s * 1000 <= dur
                && q.unload_s <= unload;
            if room && places && in_time {
                need = all;
                for k in 0..3 {
                    taken[k] += n[k];
                }
                on.push(r);
            }
        }

        let van = &mut self.st.vans[v];
        van.stops[next].requests.extend(&on);
        let d = van.stops[next..].iter().position(|s| s.dest.is_some()).expect("found above") + next;
        van.stops[d].requests.extend(&on);
        if let Some(l) = &mut van.log {
            let layout = m.sc.vehicle[v].seat_layouts.iter().position(|l| fits(l, (need[0] + need[1], need[2])));
            l.layout = layout.map_or(l.layout, |x| x as u32);
        }
        for r in &on {
            self.note_assigned(*r, v, t);
        }
        on
    }

    pub(crate) fn note_assigned(&mut self, r: u32, v: usize, t: i64) {
        let m = self.model.clone();
        self.st.requests[r as usize] = RequestRt::Assigned(v as u32);
        let l = &mut self.st.ledger[r as usize];
        (l.assigned_ms, l.vehicle, l.search) = (Some(t), Some(v as u32), RideSearch::Planned);
        let (van, request) = (m.sc.vehicle[v].id.as_str(), m.sc.request[r as usize].id.as_str());
        self.log(t, SubjectKind::Vehicle, van, "", request, Reason::RequestAssigned);
    }

    /// back to the pool since the vehicle could not come after all
    pub(crate) fn reopen(&mut self, r: usize) {
        self.st.requests[r] = RequestRt::Open;
        let l = &mut self.st.ledger[r];
        (l.assigned_ms, l.vehicle, l.search) = (None, None, RideSearch::NotSearched);
    }

    pub fn standing(&self, p: usize) -> Standing {
        let m = &self.model;
        let x = &self.st.persons[p];
        let h = m.person_house[p] as usize;
        let (house, policy) = (&self.st.houses[h], m.sc.household[h].policy);
        let refused = matches!(x.reason, Reason::DestinationFull | Reason::DestinationClosed);
        match x.state {
            PersonState::Accepted => return Standing::Accepted,
            PersonState::Unresolved if refused => return Standing::DestinationRefused,
            PersonState::Transferring | PersonState::Unloading => return Standing::Arriving,
            PersonState::Boarding | PersonState::Traveling => {
                return if m.person_request[p].is_some() { Standing::RideUnderWay } else { Standing::OwnCar };
            }
            PersonState::Waiting if x.reason == Reason::NoRoute => return Standing::NoRoute,
            PersonState::AtOrigin | PersonState::Waiting | PersonState::Unresolved => {}
        }
        let undecided = || {
            if policy == HouseholdPolicy::Remain || house.stayed {
                Standing::Declined
            } else if house.ready_ms.is_some() {
                Standing::Preparing
            } else if house.informed_ms.is_none() {
                Standing::NotInformed
            } else {
                Standing::NotUnderstood
            }
        };
        let Some(r) = m.person_request[p].map(|r| r as usize) else {
            return if x.state == PersonState::Waiting || house.ready { Standing::NoRequest } else { undecided() };
        };
        match self.st.requests[r] {
            RequestRt::Pending => undecided(),
            RequestRt::Assigned(_) => Standing::RideAssigned,
            RequestRt::Aboard(_) | RequestRt::Done => Standing::RideUnderWay,
            RequestRt::Open => {
                let l = &self.st.ledger[r];
                match l.search {
                    RideSearch::NotSearched if !self.anyone_can_serve(r) => Standing::RideIncompatible,
                    RideSearch::NotSearched => Standing::RideNotSearched,
                    RideSearch::AllBusy => Standing::RideAllBusy,
                    RideSearch::Planned => Standing::RidePlanned,
                    RideSearch::NotFound => Standing::RideNotFound,
                    RideSearch::Incompatible => Standing::RideIncompatible,
                    RideSearch::Unreachable => Standing::RideUnreachable,
                    RideSearch::TooLate if l.possible_at_first == Some(true) => Standing::RideRanOutOfTime,
                    RideSearch::TooLate => Standing::RideTooLate,
                }
            }
        }
    }

    fn anyone_can_serve(&self, r: usize) -> bool {
        self.model.fleet.as_ref().is_some_and(|b| (0..b.problem.vehicles.len()).any(|v| b.problem.compatible(v, r)))
    }

    /// standing of everybody now
    /// people who are not at risk are skipped
    pub(crate) fn standings(&self) -> Vec<Option<Standing>> {
        (0..self.st.persons.len()).map(|p| self.model.at_risk[p].then(|| self.standing(p))).collect()
    }

    pub(crate) fn road_seconds(&mut self, a: u32, b: u32, class: VehicleClass) -> Option<i64> {
        if a == b {
            return Some(0);
        }
        let (from, to) = (self.model.sites[a as usize].edge, self.model.sites[b as usize].clone());
        let ms = self.traffic.route_ms(true, class, from, Dest::Site { edge: to.edge, cell: to.cell })?;
        Some((ms + 999) / 1000)
    }
}

/// open requests split into groups
/// requests that could compete for the same vehicles share one
fn provider_groups(p: &FleetProblem, open: &BTreeSet<usize>) -> Vec<Vec<usize>> {
    let mut groups: Vec<(BTreeSet<usize>, Vec<usize>)> = vec![];
    for &r in open {
        let mut mine: BTreeSet<usize> = (0..p.vehicles.len()).filter(|v| p.compatible(*v, r)).collect();
        let mut members = vec![r];
        groups.retain_mut(|(vans, rs)| {
            let apart = vans.is_disjoint(&mine);
            if !apart {
                mine.append(vans);
                members.append(rs);
            }
            apart
        });
        members.sort_unstable();
        groups.push((mine, members));
    }
    groups.sort_by_key(|g| g.1[0]);
    groups.into_iter().map(|g| g.1).collect()
}

pub(crate) fn request_index(m: &Scenario) -> std::collections::HashMap<String, u32> {
    m.request.iter().enumerate().map(|(i, r)| (r.id.0.clone(), i as u32)).collect()
}
