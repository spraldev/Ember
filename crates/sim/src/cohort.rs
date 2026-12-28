//! map the fixed cohort of a scenario into the time-expanded relaxation of lco-bounds
//!
//! every simulated trajectory must fit
//! releases round down and deadlines up while travel rounds down and service up
//! anything that cannot be mapped safely is an error and not an approximation

use crate::model::Model;
use lco_core::scenario::*;
use lco_core::{LcoError, Result};
use lco_people::cues::departing_cars;
use std::collections::BTreeMap;

/// largest burst in pcu that a cell or portal can release beyond its rate
/// one saved vehicle plus one undelayed vehicle passing on credit
const BURST_PCU: f64 = 3.0;

pub fn cohort_problem(m: &Model, step_s: i64, deadline_s: i64) -> Result<CutProblem> {
    if step_s <= 0 || deadline_s < 0 {
        return Err(LcoError::invalid("bound: step must be positive and the deadline non-negative"));
    }
    let sc = &m.sc;
    if !sc.contraflow.is_empty() {
        return Err(LcoError::invalid("bound: contraflow is outside the certified scope"));
    }
    let step_ms = step_s * 1000;
    let node = |n: &lco_core::NodeId| format!("node:{n}");
    let gate = |e: &lco_core::EdgeId| format!("gate:{e}");
    let portal_on = |e: &lco_core::EdgeId| sc.portal.iter().find(|p| &p.edge == e);
    let end_of = |e: &Edge| if portal_on(&e.id).is_some() { gate(&e.id) } else { node(&e.to) };

    // a road shorter than one step would need an instantaneous arc
    // merging its two ends instead drops its length and capacity
    // which can only help the relaxed cohort
    let mut alias: BTreeMap<String, String> = BTreeMap::new();
    fn root(alias: &BTreeMap<String, String>, x: &str) -> String {
        let mut x = x.to_string();
        while let Some(y) = alias.get(&x) {
            x = y.clone();
        }
        x
    }
    for (e, er) in m.net.edges.iter().enumerate() {
        if er.free_ms < step_ms {
            let (a, b) = (root(&alias, &node(&sc.edge[e].from)), root(&alias, &end_of(&sc.edge[e])));
            if a != b {
                alias.insert(a, b);
            }
        }
    }

    let mut supply: BTreeMap<(String, u32), u64> = BTreeMap::new();
    for (h, house) in sc.household.iter().enumerate() {
        let cars = u64::from(departing_cars(house, house.drivers)).min(m.members[h].len() as u64);
        if cars == 0 {
            continue;
        }
        let Some(ready) = house.ready_s else {
            return Err(LcoError::invalid(format!("bound: household {} has no fixed ready_s", house.id)));
        };
        let site = &m.sites[m.house_building[h] as usize];
        let t = (ready + sc.zone[site.zone as usize].release_offset_s) / step_s;
        let t = u32::try_from(t).map_err(|_| LcoError::overflow("release tick"))?;
        *supply.entry((root(&alias, &end_of(&sc.edge[site.edge.idx()])), t)).or_default() += cars;
    }

    let burst = |pcu_s: f64| (pcu_s * step_s as f64 + BURST_PCU).ceil() as u64;
    let mut arcs = vec![];
    for (e, er) in m.net.edges.iter().enumerate() {
        let id = &sc.edge[e].id;
        let (from, to) = (root(&alias, &node(&sc.edge[e].from)), root(&alias, &end_of(&sc.edge[e])));
        if from != to && er.free_ms >= step_ms {
            let q = er.slots().map(|s| m.net.slots[s].q_mpcu_h).max().unwrap_or(0) as f64 / 3.6e6;
            arcs.push(CutArc {
                id: id.0.clone(),
                from,
                to,
                transit_ticks: u32::try_from(er.free_ms / step_ms).map_err(|_| LcoError::overflow("transit"))?,
                capacity_per_tick: burst(q * f64::from(er.groups.max(1))),
            });
        }
        if let Some(p) = portal_on(id) {
            arcs.push(CutArc {
                id: format!("portal:{}", p.id),
                from: root(&alias, &gate(id)),
                to: "outside".into(),
                transit_ticks: 1,
                capacity_per_tick: burst(p.service_pcu_h / 3600.0),
            });
        }
    }
    // every path crosses exactly one portal arc
    // so one extra tick there and one extra tick at the deadline cancel
    let last = (deadline_s + step_s - 1) / step_s + 1;
    Ok(CutProblem {
        sources: supply.into_iter().map(|((node, release_tick), vehicles)| CutSource { node, release_tick, vehicles }).collect(),
        arcs,
        sinks: vec![CutSink { node: "outside".into(), capacity: None }],
        deadline_tick: u32::try_from(last).map_err(|_| LcoError::overflow("deadline"))?,
    })
}
