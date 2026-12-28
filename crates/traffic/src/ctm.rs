//! cell transmission arithmetic
//! shared by the discrete kernel's validation and the fractional reference road

use lco_core::validate::triangular_capacity_pcu_s;
use lco_core::{LcoError, Result};

/// one homogeneous cell
/// densities and capacities are per lane
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellParams {
    pub length_m: f64,
    pub v_mps: f64,
    pub w_mps: f64,
    pub lanes: f64,
    pub jam_pcu_m: f64,
    pub q_pcu_s: f64,
    pub dt_s: f64,
}

impl CellParams {
    /// enforces max(v, w) * dt <= L with equality allowed
    /// and q <= v * w * k / (v + w)
    pub fn check(&self) -> Result<()> {
        let eps = 1e-9 * self.length_m;
        if self.v_mps * self.dt_s > self.length_m + eps {
            return Err(LcoError::invalid(format!("CFL: v·dt = {} m exceeds cell length {} m", self.v_mps * self.dt_s, self.length_m)));
        }
        if self.w_mps * self.dt_s > self.length_m + eps {
            return Err(LcoError::invalid(format!("CFL: w·dt = {} m exceeds cell length {} m", self.w_mps * self.dt_s, self.length_m)));
        }
        let cap = triangular_capacity_pcu_s(self.v_mps, self.w_mps, self.jam_pcu_m);
        if self.q_pcu_s > cap * (1.0 + 1e-9) {
            return Err(LcoError::invalid(format!("capacity {} exceeds {cap} pcu/s/lane", self.q_pcu_s)));
        }
        Ok(())
    }
    pub fn storage(&self) -> f64 {
        self.jam_pcu_m * self.lanes * self.length_m
    }
    pub fn flow_cap(&self) -> f64 {
        self.q_pcu_s * self.lanes * self.dt_s
    }
    /// v * dt / L
    pub fn courant_v(&self) -> f64 {
        self.v_mps * self.dt_s / self.length_m
    }
    /// w * dt / L
    pub fn courant_w(&self) -> f64 {
        self.w_mps * self.dt_s / self.length_m
    }
}

/// sending flow is min(n, v * dt * n / L, Q)
pub fn sending(n: f64, courant_v: f64, q: f64) -> f64 {
    n.min(courant_v * n).min(q).max(0.0)
}
/// receiving flow is min(max(0, K - n) * w * dt / L, Q)
pub fn receiving(n: f64, k: f64, courant_w: f64, q: f64) -> f64 {
    ((k - n).max(0.0) * courant_w).min(q)
}

#[cfg(test)]
mod tests {
    use super::*;
    // L=100 v=20 w=5 dt=5 K=20 Q=3
    /// v * dt / L for 20 m/s over 5 s and 100 m
    const CV: f64 = 1.0;
    const CW: f64 = 5.0 * 5.0 / 100.0;
    fn sr(n: f64) -> (f64, f64) {
        (sending(n, CV, 3.0), receiving(n, 20.0, CW, 3.0))
    }
    fn cell() -> CellParams {
        CellParams { length_m: 100.0, v_mps: 20.0, w_mps: 5.0, lanes: 1.0, jam_pcu_m: 0.2, q_pcu_s: 0.6, dt_s: 5.0 }
    }

    #[test]
    fn t05_01_empty_cell_sends_nothing() {
        assert_eq!(sr(0.0).0, 0.0);
    }
    #[test]
    fn t05_02_full_cell_receives_nothing() {
        assert_eq!(sr(20.0).1, 0.0);
    }
    #[test]
    fn t05_03_light_cell_s2_r3() {
        assert_eq!(sr(2.0), (2.0, 3.0));
        let c = cell();
        c.check().unwrap();
        assert_eq!((c.storage(), c.flow_cap(), c.courant_v(), c.courant_w()), (20.0, 3.0, CV, CW));
    }
    #[test]
    fn t05_04_dense_cell_s3_r1() {
        assert_eq!(sr(16.0), (3.0, 1.0));
    }
    #[test]
    fn t05_05_nearly_full_cell_r_quarter() {
        assert_eq!(sr(19.0).1, 0.25);
    }
    #[test]
    fn t05_06_over_full_cell_receives_zero() {
        assert_eq!(sr(25.0).1, 0.0);
    }
    #[test]
    fn t05_07_cfl_equality_accepted() {
        assert_eq!(cell().courant_v(), 1.0);
        cell().check().unwrap();
    }
    #[test]
    fn t05_08_v_dt_beyond_cell_rejected() {
        assert!(CellParams { v_mps: 20.1, ..cell() }.check().is_err());
    }
    #[test]
    fn t05_09_w_dt_beyond_cell_rejected() {
        let e = CellParams { v_mps: 1.0, w_mps: 21.0, q_pcu_s: 0.01, ..cell() }.check().unwrap_err();
        assert!(e.message.contains("w·dt"), "{e}");
    }
}
