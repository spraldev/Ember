//! freeze then predict then score to compare a hindcast with public observations
//!
//! the order matters
//! - [freeze] fixes code and inputs and seeds and arms and measurement windows and targets
//! - [predict] refuses to run under any other code or input and never sees an observed value
//! - [score] is the only function that reads observations
//!
//! these are long batch jobs that block the calling thread
//! so they are not part of the frontend contract

use crate::error::EngineResult;
use lco_core::io::{OutputDir, read_json, verify_dir};
use lco_core::scenario::{CueKind, Scenario, write_table};
use lco_core::{DISCLAIMER, ErrorCode, LcoError, Result, hash};
use lco_export::{Checkpoint, Lock, PREDICTION_SCHEMA, Parameter, PointSamples, Predictions, Targets, Window, sha256_hex};
use lco_ingest::palisades::CheckpointWindows;
use lco_sim::RunSummary;
use lco_sim::experiments::{Control, SeedRange, Spread, detector_runs};
use lco_sim::model::DetectorSpec;
use lco_traffic::detector::Edie;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

pub use lco_evaluator::{ArmScore, Report, Verdict};
pub use lco_ingest::palisades::{CompileReport, audit, compile};

pub const EXPERIMENT_SCHEMA: u32 = 1;
/// fingerprint of the source files this library was built from
pub const SOURCE_SHA256: &str = env!("LCO_SOURCE_SHA256");
const MPH: f64 = 0.44704; // metres per second
const BIN_S: i64 = 450;

