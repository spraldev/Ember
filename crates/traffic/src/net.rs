//! compiled road network
//! holds cells and lane groups plus movements and the legal turn graph

use lco_core::scenario::*;
use lco_core::units::{MilliPcu, Mm};
use lco_core::{EdgeId, EdgeIx, LcoError, NodeIx, Result};
use std::collections::{BTreeMap, HashMap};

/// memory bound
/// a network that would need more traffic cells is refused before they are allocated
pub const MAX_CELLS: usize = 20_000_000;

#[derive(Debug, Clone, Copy)]
pub struct NetOptions {
    /// target free-flow traversal of one cell
    /// at least one saturation headway so service quantisation does not slow isolated vehicles
    pub cell_s: f64,
}
impl Default for NetOptions {
    fn default() -> Self {
        Self { cell_s: 4.0 }
    }
}

/// storage unit holding one fifo queue
/// interior cells have one slot and an edge's last cell has one per lane group
#[derive(Debug, Clone)]
pub struct Slot {
    pub edge: EdgeIx,
    pub cell: u32,
    pub length: Mm,
    pub storage: MilliPcu,
    pub traverse_ms: i64,
    /// capacity in milli-pcu per hour
    pub q_mpcu_h: i64,
    /// backward wave speed kept whole so its ratio to the cell length stays rational
    /// receiving service per step = free * wave_um_s * dt / length
    pub wave_um_s: i64,
    pub last: bool,
}

#[derive(Debug, Clone)]
pub struct EdgeRt {
    pub id: EdgeId,
    pub from: NodeIx,
    pub to: NodeIx,
    pub length: Mm,
    pub lanes: u32,
    pub v_mps: f64,
    pub class_mask: u8,
    /// first slot of the edge
    /// slots first..first+cells-1 are interior and the lane groups follow
    pub first_slot: u32,
    pub cells: u32,
    pub groups: u32,
    pub free_ms: i64,
    pub short_connector: bool,
}
impl EdgeRt {
    pub fn slots(&self) -> std::ops::Range<usize> {
        self.first_slot as usize..(self.first_slot + self.cells - 1 + self.groups) as usize
    }
    pub fn cell_of_offset(&self, offset_m: f64) -> u32 {
        let f = (offset_m / self.length.m()).clamp(0.0, 1.0);
        ((f * f64::from(self.cells)) as u32).min(self.cells - 1)
    }
}

#[derive(Debug, Clone)]
pub struct MovementRt {
    pub from: EdgeIx,
    pub to: EdgeIx,
    pub group: u32,
    pub phase: Option<u32>,
    pub weight_milli: i64,
}

#[derive(Debug, Clone)]
pub struct TurnState {
    pub edge: EdgeIx,
    history: u32,
    pub succ: Vec<(u32, u32)>,
}

#[derive(Debug, Clone)]
pub struct SignalRt {
    pub cycle_ms: i64,
    pub offset_ms: i64,
    pub lost_ms: i64,
    /// phase with its start and end
    pub green: Vec<(u32, i64, i64)>,
}
impl SignalRt {
    pub fn is_green(&self, phase: u32, now_ms: i64) -> bool {
        let t = (now_ms - self.offset_ms).rem_euclid(self.cycle_ms);
        self.green.iter().any(|&(p, a, b)| p == phase && a + self.lost_ms <= t && t < b)
    }
}

/// physical facts about compilation that a reader must be able to audit
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NetAudit {
    pub cells: usize,
    pub short_connectors: usize,
    pub short_connector_delay_ms: i64,
    /// slots whose geometric storage could not hold one vehicle
    pub storage_floors: usize,
    pub storage_added_mpcu: i64,
    pub lane_km: f64,
}

