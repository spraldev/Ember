//! small deterministic statistics shared by experiments

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// quantile with linear interpolation instead of nearest rank
/// None when empty
pub fn quantile(values: &[f64], p: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    let h = (v.len() - 1) as f64 * p.clamp(0.0, 1.0);
    let (lo, hi) = (h.floor() as usize, h.ceil() as usize);
    Some(v[lo] + (v[hi] - v[lo]) * (h - lo as f64))
}
pub fn mean(values: &[f64]) -> Option<f64> {
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
}

/// standard error of the mean or None below two samples
pub fn std_error(values: &[f64]) -> Option<f64> {
    let m = mean(values)?;
    let n = values.len() as f64;
    (values.len() > 1).then(|| (values.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (n - 1.0) / n).sqrt())
}

/// 97.5% point of student's t distribution
/// exact at one and two degrees of freedom and within 0.2% from three on
/// hill's expansion around the normal quantile with small cases from a table
fn t975(df: usize) -> f64 {
    const SMALL: [f64; 10] = [12.7062, 4.302_65, 3.182_45, 2.776_45, 2.570_58, 2.446_91, 2.364_62, 2.306_00, 2.262_16, 2.228_14];
    if let Some(t) = SMALL.get(df.wrapping_sub(1)) {
        return *t;
    }
    let (z, n) = (1.959_963_984_540_054_f64, df as f64);
    let (z3, z5, z7) = (z.powi(3), z.powi(5), z.powi(7));
    z + (z3 + z) / (4.0 * n)
        + (5.0 * z5 + 16.0 * z3 + 3.0 * z) / (96.0 * n * n)
        + (3.0 * z7 + 19.0 * z5 + 17.0 * z3 - 15.0 * z) / (384.0 * n.powi(3))
}

/// 95% confidence interval of the mean or None below two samples
/// assumes independent draws and a roughly normal mean
/// says how well the mean is known and not how far single values spread
pub fn mean95(values: &[f64]) -> Option<Interval> {
    let (m, e) = (mean(values)?, std_error(values)?);
    let h = t975(values.len() - 1) * e;
    Some(Interval { low: m - h, high: m + h })
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
pub struct Interval {
    pub low: f64,
    pub high: f64,
}

/// 95% wilson score interval or None when there were no trials
pub fn wilson95(successes: u64, trials: u64) -> Option<Interval> {
    if trials == 0 {
        return None;
    }
    let (z, n) = (1.959_963_984_540_054_f64, trials as f64);
    let p = successes as f64 / n;
    let d = 1.0 + z * z / n;
    let c = (p + z * z / (2.0 * n)) / d;
    let h = z * (p * (1.0 - p) / n + z * z / (4.0 * n * n)).sqrt() / d;
    // the bound is exactly 0 or 1 at the extremes and rounding must not hide that
    Some(Interval {
        low: if successes == 0 { 0.0 } else { (c - h).max(0.0) },
        high: if successes == trials { 1.0 } else { (c + h).min(1.0) },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn t12_24_wilson_interval_finite_for_zero_successes() {
        let i = wilson95(0, 100).unwrap();
        assert_eq!(i.low, 0.0);
        assert!((i.high - 0.03699).abs() < 1e-4, "{}", i.high);
        assert!(wilson95(0, 0).is_none());
    }
    #[test]
    fn the_interval_of_a_mean_is_wide_for_few_values() {
        let four = [3.0, 7.0, 4.0, 6.0];
        let (m, e) = (mean(&four).unwrap(), std_error(&four).unwrap());
        let i = mean95(&four).unwrap();
        assert!(((i.high - m) / e - 3.18245).abs() < 1e-9 && ((m - i.low) / e - 3.18245).abs() < 1e-9);
        assert!(mean95(&[1.0]).is_none() && mean95(&[]).is_none());
        assert_eq!(mean95(&[2.0, 2.0]), Some(Interval { low: 2.0, high: 2.0 }));
        for (df, t) in [(1, 12.706), (3, 3.182), (10, 2.228), (11, 2.201), (20, 2.086), (39, 2.023), (120, 1.980)] {
            assert!((t975(df) - t).abs() < 0.0015, "{df}: {}", t975(df));
        }
    }
    #[test]
    fn quantiles_interpolate() {
        assert_eq!(quantile(&[4.0, 1.0, 3.0, 2.0], 0.5), Some(2.5));
        assert_eq!(quantile(&[], 0.5), None);
    }
}
