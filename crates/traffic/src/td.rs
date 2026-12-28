//! time-dependent shortest paths on small abstract graphs
//!
//! [fifo_dijkstra] refuses arrival functions that can overtake
//! [time_expanded] handles those by enumerating integer departure times where waiting is legal

use lco_core::{LcoError, Result};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

#[derive(Debug, Clone)]
pub struct TdArc {
    pub from: usize,
    pub to: usize,
    /// [start, end) then the travel time
    /// outside every interval the arc is closed
    pub profile: Vec<(i64, i64, i64)>,
}

#[derive(Debug, Clone)]
pub struct TdGraph {
    pub nodes: usize,
    pub arcs: Vec<TdArc>,
    pub may_wait: Vec<bool>,
}

impl TdArc {
    fn travel(&self, t: i64) -> Option<i64> {
        self.profile.iter().find(|&&(a, b, _)| a <= t && t < b).map(|&(_, _, d)| d)
    }
}

impl TdGraph {
    pub fn check(&self) -> Result<()> {
        if self.arcs.iter().any(|a| a.profile.iter().any(|&(_, _, d)| d < 0)) {
            return Err(LcoError::invalid("negative travel cost"));
        }
        if self.arcs.iter().any(|a| a.from >= self.nodes || a.to >= self.nodes) || self.may_wait.len() != self.nodes {
            return Err(LcoError::invalid("arc or waiting table does not match node count"));
        }
        Ok(())
    }

    /// earliest arrival when waiting at the tail is allowed until an interval opens
    /// fifo holds exactly when departing later never arrives earlier
    fn is_fifo(&self) -> bool {
        self.arcs.iter().all(|a| {
            let mut p = a.profile.clone();
            p.sort_unstable();
            // travel is constant within an interval so only boundaries can overtake
            p.windows(2).all(|w| w[0].1 - 1 + w[0].2 <= w[1].0 + w[1].2)
        })
    }

    pub fn fifo_dijkstra(&self, src: usize, dst: usize, depart: i64) -> Result<Option<i64>> {
        self.check()?;
        if !self.is_fifo() {
            return Err(LcoError::invalid("arrival function is not FIFO; use the time-expanded solver"));
        }
        let mut best = vec![i64::MAX; self.nodes];
        best[src] = depart;
        let mut h = BinaryHeap::from([Reverse((depart, src))]);
        while let Some(Reverse((t, u))) = h.pop() {
            if u == dst {
                return Ok(Some(t));
            }
            if t > best[u] {
                continue;
            }
            for a in self.arcs.iter().filter(|a| a.from == u) {
                let leave = if self.may_wait[u] {
                    a.profile.iter().filter(|p| p.1 > t).map(|p| (p.0.max(t), p.2)).min_by_key(|&(s, d)| s + d)
                } else {
                    a.travel(t).map(|d| (t, d))
                };
                if let Some((s, d)) = leave
                    && s + d < best[a.to]
                {
                    best[a.to] = s + d;
                    h.push(Reverse((s + d, a.to)));
                }
            }
        }
        Ok(None)
    }

    /// exact earliest arrival by explicit time expansion up to horizon
    /// zero-time arcs are followed within a layer
    pub fn time_expanded(&self, src: usize, dst: usize, depart: i64, horizon: i64) -> Result<Option<i64>> {
        self.check()?;
        if horizon - depart > 1_000_000 {
            return Err(LcoError::budget("time expansion beyond 1e6 layers"));
        }

        let mut layers: BTreeMap<i64, Vec<usize>> = BTreeMap::from([(depart, vec![src])]);
        while let Some((t, mut stack)) = layers.pop_first() {
            if t > horizon {
                break;
            }
            let mut seen = vec![false; self.nodes];
            while let Some(u) = stack.pop() {
                if std::mem::replace(&mut seen[u], true) {
                    continue;
                }
                if u == dst {
                    return Ok(Some(t));
                }
                for a in self.arcs.iter().filter(|a| a.from == u) {
                    match a.travel(t) {
                        Some(0) => stack.push(a.to),
                        Some(d) => layers.entry(t + d).or_default().push(a.to),
                        None => {}
                    }
                }
                if self.may_wait[u] {
                    layers.entry(t + 1).or_default().push(u);
                }
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn g(profile: Vec<(i64, i64, i64)>, wait: bool) -> TdGraph {
        TdGraph { nodes: 2, arcs: vec![TdArc { from: 0, to: 1, profile }], may_wait: vec![wait, true] }
    }
    const INF: i64 = 1000;

    #[test]
    fn t07_03_source_equals_target_costs_zero() {
        assert_eq!(g(vec![(0, INF, 5)], true).fifo_dijkstra(0, 0, 7).unwrap(), Some(7));
    }
    #[test]
    fn t07_04_negative_cost_rejected() {
        assert!(g(vec![(0, INF, -1)], true).fifo_dijkstra(0, 1, 0).is_err());
        assert!(g(vec![(0, INF, -1)], true).time_expanded(0, 1, 0, 50).is_err());
    }
    #[test]
    fn t07_07_waiting_at_closed_arc_only_where_legal() {
        let p = vec![(10, INF, 5)];
        assert_eq!(g(p.clone(), true).fifo_dijkstra(0, 1, 0).unwrap(), Some(15));
        assert_eq!(g(p.clone(), false).fifo_dijkstra(0, 1, 0).unwrap(), None);
        assert_eq!(g(p.clone(), true).time_expanded(0, 1, 0, 50).unwrap(), Some(15));
        assert_eq!(g(p, false).time_expanded(0, 1, 0, 50).unwrap(), None);
    }
    #[test]
    fn t07_08_known_future_opening_permits_wait() {
        let g = TdGraph {
            nodes: 3,
            arcs: vec![
                TdArc { from: 0, to: 2, profile: vec![(10, INF, 1)] },
                TdArc { from: 0, to: 1, profile: vec![(0, INF, 15)] },
                TdArc { from: 1, to: 2, profile: vec![(0, INF, 15)] },
            ],
            may_wait: vec![true; 3],
        };
        assert_eq!(g.fifo_dijkstra(0, 2, 0).unwrap(), Some(11));
    }
    #[test]
    fn t07_10_non_fifo_arrival_rejected_by_fifo_solver() {
        let e = g(vec![(0, 5, 20), (5, INF, 3)], true).fifo_dijkstra(0, 1, 0).unwrap_err();
        assert!(e.message.contains("not FIFO"));
    }
    #[test]
    fn t07_11_time_expanded_oracle_chooses_later_faster_departure() {
        // leaving at 0 arrives at 20 but waiting until 5 arrives at 8
        assert_eq!(g(vec![(0, 5, 20), (5, INF, 3)], true).time_expanded(0, 1, 0, 50).unwrap(), Some(8));
    }
}
