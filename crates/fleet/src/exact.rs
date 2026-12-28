//! exact search by memoised enumeration of operations
//!
//! every pickup and delivery starts as early as its resources allow
//! all deadlines are upper limits so some such schedule is optimal
//! without loading bays vehicles interact only through the request pool and destination places
//! which means they can be completed one at a time
//! with bays all interleavings of operations are explored
//!
//! a verified heuristic schedule is held from the start so stopping early never loses a good answer
//! an upper bound that the schedule already meets ends the question without a search
//! neither is ever used to prune a memoised state because a state's value does not depend on them
//!
//! scope of any proof: a driver stays with one vehicle for the whole horizon
//! a trip visits one destination and travel times are the instance's own

use crate::heuristic::{earliest_deadline, improve, regret_insertion};
use crate::model::*;
use crate::verify::verify_schedule;
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use ts_rs::TS;

pub const SCOPE: &str = "given travel times; one driver per vehicle for the horizon; one destination per trip; \
                         all requests, vehicles and drivers in the instance";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Answer {
    /// everyone is served by the attached schedule
    Feasible,
    /// proven within scope: no schedule serves more than at_most of required people
    /// the attached one serves best
    /// those two are equal unless the search stopped before closing the gap
    Infeasible { best: u32, at_most: u32, required: u32, scope: String },
    /// search stopped early so the attached schedule is only the best found
    /// nothing rules out that everybody could be served
    Unknown { reason: String, best_found: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Proof {
    /// every schedule was considered so completion times are optimal too
    Exhausted,
    /// the schedule reaches an upper bound that holds for any schedule
    /// settles how many people can be served but not how soon
    BoundMet,
    Open,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ExactResult {
    pub answer: Answer,
    pub schedule: Schedule,
    pub nodes: u64,
    /// no schedule serves more people than this
    pub upper_bound: u32,
    pub proof: Proof,
}

pub struct Budget<'a> {
    pub left: u64,
    /// states spent so far
    pub used: u64,
    pub cancel: &'a AtomicBool,
}
static NEVER: AtomicBool = AtomicBool::new(false);
impl Budget<'static> {
    pub fn new(states: u64) -> Self {
        Budget { left: states, used: 0, cancel: &NEVER }
    }
}
impl Budget<'_> {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Van {
    site: u16,
    t: i64,
    aboard: Vec<u8>,
}
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct State {
    cur: u8,
    vans: Vec<Van>,
    left: Vec<u8>,
    places: Vec<[u32; 3]>,
    bays: Vec<Vec<i64>>,
}
/// people served then minus the sum of completion time times people
type Value = (i64, i64);

#[derive(Debug, Clone)]
enum Op {
    Pickup { van: usize, site: usize, group: Vec<u8>, arrive: i64, start: i64, end: i64 },
    Deliver { van: usize, dest: usize, arrive: i64, start: i64, end: i64 },
    NextVan,
}

struct Search<'a> {
    p: &'a FleetProblem,
    classes: Vec<Vec<usize>>,
    /// driver and working window per vehicle or None when it cannot move
    crew: Vec<Option<(usize, i64, i64)>>,
    interleave: bool,
    memo: HashMap<State, (Value, Option<Op>)>,
    nodes: u64,
    limit: u64,
    /// loads enumerated because one state can have very many
    steps: Cell<u64>,
    cancel: &'a AtomicBool,
}

const STEPS_PER_STATE: u64 = 64;

struct Exhausted;

