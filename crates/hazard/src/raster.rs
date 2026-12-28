//! experimental surface spread by minimum travel time on an eight-neighbour raster
//!
//! spread directions are quantised to 45 degrees so isotropic fire grows as an octagon
//! that makes it up to 8.2% late between axes
//! not an operational forecast

use lco_core::rng::{Process, draw_unit};
use lco_core::{LcoError, Result};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// conditions over the whole raster from start_s until the next epoch
#[derive(Debug, Clone, Copy)]
pub struct Weather {
    pub start_s: f64,
    pub wind_mps: f64,
    /// where the wind comes from in degrees clockwise from north
    /// this is the meteorological convention
    pub wind_from_deg: f64,
    pub moisture: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct SpreadParams {
    /// rate gain per m/s of wind component along the spread direction
    pub wind_gain: f64,
    /// rate gain per unit of uphill gradient
    pub slope_gain: f64,
    pub extinction: f64,
    /// upper limit on any directional rate
    pub max_mps: f64,
}
impl Default for SpreadParams {
    fn default() -> Self {
        Self { wind_gain: 0.0, slope_gain: 0.0, extinction: 0.3, max_mps: 10.0 }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Spotting {
    pub seed: u64,
    pub probability: f64,
    pub max_distance_m: f64,
    /// smallest launch-to-ignition delay which must be positive
    pub min_delay_s: f64,
    pub max_delay_s: f64,
}

#[derive(Debug, Clone)]
pub struct Raster {
    pub cols: usize,
    pub rows: usize,
    pub cell_m: f64,
    /// rate per cell in m/s when dry and windless and flat with 0 for a barrier
    pub base_mps: Vec<f64>,
    /// row 0 is the northern edge
    pub elevation_m: Vec<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub from: usize,
    pub to: usize,
    pub launch_s: f64,
    pub ignite_s: f64,
}

#[derive(Debug, Clone)]
pub struct Spread {
    /// arrival in seconds or infinite where fire never arrives
    pub arrival_s: Vec<f64>,
    pub spots: Vec<Spot>,
}

pub fn wind_to(from_deg: f64) -> [f64; 2] {
    let r = from_deg.to_radians();
    [-r.sin(), -r.cos()]
}

impl Raster {
    pub fn uniform(cols: usize, rows: usize, cell_m: f64, rate: f64) -> Self {
        Self { cols, rows, cell_m, base_mps: vec![rate; cols * rows], elevation_m: vec![0.0; cols * rows] }
    }

    fn rate(&self, a: usize, b: usize, dir: [f64; 2], dist: f64, w: &Weather, p: &SpreadParams) -> f64 {
        // the slower fuel governs so a barrier on either side stops the front
        let base = self.base_mps[a].min(self.base_mps[b]);
        if base <= 0.0 {
            return 0.0;
        }
        let damp = (1.0 - w.moisture / p.extinction).clamp(0.0, 1.0);
        let to = wind_to(w.wind_from_deg);
        let along = w.wind_mps * (dir[0] * to[0] + dir[1] * to[1]);
        let climb = (self.elevation_m[b] - self.elevation_m[a]) / dist;
        let gain = (1.0 + p.wind_gain * along) * (1.0 + p.slope_gain * climb);
        (base * damp * gain.max(0.0)).min(p.max_mps)
    }

    /// clock time once dist is covered from t with rates integrated across weather epochs
    fn cross(&self, t: f64, dist: f64, weather: &[Weather], rate: impl Fn(&Weather) -> f64) -> f64 {
        let (mut now, mut left) = (t, dist);
        let mut k = weather.iter().rposition(|w| w.start_s <= t).unwrap_or(0);
        loop {
            let r = rate(&weather[k]);
            let end = weather.get(k + 1).map_or(f64::INFINITY, |w| w.start_s);
            if r > 0.0 && now + left / r <= end {
                return now + left / r;
            }
            if end.is_infinite() {
                return f64::INFINITY;
            }
            left -= r * (end - now);
            now = end;
            k += 1;
        }
    }

    pub fn spread(
        &self,
        ignitions: &[(usize, f64)],
        weather: &[Weather],
        p: &SpreadParams,
        spotting: Option<&Spotting>,
        horizon_s: f64,
    ) -> Result<Spread> {
        let n = self.cols * self.rows;
        let ok = self.base_mps.len() == n
            && self.elevation_m.len() == n
            && self.cell_m > 0.0
            && self.base_mps.iter().all(|r| r.is_finite() && *r >= 0.0)
            && ignitions.iter().all(|i| i.0 < n && i.1 >= 0.0);
        if !ok || weather.is_empty() || !weather.windows(2).all(|w| w[0].start_s < w[1].start_s) {
            return Err(LcoError::invalid("raster: bad dimensions, rates, ignitions or weather order"));
        }
        if let Some(s) = spotting
            && (s.min_delay_s <= 0.0 || s.max_delay_s < s.min_delay_s || !(0.0..=1.0).contains(&s.probability))
        {
            return Err(LcoError::invalid("spotting needs a positive delay and a probability in [0, 1]"));
        }
        #[derive(PartialEq, PartialOrd)]
        struct T(f64);
        impl Eq for T {}
        #[allow(clippy::derive_ord_xor_partial_ord)]
        impl Ord for T {
            fn cmp(&self, o: &Self) -> std::cmp::Ordering {
                self.0.total_cmp(&o.0)
            }
        }

        let mut arrival = vec![f64::INFINITY; n];
        let mut done = vec![false; n];
        let mut spots = vec![];
        let mut heap = BinaryHeap::new();
        for &(c, t) in ignitions {
            if t < arrival[c] {
                arrival[c] = t;
                heap.push(Reverse((T(t), c)));
            }
        }
        while let Some(Reverse((T(t), c))) = heap.pop() {
            if done[c] || t > horizon_s {
                continue;
            }
            done[c] = true;
            let (x, y) = ((c % self.cols) as i64, (c / self.cols) as i64);
            let cell = |x: i64, y: i64| {
                (x >= 0 && y >= 0 && x < self.cols as i64 && y < self.rows as i64).then(|| y as usize * self.cols + x as usize)
            };
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
                let Some(b) = cell(x + dx, y + dy) else { continue };
                if done[b] {
                    continue;
                }
                let diagonal = dx != 0 && dy != 0;
                if diagonal {
                    // no cutting between two cells that touch only at a corner
                    let side = |c: Option<usize>| c.is_some_and(|c| self.base_mps[c] > 0.0);
                    if !side(cell(x + dx, y)) || !side(cell(x, y + dy)) {
                        continue;
                    }
                }
                let dist = self.cell_m * if diagonal { std::f64::consts::SQRT_2 } else { 1.0 };
                let u = dist / self.cell_m;
                let dir = [dx as f64 / u, -dy as f64 / u];
                let a = self.cross(t, dist, weather, |w| self.rate(c, b, dir, dist, w, p));
                if a < arrival[b] {
                    arrival[b] = a;
                    heap.push(Reverse((T(a), b)));
                }
            }
            if let Some(s) = spotting {
                let u = |i| draw_unit(s.seed, Process::Spotting, c as u64, i);
                if u(0) < s.probability {
                    let w = weather.iter().rfind(|w| w.start_s <= t).unwrap_or(&weather[0]);
                    let to = wind_to(w.wind_from_deg);
                    let d = u(1) * s.max_distance_m / self.cell_m;
                    let b = cell(x + (to[0] * d).round() as i64, y - (to[1] * d).round() as i64);
                    let ignite = t + s.min_delay_s + u(2) * (s.max_delay_s - s.min_delay_s);
                    if let Some(b) = b
                        && b != c
                        && self.base_mps[b] > 0.0
                        && ignite < arrival[b]
                    {
                        arrival[b] = ignite;
                        heap.push(Reverse((T(ignite), b)));
                        spots.push(Spot { from: c, to: b, launch_s: t, ignite_s: ignite });
                    }
                }
            }
        }

        for (a, d) in arrival.iter_mut().zip(&done) {
            if !d {
                *a = f64::INFINITY;
            }
        }
        Ok(Spread { arrival_s: arrival, spots })
    }
}
