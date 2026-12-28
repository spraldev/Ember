//! iterative proportional fitting and controlled rounding on two-way tables

use lco_core::{LcoError, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct Fit {
    pub table: Vec<Vec<f64>>,
    pub iterations: u32,
    /// largest absolute margin error remaining
    pub residual: f64,
    pub converged: bool,
}

/// fit seed to the margins
/// zero cells in the seed are structural and stay zero
pub fn fit(seed: &[Vec<f64>], rows: &[f64], cols: &[f64], tol: f64, max_iter: u32) -> Result<Fit> {
    if seed.len() != rows.len() || seed.iter().any(|r| r.len() != cols.len()) {
        return Err(LcoError::invalid("IPF: seed shape does not match the margins"));
    }
    if seed.iter().flatten().chain(rows).chain(cols).any(|x| !x.is_finite() || *x < 0.0) {
        return Err(LcoError::invalid("IPF: negative or non-finite value"));
    }
    let (rt, ct): (f64, f64) = (rows.iter().sum(), cols.iter().sum());
    if (rt - ct).abs() > tol.max(1e-9) {
        return Err(LcoError::invalid(format!("IPF: margins disagree, rows total {rt} and columns {ct}")));
    }
    for (i, r) in rows.iter().enumerate() {
        if *r > 0.0 && seed[i].iter().sum::<f64>() == 0.0 {
            return Err(LcoError::invalid(format!("IPF: row {i} needs {r} but every cell is a structural zero")));
        }
    }
    for (j, c) in cols.iter().enumerate() {
        if *c > 0.0 && seed.iter().map(|r| r[j]).sum::<f64>() == 0.0 {
            return Err(LcoError::invalid(format!("IPF: column {j} needs {c} but every cell is a structural zero")));
        }
    }

    let mut t = seed.to_vec();
    let residual = |t: &[Vec<f64>]| {
        let r = rows.iter().enumerate().map(|(i, r)| (t[i].iter().sum::<f64>() - r).abs());
        let c = cols.iter().enumerate().map(|(j, c)| (t.iter().map(|r| r[j]).sum::<f64>() - c).abs());
        r.chain(c).fold(0.0, f64::max)
    };
    let mut iterations = 0;
    let mut left = residual(&t);
    while left > tol && iterations < max_iter {
        for (i, r) in rows.iter().enumerate() {
            let s: f64 = t[i].iter().sum();
            let k = if s > 0.0 { r / s } else { 0.0 };
            t[i].iter_mut().for_each(|x| *x *= k);
        }
        for (j, c) in cols.iter().enumerate() {
            let s: f64 = t.iter().map(|r| r[j]).sum();
            let k = if s > 0.0 { c / s } else { 0.0 };
            t.iter_mut().for_each(|r| r[j] *= k);
        }
        iterations += 1;
        left = residual(&t);
    }
    Ok(Fit { table: t, iterations, residual: left, converged: left <= tol })
}

/// largest-remainder rounding to a given total with ties going to the lower index
pub fn round_to_total(x: &[f64], total: u64) -> Vec<u64> {
    let sum: f64 = x.iter().sum();
    if sum <= 0.0 {
        return vec![0; x.len()];
    }
    let scaled: Vec<f64> = x.iter().map(|v| v / sum * total as f64).collect();
    let mut out: Vec<u64> = scaled.iter().map(|v| (v + 1e-9).floor() as u64).collect();
    let mut order: Vec<usize> = (0..x.len()).filter(|i| x[*i] > 0.0).collect();
    order.sort_by(|a, b| (scaled[*b] - scaled[*b].floor()).total_cmp(&(scaled[*a] - scaled[*a].floor())).then(a.cmp(b)));
    let short = total.saturating_sub(out.iter().sum());
    for i in order.into_iter().cycle().take(short as usize) {
        out[i] += 1;
    }
    out
}

/// round a fitted table to integers that meet integer margins exactly
/// every cell becomes its floor or ceiling so zeros stay zero
/// such a rounding always exists for consistent margins
pub fn controlled_round(t: &[Vec<f64>], rows: &[u64], cols: &[u64]) -> Result<Vec<Vec<u64>>> {
    let eps = 1e-6;
    let mut out: Vec<Vec<u64>> = t.iter().map(|r| r.iter().map(|x| (x + eps).floor() as u64).collect()).collect();
    let need = |want: u64, have: u64, what: String| {
        want.checked_sub(have).ok_or_else(|| LcoError::invalid(format!("rounding: {what} margin is below its floor sum")))
    };
    let mut r_need = vec![];
    for (i, r) in rows.iter().enumerate() {
        r_need.push(need(*r, out[i].iter().sum(), format!("row {i}"))?);
    }
    let mut c_need = vec![];
    for (j, c) in cols.iter().enumerate() {
        c_need.push(need(*c, out.iter().map(|r| r[j]).sum(), format!("column {j}"))?);
    }

    // bipartite augmentation over fractional cells
    // largest fraction first then by position
    let frac = |i: usize, j: usize| t[i][j] - out_floor(t[i][j], eps);
    let prefer: Vec<Vec<usize>> = (0..rows.len())
        .map(|i| {
            let mut v: Vec<usize> = (0..cols.len()).filter(|j| frac(i, *j) > eps).collect();
            v.sort_by(|a, b| frac(i, *b).total_cmp(&frac(i, *a)).then(a.cmp(b)));
            v
        })
        .collect();
    let mut up = vec![vec![false; cols.len()]; rows.len()];
    fn place(i: usize, prefer: &[Vec<usize>], up: &mut [Vec<bool>], c_need: &mut [u64], seen: &mut [bool]) -> bool {
        if let Some(&j) = prefer[i].iter().find(|j| !up[i][**j] && c_need[**j] > 0) {
            c_need[j] -= 1;
            up[i][j] = true;
            return true;
        }
        for &j in &prefer[i] {
            if up[i][j] || seen[j] {
                continue;
            }
            seen[j] = true;
            for k in 0..up.len() {
                if up[k][j] && k != i && place(k, prefer, up, c_need, seen) {
                    up[k][j] = false;
                    up[i][j] = true;
                    return true;
                }
            }
        }
        false
    }
    for (i, n) in r_need.iter().enumerate() {
        for _ in 0..*n {
            if !place(i, &prefer, &mut up, &mut c_need, &mut vec![false; cols.len()]) {
                return Err(LcoError::invalid(format!("rounding: row {i} cannot reach its margin")));
            }
        }
    }
    if c_need.iter().any(|c| *c > 0) {
        return Err(LcoError::invalid("rounding: integer margins are inconsistent"));
    }
    for i in 0..rows.len() {
        for j in 0..cols.len() {
            out[i][j] += u64::from(up[i][j]);
        }
    }
    Ok(out)
}

fn out_floor(x: f64, eps: f64) -> f64 {
    (x + eps).floor()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ones() -> Vec<Vec<f64>> {
        vec![vec![1.0; 2]; 2]
    }
    #[test]
    fn t03_01_known_independent_margins() {
        let f = fit(&ones(), &[20.0, 20.0], &[10.0, 30.0], 1e-9, 100).unwrap();
        for r in &f.table {
            assert!((r[0] - 5.0).abs() < 1e-9 && (r[1] - 15.0).abs() < 1e-9);
        }
    }
    #[test]
    fn t03_02_fitted_table_is_unchanged() {
        let t = vec![vec![5.0, 15.0], vec![5.0, 15.0]];
        let f = fit(&t, &[20.0, 20.0], &[10.0, 30.0], 1e-9, 100).unwrap();
        assert_eq!((f.table, f.iterations), (t, 0));
    }
    #[test]
    fn t03_03_structural_zero_stays_zero() {
        let f = fit(&[vec![0.0, 1.0], vec![1.0, 1.0]], &[10.0, 20.0], &[5.0, 25.0], 1e-9, 1000).unwrap();
        assert!(f.converged);
        assert_eq!(f.table[0][0], 0.0);
        assert_eq!(controlled_round(&f.table, &[10, 20], &[5, 25]).unwrap()[0][0], 0);
    }
    #[test]
    fn t03_04_positive_margin_without_support_fails() {
        let e = fit(&[vec![0.0, 0.0], vec![1.0, 1.0]], &[5.0, 5.0], &[5.0, 5.0], 1e-9, 10).unwrap_err();
        assert!(e.message.contains("row 0"), "{e}");
    }
    #[test]
    fn t03_05_contradictory_totals_reported() {
        let e = fit(&ones(), &[10.0, 10.0], &[10.0, 11.0], 1e-9, 10).unwrap_err();
        assert!(e.message.contains("20") && e.message.contains("21"), "{e}");
    }
    #[test]
    fn t03_06_iteration_cap_reports_residual() {
        let f = fit(&[vec![1.0, 9.0], vec![5.0, 1.0]], &[30.0, 10.0], &[25.0, 15.0], 1e-12, 1).unwrap();
        assert!(!f.converged && f.residual > 0.0 && f.iterations == 1);
    }
    #[test]
    fn t03_07_integer_rounding_preserves_margins() {
        let seed = vec![vec![3.0, 1.0, 2.0], vec![1.0, 4.0, 1.0], vec![2.0, 2.0, 7.0]];
        let (r, c) = ([17u64, 11, 23], [14u64, 19, 18]);
        let f = fit(&seed, &r.map(|x| x as f64), &c.map(|x| x as f64), 1e-9, 1000).unwrap();
        let t = controlled_round(&f.table, &r, &c).unwrap();
        for i in 0..3 {
            assert_eq!(t[i].iter().sum::<u64>(), r[i]);
            assert_eq!(t.iter().map(|x| x[i]).sum::<u64>(), c[i]);
            for j in 0..3 {
                assert!((t[i][j] as f64 - f.table[i][j]).abs() < 1.0);
            }
        }
    }
    #[test]
    fn t03_08_equal_rounding_tie_is_stable() {
        let t = vec![vec![0.5, 0.5], vec![0.5, 0.5]];
        assert_eq!(controlled_round(&t, &[1, 1], &[1, 1]).unwrap(), [[1, 0], [0, 1]]);
        assert_eq!(round_to_total(&[1.0, 1.0, 1.0], 4), [2, 1, 1]);
    }
}