impl Search<'_> {
    fn req(&self, c: usize) -> &FRequest {
        &self.p.requests[self.classes[c][0]]
    }
    fn load(&self, g: &[u8]) -> (u32, u32) {
        g.iter().enumerate().fold((0, 0), |a, (c, n)| {
            let x = self.req(c).places();
            (a.0 + x.0 * u32::from(*n), a.1 + x.1 * u32::from(*n))
        })
    }
    fn fits(&self, v: usize, g: &[u8]) -> bool {
        let l = self.load(g);
        self.p.vehicles[v].layouts.iter().any(|x| fits(x, l))
    }

    fn check(&self) -> Result<(), Exhausted> {
        let steps = self.steps.get() + 1;
        self.steps.set(steps);
        if steps.is_multiple_of(256) && self.cancel.load(Ordering::Relaxed) || steps / STEPS_PER_STATE > self.limit {
            return Err(Exhausted);
        }
        Ok(())
    }

    fn ops(&self, s: &State) -> Result<Vec<Op>, Exhausted> {
        let mut out = vec![];
        let vans = if self.interleave { 0..s.vans.len() } else { s.cur as usize..(s.cur as usize + 1).min(s.vans.len()) };
        for v in vans {
            let Some((_, _, end_shift)) = self.crew[v] else { continue };
            let van = &s.vans[v];
            let loaded = van.aboard.iter().any(|n| *n > 0);
            if loaded {
                let group: Vec<usize> = (0..van.aboard.len()).filter(|c| van.aboard[*c] > 0).collect();
                'dest: for d in 0..self.p.dests.len() {
                    if group.iter().any(|c| !self.req(*c).dests.contains(&d)) {
                        continue;
                    }
                    let Some(tt) = self.p.drive(v, van.site as usize, self.p.dests[d].site) else { continue };
                    let arrive = van.t + tt;
                    let dur = group.iter().map(|c| self.req(*c).unload).max().unwrap_or(0);
                    let bay = s.bays[d].iter().copied().min().unwrap_or(i64::MIN);
                    let Some(start) = self.p.open_start(d, arrive.max(bay), dur) else { continue };
                    let end = start + dur;
                    let home = if self.p.return_to_depot {
                        match self.p.drive(v, self.p.dests[d].site, self.p.vehicles[v].depot) {
                            Some(x) => end + x,
                            None => continue,
                        }
                    } else {
                        end
                    };
                    if home > end_shift {
                        continue;
                    }
                    let mut need = [0u32; 3];
                    for c in &group {
                        if end > self.req(*c).latest_arrival {
                            continue 'dest;
                        }
                        for (n, r) in need.iter_mut().zip(self.req(*c).need) {
                            *n += r * u32::from(van.aboard[*c]);
                        }
                    }
                    if (0..3).any(|k| need[k] > s.places[d][k]) {
                        continue;
                    }
                    out.push(Op::Deliver { van: v, dest: d, arrive, start, end });
                }
            }

            if !loaded || !self.p.single_pickup {
                for site in 0..self.p.sites.len() {
                    let here: Vec<usize> = (0..self.classes.len())
                        .filter(|c| s.left[*c] > 0 && self.req(*c).pickup == site && self.p.may_serve(v, self.classes[*c][0]))
                        .collect();
                    let Some(tt) = self.p.drive(v, van.site as usize, site) else { continue };
                    if here.is_empty() {
                        continue;
                    }
                    let arrive = van.t + tt;
                    let mut group = vec![0u8; self.classes.len()];
                    self.groups(s, v, van, &here, 0, &mut group, &mut |g: &[u8]| {
                        let used = here.iter().filter(|c| g[**c] > 0);
                        let start = used.clone().map(|c| self.req(*c).earliest).max().unwrap_or(0).max(arrive);
                        if used.clone().any(|c| start > self.req(*c).latest_board) {
                            return;
                        }
                        let end = start + used.map(|c| self.req(*c).board).max().unwrap_or(0);
                        if end <= end_shift {
                            out.push(Op::Pickup { van: v, site, group: g.to_vec(), arrive, start, end });
                        }
                    })?;
                }
            }
        }
        if !self.interleave && (s.cur as usize) < s.vans.len() {
            out.push(Op::NextVan);
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn groups(
        &self,
        s: &State,
        v: usize,
        van: &Van,
        here: &[usize],
        i: usize,
        g: &mut Vec<u8>,
        f: &mut dyn FnMut(&[u8]),
    ) -> Result<(), Exhausted> {
        self.check()?;
        if i == here.len() {
            if g.iter().any(|n| *n > 0) {
                f(g);
            }
            return Ok(());
        }
        let c = here[i];
        for n in 0..=s.left[c] {
            g[c] = n;
            let total: Vec<u8> = van.aboard.iter().zip(g.iter()).map(|(a, b)| a + b).collect();
            if !self.fits(v, &total) {
                break;
            }
            self.groups(s, v, van, here, i + 1, g, f)?;
        }
        g[c] = 0;
        Ok(())
    }

    fn apply(&self, s: &State, op: &Op) -> (State, Value) {
        let mut n = s.clone();
        match op {
            Op::NextVan => {
                // forget the finished van so equivalent remainders share a memo entry
                n.vans[s.cur as usize] = Van { site: 0, t: 0, aboard: vec![0; self.classes.len()] };
                n.cur += 1;
                (n, (0, 0))
            }
            Op::Pickup { van, site, group, end, .. } => {
                let v = &mut n.vans[*van];
                (v.site, v.t) = (*site as u16, *end);
                for c in 0..group.len() {
                    v.aboard[c] += group[c];
                    n.left[c] -= group[c];
                }
                (n, (0, 0))
            }
            Op::Deliver { van, dest, end, .. } => {
                let v = &mut n.vans[*van];
                let mut people = 0;
                for c in 0..v.aboard.len() {
                    for (place, need) in n.places[*dest].iter_mut().zip(self.req(c).need) {
                        *place -= need * u32::from(v.aboard[c]);
                    }
                    people += i64::from(self.req(c).people()) * i64::from(v.aboard[c]);
                    v.aboard[c] = 0;
                }
                (v.site, v.t) = (self.p.dests[*dest].site as u16, *end);
                if let Some(b) = n.bays[*dest].iter_mut().min() {
                    *b = *end;
                }
                n.bays[*dest].sort_unstable();
                (n, (people, -end * people))
            }
        }
    }

    fn best(&mut self, s: &State) -> Result<Value, Exhausted> {
        if let Some(m) = self.memo.get(s) {
            return Ok(m.0);
        }
        // an unfinished state is never stored so what the memo holds is exact
        self.nodes += 1;
        if self.nodes > self.limit {
            return Err(Exhausted);
        }
        self.check()?;
        let mut top: (Value, Option<Op>) = ((0, 0), None);
        for op in self.ops(s)? {
            let (n, gain) = self.apply(s, &op);
            let v = self.best(&n)?;
            let total = (v.0 + gain.0, v.1 + gain.1);
            if total > top.0 {
                top = (total, Some(op));
            }
        }
        let v = top.0;
        self.memo.insert(s.clone(), top);
        Ok(v)
    }

    fn start(&self) -> State {
        State {
            cur: 0,
            vans: self
                .p
                .vehicles
                .iter()
                .enumerate()
                .map(|(i, v)| Van { site: v.start as u16, t: self.crew[i].map_or(0, |c| c.1), aboard: vec![0; self.classes.len()] })
                .collect(),
            left: self.classes.iter().map(|c| c.len() as u8).collect(),
            places: self.p.dests.iter().map(|d| d.capacity.map(|c| c.unwrap_or(u32::MAX / 2))).collect(),
            bays: self.p.dests.iter().map(|d| vec![i64::MIN; d.bays.unwrap_or(0) as usize]).collect(),
        }
    }

    fn trips(&self) -> Vec<Trip> {
        let mut s = self.start();
        let mut pool: Vec<std::vec::IntoIter<usize>> = self.classes.iter().map(|c| c.clone().into_iter()).collect();
        let mut open: BTreeMap<usize, (Trip, Vec<usize>)> = BTreeMap::new();
        let mut done = vec![];
        while let Some((_, Some(op))) = self.memo.get(&s) {
            match op {
                Op::NextVan => {}
                Op::Pickup { van, site, group, arrive, start, end } => {
                    let depart_s = s.vans[*van].t;
                    let entry = open.entry(*van).or_insert_with(|| {
                        let v = &self.p.vehicles[*van];
                        let crew = self.p.crews[self.crew[*van].expect("moving van has a driver").0].id.clone();
                        (Trip { vehicle: v.id.clone(), crew, layout: 0, depart_s, stops: vec![] }, vec![])
                    });
                    let ids: Vec<usize> =
                        (0..group.len()).flat_map(|c| (0..group[c]).map(move |_| c)).map(|c| pool[c].next().expect("pool")).collect();
                    entry.0.stops.push(Stop {
                        kind: StopKind::Pickup,
                        site: self.p.sites[*site].clone(),
                        destination: None,
                        requests: ids.iter().map(|r| self.p.requests[*r].id.clone()).collect(),
                        arrive_s: *arrive,
                        start_s: *start,
                        end_s: *end,
                    });
                    entry.1.extend(ids);
                }
                Op::Deliver { van, dest, arrive, start, end } => {
                    if let Some((mut t, ids)) = open.remove(van) {
                        let load = self.load(&s.vans[*van].aboard);
                        t.layout = self.p.vehicles[*van].layouts.iter().position(|l| fits(l, load)).unwrap_or(0) as u32;
                        t.stops.push(Stop {
                            kind: StopKind::Dropoff,
                            site: self.p.sites[self.p.dests[*dest].site].clone(),
                            destination: Some(self.p.dests[*dest].id.clone()),
                            requests: ids.iter().map(|r| self.p.requests[*r].id.clone()).collect(),
                            arrive_s: *arrive,
                            start_s: *start,
                            end_s: *end,
                        });
                        done.push(t);
                    }
                }
            }
            s = self.apply(&s, op).0;
        }
        done.sort_by(|a, b| (a.depart_s, &a.vehicle).cmp(&(b.depart_s, &b.vehicle)));
        done
    }
}

