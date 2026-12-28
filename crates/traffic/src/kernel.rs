//! discrete vehicle cell transmission kernel
//!
//! one step accrues service then proposes moves against the occupancy it started with
//! and commits them at the end
//! so a vehicle moves at most one cell per step
//! and a full cell cannot reuse space vacated in the same step

use crate::detector::{Dwell, Edie, Span, record, union};
use crate::net::Network;
use crate::routing::{NO_STATE, Tree, UNREACHABLE, Weights};
use lco_core::EdgeIx;
use lco_core::scenario::VehicleClass;
use lco_core::units::{CREDIT_PER_MPCU, MilliPcu};
use lco_core::{LcoError, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct VehIx(pub u32);
impl VehIx {
    fn i(self) -> usize {
        self.0 as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Dest {
    Portal(u32),
    /// kerbside stop that leaves the network from this cell
    Site {
        edge: EdgeIx,
        cell: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VehicleSpec {
    pub uid: u64,
    pub class: VehicleClass,
    pub pcu: MilliPcu,
    pub dest: Dest,
    /// follows updated costs instead of habitual ones
    pub compliant: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Vehicle {
    pub spec: VehicleSpec,
    pub state: u32,
    next: u32,
    pub slot: u32,
    enter_ms: i64,
    ready_ms: i64,
    weights: u32,
    last_switch_ms: i64,
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct PortalRt {
    pub edge: EdgeIx,
    pub q_mpcu_h: i64,
}

#[derive(Debug, Clone)]
pub struct RoutingRt {
    pub cooldown_ms: i64,
    pub hysteresis: f64,
    pub lag_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeControl {
    /// no new entries
    pub ban: bool,
    pub block: bool,
    pub capacity_milli: i64,
    pub speed_milli: i64,
}
impl Default for EdgeControl {
    fn default() -> Self {
        Self { ban: false, block: false, capacity_milli: 1000, speed_milli: 1000 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContraflowRt {
    pub close: EdgeIx,
    pub open: EdgeIx,
    pub start_ms: i64,
    pub setup_ms: i64,
    empty_since_ms: Option<i64>,
    pub opened: bool,
}
impl ContraflowRt {
    pub fn new(close: EdgeIx, open: EdgeIx, start_ms: i64, setup_ms: i64) -> Self {
        Self { close, open, start_ms, setup_ms, empty_since_ms: None, opened: false }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Origin {
    queue: VecDeque<VehIx>,
    finish: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DetectorState {
    pub spans: Vec<(EdgeIx, Span)>,
    pub bins: Vec<Edie>,
}

/// everything that changes
/// serialising this is a complete traffic checkpoint
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrafficState {
    pub tick: u32,
    pub vehicles: Vec<Vehicle>,
    queues: Vec<VecDeque<VehIx>>,
    occ: Vec<i64>,
    /// discharge balance
    /// negative while an undelayed vehicle's headway is being repaid
    send: Vec<i64>,
    send_tick: Vec<u32>,
    recv: Vec<i64>,
    recv_tick: Vec<u32>,
    finish_slot: Vec<i64>,
    finish_mov: Vec<i64>,
    vtime: Vec<i64>,
    active: Vec<u64>,
    origins: BTreeMap<u32, Origin>,
    portal_credit: Vec<i64>,
    portal_tick: Vec<u32>,
    junction_credit: Vec<i64>,
    junction_tick: Vec<u32>,
    pub control: Vec<EdgeControl>,
    pub contraflow: Vec<ContraflowRt>,
    weights: Vec<Weights>,
    /// time of measurement and mean traversal per edge with the oldest first
    /// the front one is the one in use
    samples: VecDeque<(i64, Vec<i64>)>,
    habit: u32,
    latest: u32,
    pub edge_count: Vec<u32>,
    edge_time: Vec<i64>,
    edge_changed_ms: Vec<i64>,
    edge_exits: Vec<u32>,
    pub edge_bins: Vec<Edie>,
    pub detectors: Vec<DetectorState>,
    pub last_move_ms: i64,
    pub moves_total: u64,
    pub reroutes: u64,
    pub in_network: u32,
    pub in_origin: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arrival {
    pub vehicle: VehIx,
    pub uid: u64,
    pub dest: Dest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    /// nothing lasting
    /// it moves as soon as service allows or it ran out of time
    Free,
    Closed,
    /// its driver knows no open way to the destination
    NoPath,
    /// part of a closed ring of full road cells that wait for each other
    /// or queueing behind one
    Ring,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Work {
    pub path_queries: u64,
    pub trees_built: u64,
    pub active_cell_ticks: u64,
    pub peak_active_cells: u64,
}

#[derive(Debug, Clone, Default)]
pub struct StepOut {
    pub arrivals: Vec<Arrival>,
    pub entered: Vec<(VehIx, EdgeIx)>,
    pub moves: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Arm {
    Slot(u32),
    Origin(u32),
}

struct Staged {
    veh: VehIx,
    from: u32,
    to: u32,
    state: u32,
    next: u32,
}

pub struct Traffic {
    pub net: Arc<Network>,
    portals: Vec<PortalRt>,
    routing: RoutingRt,
    pub st: TrafficState,
    pub bin_ms: i64,
    pub detector_bin_ms: i64,
    recv_per_mpcu: Vec<i64>,
    edge_detectors: Vec<Vec<u32>>,
    trees: HashMap<(u32, VehicleClass, Dest), Arc<Tree>>,
    /// work done by this instance
    /// not part of the state and never influences it
    pub work: Work,
    staged: Vec<Staged>,
    staged_in: Vec<i64>,
}

impl Clone for Traffic {
    fn clone(&self) -> Self {
        Self::restore(self.net.clone(), self.portals.clone(), self.routing.clone(), self.st.clone(), self.bin_ms, self.detector_bin_ms)
            .expect("own state is consistent")
    }
}

const LINK_BIN_MS: i64 = 900_000;
/// finer than the 15 minute window so preceding and centred conventions are unions of bins
const DETECTOR_BIN_MS: i64 = 450_000;

impl Traffic {
    pub fn new(
        net: Arc<Network>,
        portals: Vec<PortalRt>,
        routing: RoutingRt,
        detectors: Vec<Vec<(EdgeIx, Span)>>,
        contraflow: Vec<ContraflowRt>,
        ticks: u32,
    ) -> Self {
        let horizon = i64::from(ticks) * net.dt_ms;
        let bins = |b: i64| (horizon / b + i64::from(horizon % b != 0)).max(1) as usize;
        let (ns, ne) = (net.slots.len(), net.edges.len());
        let mut control = vec![EdgeControl::default(); ne];
        for c in &contraflow {
            control[c.open.idx()].ban = true;
        }
        let mut free = Weights::free_flow(&net);
        for c in &contraflow {
            free.ms[c.open.idx()] = UNREACHABLE;
        }

        let st = TrafficState {
            tick: 0,
            vehicles: vec![],
            queues: vec![VecDeque::new(); ns],
            occ: vec![0; ns],
            send: vec![0; ns],
            send_tick: vec![0; ns],
            recv: vec![0; ns],
            recv_tick: vec![u32::MAX; ns],
            finish_slot: vec![0; ns],
            finish_mov: vec![0; net.movements.len()],
            vtime: vec![0; ns],
            active: vec![0; ns.div_ceil(64)],
            origins: BTreeMap::new(),
            portal_credit: vec![0; portals.len()],
            portal_tick: vec![u32::MAX; portals.len()],
            junction_credit: vec![0; net.node_ids.len()],
            junction_tick: vec![u32::MAX; net.node_ids.len()],
            control,
            contraflow,
            weights: vec![free],
            samples: VecDeque::new(),
            habit: 0,
            latest: 0,
            edge_count: vec![0; ne],
            edge_time: vec![0; ne],
            edge_changed_ms: vec![0; ne],
            edge_exits: vec![0; ne],
            edge_bins: vec![Edie::default(); ne * bins(LINK_BIN_MS)],
            detectors: detectors
                .into_iter()
                .map(|spans| DetectorState { spans: union(spans), bins: vec![Edie::default(); bins(DETECTOR_BIN_MS)] })
                .collect(),
            last_move_ms: 0,
            moves_total: 0,
            reroutes: 0,
            in_network: 0,
            in_origin: 0,
        };
        Self::restore(net, portals, routing, st, LINK_BIN_MS, DETECTOR_BIN_MS).expect("fresh state")
    }

    pub fn restore(
        net: Arc<Network>,
        portals: Vec<PortalRt>,
        routing: RoutingRt,
        st: TrafficState,
        bin_ms: i64,
        detector_bin_ms: i64,
    ) -> Result<Self> {
        let ns = net.slots.len();
        if st.queues.len() != ns
            || st.control.len() != net.edges.len()
            || st.finish_mov.len() != net.movements.len()
            || st.portal_credit.len() != portals.len()
        {
            return Err(LcoError::corrupt("traffic checkpoint does not match the network"));
        }
        let recv_per_mpcu = net
            .slots
            .iter()
            .map(|s| {
                (i128::from(CREDIT_PER_MPCU) * i128::from(s.wave_um_s) * i128::from(net.dt_ms) / (1_000_000 * i128::from(s.length.0)))
                    as i64
            })
            .collect();
        let mut edge_detectors = vec![vec![]; net.edges.len()];
        for (i, d) in st.detectors.iter().enumerate() {
            for (e, _) in &d.spans {
                edge_detectors[e.idx()].push(i as u32);
            }
        }
        Ok(Self {
            portals,
            routing,
            st,
            bin_ms,
            detector_bin_ms,
            recv_per_mpcu,
            edge_detectors,
            trees: HashMap::new(),
            work: Work::default(),
            staged: vec![],
            staged_in: vec![0; ns],
            net,
        })
    }

    pub fn now_ms(&self) -> i64 {
        i64::from(self.st.tick) * self.net.dt_ms
    }

    fn dest_edge(&self, d: Dest) -> EdgeIx {
        match d {
            Dest::Portal(p) => self.portals[p as usize].edge,
            Dest::Site { edge, .. } => edge,
        }
    }

    pub fn tree(&mut self, weights: u32, class: VehicleClass, dest: Dest) -> Arc<Tree> {
        self.work.path_queries += 1;
        if let Some(t) = self.trees.get(&(weights, class, dest)) {
            return t.clone();
        }
        let w = &self.st.weights[weights as usize];
        let (edge, partial) = match dest {
            Dest::Portal(p) => {
                let e = self.portals[p as usize].edge;
                (e, w.ms[e.idx()])
            }
            Dest::Site { edge, cell } => {
                let c = i64::from(self.net.edges[edge.idx()].cells);
                (edge, w.ms[edge.idx()].min(UNREACHABLE) / c * i64::from(cell + 1))
            }
        };
        let t = Arc::new(Tree::build(&self.net, w, class, edge, partial));
        self.work.trees_built += 1;
        self.trees.insert((weights, class, dest), t.clone());
        t
    }

    pub fn latest_weights(&self, compliant: bool) -> u32 {
        if compliant { self.st.latest } else { self.st.habit }
    }

    pub fn route_ms(&mut self, compliant: bool, class: VehicleClass, edge: EdgeIx, dest: Dest) -> Option<i64> {
        let t = self.tree(self.latest_weights(compliant), class, dest);
        let c = t.cost[self.net.edge_states[edge.idx()][0] as usize];
        (c < UNREACHABLE).then_some(c)
    }

    /// publish new driver information
    /// known_closed must contain only closures already announced
    /// the current link times are sampled if measure is set
    /// compliant drivers act on the newest sample that is at least lag_ms old
    pub fn publish(&mut self, known_closed: &[bool], measure: bool) {
        let now = self.now_ms();
        let shut = |i: usize, w: i64| if known_closed.get(i) == Some(&true) { UNREACHABLE } else { w };
        let mut habit = Weights::free_flow(&self.net);
        for (i, w) in habit.ms.iter_mut().enumerate() {
            *w = shut(i, *w);
        }
        for c in self.st.contraflow.iter().filter(|c| !c.opened) {
            habit.ms[c.open.idx()] = UNREACHABLE;
        }
        for c in self.st.contraflow.iter().filter(|c| now >= c.start_ms) {
            habit.ms[c.close.idx()] = UNREACHABLE;
        }
        if measure {
            let mut mean = vec![0; self.net.edges.len()];
            for (i, m) in mean.iter_mut().enumerate() {
                self.settle_edge(i, now);
                // little's law: mean traversal = vehicle time / departures
                *m = self.st.edge_time[i] / i64::from(self.st.edge_exits[i].max(1));
                self.st.edge_time[i] = 0;
                self.st.edge_exits[i] = 0;
            }
            self.st.samples.push_back((now, mean));
        }
        while self.st.samples.get(1).is_some_and(|s| s.0 + self.routing.lag_ms <= now) {
            self.st.samples.pop_front();
        }

        let mut latest = habit.clone();
        if let Some((_, mean)) = self.st.samples.front().filter(|s| s.0 + self.routing.lag_ms <= now) {
            for (w, m) in latest.ms.iter_mut().zip(mean) {
                if *w < UNREACHABLE {
                    *w = (*w).max(*m);
                }
            }
        }
        if self.st.weights[self.st.habit as usize] != habit {
            self.st.weights.push(habit);
            self.st.habit = self.st.weights.len() as u32 - 1;
        }
        if self.st.weights[self.st.latest as usize] != latest {
            if self.st.weights[self.st.habit as usize] == latest {
                self.st.latest = self.st.habit;
            } else {
                self.st.weights.push(latest);
                self.st.latest = self.st.weights.len() as u32 - 1;
            }
        }
        // old trees can be rebuilt from their weights so only recent ones stay in memory
        let (habit, recent) = (self.st.habit, (self.st.weights.len() as u32).saturating_sub(4));
        self.trees.retain(|k, _| k.0 == habit || k.0 >= recent);
    }

    fn settle_edge(&mut self, e: usize, now: i64) {
        self.st.edge_time[e] += i64::from(self.st.edge_count[e]) * (now - self.st.edge_changed_ms[e]);
        self.st.edge_changed_ms[e] = now;
    }

    fn choose_next(&mut self, v: VehIx, state: u32) -> u32 {
        let (spec, mine, last) = {
            let x = &self.st.vehicles[v.i()];
            (x.spec, x.weights, x.last_switch_ms)
        };
        let newest = self.latest_weights(spec.compliant);
        let old = self.tree(mine, spec.class, spec.dest).next[state as usize];
        if newest == mine {
            return old;
        }
        let now = self.now_ms();
        let fresh = self.tree(newest, spec.class, spec.dest);
        let best = fresh.next[state as usize];
        let stay = if old == NO_STATE { UNREACHABLE } else { fresh.cost[old as usize] };
        let go = if best == NO_STATE { UNREACHABLE } else { fresh.cost[best as usize] };
        let forced = stay >= UNREACHABLE && go < UNREACHABLE;
        let worthwhile = (go as f64) < (1.0 - self.routing.hysteresis) * stay as f64 && now - last >= self.routing.cooldown_ms;

        if best == old || forced || worthwhile {
            let x = &mut self.st.vehicles[v.i()];
            x.weights = newest;
            if best != old {
                x.last_switch_ms = now;
                self.st.reroutes += 1;
            }
            return best;
        }
        old
    }

    pub fn add_vehicle(&mut self, spec: VehicleSpec, edge: EdgeIx, cell: u32) -> VehIx {
        let v = VehIx(u32::try_from(self.st.vehicles.len()).expect("vehicle count"));
        let now = self.now_ms();
        self.st.vehicles.push(Vehicle {
            spec,
            state: self.net.edge_states[edge.idx()][0],
            next: NO_STATE,
            slot: u32::MAX,
            enter_ms: now,
            ready_ms: now,
            weights: self.latest_weights(spec.compliant),
            last_switch_ms: i64::MIN / 2,
            active: true,
        });
        let e = &self.net.edges[edge.idx()];
        let key = e.first_slot + cell.min(e.cells - 1);
        self.st.origins.entry(key).or_insert_with(|| Origin { queue: VecDeque::new(), finish: 0 }).queue.push_back(v);
        self.st.in_origin += 1;
        v
    }

    fn slot_for(&mut self, v: VehIx, state: u32, cell: u32) -> (u32, u32) {
        let e = self.net.states[state as usize].edge;
        let er = &self.net.edges[e.idx()];
        let (first, cells) = (er.first_slot, er.cells);
        if cell + 1 < cells {
            return (first + cell, NO_STATE);
        }
        let dest = self.st.vehicles[v.i()].spec.dest;
        let ends_here = match dest {
            Dest::Portal(p) => self.portals[p as usize].edge == e,
            Dest::Site { edge, cell } => edge == e && cell + 1 == cells,
        };
        if ends_here {
            return (first + cells - 1, NO_STATE);
        }
        let next = self.choose_next(v, state);
        let group = if next == NO_STATE { 0 } else { self.net.movements[self.movement(state, next)].group };
        (first + cells - 1 + group, next)
    }

    fn movement(&self, state: u32, next: u32) -> usize {
        self.net.states[state as usize].succ.iter().find(|(s, _)| *s == next).map(|(_, m)| *m as usize).expect("successor of state")
    }

    fn set_active(&mut self, s: usize, on: bool) {
        let (w, b) = (s / 64, 1u64 << (s % 64));
        if on {
            self.st.active[w] |= b;
        } else {
            self.st.active[w] &= !b;
        }
    }

    fn slot_q(&self, s: usize) -> i64 {
        let sl = &self.net.slots[s];
        sl.q_mpcu_h * self.st.control[sl.edge.idx()].capacity_milli / 1000 * self.net.dt_ms
    }
    fn slot_storage(&self, s: usize) -> i64 {
        let sl = &self.net.slots[s];
        sl.storage.0 * self.st.control[sl.edge.idx()].capacity_milli / 1000
    }

    /// receiving balance
    /// service is granted while positive and may be overdrawn by less than one vehicle
    /// so a two pcu bus cannot starve and idle cells store no burst
    fn touch_recv(&mut self, s: usize) {
        let t = self.st.tick;
        if self.st.recv_tick[s] == t {
            return;
        }
        // a discrete vehicle holds its cell up to one tick longer than the continuous model allows for
        // one tick of flow offsets that in the wave term and storage is unchanged
        let q = self.slot_q(s);
        let free = (self.slot_storage(s) + q / CREDIT_PER_MPCU - self.st.occ[s]).max(0);
        let r = (free * self.recv_per_mpcu[s]).min(q);
        let steps = if self.st.recv_tick[s] == u32::MAX { 1 } else { i64::from(t - self.st.recv_tick[s]) };
        self.st.recv[s] = (self.st.recv[s] + r.saturating_mul(steps)).min(r);
        self.st.recv_tick[s] = t;
    }

    fn accepts(&mut self, s: usize, pcu: i64) -> bool {
        let e = self.net.slots[s].edge.idx();
        if self.st.control[e].block {
            return false;
        }
        self.touch_recv(s);
        self.st.recv[s] > 0 && self.st.occ[s] + self.staged_in[s] + pcu <= self.slot_storage(s)
    }

    fn entry_open(&self, e: EdgeIx) -> bool {
        let c = &self.st.control[e.idx()];
        !c.ban && !c.block
    }

    /// accrue discharge service for an occupied slot
    /// open is false on red or blockage
    /// that forfeits whatever had been saved but never forgives debt
    fn accrue(&mut self, s: usize, open: bool) {
        let Some(&head) = self.st.queues[s].front() else { return };
        let q = self.slot_q(s);
        // debt left by the last vehicle was repaid while the slot stood empty
        let idle = i64::from(self.st.tick - self.st.send_tick[s]);
        if idle > 0 && self.st.send[s] < 0 {
            self.st.send[s] = (self.st.send[s] + q.saturating_mul(idle)).min(0);
        }
        self.st.send_tick[s] = self.st.tick + 1;
        if !open {
            self.st.send[s] = self.st.send[s].min(0);
            return;
        }
        let need = self.st.vehicles[head.i()].spec.pcu.credit().0;
        self.st.send[s] = (self.st.send[s] + q).min(need + q);
    }

    /// the head may leave when its clock allows and service covers it
    /// a queued vehicle needs its whole size in saved credit
    /// one that reaches the end of the cell undelayed is not queueing for service
    /// it passes and leaves its headway as debt for the next vehicle
    fn head_ready(&self, s: usize) -> Option<VehIx> {
        let &h = self.st.queues[s].front()?;
        let v = &self.st.vehicles[h.i()];
        let now = self.now_ms();
        if v.ready_ms > now + self.net.dt_ms {
            return None;
        }
        let undelayed = v.ready_ms > now;
        let ok = self.st.send[s] >= v.spec.pcu.credit().0 || (undelayed && self.st.send[s] > 0);
        ok.then_some(h)
    }

    fn stage(&mut self, arm: Arm, veh: VehIx, to: u32, state: u32, next: u32) {
        let pcu = self.st.vehicles[veh.i()].spec.pcu;
        let from = match arm {
            Arm::Slot(s) => {
                self.st.queues[s as usize].pop_front();
                self.st.send[s as usize] -= pcu.credit().0;
                s
            }
            Arm::Origin(k) => {
                self.st.origins.get_mut(&k).expect("origin").queue.pop_front();
                u32::MAX
            }
        };
        self.st.recv[to as usize] -= pcu.credit().0;
        self.staged_in[to as usize] += pcu.0;
        self.staged.push(Staged { veh, from, to, state, next });
    }

    /// start-time fair queueing between arms competing for one downstream cell
    fn fair_start(&self, finish: i64, cell_key: usize) -> i64 {
        finish.max(self.st.vtime[cell_key])
    }

    fn solve_cell(&mut self, edge: EdgeIx, cell: u32, upstream: Option<u32>) {
        let key = self.net.edges[edge.idx()].first_slot + cell;
        let mut arms: [Option<Arm>; 2] = [upstream.map(Arm::Slot), self.st.origins.contains_key(&key).then_some(Arm::Origin(key))];
        loop {
            let mut pick: Option<(i64, usize, VehIx)> = None;
            for (i, arm) in arms.iter_mut().enumerate() {
                let (head, finish) = match *arm {
                    Some(Arm::Slot(s)) => (self.head_ready(s as usize), self.st.finish_slot[s as usize]),
                    Some(Arm::Origin(k)) => {
                        let o = &self.st.origins[&k];
                        let open = self.entry_open(edge);
                        (o.queue.front().copied().filter(|_| open), o.finish)
                    }
                    None => continue,
                };
                let Some(h) = head else {
                    *arm = None;
                    continue;
                };
                let start = self.fair_start(finish, key as usize);
                if pick.is_none_or(|p| start < p.0) {
                    pick = Some((start, i, h));
                }
            }
            let Some((start, i, v)) = pick else { return };
            let arm = arms[i].expect("picked");
            let state = self.st.vehicles[v.i()].state;
            let (to, next) = self.slot_for(v, state, cell);
            let pcu = self.st.vehicles[v.i()].spec.pcu.0;
            if !self.accepts(to as usize, pcu) {
                arms[i] = None;
                continue;
            }
            self.stage(arm, v, to, state, next);
            self.st.vtime[key as usize] = start;
            let finish = start + pcu * 1000;
            match arm {
                Arm::Slot(s) => self.st.finish_slot[s as usize] = finish,
                Arm::Origin(k) => self.st.origins.get_mut(&k).expect("origin").finish = finish,
            }
        }
    }

    fn phase_open(&self, node: usize, phase: Option<u32>) -> bool {
        match (&self.net.signals[node], phase) {
            (Some(s), Some(p)) => s.is_green(p, self.now_ms()),
            _ => true,
        }
    }

    /// if the head's next edge refuses entry look for a legal alternative in the same lane group
    /// the driver can see the closure from here whether or not it was announced
    fn detour(&mut self, v: VehIx, state: u32, next: u32) -> u32 {
        if next != NO_STATE && self.entry_open(self.net.states[next as usize].edge) {
            return next;
        }
        let spec = self.st.vehicles[v.i()].spec;
        let tree = self.tree(self.latest_weights(spec.compliant), spec.class, spec.dest);
        let slot = self.st.vehicles[v.i()].slot;
        let e = self.net.states[state as usize].edge;
        let er = &self.net.edges[e.idx()];
        let group = slot - (er.first_slot + er.cells - 1);
        let alt = self.net.states[state as usize]
            .succ
            .iter()
            .filter(|(s, m)| {
                self.net.movements[*m as usize].group == group
                    && self.entry_open(self.net.states[*s as usize].edge)
                    && tree.cost[*s as usize] < UNREACHABLE
            })
            .map(|(s, _)| (tree.cost[*s as usize], *s))
            .min();
        match alt {
            Some((_, s)) => {
                if s != next {
                    self.st.vehicles[v.i()].next = s;
                    self.st.vehicles[v.i()].weights = self.latest_weights(spec.compliant);
                    self.st.reroutes += 1;
                }
                s
            }
            None => next,
        }
    }

    fn solve_node(&mut self, n: usize) {
        let mut arms: Vec<Arm> = vec![];
        let net = self.net.clone();
        for e in &net.in_edges[n] {
            let er = &net.edges[e.idx()];
            let last = er.first_slot + er.cells - 1;
            arms.extend((last..last + er.groups).filter(|&s| !self.st.queues[s as usize].is_empty()).map(Arm::Slot));
        }
        for e in &net.out_edges[n] {
            let k = net.edges[e.idx()].first_slot;
            if self.st.origins.contains_key(&k) {
                arms.push(Arm::Origin(k));
            }
        }
        if let Some(q) = net.junction_q[n] {
            let t = self.st.tick;
            let steps = if self.st.junction_tick[n] == u32::MAX { 1 } else { i64::from(t - self.st.junction_tick[n]) };
            let r = q * net.dt_ms;
            self.st.junction_credit[n] = (self.st.junction_credit[n] + r * steps).min(r);
            self.st.junction_tick[n] = t;
        }

        loop {
            // start tag then arm position then vehicle then state on the new edge then movement
            let mut pick: Option<(i64, usize, VehIx, u32, Option<usize>)> = None;
            let mut i = 0;
            while i < arms.len() {
                let found = match arms[i] {
                    Arm::Slot(s) => self.head_ready(s as usize).and_then(|v| {
                        let (state, next) = {
                            let x = &self.st.vehicles[v.i()];
                            (x.state, x.next)
                        };
                        let next = if next == NO_STATE { self.choose_next(v, state) } else { next };
                        let next = self.detour(v, state, next);
                        if next == NO_STATE {
                            return None;
                        }
                        let m = self.movement(state, next);
                        let to = net.states[next as usize].edge;
                        (self.phase_open(n, net.movements[m].phase) && self.entry_open(to)).then(|| {
                            let key = net.edges[to.idx()].first_slot as usize;
                            (self.fair_start(self.st.finish_mov[m], key), v, next, Some(m))
                        })
                    }),
                    Arm::Origin(k) => {
                        let e = net.slots[k as usize].edge;
                        let o = &self.st.origins[&k];
                        o.queue
                            .front()
                            .copied()
                            .filter(|_| self.entry_open(e))
                            .map(|v| (self.fair_start(o.finish, k as usize), v, self.st.vehicles[v.i()].state, None))
                    }
                };
                match found {
                    None => {
                        arms.remove(i);
                        continue;
                    }
                    Some((start, v, st, m)) => {
                        if pick.is_none_or(|p| start < p.0) {
                            pick = Some((start, i, v, st, m));
                        }
                    }
                }
                i += 1;
            }
            let Some((start, i, v, state, m)) = pick else { return };
            if net.junction_q[n].is_some() && self.st.junction_credit[n] <= 0 {
                return;
            }
            let (to, next) = self.slot_for(v, state, 0);
            let pcu = self.st.vehicles[v.i()].spec.pcu;
            if !self.accepts(to as usize, pcu.0) {
                arms.remove(i);
                continue;
            }
            self.stage(arms[i], v, to, state, next);
            if net.junction_q[n].is_some() {
                self.st.junction_credit[n] -= pcu.credit().0;
            }
            let key = net.edges[net.states[state as usize].edge.idx()].first_slot as usize;
            self.st.vtime[key] = start;
            match (arms[i], m) {
                (Arm::Slot(_), Some(m)) => {
                    self.st.finish_mov[m] = start + pcu.0 * 1_000_000 / net.movements[m].weight_milli;
                }
                (Arm::Origin(k), _) => {
                    self.st.origins.get_mut(&k).expect("origin").finish = start + pcu.0 * 1000;
                }
                _ => unreachable!("slot arms carry a movement"),
            }
        }
    }

    fn solve_exits(&mut self, s: usize, out: &mut StepOut, leaving: &mut Vec<(VehIx, u32)>) {
        while let Some(v) = self.head_ready(s) {
            let (spec, sl) = (self.st.vehicles[v.i()].spec, &self.net.slots[s]);
            match spec.dest {
                Dest::Site { edge, cell } if edge == sl.edge && cell == sl.cell => {}
                Dest::Portal(p) if sl.last && self.portals[p as usize].edge == sl.edge => {
                    let p = p as usize;
                    if self.st.portal_tick[p] != self.st.tick {
                        let r = self.portals[p].q_mpcu_h * self.net.dt_ms;
                        let steps = if self.st.portal_tick[p] == u32::MAX { 1 } else { i64::from(self.st.tick - self.st.portal_tick[p]) };
                        self.st.portal_credit[p] = (self.st.portal_credit[p] + r.saturating_mul(steps)).min(r);
                        self.st.portal_tick[p] = self.st.tick;
                    }
                    if self.st.portal_credit[p] <= 0 {
                        return;
                    }
                    self.st.portal_credit[p] -= spec.pcu.credit().0;
                }
                _ => return,
            }
            self.st.queues[s].pop_front();
            self.st.send[s] -= spec.pcu.credit().0;
            leaving.push((v, s as u32));
            out.arrivals.push(Arrival { vehicle: v, uid: spec.uid, dest: spec.dest });
        }
    }

    fn leave_slot(&mut self, v: VehIx, s: usize, at_ms: i64) {
        let d = self.dwell(v, s, at_ms);
        self.measure(self.net.slots[s].edge, d);
        self.st.occ[s] -= self.st.vehicles[v.i()].spec.pcu.0;
    }

    fn dwell(&self, v: VehIx, s: usize, at_ms: i64) -> Dwell {
        let (x, sl) = (&self.st.vehicles[v.i()], &self.net.slots[s]);
        let er = &self.net.edges[sl.edge.idx()];
        let start = sl.length.0 * i64::from(sl.cell);
        // the last cell absorbs the rounding remainder of the edge length
        let len = if sl.last { er.length.0 - start } else { sl.length.0 };
        Dwell {
            enter_ms: x.enter_ms,
            traverse_ms: (sl.traverse_ms * 1000 / self.st.control[sl.edge.idx()].speed_milli.max(1))
                .min((x.ready_ms - x.enter_ms).max(self.net.dt_ms)),
            exit_ms: at_ms,
            cell_start_mm: start,
            cell_len_mm: len,
        }
    }

    fn measure(&mut self, edge: EdgeIx, d: Dwell) {
        let nb = self.st.edge_bins.len() / self.net.edges.len();
        let full = Span { from_mm: 0, to_mm: self.net.edges[edge.idx()].length.0 };
        record(&mut self.st.edge_bins[edge.idx() * nb..(edge.idx() + 1) * nb], self.bin_ms, full, d);
        for &k in &self.edge_detectors[edge.idx()] {
            let det = &mut self.st.detectors[k as usize];
            for (_, span) in det.spans.iter().filter(|(e, _)| *e == edge) {
                record(&mut det.bins, self.detector_bin_ms, *span, d);
            }
        }
    }

    fn count(&mut self, e: usize, delta: i32, now: i64) {
        self.settle_edge(e, now);
        self.st.edge_count[e] = self.st.edge_count[e].checked_add_signed(delta).expect("edge count");
        if delta < 0 {
            self.st.edge_exits[e] += 1;
        }
    }

    /// advance one tick
    /// arrivals are effective at the end of the tick
    pub fn step(&mut self, out: &mut StepOut) {
        out.arrivals.clear();
        out.entered.clear();
        out.moves = 0;
        let (now, dt) = (self.now_ms(), self.net.dt_ms);
        self.run_contraflow(now);

        // exits and interior interfaces go in slot order and nodes follow in node order
        let mut leaving: Vec<(VehIx, u32)> = vec![];
        let mut nodes: Vec<u32> = vec![];
        for w in 0..self.st.active.len() {
            let mut bits = self.st.active[w];
            while bits != 0 {
                let s = w * 64 + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let (edge, last) = (self.net.slots[s].edge, self.net.slots[s].last);
                let blocked = self.st.control[edge.idx()].block;
                let node = self.net.edges[edge.idx()].to.idx();
                let red = last && !blocked && self.head_is_red(s, node);
                self.accrue(s, !blocked && !red);
                if blocked {
                    continue;
                }
                self.solve_exits(s, out, &mut leaving);
                if last {
                    nodes.push(node as u32);
                }
            }
        }
        // interfaces need every upstream slot accrued but no ordering among themselves
        // each downstream cell is fed by exactly one interface
        for w in 0..self.st.active.len() {
            let mut bits = self.st.active[w];
            while bits != 0 {
                let s = w * 64 + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let sl = &self.net.slots[s];
                if !sl.last && !self.st.control[sl.edge.idx()].block {
                    self.solve_cell(sl.edge, sl.cell + 1, Some(s as u32));
                }
            }
        }
        let origin_keys: Vec<u32> = self.st.origins.keys().copied().collect();
        for k in origin_keys {
            let (edge, cell) = (self.net.slots[k as usize].edge, self.net.slots[k as usize].cell);
            if cell == 0 {
                nodes.push(self.net.edges[edge.idx()].from.0);
            } else {
                let up = k as usize - 1;
                if self.st.active[up / 64] & (1 << (up % 64)) == 0 {
                    self.solve_cell(edge, cell, None);
                }
            }
        }
        nodes.sort_unstable();
        nodes.dedup();
        for n in nodes {
            self.solve_node(n as usize);
        }

        let end = now + dt;
        for (v, s) in leaving {
            self.leave_slot(v, s as usize, end);
            let e = self.net.slots[s as usize].edge.idx();
            self.count(e, -1, end);
            let x = &mut self.st.vehicles[v.i()];
            x.active = false;
            x.slot = u32::MAX;
            self.st.in_network -= 1;
            out.moves += 1;
        }
        let staged = std::mem::take(&mut self.staged);
        for m in &staged {
            let new_edge = self.net.states[m.state as usize].edge;
            if m.from == u32::MAX {
                self.st.in_origin -= 1;
                self.st.in_network += 1;
                self.count(new_edge.idx(), 1, end);
                out.entered.push((m.veh, new_edge));
            } else {
                self.leave_slot(m.veh, m.from as usize, end);
                let old = self.net.slots[m.from as usize].edge;
                if m.state != self.st.vehicles[m.veh.i()].state {
                    self.count(old.idx(), -1, end);
                    self.count(new_edge.idx(), 1, end);
                    out.entered.push((m.veh, new_edge));
                }
            }
            let to = m.to as usize;
            let speed = self.st.control[new_edge.idx()].speed_milli.max(1);
            let traverse = self.net.slots[to].traverse_ms * 1000 / speed;
            let x = &mut self.st.vehicles[m.veh.i()];
            // an undelayed vehicle keeps its sub-tick phase so rounding does not accumulate
            let undelayed = m.from != u32::MAX && x.ready_ms > now;
            x.ready_ms = if undelayed { x.ready_ms + traverse } else { end + traverse };
            x.enter_ms = end;
            x.state = m.state;
            x.next = m.next;
            x.slot = m.to;
            self.st.occ[to] += x.spec.pcu.0;
            self.st.queues[to].push_back(m.veh);
            self.staged_in[to] = 0;
            self.set_active(to, true);
            out.moves += 1;
        }
        self.staged = staged;
        self.staged.clear();

        // retire empty slots and cap service saved by blocked heads
        let mut active = 0;
        for w in 0..self.st.active.len() {
            let mut bits = self.st.active[w];
            active += u64::from(bits.count_ones());
            while bits != 0 {
                let s = w * 64 + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                match self.st.queues[s].front() {
                    None => {
                        self.st.send[s] = self.st.send[s].min(0);
                        self.set_active(s, false);
                    }
                    Some(h) => {
                        let need = self.st.vehicles[h.i()].spec.pcu.credit().0;
                        if self.st.send[s] >= need {
                            self.st.send[s] = (need - self.slot_q(s)).max(0);
                        }
                    }
                }
            }
        }
        self.work.active_cell_ticks += active;
        self.work.peak_active_cells = self.work.peak_active_cells.max(active);
        self.st.origins.retain(|_, o| !o.queue.is_empty());
        if out.moves > 0 {
            self.st.last_move_ms = end;
            self.st.moves_total += u64::from(out.moves);
        }
        self.st.tick += 1;
    }

    fn head_is_red(&self, s: usize, node: usize) -> bool {
        let Some(v) = self.st.queues[s].front() else { return false };
        let x = &self.st.vehicles[v.i()];
        self.net.signals[node].is_some()
            && x.next != NO_STATE
            && !self.phase_open(node, self.net.movements[self.movement(x.state, x.next)].phase)
    }

    fn run_contraflow(&mut self, now: i64) {
        for i in 0..self.st.contraflow.len() {
            let c = self.st.contraflow[i].clone();
            if c.opened || now < c.start_ms {
                continue;
            }
            self.st.control[c.close.idx()].ban = true;
            if self.st.edge_count[c.close.idx()] > 0 {
                self.st.contraflow[i].empty_since_ms = None;
                continue;
            }
            let since = *self.st.contraflow[i].empty_since_ms.get_or_insert(now);
            if now - since >= c.setup_ms {
                self.st.contraflow[i].opened = true;
                self.st.control[c.open.idx()].ban = false;
            }
        }
    }

    /// occupancy of one edge in milli-pcu
    pub fn edge_occupancy_mpcu(&self, e: EdgeIx) -> i64 {
        self.net.edges[e.idx()].slots().map(|s| self.st.occ[s]).sum()
    }
    pub fn slot_occupancy_mpcu(&self, s: usize) -> i64 {
        self.st.occ[s]
    }
    pub fn slot_queue(&self, s: usize) -> impl Iterator<Item = VehIx> + '_ {
        self.st.queues[s].iter().copied()
    }
    pub fn origin_len(&self, edge: EdgeIx) -> usize {
        let r = self.net.edges[edge.idx()].slots();
        self.st.origins.range(r.start as u32..r.end as u32).map(|(_, o)| o.queue.len()).sum()
    }
    pub fn head_wait_ms(&self, s: usize) -> Option<i64> {
        let v = self.st.queues[s].front()?;
        Some((self.now_ms() - self.st.vehicles[v.i()].ready_ms).max(0))
    }
    pub fn send_credit(&self, s: usize) -> i64 {
        self.st.send[s]
    }
    /// edge and metres from its start for an active vehicle
    /// uses the detector's trajectory rule
    pub fn position(&self, v: VehIx) -> Option<(EdgeIx, f64)> {
        let x = &self.st.vehicles[v.i()];
        if !x.active {
            return None;
        }
        if x.slot == u32::MAX {
            return Some((self.net.states[x.state as usize].edge, 0.0));
        }
        let d = self.dwell(v, x.slot as usize, self.now_ms());
        let f = ((d.exit_ms - d.enter_ms) as f64 / d.traverse_ms.max(1) as f64).clamp(0.0, 1.0);
        Some((self.net.slots[x.slot as usize].edge, (d.cell_start_mm as f64 + f * d.cell_len_mm as f64) / 1000.0))
    }

    pub fn measurements(&self) -> (Vec<Edie>, Vec<DetectorState>) {
        let mut t = self.clone();
        let now = t.now_ms();
        for s in 0..t.net.slots.len() {
            for v in t.st.queues[s].clone() {
                let d = t.dwell(v, s, now);
                let e = t.net.slots[s].edge;
                t.measure(e, d);
            }
        }
        (t.st.edge_bins, t.st.detectors)
    }

    /// expected drive time from the start of the vehicle's present road to another destination
    pub fn onward_ms(&mut self, v: VehIx, dest: Dest) -> Option<i64> {
        let (state, spec) = (self.st.vehicles[v.i()].state, self.st.vehicles[v.i()].spec);
        let c = self.tree(self.latest_weights(spec.compliant), spec.class, dest).cost[state as usize];
        (c < UNREACHABLE).then_some(c)
    }

    /// send a vehicle somewhere else from where it is now
    /// false when there is no open route
    /// or when it already stands in a turning lane that does not lead there
    pub fn redirect(&mut self, v: VehIx, dest: Dest) -> bool {
        let x = self.st.vehicles[v.i()].clone();
        if !x.active || self.onward_ms(v, dest).is_none() {
            return false;
        }
        let newest = self.latest_weights(x.spec.compliant);
        let mut next = NO_STATE;
        if x.slot != u32::MAX && self.net.slots[x.slot as usize].last {
            let e = self.net.states[x.state as usize].edge;
            let group = x.slot - (self.net.edges[e.idx()].first_slot + self.net.edges[e.idx()].cells - 1);
            if self.dest_edge(dest) == e {
                return false;
            }
            next = self.tree(newest, x.spec.class, dest).next[x.state as usize];
            if next == NO_STATE || self.net.movements[self.movement(x.state, next)].group != group {
                return false;
            }
        }

        let y = &mut self.st.vehicles[v.i()];
        (y.spec.dest, y.next, y.weights, y.last_switch_ms) = (dest, next, newest, x.last_switch_ms.max(i64::MIN / 2));
        self.st.reroutes += 1;
        true
    }

    /// why each active vehicle is not moving on judged from the present state alone
    /// works on a copy
    pub fn holds(&self) -> Vec<Hold> {
        let mut t = self.clone();
        let ns = t.net.slots.len();
        let mut slot: Vec<std::result::Result<Hold, usize>> = vec![Ok(Hold::Free); ns];
        for s in 0..ns {
            let Some(&h) = t.st.queues[s].front() else { continue };
            let (edge, cell, last) = (t.net.slots[s].edge, t.net.slots[s].cell, t.net.slots[s].last);
            let x = t.st.vehicles[h.i()].clone();
            slot[s] = if t.st.control[edge.idx()].block {
                Ok(Hold::Closed)
            } else if !last {
                let (to, _) = t.slot_for(h, x.state, cell + 1);
                t.room(to as usize, x.spec.pcu.0)
            } else if t.dest_edge(x.spec.dest) == edge {
                Ok(Hold::Free)
            } else {
                let next = if x.next == NO_STATE { t.choose_next(h, x.state) } else { x.next };
                let next = t.detour(h, x.state, next);
                if next == NO_STATE {
                    Ok(Hold::NoPath)
                } else if !t.entry_open(t.net.states[next as usize].edge) {
                    Ok(Hold::Closed)
                } else {
                    let (to, _) = t.slot_for(h, next, 0);
                    t.room(to as usize, x.spec.pcu.0)
                }
            };
        }
        // every full slot waits for exactly one other
        // so the chain ends at a verdict or comes back to itself
        // coming back means a ring in which nobody can go first
        let mut known: Vec<Option<Hold>> = slot.iter().map(|x| x.ok()).collect();
        for s in 0..ns {
            let mut path = vec![];
            let mut at = s;
            let end = loop {
                if let Some(k) = known[at] {
                    break k;
                }
                if path.contains(&at) {
                    break Hold::Ring;
                }
                path.push(at);
                at = slot[at].expect_err("unknown slots wait for another");
            };
            for x in path {
                known[x] = Some(end);
            }
        }
        let at_slot: Vec<Hold> = known.into_iter().map(|k| k.expect("resolved")).collect();
        let mut out = vec![Hold::Free; t.st.vehicles.len()];
        for s in 0..ns {
            for v in t.st.queues[s].clone() {
                out[v.i()] = at_slot[s];
            }
        }
        for (k, o) in t.st.origins.clone() {
            let k = k as usize;
            for v in o.queue {
                let pcu = t.st.vehicles[v.i()].spec.pcu.0;
                out[v.i()] =
                    if !t.entry_open(t.net.slots[k].edge) { Hold::Closed } else { t.room(k, pcu).unwrap_or_else(|full| at_slot[full]) };
            }
        }
        // a driver without any open way on is lost even while the queue ahead still moves
        for (i, o) in out.iter_mut().enumerate() {
            let v = VehIx(i as u32);
            let dest = t.st.vehicles[i].spec.dest;
            if t.st.vehicles[i].active && *o != Hold::Ring && t.onward_ms(v, dest).is_none() {
                *o = Hold::NoPath;
            }
        }
        out
    }

    fn room(&self, to: usize, pcu: i64) -> std::result::Result<Hold, usize> {
        if self.st.control[self.net.slots[to].edge.idx()].block {
            Ok(Hold::Closed)
        } else if self.st.occ[to] + pcu <= self.slot_storage(to) {
            Ok(Hold::Free)
        } else {
            Err(to)
        }
    }

    pub fn is_deadlocked(&self, patience_ms: i64) -> bool {
        self.st.in_network > 0 && self.now_ms() - self.st.last_move_ms >= patience_ms
    }

    /// recompute every redundant quantity and compare
    /// for tests and debug runs
    pub fn check_invariants(&self) -> Result<()> {
        let bad = |m: String| Err(LcoError::invariant(m));
        let mut seen = vec![0u8; self.st.vehicles.len()];
        for (s, q) in self.st.queues.iter().enumerate() {
            let sum: i64 = q.iter().map(|v| self.st.vehicles[v.i()].spec.pcu.0).sum();
            if sum != self.st.occ[s] {
                return bad(format!("slot {s}: occupancy {} but vehicles sum to {sum}", self.st.occ[s]));
            }
            if sum > self.net.slots[s].storage.0 {
                return bad(format!("slot {s}: {sum} mPCU exceeds storage {}", self.net.slots[s].storage.0));
            }
            for v in q {
                seen[v.i()] += 1;
                if self.st.vehicles[v.i()].slot != s as u32 {
                    return bad(format!("vehicle {} is in slot {s} but records another", v.0));
                }
            }
            if self.st.send[s] < -3 * lco_core::units::CREDIT_PER_PCU {
                return bad(format!("slot {s}: service debt exceeds one vehicle"));
            }
        }
        for v in self.st.origins.values().flat_map(|o| &o.queue) {
            seen[v.i()] += 1;
        }
        for (i, v) in self.st.vehicles.iter().enumerate() {
            if seen[i] != u8::from(v.active) {
                return bad(format!("vehicle {i} appears {} times, active = {}", seen[i], v.active));
            }
        }
        for (e, er) in self.net.edges.iter().enumerate() {
            let n: usize = er.slots().map(|s| self.st.queues[s].len()).sum();
            if n != self.st.edge_count[e] as usize {
                return bad(format!("edge {}: count {} but {n} vehicles", er.id, self.st.edge_count[e]));
            }
        }
        Ok(())
    }

    pub fn destination_edge(&self, v: VehIx) -> EdgeIx {
        self.dest_edge(self.st.vehicles[v.i()].spec.dest)
    }
}
