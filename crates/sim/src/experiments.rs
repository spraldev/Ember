//! replicated runs and paired comparison plus planning and stress and delay sweeps

use crate::model::{DetectorSpec, Model};
use crate::outcome::RunSummary;
use crate::sim::{Sim, Trace};
use lco_core::rng::{Process, draw_below};
use lco_core::scenario::*;
use lco_core::stats::{Interval, mean, mean95, quantile, std_error, wilson95};
use lco_core::{InterventionId, LcoError, Result};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use ts_rs::TS;

/// half-open seed range [start, end)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SeedRange {
    pub start: u64,
    pub end: u64,
}
impl SeedRange {
    pub fn new(start: u64, end: u64) -> Result<Self> {
        let s = Self { start, end };
        s.check()?;
        Ok(s)
    }
    pub fn check(&self) -> Result<()> {
        if self.start >= self.end || self.end > 1 << 53 {
            return Err(LcoError::invalid(format!("seed range {}..{} is empty or too large", self.start, self.end)));
        }
        if self.end - self.start > 1_000_000 {
            return Err(LcoError::budget("more than a million seeds"));
        }
        Ok(())
    }
    pub fn parse(s: &str) -> Result<Self> {
        let bad = || LcoError::invalid(format!("seeds must look like 0..100, got {s:?}"));
        let (a, b) = s.split_once("..").ok_or_else(bad)?;
        Self::new(a.parse().map_err(|_| bad())?, b.parse().map_err(|_| bad())?)
    }
    pub fn len(&self) -> u32 {
        (self.end - self.start) as u32
    }
    pub fn is_empty(&self) -> bool {
        self.start >= self.end
    }
    pub fn iter(&self) -> std::ops::Range<u64> {
        self.start..self.end
    }
    pub fn overlaps(&self, o: &Self) -> bool {
        self.start < o.end && o.start < self.end
    }
}

#[derive(Clone, Copy)]
pub struct Control<'a> {
    pub cancel: &'a AtomicBool,
    /// called from worker threads with runs finished then runs planned
    pub progress: &'a (dyn Fn(u32, u32) + Sync),
}
static NEVER: AtomicBool = AtomicBool::new(false);
impl Control<'static> {
    pub fn none() -> Self {
        Self { cancel: &NEVER, progress: &|_, _| {} }
    }
}
impl Control<'_> {
    pub fn check(&self) -> Result<()> {
        if self.cancel.load(Ordering::Relaxed) { Err(LcoError::cancelled()) } else { Ok(()) }
    }
}

/// run one seed to the horizon
/// checks for cancellation every simulated minute or so
pub fn run_seed(model: &Arc<Model>, seed: u64, trace: Trace, ctl: Control<'_>) -> Result<Sim> {
    let mut s = Sim::new(model.clone(), seed, trace)?;
    while !s.is_finished() {
        if s.tick() % 64 == 0 {
            ctl.check()?;
        }
        s.step()?;
    }
    Ok(s)
}

/// map every seed through f in parallel
/// results come back in seed order whatever the number of threads
pub fn replicate<T: Send>(model: &Arc<Model>, seeds: SeedRange, ctl: Control<'_>, f: impl Fn(Sim) -> Result<T> + Sync) -> Result<Vec<T>> {
    seeds.check()?;
    let done = AtomicU32::new(0);
    seeds
        .iter()
        .collect::<Vec<_>>()
        .into_par_iter()
        .map(|seed| {
            let r = f(run_seed(model, seed, Trace::None, ctl)?);
            (ctl.progress)(done.fetch_add(1, Ordering::Relaxed) + 1, seeds.len());
            r
        })
        .collect()
}

/// distribution over seeds where null runs are counted and never averaged away
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
pub struct Spread {
    pub runs: u32,
    /// runs in which the quantity was undefined such as a clearance that never happened
    pub undefined: u32,
    pub mean: Option<f64>,
    /// standard error of the mean
    pub std_error: Option<f64>,
    /// 95% confidence interval of the mean by student's t which says how well the mean is known
    /// min and p05 and p95 and max say where single runs lie
    #[serde(default)]
    pub mean95: Option<Interval>,
    #[serde(default)]
    pub min: Option<f64>,
    pub p05: Option<f64>,
    pub p50: Option<f64>,
    pub p95: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
}
impl Spread {
    pub fn of(v: &[Option<f64>]) -> Self {
        let x: Vec<f64> = v.iter().flatten().copied().collect();
        Self {
            runs: v.len() as u32,
            undefined: (v.len() - x.len()) as u32,
            mean: mean(&x),
            std_error: std_error(&x),
            mean95: mean95(&x),
            min: x.iter().copied().reduce(f64::min),
            max: x.iter().copied().reduce(f64::max),
            p05: quantile(&x, 0.05),
            p50: quantile(&x, 0.5),
            p95: quantile(&x, 0.95),
        }
    }
}