type Crewing = Vec<Option<(usize, i64, i64)>>;

/// hand every useful assignment of drivers to vehicles to the visit callback until it says stop
/// assignments that match up to symmetry are not repeated
///
/// drivers are interchangeable when they can drive the same vehicles over the same shift
/// vehicles are interchangeable when nothing but their name differs
/// among identical neighbours only the ordered assignment is listed
/// returns false if stopped
fn crew_assignments(p: &FleetProblem, visit: &mut dyn FnMut(&Crewing) -> bool) -> bool {
    let kind = crew_kinds(p);
    let one_kind = kind.iter().all(|k| *k == 0);
    let twin: Vec<bool> = (0..p.vehicles.len())
        .map(|v| v > 0 && FVehicle { id: p.vehicles[v].id.clone(), ..p.vehicles[v - 1].clone() } == p.vehicles[v])
        .collect();
    fn go(
        p: &FleetProblem,
        (kind, twin, one_kind): (&[usize], &[bool], bool),
        used: &mut Vec<bool>,
        cur: &mut Crewing,
        visit: &mut dyn FnMut(&Crewing) -> bool,
    ) -> bool {
        let v = cur.len();
        if v == p.vehicles.len() {
            return visit(cur);
        }
        // kind of the identical neighbour's driver or Some(None) if that van stands idle
        let before = twin[v].then(|| cur[v - 1].map(|c| kind[c.0]));
        let mut tried: Vec<usize> = vec![];
        if before != Some(None) {
            for c in 0..p.crews.len() {
                let in_order = before.flatten().is_none_or(|k| kind[c] >= k);
                if used[c] || !p.qualified(v, c) || tried.contains(&kind[c]) || !in_order {
                    continue;
                }
                tried.push(kind[c]);
                let (a, b) = window(p, v, c);
                used[c] = true;
                cur.push(Some((c, a, b)));
                let on = go(p, (kind, twin, one_kind), used, cur, visit);
                cur.pop();
                used[c] = false;
                if !on {
                    return false;
                }
            }
        }
        let free = used.iter().filter(|u| !**u).count();
        // with interchangeable drivers to spare it can never help to idle a drivable van
        if tried.is_empty() || !one_kind || free < p.vehicles.len() - v {
            cur.push(None);
            let on = go(p, (kind, twin, one_kind), used, cur, visit);
            cur.pop();
            return on;
        }
        true
    }
    go(p, (&kind, &twin, one_kind), &mut vec![false; p.crews.len()], &mut vec![], visit)
}

