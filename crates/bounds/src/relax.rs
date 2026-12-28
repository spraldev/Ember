//! time expansion and certificates with their independent checker

use crate::flow::{FlowError, FlowNet, INFINITE};
use lco_core::scenario::{CutArc, CutProblem, CutSink, CutSource};
use lco_core::{LcoError, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Budget {
    pub max_vertices: u64,
    pub max_arcs: u64,
}
impl Default for Budget {
    fn default() -> Self {
        Self { max_vertices: 4_000_000, max_arcs: 16_000_000 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Status {
    /// proven: at least deficit vehicles cannot arrive by the deadline
    CertifiedShortfall { deficit: u64 },
    /// the relaxation admits everyone
    /// this proves nothing about the physical model
    RelaxedPassInconclusive,
    /// no claim is made
    Unverified { reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CutKind {
    Supply,
    Road,
    Wait,
    Exit,
    Destination,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Limiting {
    Supply,
    Road,
    Destination,
    Mixed,
    Disconnected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct CutElement {
    pub kind: CutKind,
    /// id of a source node or road or waiting node or sink node
    pub id: String,
    /// release tick for supply and departure tick for roads and waits while sinks have null
    pub tick: Option<u32>,
    pub capacity: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FlowPath {
    pub vehicles: u64,
    pub moves: Vec<(String, u32)>,
    pub sink: String,
}

/// flow on one expanded arc which is enough to check it again without solving
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ArcFlow {
    pub kind: CutKind,
    pub id: String,
    pub tick: Option<u32>,
    pub flow: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Certificate {
    pub status: Status,
    pub demand: u64,
    pub max_flow: u64,
    pub cut_value: u64,
    pub cut: Vec<CutElement>,
    pub limiting: Limiting,
    pub flow: Vec<ArcFlow>,
    pub paths: Vec<FlowPath>,
    pub vertices: u64,
    pub arcs: u64,
    /// always vehicles because a vehicle deficit never counts people
    pub unit: String,
}

struct Expanded {
    net: FlowNet,
    /// one label per arc in insertion order
    labels: Vec<(CutKind, String, Option<u32>)>,
    s: usize,
    t: usize,
}

fn expand(p: &CutProblem, budget: Budget) -> Result<Expanded> {
    let mut nodes: BTreeSet<&str> = BTreeSet::new();
    nodes.extend(p.sources.iter().map(|s| s.node.as_str()));
    nodes.extend(p.arcs.iter().flat_map(|a| [a.from.as_str(), a.to.as_str()]));
    nodes.extend(p.sinks.iter().map(|s| s.node.as_str()));
    let ix: BTreeMap<&str, usize> = nodes.iter().enumerate().map(|(i, n)| (*n, i)).collect();

    let layers = u64::from(p.deadline_tick) + 1;
    let over = || LcoError::overflow("time-expanded graph size");
    let vertices = (nodes.len() as u64).checked_mul(layers).and_then(|v| v.checked_add(2 + p.sinks.len() as u64)).ok_or_else(over)?;
    let arcs = (nodes.len() as u64 + p.arcs.len() as u64 + p.sinks.len() as u64)
        .checked_mul(layers)
        .and_then(|a| a.checked_add((p.sources.len() + p.sinks.len()) as u64))
        .ok_or_else(over)?;
    if vertices > budget.max_vertices || arcs > budget.max_arcs {
        return Err(LcoError::budget(format!(
            "time expansion needs {vertices} vertices and {arcs} arcs; the budget is {} and {}",
            budget.max_vertices, budget.max_arcs
        )));
    }
    let mut total = 0u64;
    for s in &p.sources {
        total = total.checked_add(s.vehicles).filter(|t| *t < INFINITE).ok_or_else(|| LcoError::overflow("supply"))?;
    }
    let (same_sink, same_arc) = (
        p.sinks.iter().map(|s| &s.node).collect::<BTreeSet<_>>().len() != p.sinks.len(),
        p.arcs.iter().map(|a| &a.id).collect::<BTreeSet<_>>().len() != p.arcs.len(),
    );
    if same_sink || same_arc {
        return Err(LcoError::invalid("duplicate sink node or arc id"));
    }

    let layers = layers as usize;
    let at = |n: usize, t: usize| t * nodes.len() + n;
    let (s, t) = (nodes.len() * layers, nodes.len() * layers + 1);
    let mut e = Expanded { net: FlowNet::new(vertices as usize), labels: vec![], s, t };
    let mut add = |a: usize, b: usize, c: u64, label| -> Result<()> {
        e.net.add(a, b, c).map_err(|x| match x {
            FlowError::Overflow => LcoError::overflow("arc capacity"),
            FlowError::BadVertex => LcoError::invariant("bad vertex"),
        })?;
        e.labels.push(label);
        Ok(())
    };
    for x in &p.sources {
        if x.release_tick <= p.deadline_tick {
            add(s, at(ix[x.node.as_str()], x.release_tick as usize), x.vehicles, (CutKind::Supply, x.node.clone(), Some(x.release_tick)))?;
        }
    }
    for (n, i) in &ix {
        for k in 0..layers - 1 {
            add(at(*i, k), at(*i, k + 1), INFINITE, (CutKind::Wait, (*n).to_string(), Some(k as u32)))?;
        }
    }
    for a in &p.arcs {
        let d = a.transit_ticks as usize;
        for k in 0..layers.saturating_sub(d) {
            add(
                at(ix[a.from.as_str()], k),
                at(ix[a.to.as_str()], k + d),
                a.capacity_per_tick,
                (CutKind::Road, a.id.clone(), Some(k as u32)),
            )?;
        }
    }
    for (j, x) in p.sinks.iter().enumerate() {
        // one gate per sink so a cumulative capacity is counted once and not once per tick
        let gate = t + 1 + j;
        for k in 0..layers {
            add(at(ix[x.node.as_str()], k), gate, INFINITE, (CutKind::Exit, x.node.clone(), Some(k as u32)))?;
        }
        add(gate, t, x.capacity.unwrap_or(INFINITE).min(INFINITE), (CutKind::Destination, x.node.clone(), None))?;
    }
    Ok(e)
}

fn demand(p: &CutProblem) -> u64 {
    p.sources.iter().map(|s| s.vehicles).sum()
}

/// solve the relaxation and return a checked certificate
pub fn certify(p: &CutProblem, budget: Budget) -> Result<Certificate> {
    let mut e = expand(p, budget)?;
    let flow = e.net.max_flow(e.s, e.t).map_err(|_| LcoError::overflow("maximum flow"))?;
    let side = e.net.source_side(e.s);
    let mut cut = vec![];
    let mut cut_value = 0u64;
    let mut arc_flow = vec![];
    for (k, (kind, id, tick)) in e.labels.iter().enumerate() {
        let (a, b) = e.net.ends(k);
        if side[a] && !side[b] && e.net.capacity(k) > 0 {
            cut_value = cut_value.checked_add(e.net.capacity(k)).ok_or_else(|| LcoError::overflow("cut"))?;
            cut.push(CutElement { kind: *kind, id: id.clone(), tick: *tick, capacity: e.net.capacity(k) });
        }
        if e.net.flow_on(k) > 0 {
            arc_flow.push(ArcFlow { kind: *kind, id: id.clone(), tick: *tick, flow: e.net.flow_on(k) });
        }
    }
    // supply released after the deadline never entered the graph but is part of the deficit
    let d = demand(p);
    let kinds: BTreeSet<CutKind> = cut.iter().map(|c| c.kind).collect();
    let limiting = match kinds.iter().collect::<Vec<_>>()[..] {
        [] => Limiting::Disconnected,
        [CutKind::Supply] => Limiting::Supply,
        [CutKind::Road] => Limiting::Road,
        [CutKind::Destination] => Limiting::Destination,
        _ => Limiting::Mixed,
    };
    let status = if p.arcs.iter().any(|a| a.transit_ticks == 0) {
        Status::Unverified { reason: "zero-tick arcs: earliest travel time was rounded to nothing".into() }
    } else if flow < d {
        Status::CertifiedShortfall { deficit: d - flow }
    } else {
        Status::RelaxedPassInconclusive
    };

    let mut c = Certificate {
        status,
        demand: d,
        max_flow: flow,
        cut_value,
        cut,
        limiting,
        flow: arc_flow,
        paths: decompose(&e),
        vertices: e.net.vertices() as u64,
        arcs: e.net.arc_count() as u64,
        unit: "vehicles".into(),
    };
    if let Err(x) = verify(p, &c) {
        c.status = Status::Unverified { reason: x.message };
    }
    Ok(c)
}

fn decompose(e: &Expanded) -> Vec<FlowPath> {
    let mut left: Vec<u64> = (0..e.net.arc_count()).map(|k| e.net.flow_on(k)).collect();
    let mut out: Vec<Vec<usize>> = vec![vec![]; e.net.vertices()];
    for k in 0..left.len() {
        if left[k] > 0 {
            out[e.net.ends(k).0].push(k);
        }
    }
    let mut paths: BTreeMap<(Vec<(String, u32)>, String), u64> = BTreeMap::new();
    loop {
        let (mut u, mut path) = (e.s, vec![]);
        while u != e.t {
            while out[u].last().is_some_and(|&k| left[k] == 0) {
                out[u].pop();
            }
            let Some(&k) = out[u].last() else { break };
            path.push(k);
            u = e.net.ends(k).1;
            if path.len() > e.net.vertices() {
                return vec![]; // zero-time cycle and the status already refuses certification
            }
        }
        if path.is_empty() || u != e.t {
            break;
        }
        let f = path.iter().map(|&k| left[k]).min().unwrap_or(0);
        for &k in &path {
            left[k] -= f;
        }
        let moves = path
            .iter()
            .filter(|&&k| e.labels[k].0 == CutKind::Road)
            .map(|&k| (e.labels[k].1.clone(), e.labels[k].2.unwrap_or(0)))
            .collect();
        *paths.entry((moves, e.labels[*path.last().expect("nonempty")].1.clone())).or_default() += f;
    }
    paths.into_iter().map(|((moves, sink), vehicles)| FlowPath { vehicles, moves, sink }).collect()
}

/// check a certificate from the problem statement alone without running the solver
/// rebuilds balances from the claimed arc flows
/// and derives reachability across the claimed cut again
pub fn verify(p: &CutProblem, c: &Certificate) -> Result<()> {
    let bad = |m: &str| Err(LcoError::invariant(format!("certificate rejected: {m}")));
    let end = p.deadline_tick;
    let arc: BTreeMap<&str, &CutArc> = p.arcs.iter().map(|a| (a.id.as_str(), a)).collect();
    let sink: BTreeMap<&str, &CutSink> = p.sinks.iter().map(|s| (s.node.as_str(), s)).collect();
    if c.demand != demand(p) || c.unit != "vehicles" {
        return bad("demand or unit does not match the problem");
    }

    // balance of vehicles present per node and tick from claimed supplies and moves and exits
    let mut net: BTreeMap<(&str, u32), i128> = BTreeMap::new();
    let mut supplied: BTreeMap<(&str, u32), u64> = BTreeMap::new();
    let (mut exits, mut seen) = (BTreeMap::new(), BTreeSet::new());
    let mut delivered: BTreeMap<&str, u64> = BTreeMap::new();
    for f in &c.flow {
        if !seen.insert((f.kind, f.id.as_str(), f.tick)) && f.kind != CutKind::Supply {
            return bad("arc listed twice");
        }
        match (f.kind, f.tick) {
            (CutKind::Supply, Some(t)) => {
                *supplied.entry((&f.id, t)).or_default() += f.flow;
                *net.entry((&f.id, t)).or_default() += i128::from(f.flow);
            }
            (CutKind::Road, Some(t)) => {
                let Some(a) = arc.get(f.id.as_str()) else { return bad("unknown road") };
                if f.flow > a.capacity_per_tick || t + a.transit_ticks > end {
                    return bad("road flow exceeds capacity or the deadline");
                }
                *net.entry((&a.from, t)).or_default() -= i128::from(f.flow);
                *net.entry((&a.to, t + a.transit_ticks)).or_default() += i128::from(f.flow);
            }
            (CutKind::Wait, Some(t)) => {
                *net.entry((&f.id, t)).or_default() -= i128::from(f.flow);
                *net.entry((&f.id, t + 1)).or_default() += i128::from(f.flow);
            }
            (CutKind::Exit, Some(t)) => {
                *net.entry((&f.id, t)).or_default() -= i128::from(f.flow);
                *exits.entry(f.id.as_str()).or_insert(0u64) += f.flow;
            }
            (CutKind::Destination, None) => *delivered.entry(&f.id).or_default() += f.flow,
            _ => return bad("malformed arc"),
        }
    }
    if net.values().any(|v| *v != 0) {
        return bad("flow is not conserved");
    }
    let mut allowed: BTreeMap<(&str, u32), u64> = BTreeMap::new();
    for s in &p.sources {
        *allowed.entry((&s.node, s.release_tick)).or_default() += s.vehicles;
    }
    if supplied.iter().any(|(k, v)| allowed.get(k).is_none_or(|a| v > a)) {
        return bad("more vehicles released than exist");
    }
    if exits != delivered {
        return bad("sink gate is not conserved");
    }
    for (n, f) in &delivered {
        match sink.get(n) {
            Some(s) if s.capacity.is_none_or(|k| *f <= k) => {}
            _ => return bad("destination capacity exceeded"),
        }
    }
    if delivered.values().sum::<u64>() != c.max_flow {
        return bad("delivered vehicles differ from the claimed flow");
    }

    // cut capacities must be the problem's own
    // and removing the cut must disconnect supply
    let mut removed: BTreeSet<(CutKind, &str, Option<u32>)> = BTreeSet::new();
    let mut value = 0u64;
    for x in &c.cut {
        let cap = match (x.kind, x.tick) {
            (CutKind::Supply, Some(t)) => {
                p.sources.iter().filter(|s| s.node == x.id && s.release_tick == t).map(|s| s.vehicles).find(|v| *v == x.capacity)
            }
            (CutKind::Road, Some(t)) => arc.get(x.id.as_str()).filter(|a| t + a.transit_ticks <= end).map(|a| a.capacity_per_tick),
            (CutKind::Destination, None) => sink.get(x.id.as_str()).and_then(|s| s.capacity),
            _ => None,
        };
        if cap != Some(x.capacity) {
            return bad("cut element does not exist or has another capacity");
        }
        if !removed.insert((x.kind, &x.id, x.tick)) && x.kind != CutKind::Supply {
            return bad("cut element counted twice");
        }
        value = value.checked_add(x.capacity).ok_or_else(|| LcoError::overflow("cut"))?;
    }
    if value != c.cut_value || value != c.max_flow {
        return bad("cut capacity differs from the flow");
    }
    let mut reach: BTreeSet<(&str, u32)> = p
        .sources
        .iter()
        .filter(|s| s.vehicles > 0 && s.release_tick <= end)
        .filter(|s| !removed.contains(&(CutKind::Supply, s.node.as_str(), Some(s.release_tick))))
        .map(|s| (s.node.as_str(), s.release_tick))
        .collect();
    let mut stack: Vec<_> = reach.iter().copied().collect();
    while let Some((n, t)) = stack.pop() {
        if let Some(s) = sink.get(n)
            && s.capacity != Some(0)
            && !removed.contains(&(CutKind::Destination, n, None))
        {
            return bad("supply still reaches a sink around the cut");
        }
        let mut go = |x: (&'_ str, u32)| {
            let k = (nodes_ref(p, x.0), x.1);
            if k.1 <= end && reach.insert(k) {
                stack.push(k);
            }
        };
        go((n, t + 1));
        for a in p.arcs.iter().filter(|a| a.from == n && a.capacity_per_tick > 0) {
            if t + a.transit_ticks <= end && !removed.contains(&(CutKind::Road, a.id.as_str(), Some(t))) {
                go((&a.to, t + a.transit_ticks));
            }
        }
    }
    let want = match &c.status {
        Status::CertifiedShortfall { deficit } => c.demand.checked_sub(c.max_flow) == Some(*deficit) && *deficit > 0,
        Status::RelaxedPassInconclusive => c.demand == c.max_flow,
        Status::Unverified { .. } => true,
    };
    if !want {
        return bad("status does not follow from demand and flow");
    }
    Ok(())
}

/// borrow a node name from the problem so reachability keys share its lifetime
fn nodes_ref<'a>(p: &'a CutProblem, n: &str) -> &'a str {
    p.sources
        .iter()
        .map(|s| s.node.as_str())
        .chain(p.arcs.iter().flat_map(|a| [a.from.as_str(), a.to.as_str()]))
        .chain(p.sinks.iter().map(|s| s.node.as_str()))
        .find(|x| *x == n)
        .expect("node of the problem")
}

/// merge factor ticks into one while relaxing in every direction
/// errors if a travel time would vanish
/// because zero-step arcs can carry flow through closed periods
pub fn coarsen(p: &CutProblem, factor: u32) -> Result<CutProblem> {
    if factor == 0 {
        return Err(LcoError::invalid("coarsening factor 0"));
    }
    if let Some(a) = p.arcs.iter().find(|a| a.transit_ticks < factor) {
        return Err(LcoError::invalid(format!("coarsening by {factor} would make {} instantaneous; certification disabled", a.id)));
    }
    Ok(CutProblem {
        sources: p.sources.iter().map(|s| CutSource { release_tick: s.release_tick / factor, ..s.clone() }).collect(),
        arcs: p
            .arcs
            .iter()
            .map(|a| {
                Ok(CutArc {
                    transit_ticks: a.transit_ticks / factor,
                    capacity_per_tick: a
                        .capacity_per_tick
                        .checked_mul(u64::from(factor))
                        .ok_or_else(|| LcoError::overflow("coarse capacity"))?,
                    ..a.clone()
                })
            })
            .collect::<Result<_>>()?,
        sinks: p.sinks.clone(),
        deadline_tick: p.deadline_tick.div_ceil(factor),
    })
}

/// people who provably cannot arrive if every alternative mode is inside the relaxation
/// vehicles alone never justify a person count
pub fn person_shortfall(people: u64, max_flow: u64, max_occupants: u64, all_modes_included: bool) -> Option<u64> {
    all_modes_included.then(|| people.saturating_sub(max_flow.saturating_mul(max_occupants)))
}

/// largest uniform release delay the relaxation still passes and the first certified failure
/// with waiting allowed any schedule after a later release also works after an earlier one
/// so feasible delays are nested and this is valid
pub fn latest_release(p: &CutProblem, budget: Budget) -> Result<(Option<u32>, Option<u32>)> {
    let passes = |d: u32| -> Result<bool> {
        let mut q = p.clone();
        for s in &mut q.sources {
            s.release_tick = s.release_tick.checked_add(d).ok_or_else(|| LcoError::overflow("release"))?;
        }
        Ok(certify(&q, budget)?.max_flow == demand(p))
    };
    if !passes(0)? {
        return Ok((None, Some(0)));
    }
    let (mut lo, mut hi) = (0, p.deadline_tick + 1);
    if demand(p) == 0 || passes(hi)? {
        return Ok((Some(p.deadline_tick), None));
    }

    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if passes(mid)? { lo = mid } else { hi = mid }
    }
    Ok((Some(lo), Some(hi)))
}
