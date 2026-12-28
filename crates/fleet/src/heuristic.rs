//! insertion heuristics and bounded local search
//! results are witnesses and never proofs

use crate::model::*;
use lco_core::rng::{Process, draw_below};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq)]
struct PlanTrip {
    /// each site with its requests in visiting order
    pickups: Vec<(usize, Vec<usize>)>,
    dest: usize,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    routes: Vec<Vec<PlanTrip>>,
}

/// larger is better: people served then minus the sum of completion time times people
type Score = (i64, i64);

pub struct Planner<'a> {
    p: &'a FleetProblem,
    crew: Vec<Option<(usize, i64, i64)>>,
    /// first request that differs from this one only in name
    twin: Vec<usize>,
}

impl<'a> Planner<'a> {
    pub fn new(p: &'a FleetProblem) -> Self {
        let mut used = vec![false; p.crews.len()];
        let mut order: Vec<usize> = (0..p.vehicles.len()).collect();
        let choices = |v: usize| (0..p.crews.len()).filter(|c| p.qualified(v, *c)).count();
        order.sort_by_key(|v| (choices(*v), p.vehicles[*v].free_at, *v));
        let mut crew = vec![None; p.vehicles.len()];
        for v in order {
            let window = |c: usize| (p.vehicles[v].free_at.max(p.crews[c].start), p.vehicles[v].shift_end.min(p.crews[c].end));
            let best = (0..p.crews.len())
                .filter(|c| !used[*c] && p.qualified(v, *c) && window(*c).0 < window(*c).1)
                .max_by_key(|c| (window(*c).1 - window(*c).0, std::cmp::Reverse(*c)));
            if let Some(c) = best {
                used[c] = true;
                crew[v] = Some((c, window(c).0, window(c).1));
            }
        }

        let same = |a: usize, b: usize| FRequest { id: p.requests[b].id.clone(), ..p.requests[a].clone() } == p.requests[b];
        let mut twin: Vec<usize> = vec![];
        for r in 0..p.requests.len() {
            let first = (0..r).find(|b| twin[*b] == *b && same(*b, r)).unwrap_or(r);
            twin.push(first);
        }
        Self { p, crew, twin }
    }

    pub fn empty(&self) -> Plan {
        Plan { routes: vec![vec![]; self.p.vehicles.len()] }
    }

    fn score(&self, plan: &Plan) -> Option<Score> {
        self.time(plan, false).map(|t| t.0)
    }