fn crew_kinds(p: &FleetProblem) -> Vec<usize> {
    let same = |a: usize, b: usize| {
        (p.crews[a].start, p.crews[a].end) == (p.crews[b].start, p.crews[b].end)
            && (0..p.vehicles.len()).all(|v| p.qualified(v, a) == p.qualified(v, b))
    };
    (0..p.crews.len()).map(|a| (0..=a).find(|b| same(a, *b)).unwrap_or(a)).collect()
}

fn window(p: &FleetProblem, v: usize, c: usize) -> (i64, i64) {
    (p.vehicles[v].free_at.max(p.crews[c].start), p.vehicles[v].shift_end.min(p.crews[c].end))
}

fn request_classes(p: &FleetProblem) -> Vec<Vec<usize>> {
    let mut classes: Vec<Vec<usize>> = vec![];
    for i in 0..p.requests.len() {
        let twin = |c: &&mut Vec<usize>| {
            let mut a = p.requests[c[0]].clone();
            a.id.clone_from(&p.requests[i].id);
            a == p.requests[i]
        };
        match classes.iter_mut().find(twin) {
            Some(c) if c.len() < 255 => c.push(i),
            _ => classes.push(vec![i]),
        }
    }
    classes
}

/// most people any schedule can serve
/// comes from two relaxations that drop constraints and never add any
///
/// one lets each vehicle work as if it had every request to itself
/// and matches drivers to vehicles so these separate best results add up to as much as possible
/// the other receives no more people of a kind than the destinations have places for
pub fn upper_bound(p: &FleetProblem, budget: &mut Budget<'_>) -> u32 {
    let need = p.requests.iter().fold([0u32; 3], |mut a, r| {
        (0..3).for_each(|k| a[k] += r.need[k]);
        a
    });
    let places = |k: usize| p.dests.iter().try_fold(0u32, |a, d| Some(a.saturating_add(d.capacity[k]?))).unwrap_or(u32::MAX);
    let received: u32 = (0..3).map(|k| need[k].min(places(k))).sum();
    // nothing moves without drivers or vehicles and the matching below says so by itself
    let kind = crew_kinds(p);
    let mut known: Vec<(usize, usize, i64)> = vec![];
    let mut gain = vec![vec![0i64; p.crews.len()]; p.vehicles.len()];
    for v in 0..p.vehicles.len() {
        for c in (0..p.crews.len()).filter(|c| p.qualified(v, *c)) {
            let alike = |u: usize| FVehicle { id: p.vehicles[v].id.clone(), ..p.vehicles[u].clone() } == p.vehicles[v];
            gain[v][c] = match known.iter().find(|(u, k, _)| *k == kind[c] && alike(*u)) {
                Some(x) => x.2,
                None => {
                    // one vehicle on its own is a small search
                    // if even that is cut short we only know it cannot serve more than everybody
                    let mut q = p.clone();
                    q.vehicles = vec![p.vehicles[v].clone()];
                    let (a, b) = window(p, v, c);
                    let share = (budget.left / 8).min(200_000);
                    let mut s = Search::new(&q, vec![Some((0, a, b))], share, budget.cancel);
                    let r = s.best(&s.start());
                    budget.spend(s.nodes);
                    let most = r.map_or(i64::from(p.people()), |x| x.0);
                    known.push((v, kind[c], most));
                    most
                }
            };
        }
    }
    let moved = u32::try_from(best_matching(&gain)).unwrap_or(u32::MAX);
    received.min(moved).min(p.people())
}

