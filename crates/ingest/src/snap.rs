//! attach buildings to the nearest legal road without crossing a barrier

use lco_core::scenario::Edge;
use std::collections::HashMap;

type P = [f64; 2];

#[derive(Debug, Clone, PartialEq)]
pub enum Snap {
    To {
        edge: usize,
        offset_m: f64,
        distance_m: f64,
    },
    /// roads are near but every straight path to one crosses a barrier
    Barrier,
    TooFar,
}

const GRID_M: f64 = 100.0;

struct Grid {
    rows: Vec<(usize, P, P, f64)>,
    cells: HashMap<(i64, i64), Vec<u32>>,
}
impl Grid {
    fn new(rows: Vec<(usize, P, P, f64)>) -> Self {
        let mut cells: HashMap<(i64, i64), Vec<u32>> = HashMap::new();
        for (i, (_, a, b, _)) in rows.iter().enumerate() {
            let c = |v: f64| (v / GRID_M).floor() as i64;
            for x in c(a[0].min(b[0]))..=c(a[0].max(b[0])) {
                for y in c(a[1].min(b[1]))..=c(a[1].max(b[1])) {
                    cells.entry((x, y)).or_default().push(i as u32);
                }
            }
        }
        Self { rows, cells }
    }
    fn near(&self, p: P, r: f64) -> Vec<u32> {
        let c = |v: f64| (v / GRID_M).floor() as i64;
        let mut out = vec![];
        for x in c(p[0] - r)..=c(p[0] + r) {
            for y in c(p[1] - r)..=c(p[1] + r) {
                out.extend(self.cells.get(&(x, y)).into_iter().flatten().copied());
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

pub struct Snapper {
    roads: Grid,
    barriers: Grid,
}

fn foot(p: P, a: P, b: P) -> (P, f64) {
    let d = [b[0] - a[0], b[1] - a[1]];
    let l2 = d[0] * d[0] + d[1] * d[1];
    let t = if l2 > 0.0 { (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l2).clamp(0.0, 1.0) } else { 0.0 };
    ([a[0] + t * d[0], a[1] + t * d[1]], t)
}

impl Snapper {
    /// lines[i] is the drawn line of edges[i]
    /// usable picks the edges a driveway may join
    pub fn new(edges: &[Edge], lines: &[Vec<P>], usable: impl Fn(usize) -> bool, barriers: &[Vec<P>]) -> Self {
        let mut rows = vec![];
        for i in (0..edges.len()).filter(|i| usable(*i)) {
            let mut at = 0.0;
            for w in lines[i].windows(2) {
                rows.push((i, w[0], w[1], at));
                at += (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
            }
        }
        let bars = barriers.iter().flat_map(|l| l.windows(2).map(|w| (0, w[0], w[1], 0.0))).collect();
        Self { roads: Grid::new(rows), barriers: Grid::new(bars) }
    }

    pub fn snap(&self, p: P, radius_m: f64) -> Snap {
        let mut found: Vec<(f64, usize, f64, P)> = self
            .roads
            .near(p, radius_m)
            .into_iter()
            .filter_map(|k| {
                let (edge, a, b, at) = self.roads.rows[k as usize];
                let (q, t) = foot(p, a, b);
                let d = (q[0] - p[0]).hypot(q[1] - p[1]);
                (d <= radius_m).then(|| (d, edge, at + t * (b[0] - a[0]).hypot(b[1] - a[1]), q))
            })
            .collect();
        // both directions of a street are equally near so the lower index wins
        found.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.total_cmp(&y.2)));
        if found.is_empty() {
            return Snap::TooFar;
        }

        for (distance_m, edge, offset_m, q) in found {
            let mid = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0];
            let crossed = self.barriers.near(mid, distance_m / 2.0 + 1.0).into_iter().any(|k| {
                let (_, a, b, _) = self.barriers.rows[k as usize];
                crosses(p, q, a, b)
            });
            if !crossed {
                return Snap::To { edge, offset_m, distance_m };
            }
        }
        Snap::Barrier
    }
}

/// proper crossings only
/// ending on the line does not count
fn crosses(p: P, q: P, a: P, b: P) -> bool {
    let s = |o: P, u: P, v: P| (u[0] - o[0]) * (v[1] - o[1]) - (u[1] - o[1]) * (v[0] - o[0]);
    let (d1, d2, d3, d4) = (s(a, b, p), s(a, b, q), s(p, q, a), s(p, q, b));
    d1 * d2 < -1e-6 && d3 * d4 < 0.0
}
