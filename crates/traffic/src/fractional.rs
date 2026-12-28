//! textbook fractional ctm on a line of cells
//! used to quantify the discrete kernel's quantisation error
//! the test oracle in tests/ is a separate implementation

use crate::ctm::{receiving, sending};

#[derive(Debug, Clone)]
pub struct FractionalRoad {
    pub n: Vec<f64>,
    pub k: f64,
    pub q: f64,
    pub courant_v: f64,
    pub courant_w: f64,
    pub backlog: f64,
    pub discharged: f64,
    pub entered: f64,
    /// sink capacity per step and infinite when unrestricted
    pub sink: f64,
}

impl FractionalRoad {
    pub fn new(n: Vec<f64>, k: f64, q: f64, courant_v: f64, courant_w: f64) -> Self {
        Self { n, k, q, courant_v, courant_w, backlog: 0.0, discharged: 0.0, entered: 0.0, sink: f64::INFINITY }
    }
    /// advance one step and return the transfers
    /// one per interior interface and then the sink
    pub fn step(&mut self) -> Vec<f64> {
        let m = self.n.len();
        let s = |i: usize| sending(self.n[i], self.courant_v, self.q);
        let r = |i: usize| receiving(self.n[i], self.k, self.courant_w, self.q);
        let inflow = self.backlog.min(r(0));
        let mut f: Vec<f64> = (0..m - 1).map(|i| s(i).min(r(i + 1))).collect();
        f.push(s(m - 1).min(self.sink));

        for i in 0..m {
            let from_up = if i == 0 { inflow } else { f[i - 1] };
            self.n[i] += from_up - f[i];
        }
        self.backlog -= inflow;
        self.entered += inflow;
        self.discharged += f[m - 1];
        f
    }
    pub fn mass(&self) -> f64 {
        self.n.iter().sum::<f64>() + self.backlog + self.discharged
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn t05_23_fractional_reference_conserves_mass() {
        let mut r = FractionalRoad::new(vec![10.0, 19.0, 0.0], 20.0, 3.0, 1.0, 0.25);
        r.backlog = 50.0;
        let m0 = r.mass();
        for _ in 0..500 {
            r.step();
            assert!((r.mass() - m0).abs() < 1e-9);
            assert!(r.n.iter().all(|n| (0.0..=20.0).contains(n)));
        }
        assert!((r.discharged - m0).abs() < 1e-6);
    }
}