/// largest total over pairs of a row and a column with each used at most once
/// done with the hungarian method
fn best_matching(gain: &[Vec<i64>]) -> i64 {
    let (rows, cols) = (gain.len(), gain.first().map_or(0, Vec::len));
    let n = rows.max(cols);
    let cost = |i: usize, j: usize| if i < rows && j < cols { -gain[i][j] } else { 0 };
    let (mut u, mut v) = (vec![0i64; n + 1], vec![0i64; n + 1]);
    let (mut of, mut way) = (vec![0usize; n + 1], vec![0usize; n + 1]);
    for i in 1..=n {
        of[0] = i;
        let mut j0 = 0;
        let (mut min, mut done) = (vec![i64::MAX; n + 1], vec![false; n + 1]);
        loop {
            done[j0] = true;
            let (i0, mut delta, mut j1) = (of[j0], i64::MAX, 0);
            for j in (1..=n).filter(|j| !done[*j]) {
                let c = cost(i0 - 1, j - 1) - u[i0] - v[j];
                if c < min[j] {
                    (min[j], way[j]) = (c, j0);
                }
                if min[j] < delta {
                    (delta, j1) = (min[j], j);
                }
            }
            for j in 0..=n {
                if done[j] {
                    u[of[j]] += delta;
                    v[j] -= delta;
                } else if min[j] < i64::MAX {
                    min[j] -= delta;
                }
            }
            j0 = j1;
            if of[j0] == 0 {
                break;
            }
        }
        while j0 != 0 {
            of[j0] = of[way[j0]];
            j0 = way[j0];
        }
    }
    (1..=n).map(|j| -cost(of[j] - 1, j - 1)).sum()
}

impl<'a> Search<'a> {
    fn new(p: &'a FleetProblem, crew: Crewing, limit: u64, cancel: &'a AtomicBool) -> Self {
        let interleave = p.dests.iter().any(|d| d.bays.is_some());
        Self { p, classes: request_classes(p), crew, interleave, memo: HashMap::new(), nodes: 0, limit, steps: Cell::new(0), cancel }
    }
}
impl Budget<'_> {
    fn spend(&mut self, states: u64) {
        self.used += states;
        self.left = self.left.saturating_sub(states);
    }
}

