//! the integrated simulator: one agenda of timed events around the traffic kernel
//!
//! each tick runs disruptions first
//! then messages and ready households
//! then dispatch and routing
//! then traffic
//! then arrivals at the end of the tick
//! ties break on time then action then index

use crate::dispatch::RequestLog;
use crate::model::{Model, SEATS_PER_CAR};
use lco_core::event::{Event, PersonState, Reason, Standing, SubjectKind};
use lco_core::hash::sha256;
use lco_core::rng::{Process, draw_unit, entity_key};
use lco_core::scenario::*;
use lco_core::units::MilliPcu;
use lco_core::{EdgeIx, ErrorCode, LcoError, Result};
use lco_fleet::{Stop, StopKind, Trip};
use lco_people::cues::{self, StepKind};
use lco_traffic::kernel::{Arrival, EdgeControl, Hold, StepOut, TrafficState};
use lco_traffic::{Dest, Traffic, VehIx, VehicleSpec};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Trace {
    /// outcomes only
    None,
    #[default]
    Events,
    Full,
}

/// variant order is the processing order at equal times
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) enum Action {
    Control,
    Notice,
    Fire,
    Cue { house: u32, step: u32 },
    Ready { house: u32 },
    Depart { house: u32, car: u32 },
    Background { demand: u32 },
    RequestOpen { request: u32 },
    Accept { house: u32, car: u32, portal: u32 },
    VanArrive { van: u32 },
    VanServe { van: u32 },
    VanDone { van: u32 },
    Publish,
    Replan,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PersonRt {
    pub state: PersonState,
    pub reason: Reason,
    pub since_ms: i64,
    pub departed_ms: Option<i64>,
    pub crossed_ms: Option<i64>,
    pub accepted_ms: Option<i64>,
    pub destination: Option<u32>,
    pub last_state: PersonState,
    pub vehicle: Option<u32>,
    /// was on a road or at a site inside an observed perimeter
    /// says nothing about harm
    pub possible_exposure: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HouseRt {
    pub ready_ms: Option<i64>,
    pub informed_ms: Option<i64>,
    pub ready: bool,
    pub stayed: bool,
    /// what each cue will do to this household
    /// acted on only when its time comes
    steps: Vec<cues::CueStep>,
    pub cars: Vec<Vec<u32>>,
    pub departed: u32,
    /// (car, destination) pairs that turned the car away
    /// nobody asks twice at the same door
    pub refused: Vec<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Role {
    Household { house: u32, car: u32 },
    Background { demand: u32 },
    Fleet { van: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VanStatus {
    Idle,
    Moving,
    Serving,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StopRt {
    pub site: u32,
    pub dest: Option<u32>,
    pub requests: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VanRt {
    pub status: VanStatus,
    pub site: u32,
    pub crew: Option<u32>,
    pub stops: Vec<StopRt>,
    pub next: u32,
    pub aboard: Vec<u32>,
    pub vehicle: Option<u32>,
    pub free_ms: i64,
    pub log: Option<Trip>,
    pub refused: Vec<(u32, u32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RequestRt {
    /// the party is not ready yet and has not asked
    Pending,
    Open,
    Assigned(u32),
    Aboard(u32),
    Done,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DestRt {
    pub used: [u32; 3],
    pub bays_until_ms: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackgroundRt {
    pub k: u64,
    pub next_ms: i64,
    pub entered: u32,
    pub crossed: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueRow {
    pub t_s: i64,
    pub edge: u32,
    pub vehicles: u32,
    pub fill_permille: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimState {
    pub seed: u64,
    pub seq: u64,
    pub persons: Vec<PersonRt>,
    pub counts: [u32; 8],
    pub houses: Vec<HouseRt>,
    pub roles: Vec<Role>,
    pub vans: Vec<VanRt>,
    pub requests: Vec<RequestRt>,
    /// history of each request in the same order
    pub ledger: Vec<RequestLog>,
    pub dests: Vec<DestRt>,
    pub background: Vec<BackgroundRt>,
    pub(crate) agenda: BTreeSet<(i64, Action)>,
    stranded: Vec<(u32, u32)>,
    pub(crate) plan_dirty: bool,
    announced: Vec<[u32; 3]>,
    /// standing of everybody when the deadline passed
    /// empty before that
    pub at_deadline: Vec<Option<Standing>>,
    pub at_horizon: Vec<Option<Standing>>,
    pub trips: Vec<Trip>,
    pub queues: Vec<QueueRow>,
    pub cars_departed: u32,
    pub cars_crossed: u32,
    pub last_car_crossed_ms: Option<i64>,
    pub gridlock_ms: Option<i64>,
    pub finished: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub version: u32,
    pub model_hash: String,
    pub sim: SimState,
    pub traffic: TrafficState,
}
/// version 2 has the request ledger and the cars turned away
/// plus standings at the deadline and at the horizon
pub const CHECKPOINT_VERSION: u32 = 2;
/// magic then raw length then sha-256 of the raw state
const CHECKPOINT_HEADER: usize = 4 + 8 + 32;
const MAX_CHECKPOINT_BYTES: usize = 1 << 32;

impl Checkpoint {
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let raw = postcard::to_stdvec(self).map_err(|e| LcoError::invariant(format!("checkpoint: {e}")))?;
        let mut out = b"LCOC".to_vec();
        out.extend((raw.len() as u64).to_le_bytes());
        out.extend(sha256(&raw));
        out.extend(zstd::bulk::compress(&raw, 3)?);
        Ok(out)
    }
    pub fn from_bytes(b: &[u8]) -> Result<Self> {
        let bad = || LcoError::corrupt("checkpoint is truncated or damaged");
        let head = b.get(..CHECKPOINT_HEADER).filter(|h| &h[..4] == b"LCOC").ok_or_else(bad)?;
        let len = u64::from_le_bytes(head[4..12].try_into().expect("8 bytes"));
        let len = usize::try_from(len).ok().filter(|l| *l <= MAX_CHECKPOINT_BYTES).ok_or_else(bad)?;
        // the declared size is untrusted
        // so grow into it instead of reserving the whole thing
        let mut raw = vec![];
        let d = zstd::stream::read::Decoder::new(&b[CHECKPOINT_HEADER..]).map_err(|_| bad())?;
        std::io::Read::read_to_end(&mut std::io::Read::take(d, len as u64 + 1), &mut raw).map_err(|_| bad())?;
        if raw.len() != len || sha256(&raw) != head[12..] {
            return Err(bad());
        }
        // the version comes first in the encoding
        // so an older layout is named rather than called damaged
        let (version, _) = postcard::take_from_bytes::<u32>(&raw).map_err(|_| bad())?;
        if version != CHECKPOINT_VERSION {
            let why =
                format!("checkpoint version {version}; this version reads {CHECKPOINT_VERSION}. Run the scenario again to make a new one");
            return Err(LcoError::new(ErrorCode::UnsupportedSchema, why));
        }
        postcard::from_bytes(&raw).map_err(|_| bad())
    }
}

pub struct Sim {
    pub model: Arc<Model>,
    pub st: SimState,
    pub traffic: Traffic,
    pub trace: Trace,
    /// events since the last [Sim::drain_events]
    events: Vec<Event>,
    out: StepOut,
}

const GRIDLOCK_PATIENCE_MS: i64 = 900_000;
const QUEUE_SAMPLE_MS: i64 = 300_000;

fn publish_open(open: &[[i64; 2]], t_ms: i64) -> Option<i64> {
    if open.is_empty() {
        return Some(t_ms);
    }
    open.iter().map(|&[a, b]| (t_ms.max(a * 1000), b * 1000)).filter(|(s, b)| s < b).map(|(s, _)| s).min()
}

impl Sim {
    pub fn new(model: Arc<Model>, seed: u64, trace: Trace) -> Result<Self> {
        if seed >= 1 << 53 {
            return Err(LcoError::invalid("seed must be below 2^53"));
        }
        let traffic = Traffic::new(
            model.net.clone(),
            model.portals.clone(),
            model.routing(),
            model.det_spans.clone(),
            model.contraflow()?,
            model.ticks,
        );
        let m = &*model;
        let start = PersonRt {
            state: PersonState::AtOrigin,
            reason: Reason::Start,
            since_ms: 0,
            departed_ms: None,
            crossed_ms: None,
            accepted_ms: None,
            destination: None,
            last_state: PersonState::AtOrigin,
            vehicle: None,
            possible_exposure: false,
        };
        let mut counts = [0; 8];
        counts[PersonState::AtOrigin as usize] = m.at_risk.iter().filter(|x| **x).count() as u32;
        let mut s = Self {
            st: SimState {
                seed,
                seq: 0,
                persons: vec![start; m.sc.person.len()],
                counts,
                houses: vec![],
                roles: vec![],
                vans: vec![],
                requests: vec![],
                ledger: vec![],
                dests: vec![],
                background: vec![],
                agenda: BTreeSet::new(),
                stranded: vec![],
                plan_dirty: true,
                announced: vec![],
                at_deadline: vec![],
                at_horizon: vec![],
                trips: vec![],
                queues: vec![],
                cars_departed: 0,
                cars_crossed: 0,
                last_car_crossed_ms: None,
                gridlock_ms: None,
                finished: false,
            },
            traffic,
            trace,
            events: vec![],
            out: StepOut::default(),
            model: model.clone(),
        };
        for i in 0..m.sc.person.len() {
            if m.at_risk[i] {
                s.log(0, SubjectKind::Person, m.sc.person[i].id.as_str(), "", "at_origin", Reason::Start);
            }
        }
        s.extend_entities();
        s.schedule_disruptions(0);
        for (h, _) in m.sc.household.iter().enumerate() {
            s.plan_household(h);
        }
        let update = m.sc.routing.update_s * 1000;
        s.st.agenda.insert((update, Action::Publish));
        if m.fleet.is_some() {
            s.st.agenda.insert((0, Action::Replan));
        }
        Ok(s)
    }

    /// runtime rows for entities the state does not know yet
    fn extend_entities(&mut self) {
        let m = self.model.clone();
        let now = self.now_ms();
        for _ in self.st.houses.len()..m.sc.household.len() {
            self.st.houses.push(HouseRt {
                ready_ms: None,
                informed_ms: None,
                ready: false,
                stayed: false,
                steps: vec![],
                cars: vec![],
                departed: 0,
                refused: vec![],
            });
        }
        for v in &m.sc.vehicle[self.st.vans.len()..] {
            self.st.vans.push(VanRt {
                status: VanStatus::Idle,
                site: m.building_ix[&v.depot],
                crew: None,
                stops: vec![],
                next: 0,
                aboard: vec![],
                vehicle: None,
                free_ms: v.shift_start_s * 1000,
                log: None,
                refused: vec![],
            });
        }
        for r in self.st.requests.len()..m.sc.request.len() {
            let q = &m.sc.request[r];
            self.st.requests.push(if q.on_ready { RequestRt::Pending } else { RequestRt::Open });
            self.st.ledger.push(RequestLog::default());
            if q.on_ready {
                // asked for once the household is ready
                // which it may be already in a branch
                let house = m.request_people[r].first().map(|p| m.person_house[*p as usize] as usize);
                if let Some(h) = house.filter(|h| self.st.houses[*h].ready) {
                    self.announce_requests(h, self.st.houses[h].ready_ms.unwrap_or(now));
                }
            } else {
                let t = (q.earliest_s * 1000).max(now);
                self.st.agenda.insert((t, Action::RequestOpen { request: r as u32 }));
            }
        }
        for d in &m.sc.destination[self.st.dests.len()..] {
            self.st.announced.push([0; 3]);
            self.st.dests.push(DestRt { used: [0; 3], bays_until_ms: vec![i64::MIN; d.loading_bays.unwrap_or(0) as usize] });
        }
        for b in self.st.background.len()..m.sc.background.len() {
            self.st.background.push(BackgroundRt { k: 0, next_ms: m.sc.background[b].start_s * 1000, entered: 0, crossed: 0 });
            self.next_background(b);
        }
    }

    fn schedule_disruptions(&mut self, from_ms: i64) {
        let end = self.model.sc.run.horizon_s * 1000;
        for d in &self.model.disruptions {
            for (t, a) in
                [(d.start_ms, Action::Control), (d.end_ms, Action::Control), (d.known_ms, Action::Notice), (d.end_ms, Action::Notice)]
            {
                if t >= from_ms && t <= end {
                    self.st.agenda.insert((t, a));
                }
            }
        }
        let fires = self.model.edge_fire_ms.iter().chain(&self.model.building_fire_ms).flatten();
        for t in fires.collect::<BTreeSet<_>>() {
            if *t >= from_ms {
                self.st.agenda.insert((*t, Action::Fire));
            }
        }
    }

    fn plan_household(&mut self, h: usize) {
        let m = self.model.clone();
        let house = &m.sc.household[h];
        if self.st.houses[h].ready || m.members[h].is_empty() {
            return;
        }
        let hu = h as u32;
        let now = self.now_ms();
        let zone = &m.sc.zone[m.sites[m.house_building[h] as usize].zone as usize];
        let offset = zone.release_offset_s * 1000;
        let ready = if let Some(t) = house.ready_s {
            Some(t * 1000)
        } else {
            let r = cues::respond(&m.sc, self.st.seed, house.id.as_str(), &zone.id);
            for (i, s) in r.steps.iter().enumerate() {
                if s.at_ms >= now {
                    self.st.agenda.insert((s.at_ms, Action::Cue { house: hu, step: i as u32 }));
                }
            }
            self.st.houses[h].steps = r.steps;
            r.ready_ms
        };
        self.st.houses[h].ready_ms = ready.map(|t| t + offset);
        if let Some(t) = self.st.houses[h].ready_ms
            && house.policy != HouseholdPolicy::Remain
        {
            self.st.agenda.insert((t.max(now), Action::Ready { house: hu }));
        }
    }

    // queries

    pub fn tick(&self) -> u32 {
        self.traffic.st.tick
    }
    pub fn now_ms(&self) -> i64 {
        self.traffic.now_ms()
    }
    pub fn is_finished(&self) -> bool {
        self.st.finished
    }
    pub fn last_entered(&self) -> &[(VehIx, EdgeIx)] {
        &self.out.entered
    }
    pub fn drain_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }
    pub fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            version: CHECKPOINT_VERSION,
            model_hash: self.model.hash.clone(),
            sim: self.st.clone(),
            traffic: self.traffic.st.clone(),
        }
    }

    pub fn restore(model: Arc<Model>, c: Checkpoint, trace: Trace) -> Result<Self> {
        if c.model_hash != model.hash {
            return Err(LcoError::new(ErrorCode::StaleLock, "checkpoint belongs to another scenario"));
        }
        Self::adopt(model, c, trace)
    }

    fn adopt(model: Arc<Model>, c: Checkpoint, trace: Trace) -> Result<Self> {
        if c.sim.persons.len() != model.sc.person.len() || c.sim.houses.len() != model.sc.household.len() {
            return Err(LcoError::corrupt("checkpoint does not match the scenario"));
        }
        let traffic = Traffic::restore(model.net.clone(), model.portals.clone(), model.routing(), c.traffic, 900_000, 450_000)?;
        Ok(Self { model, st: c.sim, traffic, trace, events: vec![], out: StepOut::default() })
    }

    /// continue under changed conditions
    /// with no changes the suffix is identical
    pub fn branch(&self, ops: &[PatchOp], trace: Trace) -> Result<Self> {
        if self.st.finished {
            return Err(LcoError::new(ErrorCode::InvalidState, "the run has finished; branch from an earlier second"));
        }
        if ops.is_empty() {
            return Self::adopt(self.model.clone(), self.checkpoint(), trace);
        }
        let now = self.now_ms();
        let old = &self.model.sc;
        let model = Arc::new(self.model.amended(ops, now.div_euclid(1000) + i64::from(now % 1000 != 0))?);
        let mut s = Self::adopt(model.clone(), self.checkpoint(), trace)?;
        for r in s.st.requests.len()..model.sc.request.len() {
            // somebody already in a vehicle or received cannot also wait for a ride
            let gone = model.request_people[r]
                .iter()
                .find(|p| !matches!(s.st.persons[**p as usize].state, PersonState::AtOrigin | PersonState::Waiting));
            if let Some(p) = gone {
                let (q, who) = (&model.sc.request[r].id, &model.sc.person[*p as usize].id);
                return Err(LcoError::new(ErrorCode::InvalidState, format!("request {q}: {who} has already left")));
            }
        }
        s.extend_entities();
        s.schedule_disruptions(now);
        s.st.agenda.insert((now, Action::Control));
        s.st.agenda.insert((now, Action::Notice));
        if model.fleet.is_some() {
            s.st.plan_dirty = true;
            s.st.agenda.insert((now, Action::Replan));
        }
        let mut again = vec![false; model.sc.household.len()];
        for (h, again) in again.iter_mut().enumerate() {
            let z = model.sites[model.house_building[h] as usize].zone as usize;
            *again = old.zone[z].release_offset_s != model.sc.zone[z].release_offset_s
                || (old.cue.len() != model.sc.cue.len() && model.sc.cue[old.cue.len()..].iter().any(|c| c.zone == model.sc.zone[z].id));
        }
        s.st.agenda.retain(|(_, a)| {
            !matches!(a, Action::Cue { house, .. } | Action::Ready { house } if again[*house as usize] && !s.st.houses[*house as usize].ready)
        });
        for h in (0..again.len()).filter(|h| again[*h]) {
            s.plan_household(h);
        }
        Ok(s)
    }

    pub(crate) fn log(&mut self, t_ms: i64, kind: SubjectKind, subject: &str, from: &str, to: &str, reason: Reason) {
        let seq = self.st.seq;
        self.st.seq += 1;
        if self.trace == Trace::None {
            return;
        }
        let dt = self.model.clock.ms(1);
        self.events.push(Event {
            tick: ((t_ms + dt - 1) / dt) as u32,
            seq,
            kind,
            subject: subject.into(),
            from: from.into(),
            to: to.into(),
            reason,
        });
    }

    pub(crate) fn set_state(&mut self, p: u32, to: PersonState, reason: Reason, t_ms: i64) {
        let x = &mut self.st.persons[p as usize];
        let from = x.state;
        if from == to && x.reason == reason {
            return;
        }
        if to == PersonState::Unresolved {
            x.last_state = from;
        }
        (x.state, x.reason, x.since_ms) = (to, reason, t_ms);
        self.st.counts[from as usize] -= 1;
        self.st.counts[to as usize] += 1;
        if self.trace != Trace::None {
            let m = self.model.clone();
            self.log(t_ms, SubjectKind::Person, m.sc.person[p as usize].id.as_str(), state_name(from), state_name(to), reason);
        } else {
            self.st.seq += 1;
        }
    }

    pub fn step(&mut self) -> Result<()> {
        if self.st.finished {
            return Err(LcoError::new(ErrorCode::InvalidState, "the run has finished"));
        }
        let now = self.now_ms();
        self.process(now)?;
        let mut out = std::mem::take(&mut self.out);
        self.traffic.step(&mut out);
        let end = self.now_ms();
        self.reapply_contraflow_bans();
        for a in &out.arrivals {
            self.arrived(*a, end);
        }
        self.entered(&out.entered, end);
        self.out = out;
        // a standstill alone proves nothing since everybody may be waiting at a closed road
        // it is called gridlock only if full roads wait for each other in a ring
        // looked at once per patience
        let still = end - self.traffic.st.last_move_ms;
        if self.st.gridlock_ms.is_none()
            && self.traffic.is_deadlocked(GRIDLOCK_PATIENCE_MS)
            && still % GRIDLOCK_PATIENCE_MS < self.model.clock.ms(1)
            && self.traffic.holds().contains(&Hold::Ring)
        {
            self.st.gridlock_ms = Some(self.traffic.st.last_move_ms);
        }
        if end % QUEUE_SAMPLE_MS < self.model.clock.ms(1) {
            self.sample_queues(end);
        }
        if self.tick() >= self.model.ticks {
            self.process(end)?;
            self.finish(end);
        }
        Ok(())
    }

    pub fn run_to_end(&mut self) -> Result<()> {
        while !self.st.finished {
            self.step()?;
        }
        Ok(())
    }

    fn process(&mut self, now: i64) -> Result<()> {
        let mut guard = 0u64;
        let limit = 1000 + 64 * (self.st.persons.len() + self.st.houses.len() + self.st.vans.len()) as u64;
        let limit = limit + 4 * self.st.agenda.len() as u64;
        let deadline = self.model.deadline_ms();
        loop {
            let next = self.st.agenda.first().copied().filter(|(t, _)| *t <= now);
            if self.st.at_deadline.is_empty() && now >= deadline && next.is_none_or(|(t, _)| t > deadline) {
                self.st.at_deadline = self.standings();
            }
            let Some((t, a)) = next else { break };
            self.st.agenda.pop_first();
            guard += 1;
            if guard > limit {
                return Err(LcoError::invariant(format!("zero-time events do not terminate at {now} ms ({a:?})")));
            }
            match a {
                Action::Control => self.apply_controls(now),
                Action::Notice => {
                    self.publish(now, false);
                }
                Action::Fire => self.fire(t),
                Action::Cue { house, step } => self.cue_step(house, step, t),
                Action::Ready { house } => self.ready(house, t),
                Action::Depart { house, car } => self.depart(house, car, t),
                Action::Background { demand } => self.spawn_background(demand as usize),
                Action::RequestOpen { request } => self.open_request(request, t),
                Action::Accept { house, car, portal } => self.car_at_site(house, car, portal, t),
                Action::VanArrive { van } => self.van_arrive(van, t),
                Action::VanServe { van } => self.van_serve(van, t),
                Action::VanDone { van } => self.van_done(van, t),
                Action::Publish => {
                    self.publish(now, true);
                    self.st.agenda.insert((t + self.model.sc.routing.update_s * 1000, Action::Publish));
                }
                Action::Replan => self.replan(now)?,
            }
        }
        Ok(())
    }

    fn apply_controls(&mut self, now: i64) {
        let edges: BTreeSet<usize> = self.model.disruptions.iter().map(|d| d.edge).collect();
        for e in edges {
            let mut c = EdgeControl::default();
            for d in self.model.disruptions.iter().filter(|d| d.edge == e && d.start_ms <= now && now < d.end_ms) {
                match d.mode {
                    DisruptionMode::EntryBan => c.ban = true,
                    DisruptionMode::HardBlock => c.block = true,
                    DisruptionMode::CapacityFactor => c.capacity_milli = c.capacity_milli.min(d.factor_milli),
                    DisruptionMode::SpeedFactor => c.speed_milli = c.speed_milli.min(d.factor_milli.max(1)),
                }
            }
            if self.traffic.st.control[e] != c {
                let id = self.model.net.edges[e].id.clone();
                let shut = c.ban || c.block;
                let was = self.traffic.st.control[e].ban || self.traffic.st.control[e].block;
                if shut != was {
                    let (a, b, r) = if shut { ("open", "closed", Reason::Closure) } else { ("closed", "open", Reason::Reopened) };
                    self.log(now, SubjectKind::Edge, id.as_str(), a, b, r);
                }
                self.traffic.st.control[e] = c;
            }
        }
        self.reapply_contraflow_bans();
    }

    fn reapply_contraflow_bans(&mut self) {
        let now = self.now_ms();
        for i in 0..self.traffic.st.contraflow.len() {
            let (open, close, opened, start) = {
                let c = &self.traffic.st.contraflow[i];
                (c.open, c.close, c.opened, c.start_ms)
            };
            let banned = |e: EdgeIx| {
                self.model
                    .disruptions
                    .iter()
                    .any(|d| d.edge == e.idx() && d.mode == DisruptionMode::EntryBan && d.start_ms <= now && now < d.end_ms)
            };
            let (a, b) = (!opened || banned(open), now >= start || banned(close));
            self.traffic.st.control[open.idx()].ban = a;
            self.traffic.st.control[close.idx()].ban = b;
        }
    }

    fn publish(&mut self, now: i64, measure: bool) {
        let mut known = vec![false; self.model.net.edges.len()];
        for d in &self.model.disruptions {
            let closes = matches!(d.mode, DisruptionMode::EntryBan | DisruptionMode::HardBlock);
            if closes && d.known_ms <= now && now < d.end_ms {
                known[d.edge] = true;
            }
        }
        self.traffic.publish(&known, measure);
        self.announce_places(now);
        if known.contains(&true) {
            self.leave_cut_off_exits(now);
        }
        // whoever had no route tries again with the new information
        for (h, c) in std::mem::take(&mut self.st.stranded) {
            self.st.agenda.insert((now, Action::Depart { house: h, car: c }));
        }
        if self.model.fleet.is_some() {
            self.st.plan_dirty = true;
            self.st.agenda.insert((now, Action::Replan));
        }
    }

    fn sample_queues(&mut self, now: i64) {
        for (e, er) in self.model.net.edges.iter().enumerate() {
            let n = self.traffic.st.edge_count[e];
            if n < 3 {
                continue;
            }
            let room: i64 = er.slots().map(|s| self.model.net.slots[s].storage.0).sum();
            let fill = self.traffic.edge_occupancy_mpcu(EdgeIx(e as u32)) * 1000 / room.max(1);
            if fill >= 500 {
                self.st.queues.push(QueueRow { t_s: now / 1000, edge: e as u32, vehicles: n, fill_permille: fill as u32 });
            }
        }
    }

    fn fire(&mut self, t: i64) {
        let m = self.model.clone();
        for p in 0..self.st.persons.len() {
            let x = &self.st.persons[p];
            if !m.at_risk[p] || x.possible_exposure {
                continue;
            }
            let hit = match x.state {
                PersonState::AtOrigin | PersonState::Waiting | PersonState::Boarding => {
                    let site = self.person_site(p);
                    m.building_fire_ms[site as usize].is_some_and(|f| f <= t)
                }
                PersonState::Traveling => x
                    .vehicle
                    .and_then(|v| self.traffic.position(VehIx(v)))
                    .is_some_and(|(e, _)| m.edge_fire_ms[e.idx()].is_some_and(|f| f <= t)),
                _ => false,
            };
            self.st.persons[p].possible_exposure = hit;
        }
    }

    fn person_site(&self, p: usize) -> u32 {
        let m = &self.model;
        // a walk-up party is at home until it asks for its ride
        if let Some(r) = m.person_request[p].filter(|r| self.st.requests[*r as usize] != RequestRt::Pending) {
            return m.building_ix[&m.sc.request[r as usize].pickup];
        }
        match &m.sc.person[p].initial_site {
            Some(b) => m.building_ix[b],
            None => m.house_building[m.person_house[p] as usize],
        }
    }

    fn entered(&mut self, entered: &[(VehIx, EdgeIx)], end: i64) {
        let m = self.model.clone();
        let fires = m.edge_fire_ms.iter().any(Option::is_some);
        if !fires && self.trace != Trace::Full {
            return;
        }
        for (v, e) in entered {
            if m.edge_fire_ms[e.idx()].is_some_and(|f| f <= end) {
                for p in self.riders(v.0) {
                    self.st.persons[p as usize].possible_exposure = true;
                }
            }
            if self.trace == Trace::Full {
                let id = self.vehicle_name(v.0);
                self.log(end, SubjectKind::Vehicle, &id, "", m.net.edges[e.idx()].id.as_str(), Reason::EnteredEdge);
            }
        }
    }

    pub fn riders(&self, v: u32) -> Vec<u32> {
        match &self.st.roles[v as usize] {
            Role::Household { house, car } => self.st.houses[*house as usize].cars[*car as usize].clone(),
            Role::Fleet { van } => self.st.vans[*van as usize].aboard.clone(),
            Role::Background { .. } => vec![],
        }
    }

    pub fn vehicle_name(&self, v: u32) -> String {
        match &self.st.roles[v as usize] {
            Role::Household { house, car } => format!("{}/car{car}", self.model.sc.household[*house as usize].id),
            Role::Fleet { van } => self.model.sc.vehicle[*van as usize].id.0.clone(),
            Role::Background { demand } => format!("{}#{v}", self.model.sc.background[*demand as usize].id),
        }
    }

    fn cue_step(&mut self, h: u32, i: u32, t: i64) {
        let m = self.model.clone();
        let house = &m.sc.household[h as usize];
        let Some(s) = self.st.houses[h as usize].steps.get(i as usize).cloned() else { return };
        let reason = match s.kind {
            StepKind::Missed => Reason::CueMissed,
            StepKind::Received => {
                self.st.houses[h as usize].informed_ms.get_or_insert(t);
                Reason::CueReceived
            }
            StepKind::NotUnderstood => Reason::CueNotUnderstood,
            StepKind::DecidedToStay => {
                self.st.houses[h as usize].stayed = true;
                Reason::DecidedToStay
            }
            StepKind::DecidedToLeave => Reason::DecidedToLeave,
        };
        self.log(t, SubjectKind::Household, house.id.as_str(), "", m.sc.cue[s.cue as usize].id.as_str(), reason);
    }

    /// the household is packed
    /// decide who rides in which car and who has to wait
    fn ready(&mut self, h: u32, t: i64) {
        let m = self.model.clone();
        let hi = h as usize;
        if self.st.houses[hi].ready {
            return;
        }
        self.st.houses[hi].ready = true;
        let house = &m.sc.household[hi];
        self.log(t, SubjectKind::Household, house.id.as_str(), "", "ready", Reason::Ready);
        self.announce_requests(hi, t);
        let home = m.house_building[hi];
        // riders at home without a booking are kept together by care group
        let mut groups: BTreeMap<String, Vec<u32>> = BTreeMap::new();
        for &p in &m.members[hi] {
            let x = &m.sc.person[p as usize];
            if m.person_request[p as usize].is_none() && self.person_site(p as usize) == home {
                let key = x.care_group.clone().map_or_else(|| format!("p:{}", x.id), |g| format!("g:{g}"));
                groups.entry(key).or_default().push(p);
            }
        }
        let cars = cues::departing_cars(house, house.drivers) as usize;
        // an ordinary car has no wheelchair position
        // so that person and their carers wait
        let (stay, go): (Vec<_>, Vec<_>) = groups
            .into_values()
            .partition(|g| cars == 0 || g.iter().any(|p| m.sc.person[*p as usize].assistance == Assistance::Wheelchair));
        let cars = cars.min(go.len());
        let mut load: Vec<Vec<u32>> = vec![vec![]; cars];
        let mut left: Vec<u32> = stay.into_iter().flatten().collect();

        for g in go {
            match (0..cars).min_by_key(|c| (load[*c].len(), *c)).filter(|c| load[*c].len() + g.len() <= SEATS_PER_CAR) {
                Some(c) => load[c].extend(g),
                None => left.extend(g),
            }
        }
        let why = if house.policy != HouseholdPolicy::SelfDrive {
            Reason::NoRideAvailable
        } else if house.vehicles == 0 {
            Reason::NoVehicle
        } else if house.drivers == 0 {
            Reason::NoDriver
        } else {
            Reason::NoRideAvailable
        };
        left.sort_unstable();
        for p in left {
            self.set_state(p, PersonState::Waiting, why, t);
        }
        let board = (m.sc.behavior.boarding_s * 1000.0).round() as i64;
        for (c, riders) in load.iter().enumerate() {
            let start = t + cues::follow_delay_ms(&m.sc, self.st.seed, house.id.as_str(), c as u32);
            for p in riders {
                self.set_state(*p, PersonState::Boarding, Reason::Boarded, t);
            }
            self.st.agenda.insert((start + board, Action::Depart { house: h, car: c as u32 }));
        }
        self.st.houses[hi].cars = load;
    }

    fn depart(&mut self, h: u32, car: u32, t: i64) {
        let m = self.model.clone();
        let house = &m.sc.household[h as usize];
        let site = &m.sites[m.house_building[h as usize] as usize];
        let u = draw_unit(self.st.seed, Process::RouteCompliance, entity_key(house.id.as_str()), u64::from(car));
        let compliant = u < m.sc.routing.compliance;
        let riders = self.st.houses[h as usize].cars[car as usize].clone();
        let need = self.kinds(&riders);
        // nearest first
        // a site announced full or shut for good is taken only if nothing else is left
        let mut nearest = |among: &[u32]| {
            let cost = |p: &u32| {
                let dest = m.portal_dest[*p as usize];
                let hopeless = !self.has_room(dest, self.st.announced[dest as usize], need) || self.shut_for_good(dest, t);
                Some((hopeless, self.traffic.route_ms(compliant, VehicleClass::Car, site.edge, Dest::Portal(*p))?, *p))
            };
            among.iter().filter_map(cost).min()
        };
        // an assignment is advice
        // with every assigned exit cut off any other one will do
        let Some((_, _, portal)) = nearest(&m.zone_portals[site.zone as usize]).or_else(|| nearest(&m.every_portal)) else {
            for p in riders {
                self.set_state(p, PersonState::Waiting, Reason::NoRoute, t);
            }
            self.st.stranded.push((h, car));
            return;
        };
        let v = self.traffic.add_vehicle(
            VehicleSpec {
                uid: self.st.roles.len() as u64,
                class: VehicleClass::Car,
                pcu: Model::car_pcu(),
                dest: Dest::Portal(portal),
                compliant,
            },
            site.edge,
            site.cell,
        );
        self.st.roles.push(Role::Household { house: h, car });
        self.st.houses[h as usize].departed += 1;
        self.st.cars_departed += 1;
        for p in riders {
            let x = &mut self.st.persons[p as usize];
            (x.departed_ms, x.vehicle) = (Some(t), Some(v.0));
            self.set_state(p, PersonState::Traveling, Reason::Departed, t);
        }
    }

    /// poisson arrivals
    /// the k-th gap uses draw k so scaling demand keeps the draws
    fn next_background(&mut self, b: usize) {
        let m = self.model.clone();
        let d = &m.sc.background[b];
        let per_ms = d.vehicles_per_h * m.sc.behavior.background_scale / 3.6e6;
        if per_ms <= 0.0 {
            return;
        }
        let x = &mut self.st.background[b];
        let u = draw_unit(self.st.seed, Process::BackgroundTrip, entity_key(&d.id), x.k);
        x.k += 1;
        x.next_ms += (-(1.0 - u).ln() / per_ms).ceil() as i64;
        if x.next_ms < d.end_s * 1000 {
            self.st.agenda.insert((x.next_ms, Action::Background { demand: b as u32 }));
        }
    }

    fn spawn_background(&mut self, b: usize) {
        let m = self.model.clone();
        let d = &m.sc.background[b];
        let k = self.st.background[b].k;
        let portal = m.sc.portal.iter().position(|p| p.id == d.to_portal).expect("validated") as u32;
        let edge = m.net.edge(&d.from_edge).expect("validated");
        let u = draw_unit(self.st.seed, Process::RouteCompliance, entity_key(&d.id), k);
        let compliant = u < m.sc.routing.compliance;
        if self.traffic.route_ms(compliant, VehicleClass::Car, edge, Dest::Portal(portal)).is_some() {
            let uid = self.st.roles.len() as u64;
            let spec = VehicleSpec { uid, class: VehicleClass::Car, pcu: Model::car_pcu(), dest: Dest::Portal(portal), compliant };
            self.traffic.add_vehicle(spec, edge, 0);
            self.st.roles.push(Role::Background { demand: b as u32 });
            self.st.background[b].entered += 1;
        }
        self.next_background(b);
    }

    fn arrived(&mut self, a: Arrival, end: i64) {
        let m = self.model.clone();
        match self.st.roles[a.vehicle.0 as usize].clone() {
            Role::Background { demand } => self.st.background[demand as usize].crossed += 1,
            Role::Household { house, car } => {
                self.st.cars_crossed += 1;
                self.st.last_car_crossed_ms = Some(end);
                let Dest::Portal(portal) = a.dest else { return };
                let after = m.sc.destination[m.portal_dest[portal as usize] as usize].unload_s * 1000;
                for p in self.st.houses[house as usize].cars[car as usize].clone() {
                    let x = &mut self.st.persons[p as usize];
                    (x.crossed_ms, x.vehicle) = (Some(end), None);
                    self.set_state(p, PersonState::Transferring, Reason::CrossedBoundary, end);
                }
                self.st.agenda.insert((end + after, Action::Accept { house, car, portal }));
            }
            Role::Fleet { van } => {
                self.st.vans[van as usize].vehicle = None;
                self.van_arrive(van, end);
            }
        }
    }

    /// people by assistance in Assistance order
    fn kinds(&self, people: &[u32]) -> [u32; 3] {
        let mut n = [0; 3];
        for p in people {
            n[self.model.sc.person[*p as usize].assistance as usize] += 1;
        }
        n
    }

    fn has_room(&self, dest: u32, used: [u32; 3], need: [u32; 3]) -> bool {
        let c = &self.model.sc.destination[dest as usize].capacity_by_type;
        c.is_empty()
            || [Assistance::None, Assistance::Ride, Assistance::Wheelchair]
                .iter()
                .enumerate()
                .all(|(k, a)| need[k] == 0 || used[k] + need[k] <= c.get(a).copied().unwrap_or(0))
    }

    fn shut_for_good(&self, dest: u32, t: i64) -> bool {
        publish_open(&self.model.sc.destination[dest as usize].open_intervals, t).is_none()
    }

    fn receive(&mut self, p: u32, dest: u32, t: i64) {
        let kind = self.model.sc.person[p as usize].assistance;
        self.st.dests[dest as usize].used[kind as usize] += 1;
        let x = &mut self.st.persons[p as usize];
        (x.accepted_ms, x.destination) = (Some(t), Some(dest));
        self.set_state(p, PersonState::Accepted, Reason::Unloaded, t);
    }

    /// lets in those of a party who still fit where they stand
    /// carers and dependants stay together and the others are turned away for good
    fn receive_some(&mut self, party: &[u32], dest: u32, why: Reason, t: i64) {
        let m = self.model.clone();
        let mut units: BTreeMap<String, Vec<u32>> = BTreeMap::new();
        for &p in party {
            let x = &m.sc.person[p as usize];
            units.entry(x.care_group.clone().map_or_else(|| format!("p:{}", x.id), |g| format!("g:{g}"))).or_default().push(p);
        }
        for u in units.into_values() {
            let fits = why == Reason::DestinationFull && self.has_room(dest, self.st.dests[dest as usize].used, self.kinds(&u));
            for p in u {
                if fits {
                    self.receive(p, dest, t);
                } else {
                    self.set_state(p, PersonState::Unresolved, why, t);
                }
            }
        }
    }

    /// a household car asks to be let in
    /// a car that is turned away drives on from here and by road
    /// to the nearest permitted site that still has places for everybody in it
    fn car_at_site(&mut self, h: u32, car: u32, portal: u32, t: i64) {
        let m = self.model.clone();
        let dest = m.portal_dest[portal as usize];
        let riders = self.st.houses[h as usize].cars[car as usize].clone();
        let why = match publish_open(&m.sc.destination[dest as usize].open_intervals, t) {
            Some(s) if s > t => {
                for p in riders {
                    self.set_state(p, PersonState::Transferring, Reason::DestinationClosed, t);
                }
                self.st.agenda.insert((s, Action::Accept { house: h, car, portal }));
                return;
            }
            Some(_) if self.has_room(dest, self.st.dests[dest as usize].used, self.kinds(&riders)) => {
                for p in riders {
                    self.receive(p, dest, t);
                }
                return;
            }
            Some(_) => Reason::DestinationFull,
            None => Reason::DestinationClosed,
        };
        self.st.houses[h as usize].refused.push((car, dest));

        let edge = m.portals[portal as usize].edge;
        let Some(next) = self.other_site(h, car, &riders, t, |tr, c, p| tr.route_ms(c, VehicleClass::Car, edge, Dest::Portal(p))) else {
            return self.receive_some(&riders, dest, why, t);
        };
        // not through after all so the car goes back onto the road it came by
        self.st.cars_crossed -= 1;
        let spec = VehicleSpec {
            uid: self.st.roles.len() as u64,
            class: VehicleClass::Car,
            pcu: Model::car_pcu(),
            dest: Dest::Portal(next),
            compliant: self.follows_news(h, car),
        };
        let v = self.traffic.add_vehicle(spec, edge, m.net.edges[edge.idx()].cells - 1);
        self.st.roles.push(Role::Household { house: h, car });
        for p in riders {
            self.set_state(p, PersonState::Transferring, why, t);
            let x = &mut self.st.persons[p as usize];
            (x.crossed_ms, x.vehicle) = (None, Some(v.0));
            self.set_state(p, PersonState::Traveling, Reason::Reroute, t);
        }
    }

    fn follows_news(&self, h: u32, car: u32) -> bool {
        let id = self.model.sc.household[h as usize].id.as_str();
        draw_unit(self.st.seed, Process::RouteCompliance, entity_key(id), u64::from(car)) < self.model.sc.routing.compliance
    }

    /// nearest exit whose site has room now for the whole car
    /// and has not turned it away before
    fn other_site(
        &mut self,
        h: u32,
        car: u32,
        riders: &[u32],
        t: i64,
        cost: impl Fn(&mut Traffic, bool, u32) -> Option<i64>,
    ) -> Option<u32> {
        let m = self.model.clone();
        let zone = m.sites[m.house_building[h as usize] as usize].zone as usize;
        let (need, compliant) = (self.kinds(riders), self.follows_news(h, car));
        let mut best = None;
        for &p in &m.zone_portals[zone] {
            let d = m.portal_dest[p as usize];
            if self.st.houses[h as usize].refused.contains(&(car, d))
                || !self.has_room(d, self.st.dests[d as usize].used, need)
                || self.shut_for_good(d, t)
            {
                continue;
            }
            if let Some(ms) = cost(&mut self.traffic, compliant, p)
                && best.is_none_or(|b| (ms, p) < b)
            {
                best = Some((ms, p));
            }
        }
        best.map(|b| b.1)
    }

    /// sites say how many people they have taken
    /// drivers who follow the news may be heading for one shut for good or without room for them
    /// those turn towards another while they still can
    fn announce_places(&mut self, now: i64) {
        let m = self.model.clone();
        for (a, d) in self.st.announced.iter_mut().zip(&self.st.dests) {
            *a = d.used;
        }
        let limited: Vec<bool> = (0..m.sc.destination.len())
            .map(|d| !m.sc.destination[d].capacity_by_type.is_empty() || self.shut_for_good(d as u32, now))
            .collect();
        if !limited.contains(&true) {
            return;
        }
        for v in 0..self.st.roles.len() {
            let x = &self.traffic.st.vehicles[v];
            let (Dest::Portal(p), true, true) = (x.spec.dest, x.active, x.spec.compliant) else { continue };
            let Role::Household { house, car } = self.st.roles[v] else { continue };
            let d = m.portal_dest[p as usize];
            if !limited[d as usize] {
                continue;
            }
            let riders = self.st.houses[house as usize].cars[car as usize].clone();
            if self.has_room(d, self.st.announced[d as usize], self.kinds(&riders)) && !self.shut_for_good(d, now) {
                continue;
            }
            let ix = VehIx(v as u32);
            if let Some(q) = self.other_site(house, car, &riders, now, |tr, _, p| tr.onward_ms(ix, Dest::Portal(p)))
                && self.traffic.redirect(ix, Dest::Portal(q))
            {
                for r in riders {
                    self.set_state(r, PersonState::Traveling, Reason::Reroute, now);
                }
            }
        }
    }

    /// household cars whose exit is cut off by the closures announced so far
    /// head for the nearest one still in reach: an assigned one if possible and any other one if not
    fn leave_cut_off_exits(&mut self, now: i64) {
        let m = self.model.clone();
        for v in 0..self.st.roles.len() {
            let x = &self.traffic.st.vehicles[v];
            let (dest, true) = (x.spec.dest, x.active) else { continue };
            let Role::Household { house, car } = self.st.roles[v] else { continue };
            let ix = VehIx(v as u32);
            if self.traffic.onward_ms(ix, dest).is_some() {
                continue;
            }
            let riders = self.st.houses[house as usize].cars[car as usize].clone();
            let cost = |tr: &mut Traffic, _: bool, p: u32| tr.onward_ms(ix, Dest::Portal(p));
            let next = self.other_site(house, car, &riders, now, cost).or_else(|| {
                let need = self.kinds(&riders);
                let open = |s: &Self, p: u32| {
                    let d = m.portal_dest[p as usize];
                    s.has_room(d, s.st.announced[d as usize], need) && !s.shut_for_good(d, now)
                };
                let all: Vec<u32> = m.every_portal.iter().copied().filter(|p| open(self, *p)).collect();
                all.into_iter().filter_map(|p| Some((self.traffic.onward_ms(ix, Dest::Portal(p))?, p))).min().map(|x| x.1)
            });
            if next.is_some_and(|p| self.traffic.redirect(ix, Dest::Portal(p))) {
                for r in riders {
                    self.set_state(r, PersonState::Traveling, Reason::Reroute, now);
                }
            }
        }
    }

    pub(crate) fn start_trip(&mut self, v: usize, trip: Trip, now: i64) {
        let m = self.model.clone();
        let req = |id: &str| m.request_ix[id];
        let stops: Vec<StopRt> = trip
            .stops
            .iter()
            .map(|s| StopRt {
                site: m.building_ix[&lco_core::BuildingId::from(s.site.as_str())],
                dest: s.destination.as_ref().map(|d| m.destination_ix[&lco_core::DestinationId::from(d.as_str())]),
                requests: s.requests.iter().map(|r| req(r)).collect(),
            })
            .collect();
        for r in stops.iter().filter(|s| s.dest.is_none()).flat_map(|s| s.requests.clone()) {
            self.note_assigned(r, v, now);
        }
        let van = &mut self.st.vans[v];
        van.crew = Some(m.sc.crew.iter().position(|c| c.id.as_str() == trip.crew).expect("known crew") as u32);
        van.stops = stops;
        van.next = 0;
        van.free_ms = trip.stops.last().map_or(now, |s| s.end_s * 1000);
        van.log = Some(Trip { depart_s: now / 1000, stops: vec![], ..trip });
        self.drive_on(v as u32, now);
    }

    fn drive_on(&mut self, v: u32, t: i64) {
        let m = self.model.clone();
        let vi = v as usize;
        let (site, next) = {
            let x = &self.st.vans[vi];
            (x.site, x.stops.get(x.next as usize).cloned())
        };
        let Some(stop) = next else { return self.end_trip(v, t) };
        self.drive_to(v, site, stop.site, t, &m);
    }

    fn drive_to(&mut self, v: u32, site: u32, to: u32, t: i64, m: &Model) {
        let vi = v as usize;
        self.st.vans[vi].status = VanStatus::Moving;
        if site == to {
            self.st.agenda.insert((t, Action::VanArrive { van: v }));
            return;
        }
        let base = m.fleet.as_ref().expect("fleet");
        if base.fixed {
            let at = |b: u32| base.sites.iter().position(|s| *s == b).expect("listed site");
            match base.problem.drive(vi, at(site), at(to)) {
                Some(s) => {
                    self.st.agenda.insert((t + s * 1000, Action::VanArrive { van: v }));
                }
                None => self.strand(v, t),
            }
            return;
        }
        let (a, b) = (&m.sites[site as usize], &m.sites[to as usize]);
        let x = &m.sc.vehicle[vi];
        let dest = Dest::Site { edge: b.edge, cell: b.cell };
        if self.traffic.route_ms(true, x.class, a.edge, dest).is_none() {
            return self.strand(v, t);
        }
        let pcu = MilliPcu::from_pcu(x.pcu).expect("validated");
        let spec = VehicleSpec { uid: self.st.roles.len() as u64, class: x.class, pcu, dest, compliant: true };
        let ix = self.traffic.add_vehicle(spec, a.edge, a.cell);
        self.st.roles.push(Role::Fleet { van: v });
        self.st.vans[vi].vehicle = Some(ix.0);
        for p in self.st.vans[vi].aboard.clone() {
            self.st.persons[p as usize].vehicle = Some(ix.0);
        }
    }

    /// no legal way on
    /// requests not yet picked up go back to the pool and riders stay aboard
    fn strand(&mut self, v: u32, t: i64) {
        self.release_requests(v);
        for p in self.st.vans[v as usize].aboard.clone() {
            self.set_state(p, self.st.persons[p as usize].state, Reason::NoRoute, t);
        }
        if self.st.vans[v as usize].aboard.is_empty() {
            self.end_trip(v, t);
        } else {
            let retry = t + self.model.sc.routing.update_s * 1000;
            self.st.vans[v as usize].status = VanStatus::Serving;
            self.st.agenda.insert((retry, Action::VanDone { van: v }));
        }
    }

    fn release_requests(&mut self, v: u32) {
        for r in 0..self.st.requests.len() {
            if self.st.requests[r] == RequestRt::Assigned(v) {
                self.reopen(r);
            }
        }
        let van = &mut self.st.vans[v as usize];
        let n = van.next as usize;
        let mut k = 0;
        van.stops.retain(|s| {
            k += 1;
            k <= n || s.dest.is_some()
        });
    }

    fn end_trip(&mut self, v: u32, t: i64) {
        let van = &mut self.st.vans[v as usize];
        van.status = VanStatus::Idle;
        van.stops.clear();
        van.next = 0;
        van.free_ms = t;
        if let Some(l) = van.log.take().filter(|l| !l.stops.is_empty()) {
            self.st.trips.push(l);
        }
        self.st.plan_dirty = true;
        self.st.agenda.insert((t, Action::Replan));
    }

    pub(crate) fn send_home(&mut self, idle: &[usize], now: i64) {
        let m = self.model.clone();
        if !m.sc.dispatch.return_to_depot {
            return;
        }
        for &v in idle {
            let home = m.building_ix[&m.sc.vehicle[v].depot];
            let site = self.st.vans[v].site;
            if site != home && self.st.vans[v].crew.is_some() {
                self.drive_to(v as u32, site, home, now, &m);
            }
        }
    }

    fn van_arrive(&mut self, v: u32, t: i64) {
        let m = self.model.clone();
        let vi = v as usize;
        let Some(stop) = self.st.vans[vi].stops.get(self.st.vans[vi].next as usize).cloned() else {
            self.st.vans[vi].site = m.building_ix[&m.sc.vehicle[vi].depot];
            return self.end_trip(v, t);
        };
        self.st.vans[vi].site = stop.site;
        self.st.vans[vi].status = VanStatus::Serving;
        let start = match stop.dest {
            None => stop.requests.iter().map(|r| m.sc.request[*r as usize].earliest_s * 1000).max().unwrap_or(t).max(t),
            Some(d) => {
                let dur = self.unload_ms(v, &stop);
                let bays = &self.st.dests[d as usize].bays_until_ms;
                let from = bays.iter().copied().min().unwrap_or(t).max(t);
                let open = &m.sc.destination[d as usize].open_intervals;
                let start = if open.is_empty() {
                    Some(from)
                } else {
                    open.iter().map(|&[a, b]| (from.max(a * 1000), b * 1000)).filter(|(s, b)| s < b && s + dur <= *b).map(|(s, _)| s).min()
                };
                let Some(start) = start else {
                    // doors never open again for long enough
                    // go on to another site if there is one
                    for p in self.st.vans[vi].aboard.clone() {
                        self.set_state(p, PersonState::Traveling, Reason::DestinationClosed, t);
                    }
                    self.hand_over(v, d, &stop.requests, t, Some(Reason::DestinationClosed));
                    return self.next_stop(v, t);
                };
                if let Some(b) = self.st.dests[d as usize].bays_until_ms.iter_mut().min() {
                    *b = start + dur;
                }
                start
            }
        };
        if let Some(l) = &mut self.st.vans[vi].log {
            l.stops.push(Stop {
                kind: if stop.dest.is_some() { StopKind::Dropoff } else { StopKind::Pickup },
                site: m.sc.building[stop.site as usize].id.0.clone(),
                destination: stop.dest.map(|d| m.sc.destination[d as usize].id.0.clone()),
                requests: vec![],
                arrive_s: (t + 999) / 1000,
                start_s: (start + 999) / 1000,
                end_s: (start + 999) / 1000,
            });
        }
        self.st.agenda.insert((start, Action::VanServe { van: v }));
    }

    fn unload_ms(&self, v: u32, s: &StopRt) -> i64 {
        s.requests
            .iter()
            .filter(|r| self.st.requests[**r as usize] == RequestRt::Aboard(v))
            .map(|r| self.model.sc.request[*r as usize].unload_s * 1000)
            .max()
            .unwrap_or(0)
    }

    /// doors open and people start boarding or unloading
    fn van_serve(&mut self, v: u32, t: i64) {
        let m = self.model.clone();
        let vi = v as usize;
        let stop = self.st.vans[vi].stops[self.st.vans[vi].next as usize].clone();
        let mut served = vec![];
        let dur = if stop.dest.is_none() {
            let mut dur = 0;
            for &r in &stop.requests {
                let q = &m.sc.request[r as usize];
                if q.latest_board_s.is_some_and(|l| t > l * 1000) {
                    self.reopen(r as usize);
                    continue;
                }
                dur = dur.max(q.board_s * 1000);
                served.push(r);
            }
            if !served.is_empty() {
                let booked = served.clone();
                served.extend(self.walk_ons(vi, &stop, &booked, dur, t));
            }
            for &r in &served {
                self.st.requests[r as usize] = RequestRt::Aboard(v);
                self.st.ledger[r as usize].boarded_ms = Some(t);
                for &p in &m.request_people[r as usize] {
                    self.st.vans[vi].aboard.push(p);
                    self.set_state(p, PersonState::Boarding, Reason::Boarded, t);
                }
            }
            dur
        } else {
            served.extend(stop.requests.iter().filter(|r| self.st.requests[**r as usize] == RequestRt::Aboard(v)));
            for p in served.iter().flat_map(|r| &m.request_people[*r as usize]) {
                self.set_state(*p, PersonState::Unloading, Reason::ArrivedAtSite, t);
            }
            self.unload_ms(v, &stop)
        };
        if let Some(s) = self.st.vans[vi].log.as_mut().and_then(|l| l.stops.last_mut()) {
            s.requests = served.iter().map(|r| m.sc.request[*r as usize].id.0.clone()).collect();
            s.end_s = (t + dur + 999) / 1000;
        }
        self.st.agenda.insert((t + dur, Action::VanDone { van: v }));
    }

    fn van_done(&mut self, v: u32, t: i64) {
        let vi = v as usize;
        let stop = self.st.vans[vi].stops.get(self.st.vans[vi].next as usize).cloned();
        let served_here = stop.as_ref().is_some_and(|s| s.site == self.st.vans[vi].site);
        if let Some(stop) = stop.filter(|_| served_here) {
            match stop.dest {
                None => {
                    for p in self.st.vans[vi].aboard.clone() {
                        if self.st.persons[p as usize].state == PersonState::Boarding {
                            self.st.persons[p as usize].departed_ms = Some(t);
                            self.set_state(p, PersonState::Traveling, Reason::Departed, t);
                        }
                    }
                }
                Some(d) => {
                    self.hand_over(v, d, &stop.requests, t, None);
                }
            }
            return self.next_stop(v, t);
        }
        self.drive_on(v, t);
    }

    /// this stop is done so go on
    /// the trip ends if nobody is aboard or still to be collected
    fn next_stop(&mut self, v: u32, t: i64) {
        let vi = v as usize;
        self.st.vans[vi].next += 1;
        let next = self.st.vans[vi].next as usize;
        let more = self.st.vans[vi].stops[next..].iter().any(|s| s.dest.is_none());
        if self.st.vans[vi].aboard.is_empty() && !more {
            return self.end_trip(v, t);
        }
        self.drive_on(v, t);
    }

    /// the site takes each party or turns it away
    /// a party turned away stays aboard and goes on to another of its eligible sites if a road leads there
    /// otherwise it is left unresolved here
    fn hand_over(&mut self, v: u32, d: u32, requests: &[u32], t: i64, shut: Option<Reason>) {
        let m = self.model.clone();
        let vi = v as usize;
        let here = self.st.vans[vi].site;

        let mut onward: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for &r in requests {
            if self.st.requests[r as usize] != RequestRt::Aboard(v) {
                continue;
            }
            let party = m.request_people[r as usize].clone();
            let need = self.kinds(&party);
            let why = match publish_open(&m.sc.destination[d as usize].open_intervals, t) {
                _ if shut.is_some() => shut,
                Some(s) if s <= t && self.has_room(d, self.st.dests[d as usize].used, need) => None,
                Some(_) => Some(Reason::DestinationFull),
                None => Some(Reason::DestinationClosed),
            };
            let mut next = None;
            if why.is_some() {
                self.st.vans[vi].refused.push((r, d));
                for e in &m.sc.request[r as usize].eligible_destinations {
                    let x = m.destination_ix[e];
                    let Some(site) = &m.sc.destination[x as usize].site else { continue };
                    let used = self.promised(x);
                    if self.st.vans[vi].refused.contains(&(r, x)) || !self.has_room(x, used, need) || self.shut_for_good(x, t) {
                        continue;
                    }
                    if let Some(s) = self.fleet_seconds(vi, here, m.building_ix[site])
                        && next.is_none_or(|n| (s, x) < n)
                    {
                        next = Some((s, x));
                    }
                }
            }
            if let Some((_, x)) = next {
                for &p in &party {
                    self.set_state(p, PersonState::Unloading, why.expect("turned away"), t);
                    self.set_state(p, PersonState::Traveling, Reason::Reroute, t);
                }
                onward.entry(x).or_default().push(r);
                continue;
            }
            self.st.vans[vi].aboard.retain(|p| !party.contains(p));
            for &p in &party {
                self.st.persons[p as usize].vehicle = None;
            }
            match why {
                None => {
                    for p in party {
                        self.receive(p, d, t);
                    }
                    self.st.ledger[r as usize].delivered_ms = Some(t);
                }
                Some(why) => self.receive_some(&party, d, why, t),
            }
            self.st.requests[r as usize] = RequestRt::Done;
        }

        let at = self.st.vans[vi].next as usize + 1;
        for (dest, requests) in onward {
            let site = m.building_ix[m.sc.destination[dest as usize].site.as_ref().expect("has a site")];
            self.st.vans[vi].stops.insert(at, StopRt { site, dest: Some(dest), requests });
        }
    }

    fn fleet_seconds(&mut self, v: usize, a: u32, b: u32) -> Option<i64> {
        let m = self.model.clone();
        let base = m.fleet.as_ref()?;
        if base.fixed {
            let at = |b: u32| base.sites.iter().position(|s| *s == b);
            return base.problem.drive(v, at(a)?, at(b)?);
        }
        self.road_seconds(a, b, m.sc.vehicle[v].class)
    }

    /// everybody not accepted becomes explicitly unresolved with the best-supported reason
    fn finish(&mut self, end: i64) {
        let m = self.model.clone();
        self.st.at_horizon = self.standings();
        let holds = if self.st.counts[PersonState::Traveling as usize] > 0 { self.traffic.holds() } else { vec![] };
        for p in 0..self.st.persons.len() {
            if !m.at_risk[p] {
                continue;
            }
            let x = &self.st.persons[p];
            let pending = m.person_request[p].is_some_and(|r| self.st.requests[r as usize] == RequestRt::Pending);
            let house = &self.st.houses[m.person_house[p] as usize];
            let reason = match x.state {
                PersonState::Accepted | PersonState::Unresolved => continue,
                PersonState::AtOrigin => {
                    if m.sc.household[m.person_house[p] as usize].policy == HouseholdPolicy::Remain {
                        Reason::ChoseToRemain
                    } else if house.ready && pending {
                        Reason::HorizonReached
                    } else if house.ready {
                        Reason::NoRideAvailable
                    } else if house.ready_ms.is_some() {
                        Reason::HorizonReached
                    } else if house.informed_ms.is_none() {
                        Reason::NeverInformed
                    } else if house.stayed {
                        Reason::DecidedToStay
                    } else {
                        Reason::CueNotUnderstood
                    }
                }
                PersonState::Waiting if x.reason == Reason::Ready => Reason::NoRideAvailable,
                PersonState::Waiting => x.reason,
                PersonState::Traveling | PersonState::Transferring if matches!(x.reason, Reason::DestinationClosed | Reason::NoRoute) => {
                    x.reason
                }
                // each of these is a finding about this vehicle at the end and not a guess from the total
                PersonState::Traveling => match x.vehicle.and_then(|v| holds.get(v as usize)) {
                    Some(Hold::Ring) => Reason::Gridlock,
                    Some(Hold::NoPath) => Reason::NoRoute,
                    Some(Hold::Closed) => Reason::RoadBlocked,
                    Some(Hold::Free) | None => Reason::HorizonReached,
                },
                _ => Reason::HorizonReached,
            };
            self.set_state(p as u32, PersonState::Unresolved, reason, end);
        }

        for v in 0..self.st.vans.len() {
            if let Some(l) = self.st.vans[v].log.take().filter(|l| !l.stops.is_empty()) {
                self.st.trips.push(l);
            }
        }
        self.st.trips.sort_by(|a, b| (a.depart_s, &a.vehicle).cmp(&(b.depart_s, &b.vehicle)));
        self.st.finished = true;
    }

    pub fn check_invariants(&self) -> Result<()> {
        let bad = |m: String| Err(LcoError::invariant(m));
        self.traffic.check_invariants()?;
        let m = &self.model;
        let mut counts = [0u32; 8];
        let mut seated = vec![0u32; self.st.persons.len()];
        for (v, x) in self.traffic.st.vehicles.iter().enumerate() {
            if x.active {
                for p in self.riders(v as u32) {
                    seated[p as usize] += 1;
                }
            }
        }
        for (i, van) in self.st.vans.iter().enumerate() {
            if van.vehicle.is_none() {
                for p in &van.aboard {
                    seated[*p as usize] += 1;
                }
            }
            let (s, w) = van.aboard.iter().fold((0, 0), |a, p| match m.sc.person[*p as usize].assistance {
                Assistance::Wheelchair => (a.0, a.1 + 1),
                _ => (a.0 + 1, a.1),
            });
            if !m.sc.vehicle[i].seat_layouts.iter().any(|l| s <= l.seats && w <= l.wheelchairs) {
                return bad(format!("{} carries {s}+{w} people, more than any layout", m.sc.vehicle[i].id));
            }
            if van.crew.is_some() && self.st.vans[..i].iter().any(|o| o.crew == van.crew) {
                return bad(format!("driver of {} is also driving another vehicle", m.sc.vehicle[i].id));
            }
        }
        for (p, x) in self.st.persons.iter().enumerate() {
            if !m.at_risk[p] {
                continue;
            }
            counts[x.state as usize] += 1;
            if seated[p] > 1 {
                return bad(format!("{} sits in {} vehicles", m.sc.person[p].id, seated[p]));
            }
            if x.state == PersonState::Traveling && seated[p] != 1 {
                return bad(format!("{} travels without a vehicle", m.sc.person[p].id));
            }
            if (x.state == PersonState::Accepted) != x.accepted_ms.is_some() {
                return bad(format!("{} acceptance time disagrees with state", m.sc.person[p].id));
            }
        }
        if counts != self.st.counts {
            return bad(format!("state counts {:?} but people are {counts:?}", self.st.counts));
        }
        for (d, x) in self.st.dests.iter().enumerate() {
            let n = self.st.persons.iter().filter(|p| p.destination == Some(d as u32)).count() as u32;
            if n != x.used.iter().sum::<u32>() {
                return bad(format!("destination {} counts disagree", m.sc.destination[d].id));
            }
        }
        Ok(())
    }
}

pub fn state_name(s: PersonState) -> &'static str {
    match s {
        PersonState::AtOrigin => "at_origin",
        PersonState::Waiting => "waiting",
        PersonState::Boarding => "boarding",
        PersonState::Traveling => "traveling",
        PersonState::Transferring => "transferring",
        PersonState::Unloading => "unloading",
        PersonState::Accepted => "accepted",
        PersonState::Unresolved => "unresolved",
    }
}

/// rebuild the final state of every person from the log alone
/// fails if a transition does not start where the previous one ended
pub fn replay_events(events: &[Event]) -> Result<BTreeMap<String, PersonState>> {
    let mut at: BTreeMap<String, PersonState> = BTreeMap::new();
    let mut last = None;
    for e in events {
        if last.is_some_and(|l| e.seq <= l) {
            return Err(LcoError::corrupt(format!("event {} is out of sequence", e.seq)));
        }
        last = Some(e.seq);
        if e.kind != SubjectKind::Person {
            continue;
        }
        let to = PersonState::ALL.into_iter().find(|s| state_name(*s) == e.to);
        let to = to.ok_or_else(|| LcoError::corrupt(format!("unknown state {:?}", e.to)))?;
        let was = at.insert(e.subject.clone(), to);
        if was.map_or("", state_name) != e.from {
            return Err(LcoError::corrupt(format!("{} was {was:?}, event {} says {:?}", e.subject, e.seq, e.from)));
        }
    }
    Ok(at)
}