    /// time every operation in order of arrival or give None if any constraint fails
    /// the trips are written out only on request
    fn time(&self, plan: &Plan, write: bool) -> Option<(Score, Vec<Trip>)> {
        let p = self.p;
        let mut places: Vec<[i64; 3]> = p.dests.iter().map(|d| d.capacity.map(|c| c.map_or(i64::MAX / 2, i64::from))).collect();
        let mut bays: Vec<Vec<i64>> = p.dests.iter().map(|d| vec![i64::MIN; d.bays.unwrap_or(0) as usize]).collect();
        // cursor per vehicle: trip index then stop index then site then time
        let mut at: Vec<(usize, usize, usize, i64)> =
            (0..p.vehicles.len()).map(|v| (0, 0, p.vehicles[v].start, self.crew[v].map_or(0, |c| c.1))).collect();
        let mut open: Vec<Option<Trip>> = vec![None; p.vehicles.len()];
        let (mut score, mut trips) = ((0, 0), vec![]);
        loop {
            let mut next: Option<(i64, usize)> = None;
            for v in 0..at.len() {
                let (k, i, site, t) = at[v];
                let Some(tr) = plan.routes[v].get(k) else { continue };
                let to = tr.pickups.get(i).map_or(p.dests[tr.dest].site, |x| x.0);
                let arrive = t + p.drive(v, site, to)?;
                if next.is_none_or(|n| (arrive, v) < n) {
                    next = Some((arrive, v));
                }
            }
            let Some((arrive, v)) = next else { break };
            let (crew, _, shift_end) = self.crew[v]?;
            let (k, i, _, t) = at[v];
            let tr = &plan.routes[v][k];
            if write && open[v].is_none() {
                open[v] =
                    Some(Trip { vehicle: p.vehicles[v].id.clone(), crew: p.crews[crew].id.clone(), layout: 0, depart_s: t, stops: vec![] });
            }
            let names = |g: &[usize]| g.iter().map(|r| p.requests[*r].id.clone()).collect::<Vec<_>>();
            if let Some((site, group)) = tr.pickups.get(i) {
                let start = group.iter().map(|r| p.requests[*r].earliest).max()?.max(arrive);
                let end = start + group.iter().map(|r| p.requests[*r].board).max()?;
                if group.iter().any(|r| start > p.requests[*r].latest_board || !p.may_serve(v, *r)) {
                    return None;
                }
                if let Some(trip) = &mut open[v] {
                    trip.stops.push(Stop {
                        kind: StopKind::Pickup,
                        site: p.sites[*site].clone(),
                        destination: None,
                        requests: names(group),
                        arrive_s: arrive,
                        start_s: start,
                        end_s: end,
                    });
                }
                at[v] = (k, i + 1, *site, end);
                continue;
            }

            let all: Vec<usize> = tr.pickups.iter().flat_map(|x| x.1.iter().copied()).collect();
            let load = all.iter().fold((0, 0), |a, r| {
                let x = p.requests[*r].places();
                (a.0 + x.0, a.1 + x.1)
            });
            let layout = p.vehicles[v].layouts.iter().position(|l| fits(l, load))? as u32;
            let dur = all.iter().map(|r| p.requests[*r].unload).max()?;
            let bay = bays[tr.dest].iter().copied().min().unwrap_or(i64::MIN);
            let start = p.open_start(tr.dest, arrive.max(bay), dur)?;
            let end = start + dur;
            if let Some(b) = bays[tr.dest].iter_mut().min() {
                *b = end;
            }
            let site = p.dests[tr.dest].site;
            let home = if p.return_to_depot { end + p.drive(v, site, p.vehicles[v].depot)? } else { end };
            if home > shift_end {
                return None;
            }
            for r in &all {
                let q = &p.requests[*r];
                if end > q.latest_arrival || !q.dests.contains(&tr.dest) {
                    return None;
                }
                for (k, place) in places[tr.dest].iter_mut().enumerate() {
                    *place -= i64::from(q.need[k]);
                    if *place < 0 {
                        return None;
                    }
                }
                score.0 += i64::from(q.people());
                score.1 -= end * i64::from(q.people());
            }
            if let Some(mut trip) = open[v].take() {
                trip.layout = layout;
                trip.stops.push(Stop {
                    kind: StopKind::Dropoff,
                    site: p.sites[site].clone(),
                    destination: Some(p.dests[tr.dest].id.clone()),
                    requests: names(&all),
                    arrive_s: arrive,
                    start_s: start,
                    end_s: end,
                });
                trips.push(trip);
            }
            at[v] = (k + 1, 0, site, end);
        }
        trips.sort_by(|a, b| (a.depart_s, &a.vehicle).cmp(&(b.depart_s, &b.vehicle)));
        Some((score, trips))
    }

    fn insertions(&self, plan: &Plan, r: usize) -> (Option<(Score, Plan)>, Option<Score>) {
        let q = &self.p.requests[r];
        let (mut best, mut second): (Option<(Score, Plan)>, Option<Score>) = (None, None);
        let mut consider = |cand: Plan| {
            let Some(s) = self.score(&cand) else { return };
            match &best {
                Some((b, _)) if s <= *b => {
                    if second.is_none_or(|x| s > x) {
                        second = Some(s);
                    }
                }
                _ => {
                    second = best.as_ref().map(|b| b.0);
                    best = Some((s, cand));
                }
            }
        };
        let mut idle_seen: Vec<usize> = vec![];
        for v in 0..self.p.vehicles.len() {
            if self.crew[v].is_none() || !self.p.may_serve(v, r) {
                continue;
            }
            if plan.routes[v].is_empty() {
                let twin = |u: &usize| {
                    let (a, b) = (&self.p.vehicles[*u], &self.p.vehicles[v]);
                    (a.start, a.free_at, a.shift_end, &a.layouts, &a.provider, a.roads)
                        == (b.start, b.free_at, b.shift_end, &b.layouts, &b.provider, b.roads)
                        && self.crew[*u].map(|c| (c.1, c.2)) == self.crew[v].map(|c| (c.1, c.2))
                };
                if idle_seen.iter().any(twin) {
                    continue;
                }
                idle_seen.push(v);
            }
            for k in 0..=plan.routes[v].len() {
                for &d in &q.dests {
                    let mut c = plan.clone();
                    c.routes[v].insert(k, PlanTrip { pickups: vec![(q.pickup, vec![r])], dest: d });
                    consider(c);
                }
                if let Some(t) = plan.routes[v].get(k) {
                    if let Some(i) = t.pickups.iter().position(|x| x.0 == q.pickup) {
                        let mut c = plan.clone();
                        c.routes[v][k].pickups[i].1.push(r);
                        consider(c);
                    } else if !self.p.single_pickup {
                        for i in 0..=t.pickups.len() {
                            let mut c = plan.clone();
                            c.routes[v][k].pickups.insert(i, (q.pickup, vec![r]));
                            consider(c);
                        }
                    }
                }
            }
        }
        (best, second)
    }