/// people served then minus the sum of completion time times people
/// schedules are compared in that order
fn value(p: &FleetProblem, s: &Schedule) -> Value {
    let people: BTreeMap<&str, i64> = p.requests.iter().map(|r| (r.id.as_str(), i64::from(r.people()))).collect();
    let drops = s.trips.iter().flat_map(|t| &t.stops).filter(|x| x.kind == StopKind::Dropoff);
    let late: i64 = drops.map(|x| x.end_s * x.requests.iter().map(|r| people[r.as_str()]).sum::<i64>()).sum();
    (i64::from(s.persons_served), -late)
}

/// moves of the local search that prepares the exact one
const WARM_UP: u32 = 200;
const WARM_UP_REQUESTS: usize = 60;

/// best schedule so far with its value
struct Best {
    top: Value,
    schedule: Schedule,
}
impl Best {
    /// take s if it is better and the independent checker accepts it for exactly this instance
    /// the first of equals stays so the result does not depend on how long anything took
    fn offer(&mut self, p: &FleetProblem, s: Schedule) {
        let v = value(p, &s);
        if v > self.top && verify_schedule(p, &s).is_ok() {
            (self.top, self.schedule) = (v, s);
        }
    }
}

/// how many people can be served
/// like solve_exact but satisfied as soon as that number is settled
/// whether by a complete schedule or by the bound or by the search
/// known holds schedules worth trying first
pub fn settle(p: &FleetProblem, known: &[&Schedule], states: u64, budget: &mut Budget<'_>) -> ExactResult {
    solve(p, known, states, budget, true)
}

/// maximise people served then minimise person-weighted completion time
pub fn solve_exact(p: &FleetProblem, node_limit: u64) -> ExactResult {
    solve(p, &[], node_limit, &mut Budget::new(node_limit), false)
}

