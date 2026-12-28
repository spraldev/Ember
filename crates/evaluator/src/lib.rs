//! offline scorer
//! reads frozen predictions and separately the observed speeds

use lco_export::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ScoreError {
    #[error("stale or altered lock: {0}")]
    Lock(String),
    #[error("invalid input: {0}")]
    Input(String),
    #[error("corrupt data: {0}")]
    Corrupt(String),
}
type Result<T> = std::result::Result<T, ScoreError>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub id: String,
    pub local_time: String,
    pub road: String,
    pub cross_street: String,
    pub direction: String,
    /// kept verbatim with the leading sign of the segment code
    pub tmc_hint: String,
    /// empty means missing and missing is never zero
    pub observed_mph: Option<f64>,
    pub slide: u32,
}

pub fn parse_observations(csv_text: &str) -> Result<Vec<Observation>> {
    let mut out: Vec<Observation> = vec![];
    for row in csv::Reader::from_reader(csv_text.as_bytes()).deserialize() {
        let o: Observation = row.map_err(|e| ScoreError::Input(e.to_string()))?;
        if out.iter().any(|x| x.id == o.id) {
            return Err(ScoreError::Input(format!("observation {} appears twice", o.id)));
        }
        if o.observed_mph.is_some_and(|v| !v.is_finite() || v < 0.0) {
            return Err(ScoreError::Input(format!("observation {} has an impossible speed", o.id)));
        }
        out.push(o);
    }
    Ok(out)
}