/// share of runs with an event and its 95% wilson interval over seeds
/// this is monte carlo uncertainty of the model and not a calibrated probability about the world
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
pub struct Frequency {
    pub events: u32,
    pub runs: u32,
    pub wilson95: Option<Interval>,
}
impl Frequency {
    pub fn of(events: u32, runs: u32) -> Self {
        Self { events, runs, wilson95: wilson95(u64::from(events), u64::from(runs)) }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct EnsembleStats {
    pub seeds: SeedRange,
    pub persons_total: u32,
    pub accepted_by_deadline: Spread,
    pub accepted: Spread,
    pub persons_crossed: Spread,
    /// people who need assistance and were not accepted by the deadline
    pub assistance_unresolved: Spread,
    pub civilian_cars: Spread,
    pub civilian_cars_crossed: Spread,
    pub civilian_clearance_s: Spread,
    pub full_acceptance_s: Spread,
    pub p95_accept_s: Spread,
    /// runs in which somebody was not accepted by the deadline
    pub shortfall: Frequency,
    pub gridlock: Frequency,
}

pub fn assistance_unresolved(s: &RunSummary) -> u32 {
    s.by_assistance.iter().filter(|(a, _)| **a != Assistance::None).map(|(_, g)| g.total - g.accepted_by_deadline).sum()
}

pub fn ensemble_stats(seeds: SeedRange, runs: &[RunSummary]) -> EnsembleStats {
    let f = |g: &dyn Fn(&RunSummary) -> Option<f64>| Spread::of(&runs.iter().map(g).collect::<Vec<_>>());
    let n = runs.len() as u32;
    let count = |g: &dyn Fn(&RunSummary) -> bool| Frequency::of(runs.iter().filter(|r| g(r)).count() as u32, n);
    EnsembleStats {
        seeds,
        persons_total: runs.first().map_or(0, |r| r.persons.total),
        accepted_by_deadline: f(&|r| Some(f64::from(r.persons.accepted_by_deadline))),
        accepted: f(&|r| Some(f64::from(r.persons.accepted))),
        persons_crossed: f(&|r| Some(f64::from(r.persons_crossed))),
        assistance_unresolved: f(&|r| Some(f64::from(assistance_unresolved(r)))),
        civilian_cars: f(&|r| Some(f64::from(r.civilian_cars))),
        civilian_cars_crossed: f(&|r| Some(f64::from(r.civilian_cars_crossed))),
        civilian_clearance_s: f(&|r| r.civilian_clearance_s),
        full_acceptance_s: f(&|r| r.full_acceptance_s),
        p95_accept_s: f(&|r| r.p95_accept_s),
        shortfall: count(&|r| r.persons.accepted_by_deadline < r.persons.total),
        gridlock: count(&|r| r.gridlock_s.is_some()),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Ensemble {
    pub stats: EnsembleStats,
    pub runs: Vec<RunSummary>,
}

pub fn ensemble(model: &Arc<Model>, seeds: SeedRange, ctl: Control<'_>) -> Result<Ensemble> {
    let runs = replicate(model, seeds, ctl, |s| Ok(s.summary()))?;
    Ok(Ensemble { stats: ensemble_stats(seeds, &runs), runs })
}

// comparison

/// difference to the first plan on the same seed
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct PairedDelta {
    pub plan: String,
    pub versus: String,
    /// people accepted by the deadline under the plan minus those under the reference
    pub accepted_by_deadline: Spread,
    pub assistance_unresolved: Spread,
    /// seconds and only for seeds where both plans have the value
    pub p95_accept_s: Spread,
    pub wins: u32,
    pub ties: u32,
    pub losses: u32,
    /// assistance groups with fewer people accepted on average than under the reference
    pub groups_worse_off: Vec<Assistance>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct PlanResult {
    pub plan: String,
    pub cost: i64,
    pub stats: EnsembleStats,
    pub runs: Vec<RunSummary>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Comparison {
    pub seeds: SeedRange,
    pub plans: Vec<PlanResult>,
    pub deltas: Vec<PairedDelta>,
}

fn group_means(runs: &[RunSummary]) -> BTreeMap<Assistance, f64> {
    let mut m: BTreeMap<Assistance, f64> = BTreeMap::new();
    for r in runs {
        for (a, g) in &r.by_assistance {
            *m.entry(*a).or_default() += f64::from(g.accepted_by_deadline) / runs.len() as f64;
        }
    }
    m
}

pub fn paired(plan: &str, a: &[RunSummary], versus: &str, b: &[RunSummary]) -> Result<PairedDelta> {
    if a.len() != b.len() || a.iter().zip(b).any(|(x, y)| x.seed != y.seed) {
        return Err(LcoError::invalid("paired comparison needs the same seeds in the same order"));
    }
    let d = |f: &dyn Fn(&RunSummary) -> Option<f64>| -> Vec<Option<f64>> { a.iter().zip(b).map(|(x, y)| Some(f(x)? - f(y)?)).collect() };
    let on_time = d(&|r| Some(f64::from(r.persons.accepted_by_deadline)));
    let count = |f: fn(f64) -> bool| on_time.iter().flatten().filter(|x| f(**x)).count() as u32;
    let (ga, gb) = (group_means(a), group_means(b));
    Ok(PairedDelta {
        plan: plan.into(),
        versus: versus.into(),
        wins: count(|x| x > 0.0),
        ties: count(|x| x == 0.0),
        losses: count(|x| x < 0.0),
        accepted_by_deadline: Spread::of(&on_time),
        assistance_unresolved: Spread::of(&d(&|r| Some(f64::from(assistance_unresolved(r))))),
        p95_accept_s: Spread::of(&d(&|r| r.p95_accept_s)),
        groups_worse_off: gb.iter().filter(|(k, v)| ga.get(k).copied().unwrap_or(0.0) < **v - 1e-9).map(|(k, _)| *k).collect(),
    })
}

/// run named plans on the same seeds
/// the first plan is the reference
pub fn compare(sc: &Scenario, plans: &[String], seeds: SeedRange, ctl: Control<'_>) -> Result<Comparison> {
    if plans.is_empty() {
        return Err(LcoError::invalid("compare needs at least one plan"));
    }
    if let Some((i, name)) = plans.iter().enumerate().find(|(i, name)| plans[..*i].contains(name)) {
        return Err(LcoError::invalid(format!("plan {name:?} listed twice, again as number {}", i + 1)));
    }
    let total = plans.len() as u32 * seeds.len();
    let done = AtomicU32::new(0);
    let tick = |_: u32, _: u32| (ctl.progress)(done.fetch_add(1, Ordering::Relaxed) + 1, total);
    // plans run side by side as well as seeds and on the same threads
    // a run holds its own state only and no more runs are alive than there are threads
    // results keep the order of the plans
    let one = |name: &String| -> Result<PlanResult> {
        let model = Arc::new(Model::new(sc.with_plan(name)?, vec![])?);
        let e = ensemble(&model, seeds, Control { cancel: ctl.cancel, progress: &tick })?;
        let ids = sc.plan.iter().find(|p| &p.name == name).map(|p| p.interventions.clone()).unwrap_or_default();
        Ok(PlanResult { plan: name.clone(), cost: sc.check_interventions(&ids)?, stats: e.stats, runs: e.runs })
    };
    let out: Vec<PlanResult> = plans.par_iter().map(one).collect::<Result<_>>()?;
    let deltas = out[1..].iter().map(|p| paired(&p.plan, &p.runs, &out[0].plan, &out[0].runs)).collect::<Result<_>>()?;
    Ok(Comparison { seeds, plans: out, deltas })
}

pub const SEARCH_SEEDS: SeedRange = SeedRange { start: 1000, end: 1100 };
pub const EVALUATION_SEEDS: SeedRange = SeedRange { start: 2000, end: 2200 };

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct OptimizeConfig {
    pub budget: i64,
    pub search_seeds: SeedRange,
    pub evaluation_seeds: SeedRange,
    pub max_candidates: u32,
}
impl Default for OptimizeConfig {
    fn default() -> Self {
        Self { budget: 0, search_seeds: SEARCH_SEEDS, evaluation_seeds: EVALUATION_SEEDS, max_candidates: 1024 }
    }
}

/// mean outcomes in order of priority
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
pub struct Objective {
    pub accepted_by_deadline: f64,
    pub assistance_unresolved: f64,
    /// minimise
    /// runs that never reach 95% count as the horizon
    pub p95_accept_s: f64,
    pub cost: i64,
}
impl Objective {
    fn of(runs: &[RunSummary], cost: i64, horizon_s: i64) -> Self {
        let avg = |f: &dyn Fn(&RunSummary) -> f64| runs.iter().map(f).sum::<f64>() / runs.len().max(1) as f64;
        Self {
            accepted_by_deadline: avg(&|r| f64::from(r.persons.accepted_by_deadline)),
            assistance_unresolved: avg(&|r| f64::from(assistance_unresolved(r))),
            p95_accept_s: avg(&|r| r.p95_accept_s.unwrap_or(horizon_s as f64)),
            cost,
        }
    }
    pub fn rank(&self, o: &Self) -> std::cmp::Ordering {
        o.accepted_by_deadline
            .total_cmp(&self.accepted_by_deadline)
            .then(self.assistance_unresolved.total_cmp(&o.assistance_unresolved))
            .then(self.p95_accept_s.total_cmp(&o.p95_accept_s))
            .then(self.cost.cmp(&o.cost))
    }
    fn dominates(&self, o: &Self) -> bool {
        let no_worse = self.accepted_by_deadline >= o.accepted_by_deadline
            && self.assistance_unresolved <= o.assistance_unresolved
            && self.p95_accept_s <= o.p95_accept_s
            && self.cost <= o.cost;
        no_worse && self != o
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Candidate {
    pub interventions: Vec<InterventionId>,
    pub objective: Objective,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct PlanSearch {
    pub config: OptimizeConfig,
    pub exhaustive: bool,
    pub evaluated: u32,
    /// bundles within budget and rules or null when there are too many to count
    pub admissible: Option<u32>,
    /// best on the search seeds where the empty baseline is always a candidate
    pub best: Candidate,
    pub baseline: Candidate,
    /// not dominated on people or assistance or tail delay or cost
    pub pareto: Vec<Candidate>,
    /// best against baseline on seeds never used in the search
    pub evaluation: PairedDelta,
    pub claim: String,
}

/// all bundles that respect budget and prerequisites and exclusions
/// the empty one comes first
/// None once more than limit exist
pub fn admissible(sc: &Scenario, budget: i64, limit: u32) -> Option<Vec<Vec<InterventionId>>> {
    let ids: Vec<&Intervention> = sc.intervention.iter().collect();
    if ids.len() > 20 {
        return None;
    }
    let mut out = vec![];
    for mask in 0u32..1 << ids.len() {
        let set: Vec<InterventionId> = ids.iter().enumerate().filter(|(i, _)| mask >> i & 1 == 1).map(|(_, x)| x.id.clone()).collect();
        if sc.check_interventions(&set).is_ok_and(|c| c <= budget) {
            out.push(set);
            if out.len() > limit as usize {
                return None;
            }
        }
    }
    Some(out)
}

pub fn optimize(sc: &Scenario, cfg: &OptimizeConfig, ctl: Control<'_>) -> Result<PlanSearch> {
    cfg.search_seeds.check()?;
    cfg.evaluation_seeds.check()?;
    if cfg.search_seeds.overlaps(&cfg.evaluation_seeds) {
        return Err(LcoError::invalid("search and evaluation seeds overlap; the evaluation would not be independent"));
    }
    if cfg.budget < 0 || cfg.max_candidates == 0 {
        return Err(LcoError::invalid("budget must be >= 0 and max_candidates > 0"));
    }
    let planned = AtomicU32::new(0);
    let done = AtomicU32::new(0);
    let evaluate = |set: &[InterventionId]| -> Result<Candidate> {
        let model = Arc::new(Model::new(sc.with_interventions(set)?, vec![])?);
        let tick = |_: u32, _: u32| {
            let d = done.fetch_add(1, Ordering::Relaxed) + 1;
            (ctl.progress)(d, planned.load(Ordering::Relaxed).max(d));
        };
        let runs = ensemble(&model, cfg.search_seeds, Control { cancel: ctl.cancel, progress: &tick })?.runs;
        let cost = sc.check_interventions(set)?;
        Ok(Candidate { interventions: set.to_vec(), objective: Objective::of(&runs, cost, sc.run.horizon_s) })
    };
    let all = admissible(sc, cfg.budget, cfg.max_candidates);
    let exhaustive = all.is_some();
    let mut seen: Vec<Candidate> = vec![];
    if let Some(all) = &all {
        planned.store(all.len() as u32 * cfg.search_seeds.len(), Ordering::Relaxed);
        seen = all.par_iter().map(|set| evaluate(set)).collect::<Result<_>>()?;
    } else {
        planned.store(cfg.max_candidates * cfg.search_seeds.len(), Ordering::Relaxed);
        seen.push(evaluate(&[])?);
        let mut tried: BTreeSet<Vec<InterventionId>> = [vec![]].into();
        let mut at = seen[0].clone();
        let mut misses = 0;
        for k in 0..u64::from(cfg.max_candidates) * 20 {
            if seen.len() >= cfg.max_candidates as usize || misses > 200 {
                break;
            }
            let i = draw_below(cfg.search_seeds.start, Process::Search, 0, k, sc.intervention.len() as u64) as usize;
            let mut set: BTreeSet<InterventionId> = at.interventions.iter().cloned().collect();
            let x = &sc.intervention[i];
            if !set.remove(&x.id) {
                set.insert(x.id.clone());
                set.extend(x.requires.iter().cloned());
                set.retain(|y| !x.excludes.contains(y));
            }
            let set: Vec<_> = set.into_iter().collect();
            if sc.check_interventions(&set).map_or(true, |c| c > cfg.budget) || !tried.insert(set.clone()) {
                misses += 1;
                continue;
            }
            misses = 0;
            let c = evaluate(&set)?;
            if c.objective.rank(&at.objective).is_lt() {
                at = c.clone();
            }
            seen.push(c);
        }
    }

    let baseline = seen[0].clone();
    let best = seen.iter().min_by(|a, b| a.objective.rank(&b.objective)).expect("baseline").clone();
    let pareto = seen.iter().filter(|c| !seen.iter().any(|o| o.objective.dominates(&c.objective))).cloned().collect();
    let run = |set: &[InterventionId]| -> Result<Vec<RunSummary>> {
        let model = Arc::new(Model::new(sc.with_interventions(set)?, vec![])?);
        Ok(ensemble(&model, cfg.evaluation_seeds, Control { cancel: ctl.cancel, progress: &|_, _| {} })?.runs)
    };
    let evaluation = paired("best", &run(&best.interventions)?, "base", &run(&[])?)?;
    Ok(PlanSearch {
        config: cfg.clone(),
        exhaustive,
        evaluated: seen.len() as u32,
        admissible: all.map(|a| a.len() as u32),
        claim: if exhaustive {
            "best of every admissible bundle on the search seeds".into()
        } else {
            format!("best found among {} bundles tried; not proven best", seen.len())
        },
        best,
        baseline,
        pareto,
        evaluation,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct StressCase {
    pub failures: Vec<String>,
    pub served: u64,
    pub demand: u64,
    pub fails: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct StressReport {
    pub max_order: u32,
    pub cases: Vec<StressCase>,
    pub minimal_failures: Vec<Vec<String>>,
    /// size of the smallest failing set and only if every smaller set was tested
    pub minimum_cardinality: Option<u32>,
    pub complete: bool,
    pub claim: String,
}

/// losses of up to order elements at a time with the smallest sets first
fn subsets(n: usize, order: usize) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = vec![vec![]];
    let mut level: Vec<Vec<usize>> = vec![vec![]];
    for _ in 0..order.min(n) {
        level = level
            .iter()
            .flat_map(|s| {
                let from = s.last().map_or(0, |l| l + 1);
                (from..n).map(move |i| s.iter().copied().chain([i]).collect())
            })
            .collect();
        out.extend(level.iter().cloned());
    }
    out
}

/// enumerate failure combinations up to max_order
/// failures with a patch run the full simulation on seeds
/// the others act on the shared-deadline capacity of the links
pub fn stress(sc: &Scenario, max_order: u32, seeds: SeedRange, max_cases: u32, ctl: Control<'_>) -> Result<StressReport> {
    let p = sc.stress.as_ref().ok_or_else(|| LcoError::new(lco_core::ErrorCode::MissingData, "scenario has no [stress] table"))?;
    let links: BTreeSet<&str> = p.links.iter().map(|l| l.id.as_str()).collect();
    for f in &p.failures {
        if let Some(l) = f.removes.iter().find(|l| !links.contains(l.as_str())) {
            return Err(LcoError::not_found(format!("failure {} removes unknown link {l:?}", f.id)));
        }
        if !f.patch.is_empty() && (!f.removes.is_empty() || f.extra_demand > 0) {
            return Err(LcoError::invalid(format!("failure {} mixes a patch with link losses", f.id)));
        }
    }
    let simulated = p.failures.iter().any(|f| !f.patch.is_empty());
    if simulated && !p.failures.iter().all(|f| !f.patch.is_empty()) {
        return Err(LcoError::invalid("stress: either every failure has a patch or none has"));
    }
    let mut sets = subsets(p.failures.len(), max_order as usize);
    let complete = sets.len() <= max_cases as usize;
    sets.truncate(max_cases as usize);
    let total = sets.len() as u32;
    let mut cases = vec![];
    for (i, set) in sets.iter().enumerate() {
        ctl.check()?;
        let (served, demand) = if simulated {
            let mut s = sc.clone();
            for f in set {
                s.apply(&p.failures[*f].patch)?;
            }
            let quiet = Control { cancel: ctl.cancel, progress: &|_, _| {} };
            let e = ensemble(&Arc::new(Model::new(s, vec![])?), seeds, quiet)?;
            // the worst seed decides so a combination passes only if it always passes
            let served = e.runs.iter().map(|r| r.persons.accepted_by_deadline).min().unwrap_or(0);
            (u64::from(served), u64::from(e.stats.persons_total))
        } else {
            let gone: BTreeSet<&str> = set.iter().flat_map(|f| p.failures[*f].removes.iter().map(String::as_str)).collect();
            let over = || LcoError::overflow("stress capacity");
            let cap = p
                .links
                .iter()
                .filter(|l| !gone.contains(l.id.as_str()))
                .try_fold(0u64, |a, l| a.checked_add(l.capacity))
                .ok_or_else(over)?;
            let demand = set.iter().try_fold(p.demand, |a, f| a.checked_add(p.failures[*f].extra_demand)).ok_or_else(over)?;
            (cap.min(demand), demand)
        };
        cases.push(StressCase {
            failures: set.iter().map(|f| p.failures[*f].id.clone()).collect(),
            served,
            demand,
            fails: served < demand,
        });
        (ctl.progress)(i as u32 + 1, total);
    }
    let failing: Vec<BTreeSet<&String>> = cases.iter().filter(|c| c.fails).map(|c| c.failures.iter().collect()).collect();
    let minimal: Vec<Vec<String>> = failing
        .iter()
        .filter(|s| !failing.iter().any(|o| o.len() < s.len() && o.is_subset(s)))
        .map(|s| s.iter().map(|x| (*x).clone()).collect())
        .collect();
    // cases are ordered by size so everything smaller than the first failure was tested
    let smallest = cases.iter().find(|c| c.fails).map(|c| c.failures.len() as u32);
    Ok(StressReport {
        max_order,
        minimal_failures: minimal,
        minimum_cardinality: smallest,
        complete,
        claim: match (smallest, complete) {
            (Some(0), _) => "fails without any loss".into(),
            (Some(n), _) => format!("minimum cardinality {n}: every smaller combination was tested and passes"),
            (None, true) => format!("no failure up to {max_order} simultaneous losses"),
            (None, false) => format!("no failure among the {total} combinations tested; the enumeration is incomplete"),
        },
        cases,
    })
}

/// greedy search on catalogues too large to enumerate
/// the witness is shrunk until no single loss can be put back
/// and is only ever called the smallest found
pub fn stress_search(sc: &Scenario, tries: u32, seed: u64) -> Result<Option<Vec<String>>> {
    let p = sc.stress.as_ref().ok_or_else(|| LcoError::invalid("scenario has no [stress] table"))?;
    let n = p.failures.len();
    let fails = |set: &[usize]| {
        let gone: BTreeSet<&String> = set.iter().flat_map(|f| &p.failures[*f].removes).collect();
        let cap: u64 = p.links.iter().filter(|l| !gone.contains(&l.id)).map(|l| l.capacity).sum();
        cap < p.demand + set.iter().map(|f| p.failures[*f].extra_demand).sum::<u64>()
    };
    let mut best: Option<Vec<usize>> = None;
    for k in 0..u64::from(tries) {
        let mut order: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            order.swap(i, draw_below(seed, Process::Search, k + 1, i as u64, i as u64 + 1) as usize);
        }
        let Some(end) = (0..=n).find(|e| fails(&order[..*e])) else { continue };
        let mut set = order[..end].to_vec();
        let mut i = 0;
        while i < set.len() {
            let mut less = set.clone();
            less.remove(i);
            if fails(&less) { set = less } else { i += 1 }
        }
        if best.as_ref().is_none_or(|b| set.len() < b.len()) {
            best = Some(set);
        }
    }
    Ok(best.map(|b| b.iter().map(|f| p.failures[*f].id.clone()).collect()))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SweepPoint {
    pub delay_s: i64,
    pub accepted_by_deadline: Spread,
    /// everyone was accepted by the deadline on every seed
    pub all_pass: bool,
}

/// outcomes over a grid of release delays
/// the whole grid is run because behaviour and congestion need not respond monotonically
/// so bisection would be unsound
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct DelaySweep {
    pub seeds: SeedRange,
    pub points: Vec<SweepPoint>,
    pub latest_observed_pass_s: Option<i64>,
    pub first_observed_failure_s: Option<i64>,
    pub non_monotone: bool,
}

pub fn delay_sweep(sc: &Scenario, delays_s: &[i64], seeds: SeedRange, ctl: Control<'_>) -> Result<DelaySweep> {
    if delays_s.is_empty() || delays_s.windows(2).any(|w| w[0] >= w[1]) || delays_s[0] < 0 {
        return Err(LcoError::invalid("delays must be non-negative and strictly increasing"));
    }
    let total = delays_s.len() as u32 * seeds.len();
    let mut points = vec![];
    for (i, d) in delays_s.iter().enumerate() {
        let mut s = sc.clone();
        for z in &mut s.zone {
            z.release_offset_s += d;
        }
        for r in &mut s.request {
            r.earliest_s += d;
        }
        let base = i as u32 * seeds.len();
        let shift = |k: u32, _: u32| (ctl.progress)(base + k, total);
        let e = ensemble(&Arc::new(Model::new(s, vec![])?), seeds, Control { cancel: ctl.cancel, progress: &shift })?;
        points.push(SweepPoint {
            delay_s: *d,
            all_pass: e.stats.shortfall.events == 0,
            accepted_by_deadline: e.stats.accepted_by_deadline,
        });
    }

    let first_fail = points.iter().position(|p| !p.all_pass);
    let last_pass = points.iter().rposition(|p| p.all_pass);
    let improves = points.windows(2).any(|w| w[1].accepted_by_deadline.mean > w[0].accepted_by_deadline.mean);
    Ok(DelaySweep {
        seeds,
        latest_observed_pass_s: last_pass.map(|i| points[i].delay_s),
        first_observed_failure_s: first_fail.map(|i| points[i].delay_s),
        non_monotone: improves || matches!((first_fail, last_pass), (Some(f), Some(p)) if p > f),
        points,
    })
}

/// edie samples of one run by detector and then by 450 s bin
pub type DetectorBins = Vec<Vec<lco_traffic::detector::Edie>>;

/// detector measurements for every seed
/// the scorer never sees anything else of the run
pub fn detector_runs(sc: &Scenario, det: &[DetectorSpec], seeds: SeedRange, ctl: Control<'_>) -> Result<Vec<(RunSummary, DetectorBins)>> {
    let model = Arc::new(Model::new(sc.clone(), det.to_vec())?);
    replicate(&model, seeds, ctl, |s| Ok((s.summary(), s.traffic.measurements().1.into_iter().map(|d| d.bins).collect())))
}