macro_rules! config {
    ($($(#[$m:meta])* struct $name:ident { $($body:tt)* })*) => {$(
        $(#[$m])*
        #[derive(Debug, Clone, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct $name { $($body)* }
    )*};
}
config! {
    struct Experiment {
        pub schema_version: u32,
        pub name: String,
        pub dataset: PathBuf,
        #[serde(default)] pub sources: Vec<PathBuf>,
        /// counts lock revisions and only the first may call itself primary
        pub revision: u32,
        pub seeds: Seeds,
        pub primary_window: Window,
        pub primary_extent_m: u32,
        pub arm: Vec<Arm>,
        #[serde(default)] pub case: Vec<Case>,
        pub completion: Option<Completion>,
        #[serde(default)] pub exclusions: Vec<String>,
        #[serde(default)] pub parameter: Vec<Parameter>,
    }
    /// all ranges are half-open
    struct Seeds {
        pub primary: [u64; 2],
        /// used instead when some checkpoint mean has a standard error above max_error_mph
        pub extended: [u64; 2],
        pub max_error_mph: f64,
        pub sensitivity: [u64; 2],
    }
    struct Arm {
        pub id: String,
        pub title: String,
        pub cues: Vec<CueKind>,
        pub disruptions: bool,
    }
    /// one assumption of an arm varied with everything else equal
    struct Case {
        pub id: String,
        pub title: String,
        pub arm: String,
        pub background_scale: Option<f64>,
        pub capacity_scale: Option<f64>,
        pub reach_scale: Option<f64>,
        pub delay_scale: Option<f64>,
        #[serde(default)] pub drop_cues: Vec<String>,
        #[serde(default)] pub drop_disruptions: Vec<String>,
        /// equal green for both phases instead of flow-proportional green
        #[serde(default)] pub even_signals: bool,
        #[serde(default)] pub all_exits: bool,
    }
    struct Completion { pub arm: String, pub horizon_s: i64, pub seeds: [u64; 2] }
}

fn range(r: [u64; 2]) -> Result<SeedRange> {
    SeedRange::new(r[0], r[1])
}

impl Experiment {
    pub fn load(path: &Path) -> Result<Self> {
        let text =
            std::fs::read_to_string(path).map_err(|e| LcoError::new(LcoError::from(e).code, format!("cannot read {}", path.display())))?;
        let x: Self = toml::from_str(&text).map_err(|e| LcoError::invalid(format!("{}: {e}", path.display())))?;
        x.check()?;
        Ok(x)
    }
    fn check(&self) -> Result<()> {
        if self.schema_version != EXPERIMENT_SCHEMA {
            return Err(LcoError::new(ErrorCode::UnsupportedSchema, format!("experiment schema {}", self.schema_version)));
        }
        let (p, e) = (self.seeds.primary, self.seeds.extended);
        for r in [p, e, self.seeds.sensitivity] {
            range(r)?;
        }
        if p[0] != e[0] || e[1] < p[1] {
            return Err(LcoError::invalid("the extended seeds must continue the primary ones"));
        }
        if self.revision == 0 {
            return Err(LcoError::invalid("revision counts from 1"));
        }
        let mut names: Vec<&str> = self.arm.iter().map(|a| a.id.as_str()).chain(self.case.iter().map(|c| c.id.as_str())).collect();
        if names.iter().any(|n| n.is_empty() || !n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) {
            return Err(LcoError::invalid("arm and case IDs may only hold letters, digits and underscores"));
        }
        names.sort_unstable();
        if names.windows(2).any(|w| w[0] == w[1]) {
            return Err(LcoError::invalid("duplicate arm or case ID"));
        }

        let known = |a: &str| self.arm.iter().any(|x| x.id == a);
        for a in self.case.iter().map(|c| &c.arm).chain(self.completion.iter().map(|c| &c.arm)) {
            if !known(a) {
                return Err(LcoError::invalid(format!("unknown arm {a}")));
            }
        }
        for c in &self.case {
            for v in [c.background_scale, c.capacity_scale, c.reach_scale, c.delay_scale].into_iter().flatten() {
                if !(v.is_finite() && v > 0.0 && v <= 10.0) {
                    return Err(LcoError::invalid(format!("case {}: scale {v}", c.id)));
                }
            }
        }
        // a causal comparison needs identical disruptions
        let abc: Vec<bool> = self.arm.iter().filter(|a| ["A", "B", "C"].contains(&a.id.as_str())).map(|a| a.disruptions).collect();
        if abc.windows(2).any(|w| w[0] != w[1]) {
            return Err(LcoError::invalid("arms A, B and C must have the same disruptions"));
        }
        Ok(())
    }
    /// values that restate the design in the lock
    fn json(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("plain data")
    }
}

/// the scenario of one arm and optionally with one assumption varied
pub fn variant(base: &Scenario, arm: &Arm, case: Option<&Case>) -> Result<Scenario> {
    let mut s = base.clone();
    s.behavior.enabled_kinds = arm.cues.clone();
    if !arm.disruptions {
        s.disruption.clear();
    }
    let Some(c) = case else { return Ok(s) };
    s.behavior.background_scale *= c.background_scale.unwrap_or(1.0);
    if let Some(k) = c.capacity_scale {
        for e in &mut s.edge {
            // the triangular relation bounds capacity by speed and wave and jam density
            let limit = e.v_mps * e.w_mps * e.jam_pcu_per_m_lane / (e.v_mps + e.w_mps) * 3600.0;
            e.q_pcu_h_lane = (e.q_pcu_h_lane * k).min(0.98 * limit).floor().max(1.0);
        }
        for j in &mut s.junction {
            j.capacity_pcu_h *= k;
        }
    }
    if let Some(k) = c.reach_scale {
        for m in &mut s.behavior.channels {
            m.p_receive = (m.p_receive * k).min(1.0);
        }
        for p in s.cue.iter_mut().filter_map(|c| c.p_receive.as_mut()) {
            *p = (*p * k).min(1.0);
        }
    }
    if let Some(k) = c.delay_scale {
        for t in [&mut s.behavior.decision, &mut s.behavior.preparation] {
            (t.min_s, t.mode_s, t.max_s) = (t.min_s * k, t.mode_s * k, t.max_s * k);
        }
    }
    let starts = |id: &str, list: &[String]| list.iter().any(|p| id.starts_with(p.as_str()));
    s.cue.retain(|x| !starts(x.id.as_str(), &c.drop_cues));
    s.disruption.retain(|x| !starts(x.id.as_str(), &c.drop_disruptions));
    if c.even_signals {
        for g in &mut s.signal {
            let half = (g.cycle_s / 2.0).round();
            for x in &mut g.green {
                (x.start_s, x.end_s) = if x.phase == 0 { (0.0, half) } else { (half, g.cycle_s) };
            }
        }
    }
    if c.all_exits {
        let all: Vec<_> = s.portal.iter().filter(|p| p.id.as_str().starts_with("exit-")).map(|p| p.id.clone()).collect();
        for z in &mut s.zone {
            z.portals = all.clone();
        }
    }
    Ok(s)
}

fn commit(from: &Path) -> String {
    let from = std::fs::canonicalize(from).unwrap_or_else(|_| from.to_owned());
    let Some(git) = from.ancestors().map(|a| a.join(".git")).find(|g| g.is_dir()) else {
        return "none: the project is not under version control; see source_tree_sha256".into();
    };
    let read = |p: &str| std::fs::read_to_string(git.join(p)).map(|s| s.trim().to_string()).ok();
    let head = read("HEAD").unwrap_or_default();
    let id = match head.strip_prefix("ref: ") {
        None => Some(head.clone()),
        Some(r) => read(r).or_else(|| {
            let packed = read("packed-refs")?;
            packed.lines().find_map(|l| l.strip_suffix(r).map(|x| x.trim().to_string()))
        }),
    };
    match id {
        Some(i) if !i.is_empty() => format!("{i}; uncommitted changes are covered by source_tree_sha256"),
        _ => "repository without a commit; see source_tree_sha256".into(),
    }
}

fn utc_now() -> String {
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let (days, r) = (s.div_euclid(86_400), s.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", r / 3600, r / 60 % 60, r % 60)
}

const FROZEN: [&str; 3] = ["scenario.toml", "checkpoints.json", "compile_report.json"];

/// copy the compiled inputs and write the lock without running any simulation
pub fn freeze(config: &Path, out: &Path) -> EngineResult<Lock> {
    let x = Experiment::load(config)?;
    let here = config.parent().unwrap_or(Path::new("."));
    let data = here.join(&x.dataset);
    let o = OutputDir::create(out)?;
    let (report, windows) = audit(&data)?;
    let mut inputs = BTreeMap::new();
    let mut take = |name: &str| -> Result<()> {
        let bytes = std::fs::read(data.join(name))?;
        inputs.insert(format!("inputs/{name}"), sha256_hex(&bytes));
        o.write(&format!("inputs/{name}"), &bytes)
    };
    for f in FROZEN {
        take(f)?;
    }
    let mut tables: Vec<String> = vec![];
    for e in std::fs::read_dir(data.join("tables")).map_err(LcoError::from)? {
        tables.push(format!("tables/{}", e.map_err(LcoError::from)?.file_name().to_string_lossy()));
    }
    tables.sort();
    for t in &tables {
        take(t)?;
    }
    for s in &x.sources {
        inputs.insert(format!("source:{}", s.display()), hash::sha256_file(&here.join(s))?);
    }
    let text = std::fs::read(config).map_err(LcoError::from)?;
    inputs.insert("experiment.toml".into(), sha256_hex(&text));
    o.write("experiment.toml", &text)?;

    let base = Scenario::load(&data.join("scenario.toml"))?;
    for a in &x.arm {
        variant(&base, a, None)?.validate()?;
    }
    for c in &x.case {
        let arm = x.arm.iter().find(|a| a.id == c.arm).expect("checked");
        variant(&base, arm, Some(c))?.validate()?;
    }

    let checkpoints = windows
        .iter()
        .map(|w| {
            let a = w
                .windows
                .get(&x.primary_extent_m)
                .ok_or_else(|| LcoError::invalid(format!("no {} m window for {}", x.primary_extent_m, w.id)))?;
            Ok(Checkpoint {
                id: w.id.clone(),
                local_time: w.local_time.clone(),
                t_s: w.t_s,
                road: w.road.clone(),
                cross_street: w.cross_street.clone(),
                direction: w.direction.clone(),
                designation: a.designation,
                confidence: w.confidence.clone(),
                extent_m: x.primary_extent_m,
                reason: format!(
                    "{} {} {}",
                    w.reason,
                    a.reason,
                    if w.cross_check_agrees { "(an independent walk agrees)" } else { "(NOT confirmed by the independent walk)" }
                ),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let mut parameters = x.parameter.clone();
    for g in &report.gaps {
        parameters.push(Parameter {
            name: g.id.clone(),
            value: serde_json::Value::Null,
            evidence: format!("MISSING: {}. {}", g.what, g.fallback),
        });
    }
    let value = x.json();
    let lock = Lock {
        schema_version: 1,
        created_at: utc_now(),
        commit: commit(here),
        dirty_diff_sha256: "not computed; source_tree_sha256 covers every first-party source file".into(),
        source_tree_sha256: SOURCE_SHA256.into(),
        engine_version: env!("CARGO_PKG_VERSION").into(),
        inputs,
        config_sha256: sha256_hex(&serde_json::to_vec(&value).expect("plain data")),
        config: value,
        seeds: x.seeds.primary,
        extended_seeds: x.seeds.extended,
        extension_rule: format!(
            "Use the extended seeds for every arm if the standard error of any checkpoint mean exceeds {} mph in any arm at the primary window and extent.",
            x.seeds.max_error_mph
        ),
        arms: x.arm.iter().map(|a| format!("{}: {}", a.id, a.title)).chain(x.case.iter().map(|c| format!("{}:{}: {}", c.arm, c.id, c.title))).collect(),
        checkpoints,
        exclusions: x.exclusions.clone(),
        aggregation: "Edie speed per seed (total distance over total time inside the window, stopped vehicles included), then the median over seeds. A window without vehicles is missing, not zero.".into(),
        baselines: vec!["A: ordinary traffic with the same disruptions".into(), "B: order-triggered evacuation only".into(), "constant 10 mph".into()],
        metrics: ["MAE", "RMSE", "bias", "worst absolute error"].map(|m| format!("{m} of per-point medians, mph")).to_vec(),
        targets: Targets::default(),
        parameters,
        status: if x.revision == 1 { "primary".into() } else { format!("exploratory: revision {}", x.revision) },
    };
    o.write_json("lock.json", &lock)?;
    o.write("lock.sha256", format!("{}\n", lock.digest()).as_bytes())?;
    o.commit()?;
    Ok(lock)
}

/// load a lock and check that nothing it covers has changed
pub fn open_lock(dir: &Path) -> Result<(Lock, Experiment)> {
    open_lock_as(dir, SOURCE_SHA256)
}
fn open_lock_as(dir: &Path, source: &str) -> Result<(Lock, Experiment)> {
    let stale = |m: String| LcoError::new(ErrorCode::StaleLock, m);
    let lock: Lock = read_json(&dir.join("lock.json"))?;
    let recorded = std::fs::read_to_string(dir.join("lock.sha256"))?;
    if recorded.trim() != lock.digest() {
        return Err(stale("lock.json was edited after freezing".into()));
    }
    if lock.config_sha256 != sha256_hex(&serde_json::to_vec(&lock.config).expect("plain data")) {
        return Err(stale("the locked configuration was edited".into()));
    }
    for (name, want) in lock.inputs.iter().filter(|x| !x.0.starts_with("source:")) {
        if hash::sha256_file(&dir.join(name)).ok().as_ref() != Some(want) {
            return Err(stale(format!("{name} changed after freezing")));
        }
    }
    if lock.source_tree_sha256 != source {
        return Err(stale("the engine was built from other source files than the lock records; freeze again as a new revision".into()));
    }
    let x: Experiment = serde_json::from_value(lock.config.clone()).map_err(|e| stale(format!("configuration: {e}")))?;
    x.check()?;
    verify_dir(dir)?;
    Ok((lock, x))
}

/// what is kept of one seed
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SeedRow {
    seed: u64,
    /// one row per detector split into 450 s bins
    bins: Vec<Vec<Edie>>,
    summary: RunSummary,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PairedDifference {
    pub checkpoint: String,
    /// arm C minus this arm
    pub minus: String,
    pub mean_mph: Option<f64>,
    pub p05_mph: Option<f64>,
    pub p95_mph: Option<f64>,
    pub seeds_both_valid: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArmSummary {
    pub arm: String,
    pub title: String,
    pub seeds: [u64; 2],
    /// predicted mph per checkpoint at the primary window and extent
    pub mph: BTreeMap<String, Spread>,
    pub at_risk: u32,
    pub crossed: Spread,
    pub cars_departed: Spread,
    pub background_arrived: Spread,
    pub background_total: Spread,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompletionSummary {
    pub arm: String,
    pub horizon_s: i64,
    pub at_risk: u32,
    pub crossed: Spread,
    pub civilian_clearance_s: Spread,
    pub note: String,
}
/// everything a prediction says without reference to an observation
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PredictSummary {
    pub disclaimer: String,
    pub mode: String,
    pub lock_sha256: String,
    pub status: String,
    pub seeds_used: [u64; 2],
    pub extended: bool,
    /// largest standard error of a checkpoint mean over the primary seeds before any extension
    pub largest_standard_error_mph: Option<f64>,
    pub arms: Vec<ArmSummary>,
    pub cases: Vec<ArmSummary>,
    pub paired: Vec<PairedDifference>,
    pub completion: Option<CompletionSummary>,
}

struct Lab<'a> {
    lock: String,
    work: PathBuf,
    detectors: Vec<DetectorSpec>,
    ctl: Control<'a>,
    total: u32,
    done: AtomicU32,
}
impl Lab<'_> {
    /// runs the seeds in batches
    /// every finished batch is on disk so an interrupted run can resume
    fn runs(&self, name: &str, sc: &Scenario, seeds: [u64; 2]) -> Result<Vec<SeedRow>> {
        const BATCH: u64 = 50;
        let mut all = vec![];
        let mut a = seeds[0];
        while a < seeds[1] {
            let b = (a + BATCH).min(seeds[1]);
            let file = self.work.join(format!("{name}-{a}-{b}.json"));
            let base = self.done.load(Ordering::Relaxed);
            let saved: Option<(String, Vec<SeedRow>)> = file.exists().then(|| read_json(&file).ok()).flatten();
            let rows = match saved {
                Some((l, rows)) if l == self.lock && rows.len() as u64 == b - a => rows,
                _ => {
                    let progress = |d: u32, _: u32| (self.ctl.progress)(base + d, self.total);
                    let ctl = Control { cancel: self.ctl.cancel, progress: &progress };
                    let r = detector_runs(sc, &self.detectors, SeedRange::new(a, b)?, ctl)?;
                    let rows: Vec<SeedRow> = (a..b).zip(r).map(|(seed, (summary, bins))| SeedRow { seed, bins, summary }).collect();
                    let tmp = file.with_extension("tmp");
                    std::fs::write(&tmp, serde_json::to_vec(&(&self.lock, &rows)).expect("plain data"))?;
                    std::fs::rename(&tmp, &file)?;
                    rows
                }
            };
            self.done.store(base + (b - a) as u32, Ordering::Relaxed);
            (self.ctl.progress)(base + (b - a) as u32, self.total);
            all.extend(rows);
            a = b;
        }
        Ok(all)
    }
}

fn bins_of(w: Window, t_s: i64) -> [i64; 2] {
    let k = t_s.div_euclid(BIN_S);
    match w {
        Window::Following => [k, k + 1],
        Window::Preceding => [k - 2, k - 1],
        Window::Centred => [k - 1, k],
    }
}
fn inside(bins: &[Edie], w: Window, t_s: i64) -> Edie {
    bins_of(w, t_s).iter().filter_map(|k| bins.get(usize::try_from(*k).ok()?)).fold(Edie::default(), |a, b| a.merge(*b))
}
fn mph(e: &Edie) -> Option<f64> {
    e.speed_mps().map(|v| v / MPH)
}

/// simulate every arm and case under a lock
///
/// the result directory holds the predictions and their hash but no observed value
///
/// resume reuses finished batches of an interrupted call with the same lock and output path
pub fn predict(lock_dir: &Path, out: &Path, resume: bool, ctl: Control<'_>) -> EngineResult<PredictSummary> {
    let (lock, x) = open_lock(lock_dir)?;
    let digest = lock.digest();
    let o = OutputDir::create(out)?;
    let work = out.with_file_name(format!("{}.work", out.file_name().map_or_else(Default::default, |n| n.to_string_lossy())));
    if work.exists() && !resume {
        std::fs::remove_dir_all(&work)?;
    }
    std::fs::create_dir_all(&work)?;

    let base = Scenario::load(&lock_dir.join("inputs/scenario.toml"))?;
    let windows: Vec<CheckpointWindows> = read_json(&lock_dir.join("inputs/checkpoints.json"))?;
    let mut detectors = vec![];
    let mut at: Vec<(usize, u32)> = vec![];
    for (i, w) in windows.iter().enumerate() {
        if w.t_s.rem_euclid(BIN_S) != 0 {
            return Err(LcoError::invalid(format!("{}: time is not on a {BIN_S} s boundary", w.id)).into());
        }
        for (extent, a) in w.windows.iter().filter(|x| !x.1.pieces.is_empty()) {
            at.push((i, *extent));
            detectors.push(DetectorSpec {
                id: format!("{}-{extent}", w.id),
                spans: a.pieces.iter().map(|p| (p.edge.as_str().into(), p.from_m, p.to_m)).collect(),
            });
        }
    }
    let count = |r: [u64; 2]| (r[1] - r[0]) as u32;
    let planned = count(x.seeds.primary) * x.arm.len() as u32
        + count(x.seeds.sensitivity) * x.case.len() as u32
        + x.completion.as_ref().map_or(0, |c| count(c.seeds));
    let lab = Lab { lock: digest.clone(), work: work.clone(), detectors, ctl, total: planned, done: AtomicU32::new(0) };

    let scenarios: Vec<Scenario> = x.arm.iter().map(|a| variant(&base, a, None)).collect::<Result<_>>()?;
    let mut rows: Vec<Vec<SeedRow>> =
        x.arm.iter().zip(&scenarios).map(|(a, s)| lab.runs(&a.id, s, x.seeds.primary)).collect::<Result<_>>()?;
    let primary = |r: &[SeedRow], i: usize| -> Vec<Option<f64>> {
        let d = at.iter().position(|k| *k == (i, x.primary_extent_m));
        r.iter().map(|r| d.and_then(|d| mph(&inside(&r.bins[d], x.primary_window, windows[i].t_s)))).collect()
    };
    let largest = rows
        .iter()
        .flat_map(|r| (0..windows.len()).filter_map(|i| Spread::of(&primary(r, i)).std_error))
        .fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.max(b))));
    let extended = largest.is_some_and(|e| e > x.seeds.max_error_mph) && x.seeds.extended[1] > x.seeds.primary[1];
    let lab =
        Lab { total: planned + if extended { (x.seeds.extended[1] - x.seeds.primary[1]) as u32 * x.arm.len() as u32 } else { 0 }, ..lab };
    if extended {
        for ((a, s), r) in x.arm.iter().zip(&scenarios).zip(&mut rows) {
            r.extend(lab.runs(&a.id, s, [x.seeds.primary[1], x.seeds.extended[1]])?);
        }
    }
    let used = if extended { x.seeds.extended } else { x.seeds.primary };

    let summarise = |id: String, title: &str, seeds: [u64; 2], r: &[SeedRow]| {
        let of = |f: &dyn Fn(&RunSummary) -> f64| Spread::of(&r.iter().map(|r| Some(f(&r.summary))).collect::<Vec<_>>());
        ArmSummary {
            arm: id,
            title: title.into(),
            seeds,
            mph: windows.iter().enumerate().map(|(i, w)| (w.id.clone(), Spread::of(&primary(r, i)))).collect(),
            at_risk: r.first().map_or(0, |r| r.summary.persons.total),
            crossed: of(&|s| f64::from(s.persons_crossed)),
            cars_departed: of(&|s| f64::from(s.civilian_cars)),
            background_arrived: of(&|s| f64::from(s.background_vehicles_crossed)),
            background_total: of(&|s| f64::from(s.background_vehicles)),
        }
    };
    let sample = |arm: &str, r: &[SeedRow], w: Window, d: usize| {
        let (i, extent) = at[d];
        let e: Vec<Edie> = r.iter().map(|r| inside(&r.bins[d], w, windows[i].t_s)).collect();
        PointSamples {
            checkpoint: windows[i].id.clone(),
            arm: arm.into(),
            window: w,
            extent_m: extent,
            mph: e.iter().map(mph).collect(),
            vehicle_seconds: e.iter().map(|e| e.time_ms as f64 / 1000.0).collect(),
            vehicle_metres: e.iter().map(|e| e.distance_mm as f64 / 1000.0).collect(),
        }
    };

    let mut samples = vec![];
    let (mut arms, mut cases) = (vec![], vec![]);
    #[derive(Serialize)]
    struct SeriesRow<'a> {
        arm: &'a str,
        checkpoint: &'a str,
        start_s: i64,
        end_s: i64,
        mph_p05: Option<f64>,
        mph_median: Option<f64>,
        mph_p95: Option<f64>,
        vehicles_mean: Option<f64>,
        valid_runs: u32,
        runs: u32,
    }
    let mut series = vec![];
    for (a, r) in x.arm.iter().zip(&rows) {
        for w in [Window::Following, Window::Preceding, Window::Centred] {
            samples.extend((0..at.len()).map(|d| sample(&a.id, r, w, d)));
        }
        arms.push(summarise(a.id.clone(), &a.title, used, r));
        for (d, (i, _)) in at.iter().enumerate().filter(|k| k.1.1 == x.primary_extent_m) {
            for q in 0..base.run.horizon_s / (2 * BIN_S) {
                let start_s = q * 2 * BIN_S;
                let e: Vec<Edie> = r.iter().map(|r| inside(&r.bins[d], Window::Following, start_s)).collect();
                let s = Spread::of(&e.iter().map(mph).collect::<Vec<_>>());
                series.push(SeriesRow {
                    arm: &a.id,
                    checkpoint: &windows[*i].id,
                    start_s,
                    end_s: start_s + 2 * BIN_S,
                    mph_p05: s.p05,
                    mph_median: s.p50,
                    mph_p95: s.p95,
                    vehicles_mean: Spread::of(&e.iter().map(|e| Some(e.time_ms as f64 / (2 * BIN_S * 1000) as f64)).collect::<Vec<_>>())
                        .mean,
                    valid_runs: s.runs - s.undefined,
                    runs: s.runs,
                });
            }
        }
    }
    for c in &x.case {
        let arm = x.arm.iter().find(|a| a.id == c.arm).expect("checked");
        let r = lab.runs(&c.id, &variant(&base, arm, Some(c))?, x.seeds.sensitivity)?;
        let id = format!("{}:{}", c.arm, c.id);
        samples.extend((0..at.len()).filter(|d| at[*d].1 == x.primary_extent_m).map(|d| sample(&id, &r, x.primary_window, d)));
        cases.push(summarise(id, &c.title, x.seeds.sensitivity, &r));
    }
    let completion = match &x.completion {
        None => None,
        Some(c) => {
            let arm = x.arm.iter().find(|a| a.id == c.arm).expect("checked");
            let mut s = variant(&base, arm, None)?;
            s.run.horizon_s = c.horizon_s;
            let r = lab.runs("completion", &s, c.seeds)?;
            Some(CompletionSummary {
                arm: c.arm.clone(),
                horizon_s: c.horizon_s,
                at_risk: r.first().map_or(0, |r| r.summary.persons.total),
                crossed: Spread::of(&r.iter().map(|r| Some(f64::from(r.summary.persons_crossed))).collect::<Vec<_>>()),
                civilian_clearance_s: Spread::of(&r.iter().map(|r| r.summary.civilian_clearance_s).collect::<Vec<_>>()),
                note: "No ordinary traffic enters after the main horizon.".into(),
            })
        }
    };
    let mut paired = vec![];
    if let Some(c) = x.arm.iter().position(|a| a.id == "C") {
        for other in x.arm.iter().enumerate().filter(|a| a.0 != c) {
            for (i, w) in windows.iter().enumerate() {
                let d: Vec<Option<f64>> =
                    primary(&rows[c], i).iter().zip(primary(&rows[other.0], i)).map(|(a, b)| Some((*a)? - b?)).collect();
                let s = Spread::of(&d);
                paired.push(PairedDifference {
                    checkpoint: w.id.clone(),
                    minus: other.1.id.clone(),
                    mean_mph: s.mean,
                    p05_mph: s.p05,
                    p95_mph: s.p95,
                    seeds_both_valid: s.runs - s.undefined,
                });
            }
        }
    }

    let mode = serde_json::to_value(base.run.mode).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
    let predictions = Predictions {
        schema_version: PREDICTION_SCHEMA,
        disclaimer: DISCLAIMER.into(),
        mode: mode.clone(),
        dataset: x.name.clone(),
        lock_sha256: digest.clone(),
        primary_window: x.primary_window,
        primary_extent_m: x.primary_extent_m,
        seeds: (used[0]..used[1]).collect(),
        checkpoints: lock.checkpoints.clone(),
        samples,
        notes: lock
            .parameters
            .iter()
            .filter(|p| p.evidence.starts_with("MISSING"))
            .map(|p| format!("{}: {}", p.name, p.evidence))
            .collect(),
    };
    let bytes = serde_json::to_vec(&predictions).expect("plain data");
    o.write("predictions.json", &bytes)?;
    o.write("predictions.sha256", format!("{}\n", sha256_hex(&bytes)).as_bytes())?;
    o.write_json("lock.json", &lock)?;
    o.write("detector_series.csv", &write_table(series)?)?;
    #[derive(Serialize)]
    struct RunRow<'a> {
        arm: &'a str,
        seed: u64,
        persons_at_risk: u32,
        persons_crossed: u32,
        civilian_cars: u32,
        civilian_cars_crossed: u32,
        background_vehicles: u32,
        background_vehicles_crossed: u32,
    }
    o.write(
        "runs.csv",
        &write_table(x.arm.iter().zip(&rows).flat_map(|(a, r)| {
            r.iter().map(|r| RunRow {
                arm: &a.id,
                seed: r.seed,
                persons_at_risk: r.summary.persons.total,
                persons_crossed: r.summary.persons_crossed,
                civilian_cars: r.summary.civilian_cars,
                civilian_cars_crossed: r.summary.civilian_cars_crossed,
                background_vehicles: r.summary.background_vehicles,
                background_vehicles_crossed: r.summary.background_vehicles_crossed,
            })
        }))?,
    )?;
    let summary = PredictSummary {
        disclaimer: DISCLAIMER.into(),
        mode,
        lock_sha256: digest,
        status: lock.status.clone(),
        seeds_used: used,
        extended,
        largest_standard_error_mph: largest,
        arms,
        cases,
        paired,
        completion,
    };
    o.write_json("summary.json", &summary)?;
    o.write("report.md", predict_report(&summary, &lock).as_bytes())?;
    o.commit()?;
    std::fs::remove_dir_all(&work)?;
    Ok(summary)
}

fn num(v: Option<f64>) -> String {
    v.map_or_else(|| "none".into(), |v| format!("{v:.1}"))
}

fn predict_report(s: &PredictSummary, lock: &Lock) -> String {
    let mut m = format!(
        "# Predicted speeds\n\n{}\n\nMode: {}. Lock {} ({}). Seeds {}..{}{}. No observed value was read.\n\n",
        s.disclaimer,
        s.mode,
        &s.lock_sha256[..12],
        s.status,
        s.seeds_used[0],
        s.seeds_used[1],
        if s.extended { ", extended by the locked rule" } else { "" }
    );
    let ids: Vec<&String> = s.arms.first().map(|a| a.mph.keys().collect()).unwrap_or_default();
    let _ = writeln!(
        m,
        "Median Edie speed in mph (5th to 95th percentile over seeds). The spread shows model randomness only; it is not a calibrated confidence interval.\n"
    );
    let head = |m: &mut String, first: &str| {
        let _ = writeln!(m, "| {first} | {} |", ids.iter().map(|i| i.as_str()).collect::<Vec<_>>().join(" | "));
        let _ = writeln!(m, "|---|{}", "---|".repeat(ids.len()));
    };
    let row = |m: &mut String, a: &ArmSummary| {
        let cells: Vec<String> = ids
            .iter()
            .map(|i| {
                let p = &a.mph[*i];
                format!("{} ({} to {})", num(p.p50), num(p.p05), num(p.p95))
            })
            .collect();
        let _ = writeln!(m, "| {}: {} | {} |", a.arm, a.title, cells.join(" | "));
    };
    head(&mut m, "Arm");
    s.arms.iter().for_each(|a| row(&mut m, a));
    if !s.cases.is_empty() {
        let _ = writeln!(m, "\n## One assumption varied\n");
        head(&mut m, "Case");
        s.cases.iter().for_each(|a| row(&mut m, a));
    }
    let _ = writeln!(
        m,
        "\n## Paired differences, same seeds\n\n| Checkpoint | Arm C minus | Mean mph | 5th to 95th percentile | Seeds |\n|---|---|---|---|---|"
    );
    for p in &s.paired {
        let _ = writeln!(
            m,
            "| {} | {} | {} | {} to {} | {} |",
            p.checkpoint,
            p.minus,
            num(p.mean_mph),
            num(p.p05_mph),
            num(p.p95_mph),
            p.seeds_both_valid
        );
    }
    let _ = writeln!(
        m,
        "\n## Trips by the horizon\n\n| Arm | Residents across an exit (of at risk) | Resident cars started | Ordinary vehicles arrived (of entered or waiting) |\n|---|---|---|---|"
    );
    for a in &s.arms {
        let _ = writeln!(
            m,
            "| {} | {} of {} | {} | {} of {} |",
            a.arm,
            num(a.crossed.p50),
            a.at_risk,
            num(a.cars_departed.p50),
            num(a.background_arrived.p50),
            num(a.background_total.p50)
        );
    }
    if let Some(c) = &s.completion {
        let _ = writeln!(
            m,
            "\nExtended to {} s: median {} of {} residents across an exit; {} of {} runs cleared every car. {}",
            c.horizon_s,
            num(c.crossed.p50),
            c.at_risk,
            c.civilian_clearance_s.runs - c.civilian_clearance_s.undefined,
            c.civilian_clearance_s.runs,
            c.note
        );
    }
    let _ = writeln!(m, "\n## Checkpoints\n");
    for c in &lock.checkpoints {
        let _ = writeln!(
            m,
            "- {}: {} {} at {}, {}. {:?}, confidence {}. {}",
            c.id, c.road, c.direction, c.cross_street, c.local_time, c.designation, c.confidence, c.reason
        );
    }
    let _ = writeln!(m, "\n## Missing evidence\n");
    for p in lock.parameters.iter().filter(|p| p.evidence.starts_with("MISSING")) {
        let _ = writeln!(m, "- {}: {}", p.name, p.evidence);
    }
    m
}

/// compare finished predictions with observations
///
/// a missed target is a valid result
pub fn score(run_dir: &Path, observations: &Path, out: &Path) -> EngineResult<Report> {
    let read = |p: PathBuf| std::fs::read(&p).map_err(|e| LcoError::new(LcoError::from(e).code, format!("cannot read {}", p.display())));
    let lock: Lock = read_json(&run_dir.join("lock.json"))?;
    let bytes = read(run_dir.join("predictions.json"))?;
    let recorded = String::from_utf8_lossy(&read(run_dir.join("predictions.sha256"))?).into_owned();
    let csv = String::from_utf8(read(observations.to_owned())?).map_err(|_| LcoError::corrupt("observations are not UTF-8"))?;
    let o = OutputDir::create(out)?;
    let r = lco_evaluator::score(&lock, &bytes, &recorded, &csv)?;
    verify_dir(run_dir)?;
    o.write_json("score.json", &r)?;
    o.write("report.md", score_report(&r, &lock).as_bytes())?;
    o.commit()?;
    Ok(r)
}

fn score_report(r: &Report, lock: &Lock) -> String {
    let verdict = match r.verdict {
        Verdict::Met => "all project targets met",
        Verdict::Missed => "at least one project target missed",
        Verdict::Incomplete => "not enough points or runs to judge",
    };
    let mut m = format!(
        "# Comparison with public speed callouts\n\n{}\n\n**Result: {verdict}.** Lock status: {}. Evidence: {}.\n\n",
        r.disclaimer, lock.status, r.evidence_class
    );
    for w in &r.reasons {
        let _ = writeln!(m, "- {w}");
    }
    let t = lock.targets;
    let _ = writeln!(
        m,
        "\nTargets are this project's own: all {} points, mean absolute error of arm C at most {} mph and below arms A and B, worst error at most {} mph.\n",
        t.required_points, t.mae_mph, t.worst_mph
    );
    let table = |m: &mut String, list: &mut dyn Iterator<Item = &ArmScore>| {
        let _ = writeln!(
            m,
            "| Arm | Window | Extent m | Points | MAE mph | RMSE mph | Bias mph | Worst mph (point) |\n|---|---|---|---|---|---|---|---|"
        );
        for a in list {
            let _ = writeln!(
                m,
                "| {} | {:?} | {} | {} of {} | {} | {} | {} | {} ({}) |",
                a.arm,
                a.window,
                a.extent_m,
                a.scored,
                a.required,
                num(a.mae_mph),
                num(a.rmse_mph),
                num(a.bias_mph),
                num(a.worst_mph),
                a.worst_point.as_deref().unwrap_or("-")
            );
        }
    };
    table(&mut m, &mut r.primary.iter().chain([&r.constant_10_mph]));
    let _ = writeln!(
        m,
        "\nThe constant 10 mph row is informed by how these points were chosen. It is a diagnostic, not a forecast.\n\n## Points\n\n| Point | Place | Observed mph | Arm | Median mph | 5th to 95th percentile | Error mph | Valid runs | Designation |\n|---|---|---|---|---|---|---|---|---|"
    );
    for a in &r.primary {
        for p in &a.points {
            let _ = writeln!(
                m,
                "| {} | {}, {} | {} | {} | {} | {} to {} | {} | {} of {} | {:?} |",
                p.id,
                p.location,
                p.local_time,
                num(p.observed_mph),
                a.arm,
                num(p.median_mph),
                num(p.p05_mph),
                num(p.p95_mph),
                p.error_mph.map_or_else(|| p.excluded.clone().unwrap_or_default(), |e| format!("{e:+.1}")),
                p.valid_runs,
                p.total_runs,
                p.designation
            );
        }
    }
    let _ = writeln!(
        m,
        "\n## Other windows, extents and assumptions\n\nReported for transparency. None of them was used to choose anything.\n"
    );
    table(&mut m, &mut r.sensitivity.iter());
    m
}