pub fn quantile(v: &[f64], p: f64) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let h = (s.len() - 1) as f64 * p;
    let (a, b) = (h.floor() as usize, h.ceil() as usize);
    Some(s[a] + (s[b] - s[a]) * (h - a as f64))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PointScore {
    pub id: String,
    pub local_time: String,
    pub location: String,
    pub designation: Designation,
    pub observed_mph: Option<f64>,
    pub median_mph: Option<f64>,
    pub p05_mph: Option<f64>,
    pub p95_mph: Option<f64>,
    pub valid_runs: u32,
    pub total_runs: u32,
    pub error_mph: Option<f64>,
    /// why this point is not scored if it is not
    pub excluded: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArmScore {
    pub arm: String,
    pub window: Window,
    pub extent_m: u32,
    pub points: Vec<PointScore>,
    pub scored: u32,
    pub required: u32,
    pub mae_mph: Option<f64>,
    pub rmse_mph: Option<f64>,
    pub bias_mph: Option<f64>,
    pub worst_mph: Option<f64>,
    pub worst_point: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Met,
    /// scored in full and at least one target failed
    /// still a valid result
    Missed,
    Incomplete,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub disclaimer: String,
    pub mode: String,
    pub lock_sha256: String,
    pub predictions_sha256: String,
    pub observations_sha256: String,
    pub evidence_class: String,
    pub primary: Vec<ArmScore>,
    pub sensitivity: Vec<ArmScore>,
    pub constant_10_mph: ArmScore,
    pub verdict: Verdict,
    pub reasons: Vec<String>,
}

fn arm_score(name: &str, window: Window, extent_m: u32, points: Vec<PointScore>, required: u32) -> ArmScore {
    let e: Vec<(f64, &str)> = points.iter().filter_map(|p| Some((p.error_mph?, p.id.as_str()))).collect();
    let n = e.len() as f64;
    let mean = |f: &dyn Fn(f64) -> f64| (!e.is_empty()).then(|| e.iter().map(|x| f(x.0)).sum::<f64>() / n);
    let worst = e.iter().max_by(|a, b| a.0.abs().total_cmp(&b.0.abs()));
    ArmScore {
        arm: name.into(),
        window,
        extent_m,
        scored: e.len() as u32,
        required,
        mae_mph: mean(&f64::abs),
        rmse_mph: mean(&|x| x * x).map(f64::sqrt),
        bias_mph: mean(&|x| x),
        worst_mph: worst.map(|w| w.0.abs()),
        worst_point: worst.map(|w| w.1.to_string()),
        points,
    }
}

/// score frozen predictions
/// prediction_bytes must be exactly what was written at predict time
pub fn score(lock: &Lock, prediction_bytes: &[u8], recorded_sha256: &str, observations_csv: &str) -> Result<Report> {
    let digest = sha256_hex(prediction_bytes);
    if digest != recorded_sha256.trim() {
        return Err(ScoreError::Corrupt("predictions differ from their recorded hash".into()));
    }
    let p: Predictions = serde_json::from_slice(prediction_bytes).map_err(|e| ScoreError::Corrupt(e.to_string()))?;

    if p.schema_version != PREDICTION_SCHEMA {
        return Err(ScoreError::Input(format!("prediction schema {}", p.schema_version)));
    }
    if p.lock_sha256 != lock.digest() {
        return Err(ScoreError::Lock("predictions were made under another lock".into()));
    }
    if sha256_hex(&serde_json::to_vec(&lock.config).unwrap_or_default()) != lock.config_sha256 {
        return Err(ScoreError::Lock("locked configuration was edited".into()));
    }
    if p.mode == "synthetic" {
        return Err(ScoreError::Input("synthetic predictions cannot be scored against historical observations".into()));
    }
    if p.checkpoints != lock.checkpoints {
        return Err(ScoreError::Lock("checkpoints changed after locking".into()));
    }
    let obs = parse_observations(observations_csv)?;
    let by_id: BTreeMap<&str, &Observation> = obs.iter().map(|o| (o.id.as_str(), o)).collect();
    let t = lock.targets;

    let point = |c: &Checkpoint, s: Option<&PointSamples>| -> PointScore {
        let o = by_id.get(c.id.as_str());
        let observed = o.and_then(|o| o.observed_mph);
        let v: Vec<f64> = s.map(|s| s.mph.iter().flatten().copied().collect()).unwrap_or_default();
        let total = s.map_or(0, |s| s.mph.len());
        let enough = total > 0 && v.len() as f64 >= t.min_valid_share * total as f64;
        let mismatch = o.is_some_and(|o| {
            o.local_time != c.local_time || o.road != c.road || o.cross_street != c.cross_street || o.direction != c.direction
        });
        let excluded = if c.designation == Designation::Unmatched {
            Some(format!("no matched segment: {}", c.reason))
        } else if observed.is_none() {
            Some("no observed value".to_string())
        } else if mismatch {
            Some("observation describes another place or time".to_string())
        } else if !enough {
            Some(format!("{} of {total} runs valid, below {:.0}%", v.len(), t.min_valid_share * 100.0))
        } else {
            None
        };
        let median = quantile(&v, 0.5);
        PointScore {
            id: c.id.clone(),
            local_time: c.local_time.clone(),
            location: format!("{} {} at {}", c.road, c.direction, c.cross_street),
            designation: c.designation,
            observed_mph: observed,
            median_mph: median,
            p05_mph: quantile(&v, 0.05),
            p95_mph: quantile(&v, 0.95),
            valid_runs: v.len() as u32,
            total_runs: total as u32,
            error_mph: excluded.is_none().then(|| median.zip(observed).map(|(m, o)| m - o)).flatten(),
            excluded,
        }
    };

    let mut keys: Vec<(String, Window, u32)> = vec![];
    for s in &p.samples {
        let k = (s.arm.clone(), s.window, s.extent_m);
        if p.samples
            .iter()
            .filter(|x| (&x.checkpoint, &x.arm, x.window, x.extent_m) == (&s.checkpoint, &s.arm, s.window, s.extent_m))
            .count()
            > 1
        {
            return Err(ScoreError::Input(format!("duplicate row for {} arm {}", s.checkpoint, s.arm)));
        }
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    let of = |k: &(String, Window, u32)| {
        let pts = p
            .checkpoints
            .iter()
            .map(|c| point(c, p.samples.iter().find(|s| s.checkpoint == c.id && (&s.arm, s.window, s.extent_m) == (&k.0, k.1, k.2))))
            .collect();
        arm_score(&k.0, k.1, k.2, pts, t.required_points)
    };

    // arms named C:something vary one assumption of arm C
    let is_primary = |k: &&(String, Window, u32)| !k.0.contains(':') && k.1 == p.primary_window && k.2 == p.primary_extent_m;
    let primary: Vec<ArmScore> = keys.iter().filter(is_primary).map(of).collect();
    let sensitivity: Vec<ArmScore> = keys.iter().filter(|k| !is_primary(k)).map(of).collect();
    let constant = {
        let pts = p
            .checkpoints
            .iter()
            .map(|c| {
                let mut x = point(c, None);
                (x.median_mph, x.excluded) = (Some(10.0), None);
                x.error_mph = x.observed_mph.map(|o| 10.0 - o);
                x
            })
            .collect();
        arm_score("constant 10 mph", p.primary_window, p.primary_extent_m, pts, t.required_points)
    };
    let (verdict, reasons) = judge(&primary, &constant, t);
    let proxy = p.checkpoints.iter().any(|c| c.designation != Designation::Exact);
    Ok(Report {
        disclaimer: p.disclaimer.clone(),
        mode: p.mode.clone(),
        lock_sha256: p.lock_sha256.clone(),
        predictions_sha256: digest,
        observations_sha256: sha256_hex(observations_csv.as_bytes()),
        evidence_class: format!(
            "known retrospective benchmarks, selected for congestion; {}; not blind validation",
            if proxy { "proxy segments, not exact TMC matches" } else { "exact segment matches" }
        ),
        primary,
        sensitivity,
        constant_10_mph: constant,
        verdict,
        reasons,
    })
}

fn judge(primary: &[ArmScore], constant: &ArmScore, t: Targets) -> (Verdict, Vec<String>) {
    let arm = |n: &str| primary.iter().find(|a| a.arm == n);
    let Some(c) = arm("C") else { return (Verdict::Incomplete, vec!["arm C was not run".into()]) };
    let mut why = vec![];
    if c.scored < t.required_points {
        why.push(format!("only {} of {} points scored", c.scored, t.required_points));
        for p in &c.points {
            if let Some(x) = &p.excluded {
                why.push(format!("{}: {x}", p.id));
            }
        }
        return (Verdict::Incomplete, why);
    }
    let (Some(mae), Some(worst)) = (c.mae_mph, c.worst_mph) else { return (Verdict::Incomplete, why) };
    if mae > t.mae_mph {
        why.push(format!("MAE {mae:.2} mph exceeds {}", t.mae_mph));
    }
    if worst > t.worst_mph {
        why.push(format!("worst error {worst:.2} mph exceeds {}", t.worst_mph));
    }
    for n in ["A", "B"] {
        match arm(n).filter(|a| a.scored == c.scored).and_then(|a| a.mae_mph) {
            Some(b) if mae < b => {}
            Some(b) => why.push(format!("arm C ({mae:.2}) does not beat arm {n} ({b:.2})")),
            None => why.push(format!("arm {n} has no comparable score")),
        }
    }

    let verdict = if why.is_empty() { Verdict::Met } else { Verdict::Missed };
    if constant.mae_mph.is_some_and(|k| k <= mae) {
        why.push("a constant 10 mph answer matches or beats arm C on these selected points".into());
    }
    (verdict, why)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CSV: &str = "id,local_time,road,cross_street,direction,tmc_hint,observed_mph,slide
P1,2025-01-07T11:45:00-08:00,Sunset Blvd,Temescal Canyon Rd,EB,106+12327,8,49
P2,2025-01-07T12:00:00-08:00,Temescal Canyon Rd,CA-1,SB,106-31229,11,50
P3,2025-01-07T12:15:00-08:00,Sunset Blvd,Allenford Ave,EB,106+12329,10,52
P4,2025-01-07T13:00:00-08:00,CA-1,Temescal Canyon Rd,SB,106-06057,12,53
P5,2025-01-07T13:00:00-08:00,Entrada Dr,San Vicente Blvd,NB,106+16338,7,54
";
    /// artificial medians for testing the scorer and not simulation output
    const MEDIANS: [f64; 5] = [10.0, 10.0, 10.0, 15.0, 3.0];

    fn checkpoints() -> Vec<Checkpoint> {
        parse_observations(CSV)
            .unwrap()
            .iter()
            .map(|o| Checkpoint {
                id: o.id.clone(),
                local_time: o.local_time.clone(),
                t_s: 0,
                road: o.road.clone(),
                cross_street: o.cross_street.clone(),
                direction: o.direction.clone(),
                designation: Designation::Proxy,
                confidence: "medium".into(),
                extent_m: 250,
                reason: "test".into(),
            })
            .collect()
    }
    fn lock() -> Lock {
        let config = serde_json::json!({"x": 1});
        Lock {
            schema_version: 1,
            created_at: "t".into(),
            commit: "none".into(),
            dirty_diff_sha256: String::new(),
            source_tree_sha256: String::new(),
            engine_version: "0".into(),
            inputs: BTreeMap::new(),
            config_sha256: sha256_hex(&serde_json::to_vec(&config).unwrap()),
            config,
            seeds: [0, 100],
            extended_seeds: [100, 500],
            extension_rule: String::new(),
            arms: vec!["A".into(), "B".into(), "C".into()],
            checkpoints: checkpoints(),
            exclusions: vec![],
            aggregation: String::new(),
            baselines: vec![],
            metrics: vec![],
            targets: Targets::default(),
            parameters: vec![],
            status: "primary".into(),
        }
    }
    fn samples(arm: &str, medians: &[f64; 5], valid: usize) -> Vec<PointSamples> {
        checkpoints()
            .iter()
            .zip(medians)
            .map(|(c, m)| PointSamples {
                checkpoint: c.id.clone(),
                arm: arm.into(),
                window: Window::Following,
                extent_m: 250,
                mph: (0..100).map(|i| (i < valid).then_some(*m)).collect(),
                vehicle_seconds: vec![1.0; 100],
                vehicle_metres: vec![1.0; 100],
            })
            .collect()
    }
    fn predictions(l: &Lock) -> Predictions {
        let mut s = samples("A", &[30.0; 5], 100);
        s.extend(samples("B", &[25.0; 5], 100));
        s.extend(samples("C", &MEDIANS, 100));
        Predictions {
            schema_version: PREDICTION_SCHEMA,
            disclaimer: "d".into(),
            mode: "partial_hindcast".into(),
            dataset: "test".into(),
            lock_sha256: l.digest(),
            primary_window: Window::Following,
            primary_extent_m: 250,
            seeds: (0..100).collect(),
            checkpoints: l.checkpoints.clone(),
            samples: s,
            notes: vec![],
        }
    }
    fn run(l: &Lock, p: &Predictions, csv: &str) -> Result<Report> {
        let b = serde_json::to_vec(p).unwrap();
        score(l, &b, &sha256_hex(&b), csv)
    }
    fn c(r: &Report) -> &ArmScore {
        r.primary.iter().find(|a| a.arm == "C").unwrap()
    }

    #[test]
    fn scoring_oracle_reproduces_worked_example() {
        let l = lock();
        let r = run(&l, &predictions(&l), CSV).unwrap();
        let a = c(&r);
        let e: Vec<f64> = a.points.iter().map(|p| p.error_mph.unwrap()).collect();
        assert_eq!(e, [2.0, -1.0, 0.0, 3.0, -4.0]);
        assert_eq!((a.mae_mph, a.bias_mph, a.worst_mph), (Some(2.0), Some(0.0), Some(4.0)));
        assert_eq!(a.rmse_mph, Some(6f64.sqrt()));
        assert_eq!(r.verdict, Verdict::Met);
        assert_eq!(r.constant_10_mph.mae_mph, Some(1.6));
        assert!(r.reasons.iter().any(|x| x.contains("constant 10 mph")), "a better simple baseline must be disclosed");
    }
    #[test]
    fn t13_12_missing_1515_value_is_never_zero_filled() {
        let l = lock();
        let extra = format!("{CSV}P6,2025-01-07T15:15:00-08:00,Sunset Blvd,Temescal Canyon Rd,EB,106+12327,,55\n");
        assert_eq!(parse_observations(&extra).unwrap()[5].observed_mph, None);
        let blank = CSV.replace("106+12327,8,", "106+12327,,");
        let r = run(&l, &predictions(&l), &blank).unwrap();
        assert_eq!((c(&r).points[0].error_mph, c(&r).points[0].observed_mph), (None, None));
    }
    #[test]
    fn t13_13_one_missing_point_blocks_a_full_pass() {
        let l = lock();
        let r = run(&l, &predictions(&l), &CSV.replace("106+16338,7,", "106+16338,,")).unwrap();
        assert_eq!((r.verdict, c(&r).scored, c(&r).required), (Verdict::Incomplete, 4, 5));
        assert!(c(&r).mae_mph.is_some(), "partial score is shown with its denominator");
    }
    #[test]
    fn t13_14_94_of_100_valid_is_insufficient() {
        let l = lock();
        let mut p = predictions(&l);
        p.samples.retain(|s| s.arm != "C");
        p.samples.extend(samples("C", &MEDIANS, 94));
        assert_eq!(run(&l, &p, CSV).unwrap().verdict, Verdict::Incomplete);
    }
    #[test]
    fn t13_15_95_of_100_valid_is_sufficient() {
        let l = lock();
        let mut p = predictions(&l);
        p.samples.retain(|s| s.arm != "C");
        p.samples.extend(samples("C", &MEDIANS, 95));
        assert_eq!(run(&l, &p, CSV).unwrap().verdict, Verdict::Met);
    }
    fn two(e: [f64; 2]) -> ArmScore {
        let pts = e
            .iter()
            .map(|x| PointScore {
                error_mph: Some(*x),
                ..arm_score("", Window::Following, 0, vec![], 0).points.first().cloned().unwrap_or(PointScore {
                    id: "p".into(),
                    local_time: String::new(),
                    location: String::new(),
                    designation: Designation::Proxy,
                    observed_mph: None,
                    median_mph: None,
                    p05_mph: None,
                    p95_mph: None,
                    valid_runs: 0,
                    total_runs: 0,
                    error_mph: None,
                    excluded: None,
                })
            })
            .collect();
        arm_score("x", Window::Following, 250, pts, 2)
    }
    #[test]
    fn t13_16_errors_minus_3_and_4_give_mae_3_5() {
        assert_eq!(two([-3.0, 4.0]).mae_mph, Some(3.5));
    }
    #[test]
    fn t13_17_errors_minus_3_and_4_give_rmse_sqrt_12_5() {
        assert_eq!(two([-3.0, 4.0]).rmse_mph, Some(12.5f64.sqrt()));
    }
    #[test]
    fn t13_18_median_of_even_sample_is_the_midpoint() {
        assert_eq!(quantile(&[4.0, 1.0, 10.0, 6.0], 0.5), Some(5.0));
    }
    #[test]
    fn t13_22_synthetic_data_cannot_be_scored_as_historical() {
        let l = lock();
        let mut p = predictions(&l);
        p.mode = "synthetic".into();
        assert!(matches!(run(&l, &p, CSV), Err(ScoreError::Input(_))));
    }
    #[test]
    fn t13_23_duplicate_score_row_rejected() {
        let l = lock();
        let dup = format!("{CSV}{}\n", CSV.lines().nth(1).unwrap());
        assert!(run(&l, &predictions(&l), &dup).is_err());
        let mut p = predictions(&l);
        p.samples.push(p.samples[0].clone());
        assert!(run(&l, &p, CSV).is_err());
    }
    #[test]
    fn t13_24_baseline_tie_fails_strict_improvement() {
        let l = lock();
        let mut p = predictions(&l);
        p.samples.retain(|s| s.arm != "B");
        p.samples.extend(samples("B", &MEDIANS, 100));
        let r = run(&l, &p, CSV).unwrap();
        assert_eq!(r.verdict, Verdict::Missed);
        assert!(r.reasons.iter().any(|x| x.contains("does not beat arm B")));
    }
    #[test]
    fn altered_predictions_or_lock_are_refused() {
        let l = lock();
        let p = predictions(&l);
        let b = serde_json::to_vec(&p).unwrap();
        let mut b2 = b.clone();
        *b2.last_mut().unwrap() = b' ';
        assert!(matches!(score(&l, &b2, &sha256_hex(&b), CSV), Err(ScoreError::Corrupt(_))));
        let mut l2 = l.clone();
        l2.targets.mae_mph = 50.0;
        assert!(matches!(score(&l2, &b, &sha256_hex(&b), CSV), Err(ScoreError::Lock(_))));
        let mut l3 = l;
        l3.config = serde_json::json!({"x": 2});
        assert!(matches!(run(&l3, &predictions(&l3), CSV), Err(ScoreError::Lock(_))));
    }
}