#[derive(Debug, Clone)]
pub struct Network {
    pub dt_ms: i64,
    pub node_ids: Vec<lco_core::NodeId>,
    pub edges: Vec<EdgeRt>,
    pub slots: Vec<Slot>,
    pub movements: Vec<MovementRt>,
    pub states: Vec<TurnState>,
    pub pred: Vec<Vec<u32>>,
    /// states belonging to each edge
    /// the first has empty history
    pub edge_states: Vec<Vec<u32>>,
    pub signals: Vec<Option<SignalRt>>,
    /// shared junction capacity in milli-pcu per hour
    pub junction_q: Vec<Option<i64>>,
    pub in_edges: Vec<Vec<EdgeIx>>,
    pub out_edges: Vec<Vec<EdgeIx>>,
    pub audit: NetAudit,
    edge_ix: HashMap<EdgeId, EdgeIx>,
}

struct BanTrie {
    next: Vec<BTreeMap<u32, u32>>,
    fail: Vec<u32>,
    dead: Vec<bool>,
}
impl BanTrie {
    fn new(seqs: &[Vec<u32>]) -> Self {
        let mut t = Self { next: vec![BTreeMap::new()], fail: vec![0], dead: vec![false] };
        for s in seqs {
            let mut at = 0usize;
            for &e in s {
                at = match t.next[at].get(&e) {
                    Some(&n) => n as usize,
                    None => {
                        let n = t.next.len();
                        t.next.push(BTreeMap::new());
                        t.fail.push(0);
                        t.dead.push(false);
                        t.next[at].insert(e, n as u32);
                        n
                    }
                };
            }
            t.dead[at] = true;
        }

        let mut queue: std::collections::VecDeque<u32> = t.next[0].values().copied().collect();
        while let Some(n) = queue.pop_front() {
            for (e, c) in t.next[n as usize].clone() {
                let f = t.go(t.fail[n as usize], e);
                t.fail[c as usize] = f;
                t.dead[c as usize] |= t.dead[f as usize];
                queue.push_back(c);
            }
        }
        t
    }
    fn go(&self, mut at: u32, e: u32) -> u32 {
        loop {
            if let Some(&n) = self.next[at as usize].get(&e) {
                return n;
            }
            if at == 0 {
                return 0;
            }
            at = self.fail[at as usize];
        }
    }
}

impl Network {
    pub fn edge(&self, id: &EdgeId) -> Result<EdgeIx> {
        self.edge_ix.get(id).copied().ok_or_else(|| LcoError::not_found(format!("edge {id}")))
    }