fn solve(p: &FleetProblem, known: &[&Schedule], states: u64, budget: &mut Budget<'_>, people_only: bool) -> ExactResult {
    let required = p.people();
    let whole = budget;
    let budget = &mut Budget { left: states.min(whole.left), used: 0, cancel: whole.cancel };
    let none = p.schedule(vec![]);
    let mut best = Best { top: value(p, &none), schedule: none };
    // schedules made for another instance count only if they hold here as well
    known.iter().for_each(|k| best.offer(p, p.schedule(k.trips.clone())));
    best.offer(p, earliest_deadline(p));
    let settled = |b: &Best, bound: u32| people_only && b.schedule.persons_served >= bound;
    let mut bound = required;
    if !settled(&best, bound) {
        best.offer(p, regret_insertion(p));
    }
    if !settled(&best, bound) {
        bound = upper_bound(p, budget);
    }
    if !settled(&best, bound) && p.requests.len() <= WARM_UP_REQUESTS && !budget.cancelled() {
        best.offer(p, improve(p, WARM_UP, 0));
    }

    let mut finished = true;
    if !settled(&best, bound) {
        let end = budget.used + budget.left;
        let mut steps = 0u64;
        finished = crew_assignments(p, &mut |crew| {
            steps += 1;
            if budget.used >= end || budget.cancelled() || steps > states.saturating_mul(STEPS_PER_STATE) {
                return false;
            }
            let mut s = Search::new(p, crew.clone(), end - budget.used, budget.cancel);
            let r = s.best(&s.start());
            budget.spend(s.nodes);
            let Ok(v) = r else { return false };
            if v > best.top {
                best.offer(p, p.schedule(s.trips()));
                // the search claims a better schedule and the checker does not confirm it
                // one of them is wrong so what this search did not find proves nothing
                if best.top < v {
                    return false;
                }
            }
            // other driver assignments cannot change how many are served once everyone is in
            best.schedule.persons_served < required
        }) || best.schedule.persons_served == required;
    }
    whole.spend(budget.used);

    let is_settled = settled(&best, bound);
    let schedule = best.schedule;
    let best = schedule.persons_served;
    let proof = if is_settled || !finished && best == bound {
        Proof::BoundMet
    } else if finished {
        bound = best;
        Proof::Exhausted
    } else {
        Proof::Open
    };
    let answer = if best == required {
        Answer::Feasible
    } else if bound < required {
        Answer::Infeasible { best, at_most: bound, required, scope: SCOPE.into() }
    } else {
        let why = if budget.cancelled() { "cancelled" } else { "stopped" };
        Answer::Unknown { reason: format!("{why} after {} states", budget.used), best_found: best }
    };
    ExactResult { answer, schedule, nodes: budget.used, upper_bound: bound, proof }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct CountingBound {
    pub staffed_vehicles: u32,
    pub places_per_trip: u32,
    pub first_completion_s: i64,
    pub cycle_s: i64,
    pub deadline_s: i64,
    pub trips_per_vehicle: u32,
    pub upper_bound: u32,
}

/// valid for any instance because every term is the most favourable over all sites and vehicles
pub fn counting_bound(p: &FleetProblem) -> Option<CountingBound> {
    let deadline_s = p.requests.iter().map(|r| r.latest_arrival).max()?;
    let staffed = p.vehicles.len().min(p.crews.len()) as u32;
    let places = p.vehicles.iter().flat_map(|v| v.layouts.iter().map(|l| l.seats + l.wheelchairs)).max()?;
    let drive = |a: usize, b: usize| std::iter::once(&p.travel).chain(&p.other_travel).filter_map(|t| t[a][b]).min();
    let service = |from: &[usize]| {
        p.requests
            .iter()
            .flat_map(|r| {
                from.iter().flat_map(move |a| {
                    r.dests.iter().filter_map(move |d| Some(drive(*a, r.pickup)? + r.board + drive(r.pickup, p.dests[*d].site)? + r.unload))
                })
            })
            .min()
    };

    let starts: Vec<usize> = p.vehicles.iter().map(|v| v.start).collect();
    let ends: Vec<usize> = p.dests.iter().map(|d| d.site).collect();
    let ready = p.vehicles.iter().map(|v| v.free_at).min()?;
    let first_completion_s = ready + service(&starts)?;
    let cycle_s = service(&ends)?.max(1);
    let trips = if first_completion_s > deadline_s { 0 } else { 1 + (deadline_s - first_completion_s) / cycle_s } as u32;
    Some(CountingBound {
        staffed_vehicles: staffed,
        places_per_trip: places,
        first_completion_s,
        cycle_s,
        deadline_s,
        trips_per_vehicle: trips,
        upper_bound: staffed * places * trips,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// the checker would drop a schedule with a driver in two vans
    /// so the search must not even propose one or it misses the schedules it should have tried instead
    #[test]
    fn every_driver_assignment_is_listed_once_and_no_driver_twice() {
        let van = |i: usize| FVehicle {
            id: format!("van-{i}"),
            start: 0,
            free_at: 0,
            shift_end: 3600,
            layouts: vec![],
            provider: String::new(),
            qualification: String::new(),
            depot: 0,
            roads: 0,
        };
        let crew = |i: usize, end: i64| FCrew { id: format!("driver-{i}"), start: 0, end, qualifications: vec![] };
        let list = |vans: usize, ends: &[i64]| {
            let p = FleetProblem {
                vehicles: (0..vans).map(van).collect(),
                crews: ends.iter().enumerate().map(|(i, e)| crew(i, *e)).collect(),
                sites: vec!["depot".into()],
                travel: vec![vec![Some(0)]],
                other_travel: vec![],
                requests: vec![],
                dests: vec![],
                single_pickup: true,
                return_to_depot: false,
            };
            let mut all = vec![];
            assert!(crew_assignments(&p, &mut |c| {
                all.push(c.iter().map(|x| x.map(|y| y.0)).collect::<Vec<_>>());
                true
            }));
            for a in &all {
                let mut at_work: Vec<usize> = a.iter().flatten().copied().collect();
                at_work.sort_unstable();
                assert!(at_work.windows(2).all(|w| w[0] < w[1]), "a driver in two vans: {a:?}");
            }
            all
        };
        assert_eq!(list(2, &[3600, 3600]), [vec![Some(0), Some(1)]]);
        // with fewer drivers than vans leaving one idle is listed too
        // that costs time and never an answer
        assert!(list(3, &[3600, 3600]).contains(&vec![Some(0), Some(1), None]));
        assert_eq!(list(2, &[3600, 1800]), [vec![Some(0), Some(1)], vec![Some(0), None], vec![Some(1), None], vec![None, None]]);
    }
}