    fn regret(&self, mut plan: Plan, mut open: Vec<usize>) -> Plan {
        while !open.is_empty() {
            let mut pick: Option<((bool, i64, Score), usize, Plan)> = None;
            for (i, &r) in open.iter().enumerate() {
                // requests that differ only in name have equal insertions and the first of equals wins
                if open[..i].iter().any(|o| self.twin[*o] == self.twin[r]) {
                    continue;
                }
                let (Some((s, c)), second) = self.insertions(&plan, r) else { continue };
                // no alternative left is the strongest regret
                // equal regrets go to the better score
                let key = second.map_or((true, 0, s), |x| (false, (s.0 - x.0) * 1_000_000 + s.1 - x.1, s));
                if pick.as_ref().is_none_or(|p| key > p.0) {
                    pick = Some((key, i, c));
                }
            }
            let Some((_, i, c)) = pick else { break };
            plan = c;
            open.remove(i);
        }
        plan
    }

    fn assigned(&self, plan: &Plan) -> BTreeSet<usize> {
        plan.routes.iter().flatten().flat_map(|t| t.pickups.iter().flat_map(|x| x.1.iter().copied())).collect()
    }

    pub fn schedule(&self, plan: &Plan) -> Schedule {
        self.p.schedule(self.time(plan, true).map(|t| t.1).unwrap_or_default())
    }

    fn greedy(&self) -> Plan {
        let mut order: Vec<usize> = (0..self.p.requests.len()).collect();
        order.sort_by_key(|r| (self.p.requests[*r].latest_arrival, self.p.requests[*r].earliest, *r));
        let mut plan = self.empty();
        for r in order {
            if let (Some((_, c)), _) = self.insertions(&plan, r) {
                plan = c;
            }
        }
        plan
    }

    fn search(&self, mut plan: Plan, moves: u32, seed: u64) -> Plan {
        let Some(mut score) = self.score(&plan) else { return plan };
        let all: Vec<usize> = (0..self.p.requests.len()).collect();
        for m in 0..u64::from(moves) {
            let inside: Vec<usize> = self.assigned(&plan).into_iter().collect();
            if inside.is_empty() {
                break;
            }
            let k = 1 + draw_below(seed, Process::Search, m, 0, (inside.len() as u64).min(4)) as usize;
            let mut out = BTreeSet::new();
            for i in 0..k as u64 {
                out.insert(inside[draw_below(seed, Process::Search, m, 1 + i, inside.len() as u64) as usize]);
            }

            let mut cand = plan.clone();
            for route in &mut cand.routes {
                for t in route.iter_mut() {
                    for s in &mut t.pickups {
                        s.1.retain(|r| !out.contains(r));
                    }
                    t.pickups.retain(|s| !s.1.is_empty());
                }
                route.retain(|t| !t.pickups.is_empty());
            }
            let held = self.assigned(&cand);
            let open = all.iter().copied().filter(|r| !held.contains(r)).collect();
            let cand = self.regret(cand, open);
            if let Some(s) = self.score(&cand)
                && s > score
            {
                (plan, score) = (cand, s);
            }
        }
        plan
    }
}

pub fn earliest_deadline(p: &FleetProblem) -> Schedule {
    let pl = Planner::new(p);
    pl.schedule(&pl.greedy())
}
/// regret-2 insertion
pub fn regret_insertion(p: &FleetProblem) -> Schedule {
    let pl = Planner::new(p);
    pl.schedule(&pl.regret(pl.empty(), (0..p.requests.len()).collect()))
}
/// better of the two constructions then moves rounds of relocation and reinsertion
pub fn improve(p: &FleetProblem, moves: u32, seed: u64) -> Schedule {
    let pl = Planner::new(p);
    let (a, b) = (pl.greedy(), pl.regret(pl.empty(), (0..p.requests.len()).collect()));
    let first = if pl.score(&b) > pl.score(&a) { b } else { a };
    pl.schedule(&pl.search(first, moves, seed))
}