    pub fn compile(sc: &Scenario, opt: NetOptions) -> Result<Self> {
        let dt_ms = sc.run.tick_ms;
        let node_ix: HashMap<_, _> = sc.node.iter().enumerate().map(|(i, n)| (n.id.clone(), NodeIx::from_usize(i))).collect();
        let edge_ix: HashMap<_, _> = sc.edge.iter().enumerate().map(|(i, e)| (e.id.clone(), EdgeIx::from_usize(i))).collect();
        let node = |id| node_ix.get(id).copied().ok_or_else(|| LcoError::not_found(format!("node {id}")));
        let nn = sc.node.len();
        let mut in_edges = vec![vec![]; nn];
        let mut out_edges = vec![vec![]; nn];
        for (i, e) in sc.edge.iter().enumerate() {
            in_edges[node(&e.to)?.idx()].push(EdgeIx::from_usize(i));
            out_edges[node(&e.from)?.idx()].push(EdgeIx::from_usize(i));
        }

        // every legal turn counts unless an explicit row overrides it
        let explicit: HashMap<(u32, u32), &Movement> =
            sc.movement.iter().map(|m| ((edge_ix[&m.from_edge].0, edge_ix[&m.to_edge].0), m)).collect();
        let mut movements: Vec<MovementRt> = vec![];
        let mut mov_ix: HashMap<(u32, u32), u32> = HashMap::new();
        let mut edge_groups: Vec<Vec<(u32, Option<i64>)>> = vec![];
        for (i, e) in sc.edge.iter().enumerate() {
            let mut groups: Vec<(u32, Option<i64>)> = vec![(e.lanes, None)];
            let outs = &out_edges[node(&e.to)?.idx()];
            let is_uturn = |o: &EdgeIx| sc.edge[o.idx()].to == e.from;
            let dead_end = outs.iter().all(is_uturn);
            for o in outs {
                let m = explicit.get(&(i as u32, o.0)).copied();
                if m.is_some_and(|m| m.restriction == Restriction::Prohibited) || (m.is_none() && is_uturn(o) && !dead_end) {
                    continue;
                }
                let group = match m.and_then(|m| m.dedicated_lanes) {
                    Some(l) => {
                        if l == 0 || l >= groups[0].0 {
                            return Err(LcoError::invalid(format!("edge {}: dedicated lanes must leave at least one shared lane", e.id)));
                        }
                        groups[0].0 -= l;
                        groups.push((l, m.and_then(|m| m.saturation_pcu_h).map(|q| (q * 1000.0).round() as i64)));
                        groups.len() as u32 - 1
                    }
                    None => 0,
                };
                mov_ix.insert((i as u32, o.0), movements.len() as u32);
                movements.push(MovementRt {
                    from: EdgeIx::from_usize(i),
                    to: *o,
                    group,
                    phase: m.and_then(|m| m.phase),
                    weight_milli: m.map_or(1000, |m| ((m.weight * 1000.0).round() as i64).max(1)),
                });
            }
            edge_groups.push(groups);
        }

        let mut audit = NetAudit::default();
        let mut slots = vec![];
        let mut edges = vec![];
        for (i, e) in sc.edge.iter().enumerate() {
            let length = Mm::from_m(e.length_m)?;
            let free_ms_exact = e.length_m / e.v_mps * 1000.0;
            let target_ms = (opt.cell_s * 1000.0).max(dt_ms as f64);
            let mut cells = ((free_ms_exact / target_ms + 1e-9).floor() as u32).max(1);
            // one more thing: the backward wave has to satisfy cfl too
            cells = cells.min(((e.length_m / (e.w_mps * dt_ms as f64 / 1000.0) + 1e-9).floor() as u32).max(1));
            if slots.len() + cells as usize > MAX_CELLS {
                return Err(LcoError::budget(format!("edge {}: the network needs more than {MAX_CELLS} cells", e.id)));
            }
            let short = free_ms_exact < dt_ms as f64 - 1e-6;
            let first_slot = slots.len() as u32;
            let cell_len = Mm((length.0 / i64::from(cells)).max(1));
            let traverse_ms = ((free_ms_exact / f64::from(cells)).round() as i64).max(dt_ms);
            let floor_pcu = MilliPcu(if e.classes.contains(&VehicleClass::Bus) { 2000 } else { 1000 });
            let groups = &edge_groups[i];
            let mut push = |cell: u32, lanes: u32, q: Option<i64>, last: bool| -> Result<()> {
                let geometric = MilliPcu::from_pcu(e.jam_pcu_per_m_lane * f64::from(lanes) * cell_len.m())?;
                // a connector crossed in under two ticks must still pass its capacity
                // that takes two ticks of flow (occupy then clear) plus the vehicle being admitted
                let q_step = MilliPcu((e.q_pcu_h_lane * f64::from(lanes) * dt_ms as f64 / 3600.0) as i64);
                let pass = if free_ms_exact < 2.0 * dt_ms as f64 { 2 * q_step.0 + 1000 } else { 0 };
                let one_vehicle = lanes == 1 && geometric >= floor_pcu;
                let storage = geometric.max(floor_pcu).max(MilliPcu(if one_vehicle { 0 } else { pass }));
                if storage > geometric {
                    audit.storage_floors += 1;
                    audit.storage_added_mpcu += storage.0 - geometric.0;
                }
                slots.push(Slot {
                    edge: EdgeIx::from_usize(i),
                    cell,
                    length: cell_len,
                    storage,
                    traverse_ms,
                    q_mpcu_h: q.unwrap_or((e.q_pcu_h_lane * f64::from(lanes) * 1000.0).round() as i64),
                    wave_um_s: (e.w_mps * 1.0e6).round() as i64,
                    last,
                });
                Ok(())
            };
            for c in 0..cells - 1 {
                push(c, e.lanes, None, false)?;
            }
            for &(l, q) in groups {
                push(cells - 1, l, q, true)?;
            }
            let free_ms = traverse_ms * i64::from(cells);
            if short {
                audit.short_connectors += 1;
                audit.short_connector_delay_ms += free_ms - free_ms_exact.round() as i64;
            }
            audit.lane_km += e.length_m * f64::from(e.lanes) / 1000.0;
            edges.push(EdgeRt {
                id: e.id.clone(),
                from: node(&e.from)?,
                to: node(&e.to)?,
                length,
                lanes: e.lanes,
                v_mps: e.v_mps,
                class_mask: e.classes.iter().fold(0, |m, c| m | c.bit()),
                first_slot,
                cells,
                groups: groups.len() as u32,
                free_ms,
                short_connector: short,
            });
        }
        audit.cells = edges.iter().map(|e| e.cells as usize).sum();

        let seqs: Vec<Vec<u32>> = sc.turn_ban.iter().map(|b| b.edges.iter().map(|e| edge_ix[e].0).collect()).collect();
        let trie = BanTrie::new(&seqs);
        let mut states: Vec<TurnState> = vec![];
        let mut state_ix: HashMap<(u32, u32), u32> = HashMap::new();
        let mut edge_states = vec![vec![]; edges.len()];
        for i in 0..edges.len() as u32 {
            let h = trie.go(0, i);
            state_ix.insert((i, h), i);
            edge_states[i as usize].push(i);
            states.push(TurnState { edge: EdgeIx(i), history: h, succ: vec![] });
        }

        let mut at = 0;
        while at < states.len() {
            let (e, h) = (states[at].edge, states[at].history);
            let mut succ = vec![];
            for o in &out_edges[edges[e.idx()].to.idx()] {
                let Some(&m) = mov_ix.get(&(e.0, o.0)) else { continue };
                let nh = trie.go(h, o.0);
                if trie.dead[nh as usize] {
                    continue;
                }
                let next = states.len() as u32;
                let s = *state_ix.entry((o.0, nh)).or_insert(next);
                if s == next {
                    states.push(TurnState { edge: *o, history: nh, succ: vec![] });
                    edge_states[o.idx()].push(s);
                }
                succ.push((s, m));
            }
            states[at].succ = succ;
            at += 1;
        }
        let mut pred = vec![vec![]; states.len()];
        for (i, s) in states.iter().enumerate() {
            for &(n, _) in &s.succ {
                pred[n as usize].push(i as u32);
            }
        }

        let mut signals = vec![None; nn];
        for s in &sc.signal {
            let ms = |x: f64| (x * 1000.0).round() as i64;
            signals[node(&s.node)?.idx()] = Some(SignalRt {
                cycle_ms: ms(s.cycle_s),
                offset_ms: ms(s.offset_s),
                lost_ms: ms(s.lost_s),
                green: s.green.iter().map(|g| (g.phase, ms(g.start_s), ms(g.end_s))).collect(),
            });
        }
        let mut junction_q = vec![None; nn];
        for j in &sc.junction {
            junction_q[node(&j.node)?.idx()] = Some((j.capacity_pcu_h * 1000.0).round() as i64);
        }

        Ok(Self {
            dt_ms,
            node_ids: sc.node.iter().map(|n| n.id.clone()).collect(),
            edges,
            slots,
            movements,
            states,
            pred,
            edge_states,
            signals,
            junction_q,
            in_edges,
            out_edges,
            audit,
            edge_ix,
        })
    }

    pub fn components(&self) -> Vec<usize> {
        let mut parent: Vec<usize> = (0..self.node_ids.len()).collect();
        fn root(p: &mut [usize], mut i: usize) -> usize {
            while p[i] != i {
                p[i] = p[p[i]];
                i = p[i];
            }
            i
        }
        for e in &self.edges {
            let (a, b) = (root(&mut parent, e.from.idx()), root(&mut parent, e.to.idx()));
            parent[a.max(b)] = a.min(b);
        }
        let mut sizes: BTreeMap<usize, usize> = BTreeMap::new();
        for e in &self.edges {
            *sizes.entry(root(&mut parent, e.from.idx())).or_default() += 1;
        }
        let mut v: Vec<_> = sizes.into_values().collect();
        v.sort_unstable_by(|a, b| b.cmp(a));
        v
    }
}
