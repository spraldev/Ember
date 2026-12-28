//! deterministic shortest paths over legal turns

use crate::net::Network;
use lco_core::EdgeIx;
use lco_core::scenario::VehicleClass;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

pub const UNREACHABLE: i64 = i64::MAX / 4;

/// traversal cost of every edge as known at one moment
/// UNREACHABLE means known closed
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Weights {
    pub ms: Vec<i64>,
}
impl Weights {
    pub fn free_flow(net: &Network) -> Self {
        Self { ms: net.edges.iter().map(|e| e.free_ms).collect() }
    }
}

#[derive(Debug, Clone)]
pub struct Tree {
    pub target: EdgeIx,
    pub cost: Vec<i64>,
    pub next: Vec<u32>,
}
pub const NO_STATE: u32 = u32::MAX;

impl Tree {
    /// partial_ms is the cost of the target edge itself up to the stop point
    /// ties go to the lowest state index which follows edge id order
    pub fn build(net: &Network, w: &Weights, class: VehicleClass, target: EdgeIx, partial_ms: i64) -> Self {
        let n = net.states.len();
        let usable = |e: EdgeIx| net.edges[e.idx()].class_mask & class.bit() != 0 && w.ms[e.idx()] < UNREACHABLE;
        let mut cost = vec![UNREACHABLE; n];
        let mut heap = BinaryHeap::new();
        if usable(target) {
            for &s in &net.edge_states[target.idx()] {
                cost[s as usize] = partial_ms;
                heap.push(Reverse((partial_ms, s)));
            }
        }
        while let Some(Reverse((c, s))) = heap.pop() {
            if c > cost[s as usize] {
                continue;
            }
            for &p in &net.pred[s as usize] {
                let e = net.states[p as usize].edge;
                if !usable(e) {
                    continue;
                }
                let nc = c + w.ms[e.idx()];
                if nc < cost[p as usize] {
                    cost[p as usize] = nc;
                    heap.push(Reverse((nc, p)));
                }
            }
        }

        let next = net
            .states
            .iter()
            .map(|st| {
                st.succ.iter().map(|&(s, _)| (cost[s as usize], s)).filter(|&(c, _)| c < UNREACHABLE).min().map_or(NO_STATE, |(_, s)| s)
            })
            .collect();
        Self { target, cost, next }
    }

    pub fn path(&self, net: &Network, mut s: u32) -> Option<Vec<EdgeIx>> {
        if self.cost[s as usize] >= UNREACHABLE {
            return None;
        }
        let mut out = vec![net.states[s as usize].edge];
        while net.states[s as usize].edge != self.target {
            s = self.next[s as usize];
            if s == NO_STATE || out.len() > net.states.len() {
                return None;
            }
            out.push(net.states[s as usize].edge);
        }
        Some(out)
    }
}
