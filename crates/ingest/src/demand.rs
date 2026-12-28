//! ordinary traffic from sparse directional counts
//!
//! vehicles are spread over candidate trips so that modelled volumes approach the counted ones
//! the prior changes as little as possible (multiplicative balancing)
//! counts from the incident day must never be passed in

use lco_core::{LcoError, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pattern {
    pub id: String,
    pub prior: f64,
    pub stations: Vec<usize>,
    #[serde(default)]
    pub limits: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fit {
    /// vehicles per hour by pattern
    pub flow: Vec<f64>,
    /// (counted, modelled) by station
    pub stations: Vec<(f64, f64)>,
    pub iterations: u32,
    /// counted stations that no pattern can reach
    pub unreachable: Vec<usize>,
}
impl Fit {
    /// mean of |modelled - counted| / counted over reachable stations
    pub fn mean_relative_error(&self) -> f64 {
        let errors: Vec<f64> = self
            .stations
            .iter()
            .enumerate()
            .filter(|(i, s)| !self.unreachable.contains(i) && s.0 > 0.0)
            .map(|(_, s)| (s.1 - s.0).abs() / s.0)
            .collect();
        if errors.is_empty() { 0.0 } else { errors.iter().sum::<f64>() / errors.len() as f64 }
    }
    /// counted volume at reachable stations over the counted volume at all of them
    pub fn coverage(&self) -> f64 {
        let all: f64 = self.stations.iter().map(|s| s.0).sum();
        let lost: f64 = self.unreachable.iter().map(|i| self.stations[*i].0).sum();
        if all > 0.0 { 1.0 - lost / all } else { 0.0 }
    }
}

/// damped balancing
/// inconsistent counts converge to a compromise and the residuals report it
/// the result exceeds no limit even where a count asks for more
pub fn fit(patterns: &[Pattern], counts: &[f64], limits: &[f64], iterations: u32) -> Result<Fit> {
    if limits.iter().any(|c| c.is_nan() || *c <= 0.0) || patterns.iter().flat_map(|p| &p.limits).any(|l| *l >= limits.len()) {
        return Err(LcoError::invalid("limits must be positive and known"));
    }
    if counts.iter().any(|c| !c.is_finite() || *c < 0.0) || patterns.iter().any(|p| !(p.prior.is_finite() && p.prior >= 0.0)) {
        return Err(LcoError::invalid("counts and priors must be finite and not negative"));
    }
    if patterns.iter().flat_map(|p| &p.stations).any(|s| *s >= counts.len()) {
        return Err(LcoError::invalid("pattern refers to an unknown station"));
    }

    let mut flow: Vec<f64> = patterns.iter().map(|p| p.prior).collect();
    let volume = |flow: &[f64]| {
        let mut v = vec![0.0; counts.len()];
        for (p, f) in patterns.iter().zip(flow) {
            for s in &p.stations {
                v[*s] += f;
            }
        }
        v
    };
    let hold = |flow: &mut [f64]| {
        let mut v = vec![0.0; limits.len()];
        for (p, f) in patterns.iter().zip(&*flow) {
            for l in &p.limits {
                v[*l] += f;
            }
        }
        // every trip through a limit shrinks at least by the excess of that limit
        // so all limits hold after one pass
        for (p, f) in patterns.iter().zip(flow) {
            *f *= p.limits.iter().map(|l| if v[*l] > limits[*l] { limits[*l] / v[*l] } else { 1.0 }).fold(1.0, f64::min);
        }
    };
    for _ in 0..iterations {
        let v = volume(&flow);
        for (p, f) in patterns.iter().zip(&mut flow) {
            if p.stations.is_empty() {
                continue;
            }
            // geometric mean of the corrections wanted along the route
            // taken half a step at a time
            let mut log = 0.0;
            for s in &p.stations {
                if v[*s] <= 0.0 {
                    continue;
                }
                if counts[*s] == 0.0 {
                    log = f64::NEG_INFINITY;
                    break;
                }
                log += (counts[*s] / v[*s]).ln();
            }
            *f *= (0.5 * log / p.stations.len() as f64).exp();
        }
        hold(&mut flow);
    }
    hold(&mut flow);

    let v = volume(&flow);
    Ok(Fit {
        unreachable: (0..counts.len()).filter(|s| !patterns.iter().any(|p| p.prior > 0.0 && p.stations.contains(s))).collect(),
        stations: counts.iter().copied().zip(v).collect(),
        flow,
        iterations,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(id: &str, stations: &[usize]) -> Pattern {
        Pattern { id: id.into(), prior: 1.0, stations: stations.to_vec(), limits: vec![] }
    }
    #[test]
    fn consistent_counts_are_met() {
        // a passes both stations while b has only the first and c only the second
        let f = fit(&[p("a", &[0, 1]), p("b", &[0]), p("c", &[1])], &[900.0, 500.0], &[], 400).unwrap();
        assert!(f.mean_relative_error() < 1e-3, "{f:?}");
        assert!(f.flow.iter().all(|x| *x > 0.0));
    }
    #[test]
    fn contradictory_counts_leave_a_visible_residual() {
        let f = fit(&[p("a", &[0, 1])], &[1000.0, 250.0], &[], 200).unwrap();
        assert!((f.flow[0] - 500.0).abs() < 1.0);
        assert!(f.mean_relative_error() > 0.5);
    }
    #[test]
    fn zero_counts_and_unreached_stations() {
        let f = fit(&[p("a", &[0])], &[0.0, 80.0], &[], 10).unwrap();
        assert_eq!((f.flow[0], f.unreachable), (0.0, vec![1]));
        assert!(fit(&[p("a", &[3])], &[1.0], &[], 1).is_err());
        assert!(fit(&[p("a", &[0])], &[f64::NAN], &[], 1).is_err());
    }
    #[test]
    fn capacity_beats_counts() {
        let mut a = p("a", &[0]);
        a.limits = vec![0];
        let mut b = p("b", &[0]);
        b.limits = vec![0, 1];
        let f = fit(&[a, b], &[1000.0], &[800.0, 100.0], 200).unwrap();
        assert!(f.flow[0] + f.flow[1] <= 800.0 + 1e-6 && f.flow[1] <= 100.0 + 1e-6);
        assert!(f.flow[0] > 600.0, "{f:?}");
        assert!(fit(&[p("a", &[0])], &[1.0], &[0.0], 1).is_err());
    }
}
