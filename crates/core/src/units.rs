//! exact unit conversions and fixed-point quantities
//!
//! lengths are integer millimetres and vehicle sizes are integer milli-pcu
//! service credits are integers in units of pcu / 3.6e9
//! so q [mPCU/h] * dt [ms] accrues with no rounding

use crate::{LcoError, Result};
use serde::{Deserialize, Serialize};

pub const METRES_PER_MILE: f64 = 1609.344;
pub const MPS_PER_MPH: f64 = 0.44704;
pub const CREDIT_PER_PCU: i64 = 3_600_000_000;
/// service credit equal to one milli-pcu
pub const CREDIT_PER_MPCU: i64 = 3_600_000;

pub fn miles_to_m(miles: f64) -> f64 {
    miles * METRES_PER_MILE
}
pub fn mph_to_mps(mph: f64) -> f64 {
    mph * MPS_PER_MPH
}
pub fn mps_to_mph(mps: f64) -> f64 {
    mps / MPS_PER_MPH
}
pub fn per_hour_to_per_second(q: f64) -> f64 {
    q / 3600.0
}

/// reject nan and infinities at the boundary so the maths inside can assume finite values
pub fn finite(name: &str, v: f64) -> Result<f64> {
    if v.is_finite() { Ok(v) } else { Err(LcoError::invalid(format!("{name} must be finite, got {v}"))) }
}
pub fn positive(name: &str, v: f64) -> Result<f64> {
    if finite(name, v)? > 0.0 { Ok(v) } else { Err(LcoError::invalid(format!("{name} must be > 0, got {v}"))) }
}
pub fn non_negative(name: &str, v: f64) -> Result<f64> {
    if finite(name, v)? >= 0.0 { Ok(v) } else { Err(LcoError::invalid(format!("{name} must be >= 0, got {v}"))) }
}

/// length in integer millimetres
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
pub struct Mm(pub i64);
impl Mm {
    pub fn from_m(m: f64) -> Result<Self> {
        finite("length", m)?;
        let mm = (m * 1000.0).round();
        if mm.abs() > 9.0e15 {
            return Err(LcoError::overflow(format!("length {m} m")));
        }
        Ok(Self(mm as i64))
    }
    pub fn m(self) -> f64 {
        self.0 as f64 / 1000.0
    }
}

/// vehicle size or storage in thousandths of a passenger-car unit
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
pub struct MilliPcu(pub i64);
impl MilliPcu {
    pub fn from_pcu(p: f64) -> Result<Self> {
        non_negative("pcu", p)?;
        if p > 1.0e12 {
            return Err(LcoError::overflow(format!("{p} pcu")));
        }
        Ok(Self((p * 1000.0).round() as i64))
    }
    pub fn pcu(self) -> f64 {
        self.0 as f64 / 1000.0
    }
    pub fn credit(self) -> Credit {
        Credit(self.0 * CREDIT_PER_MPCU)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
pub struct Credit(pub i64);
impl Credit {
    pub const ZERO: Self = Self(0);
    /// service granted by q_mpcu_h milli-pcu per hour over dt_ms
    pub fn accrue(q_mpcu_h: i64, dt_ms: i64) -> Self {
        Self(q_mpcu_h * dt_ms)
    }
    pub fn from_pcu(p: f64) -> Self {
        Self((p * CREDIT_PER_PCU as f64).round() as i64)
    }
    pub fn pcu(self) -> f64 {
        self.0 as f64 / CREDIT_PER_PCU as f64
    }
}
impl std::ops::Add for Credit {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self(self.0 + o.0)
    }
}
impl std::ops::Sub for Credit {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self(self.0 - o.0)
    }
}

/// part / whole or None when the denominator is empty
pub fn rate(part: u64, whole: u64) -> Option<f64> {
    (whole > 0).then(|| part as f64 / whole as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn t01_01_mile_is_1609_344_m() {
        assert_eq!(miles_to_m(1.0), 1609.344);
        assert_eq!(Mm::from_m(miles_to_m(1.0)).unwrap(), Mm(1_609_344));
    }
    #[test]
    fn t01_02_mph_is_0_44704_mps() {
        assert_eq!(mph_to_mps(1.0), 0.44704);
        assert!((mps_to_mph(mph_to_mps(37.5)) - 37.5).abs() < 1e-12);
    }
    #[test]
    fn t01_03_3600_veh_per_hour_is_one_per_second() {
        assert_eq!(per_hour_to_per_second(3600.0), 1.0);
        assert_eq!(Credit::accrue(3_600_000, 1000), MilliPcu(1000).credit());
    }
    #[test]
    fn t01_10_nan_rejected() {
        assert!(finite("x", f64::NAN).is_err());
        assert!(Mm::from_m(f64::NAN).is_err());
        assert!(MilliPcu::from_pcu(f64::NAN).is_err());
    }
    #[test]
    fn t01_11_infinity_rejected() {
        for v in [f64::INFINITY, f64::NEG_INFINITY] {
            assert!(finite("x", v).is_err());
            assert!(Mm::from_m(v).is_err());
        }
    }
    #[test]
    fn t01_18_empty_demand_yields_null_rate() {
        assert_eq!(rate(0, 0), None);
        assert_eq!(rate(1, 2), Some(0.5));
        assert_eq!(serde_json::to_string(&rate(0, 0)).unwrap(), "null");
    }
}
