//! long analyses to call directly or to run in the background as jobs

use crate::api::*;
use crate::engine::Engine;
use crate::error::{EngineError, EngineResult};
use crate::stream::lock;
use lco_bounds::{Budget, certify, latest_release, verify};
use lco_core::scenario::{Crew, Scenario, Vehicle};
use lco_core::{CrewId, VehicleId};
use lco_core::{ErrorCode, LcoError};
use lco_fleet::conflict::TestedRepair;
use lco_fleet::{ConflictReport, Effort, FleetProblem, Replay, analyse_with};
use lco_sim::experiments::{self as x, Control};
use lco_sim::{Model, Trace};
use lco_traffic::{Dest, Traffic};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub(crate) struct Job {
    id: JobId,
    cancel: AtomicBool,
    done: AtomicU32,
    total: AtomicU32,
    begun: Instant,
    outcome: Mutex<Option<(u64, EngineResult<JobResult>)>>,
}
impl Job {
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    fn info(&self) -> JobInfo {
        let o = lock(&self.outcome);
        let (state, error) = match &*o {
            None => (JobState::Running, None),
            Some((_, Ok(_))) => (JobState::Finished, None),
            Some((_, Err(e))) if e.code == ErrorCode::Cancelled => (JobState::Cancelled, None),
            Some((_, Err(e))) => (JobState::Failed, Some(e.clone())),
        };
        JobInfo {
            job: self.id.clone(),
            state,
            done: self.done.load(Ordering::Relaxed),
            total: self.total.load(Ordering::Relaxed),
            elapsed_ms: o.as_ref().map_or_else(|| self.begun.elapsed().as_millis() as u64, |x| x.0),
            error,
        }
    }
}

pub(crate) fn fleet_problem(m: &Arc<Model>) -> lco_core::Result<FleetProblem> {
    let mut t = Traffic::new(m.net.clone(), m.portals.clone(), m.routing(), vec![], m.contraflow()?, 1);
    FleetProblem::from_scenario(&m.sc, &mut |class, a, b| {
        let (a, b) = (&m.sites[m.building_ix[a] as usize], &m.sites[m.building_ix[b] as usize]);
        let to = Dest::Site { edge: b.edge, cell: b.cell };
        Some((t.route_ms(true, class, a.edge, to)? + 999) / 1000) // whole seconds rounded up
    })
}

/// the scenario with the vehicles and drivers of a tested repair as the search assumed them
fn repaired(sc: &Scenario, r: &TestedRepair) -> lco_core::Result<Scenario> {
    let mut sc = sc.clone();
    let mut quals: Vec<String> = sc.vehicle.iter().map(|v| v.required_qualification.clone()).filter(|q| !q.is_empty()).collect();
    quals.sort();
    quals.dedup();
    let hours = (sc.vehicle.iter().map(|v| v.shift_start_s).min(), sc.vehicle.iter().map(|v| v.shift_end_s).max());
    for k in 1..=r.added {
        if let Some(id) = &r.like {
            let v = sc.vehicle.iter().find(|v| v.id.0 == *id);
            let v = v.ok_or_else(|| LcoError::not_found(format!("vehicle {id}")))?.clone();
            sc.vehicle.push(Vehicle { id: VehicleId(format!("{id}-added-{k}")), fictional: true, ..v });
        }
        sc.crew.push(Crew {
            id: CrewId(format!("driver-added-{k}")),
            qualifications: quals.clone(),
            shift_start_s: hours.0.unwrap_or(0),
            shift_end_s: hours.1.unwrap_or(0),
            fictional: true,
        });
    }

    Ok(sc)
}

fn replay(m: &Arc<Model>, repair: Option<u32>, ctl: Control<'_>) -> lco_core::Result<Replay> {
    let seed = m.sc.run.seed;
    let rows = x::run_seed(m, seed, Trace::None, ctl)?.request_table();
    let limits = m.sc.request.iter().map(|q| q.latest_arrival_s as f64);
    let in_time: Vec<u32> =
        rows.iter().zip(limits).filter(|(r, by)| r.delivered_s.is_some_and(|t| t <= *by)).map(|(r, _)| r.people).collect();
    Ok(Replay {
        repair,
        seed,
        requested: rows.iter().map(|r| r.people).sum(),
        in_time: in_time.iter().sum(),
        requests: rows.len() as u32,
        requests_in_time: in_time.len() as u32,
    })
}

impl Engine {
    fn model(&self, h: &ScenarioHandle) -> EngineResult<Arc<Model>> {
        Ok(self.loaded(h)?.model.clone())
    }
    /// run blocking work such as [crate::historical::predict] on this engine's worker threads
    pub fn with_workers<T: Send>(&self, f: impl FnOnce() -> T + Send) -> T {
        self.inner.pool.install(f)
    }
    fn pooled<T: Send>(&self, f: impl FnOnce() -> lco_core::Result<T> + Send) -> EngineResult<T> {
        Ok(self.inner.pool.install(f)?)
    }

    // each of these blocks until done and start_job is the background form

    pub fn run_ensemble(&self, r: &EnsembleRequest, ctl: Control<'_>) -> EngineResult<x::Ensemble> {
        let m = self.model(&r.scenario)?;
        self.pooled(|| x::ensemble(&m, r.seeds, ctl))
    }
    /// paired comparison on the same seeds with the first plan as the reference
    pub fn compare_scenarios(&self, r: &CompareRequest, ctl: Control<'_>) -> EngineResult<x::Comparison> {
        let m = self.model(&r.scenario)?;
        self.pooled(|| x::compare(&m.sc, &r.plans, r.seeds, ctl))
    }
    pub fn optimize_plan(&self, r: &OptimizeRequest, ctl: Control<'_>) -> EngineResult<x::PlanSearch> {
        let m = self.model(&r.scenario)?;
        self.pooled(|| x::optimize(&m.sc, &r.config, ctl))
    }
    pub fn detect_conflicts(&self, r: &ConflictRequest, ctl: Control<'_>) -> EngineResult<ConflictReport> {
        let m = self.model(&r.scenario)?;
        if m.sc.request.is_empty() {
            return Err(EngineError::new(ErrorCode::MissingData, "the scenario has no transport requests"));
        }
        let each = r.node_limit.unwrap_or(5_000_000);
        let total = r.total_limit.unwrap_or(each.saturating_mul(20));
        self.pooled(|| {
            let effort = Effort { each, total, cancel: ctl.cancel, progress: ctl.progress };
            // every plan is timed on empty roads whether alone or together
            let mut found = analyse_with(&fleet_problem(&m)?, None, effort);
            ctl.check()?;
            if r.replay {
                found.replays.push(replay(&m, None, ctl)?);
                if let Some(i) = found.smallest_repair {
                    let sc = repaired(&m.sc, &found.repairs[i as usize])?;
                    let model = Arc::new(Model::new(sc, m.detectors.clone())?);
                    found.replays.push(replay(&model, Some(i), ctl)?);
                }
            }
            Ok(found)
        })
    }
    /// upper bound on what any plan can achieve with a separately checked proof
    pub fn feasibility_certificate(&self, r: &CertificateRequest) -> EngineResult<CertificateReport> {
        let m = self.model(&r.scenario)?;
        let (p, step_s, scope) = match &r.problem {
            CertificateProblem::Cut => {
                let p = m.sc.cut.clone();
                let p = p.ok_or_else(|| EngineError::new(ErrorCode::MissingData, "the scenario has no [cut] table"))?;
                (p, None, "the stated graph: fixed cohort, fixed releases, unlimited waiting")
            }
            CertificateProblem::Cohort { step_s, deadline_s } => (
                lco_sim::cohort::cohort_problem(&m, i64::from(*step_s), i64::from(*deadline_s))?,
                Some(*step_s),
                "household cars with fixed ready times against all portals; closures, turns, signals, \
                 spillback and other traffic are dropped, so the bound can only be optimistic",
            ),
        };
        let certificate = certify(&p, Budget::default())?;
        let independently_verified = verify(&p, &certificate).is_ok();
        let (latest_relaxed_pass, first_certified_failure) = latest_release(&p, Budget::default())?;
        Ok(CertificateReport {
            certificate,
            independently_verified,
            latest_relaxed_pass,
            first_certified_failure,
            step_s,
            released_too_late: p.sources.iter().filter(|x| x.release_tick >= p.deadline_tick).map(|x| x.vehicles).sum(),
            scope: scope.into(),
        })
    }
    pub fn stress_test(&self, r: &StressRequest, ctl: Control<'_>) -> EngineResult<x::StressReport> {
        let m = self.model(&r.scenario)?;
        self.pooled(|| x::stress(&m.sc, r.max_order, r.seeds, r.max_cases.unwrap_or(10_000), ctl))
    }
    pub fn sweep_release_delay(&self, r: &SweepRequest, ctl: Control<'_>) -> EngineResult<x::DelaySweep> {
        let m = self.model(&r.scenario)?;
        self.pooled(|| x::delay_sweep(&m.sc, &r.delays_s, r.seeds, ctl))
    }

    pub fn run_job(&self, r: &JobRequest, ctl: Control<'_>) -> EngineResult<JobResult> {
        Ok(match r {
            JobRequest::Ensemble(q) => JobResult::Ensemble(self.run_ensemble(q, ctl)?),
            JobRequest::Compare(q) => JobResult::Compare(self.compare_scenarios(q, ctl)?),
            JobRequest::Optimize(q) => JobResult::Optimize(self.optimize_plan(q, ctl)?),
            JobRequest::Conflicts(q) => JobResult::Conflicts(self.detect_conflicts(q, ctl)?),
            JobRequest::Certificate(q) => JobResult::Certificate(self.feasibility_certificate(q)?),
            JobRequest::Stress(q) => JobResult::Stress(self.stress_test(q, ctl)?),
            JobRequest::Sweep(q) => JobResult::Sweep(self.sweep_release_delay(q, ctl)?),
        })
    }

    /// start an analysis in the background
    ///
    /// an unknown scenario is refused immediately
    /// while other problems surface as a failed job
    pub fn start_job(&self, r: &JobRequest) -> EngineResult<JobInfo> {
        let h = match r {
            JobRequest::Ensemble(q) => &q.scenario,
            JobRequest::Compare(q) => &q.scenario,
            JobRequest::Optimize(q) => &q.scenario,
            JobRequest::Conflicts(q) => &q.scenario,
            JobRequest::Certificate(q) => &q.scenario,
            JobRequest::Stress(q) => &q.scenario,
            JobRequest::Sweep(q) => &q.scenario,
        };
        self.loaded(h)?;
        let runs = self.list_runs().len();
        let mut jobs = lock(&self.inner.jobs);
        self.check_room(runs + jobs.len())?;
        let job = Arc::new(Job {
            id: JobId(self.fresh("job")),
            cancel: AtomicBool::new(false),
            done: AtomicU32::new(0),
            total: AtomicU32::new(0),
            begun: Instant::now(),
            outcome: Mutex::new(None),
        });
        let info = job.info();

        // the worker holds the engine alive only while it computes
        let (engine, request, j) = (self.clone(), r.clone(), job.clone());
        std::thread::Builder::new()
            .name(format!("lco-{}", job.id.0))
            .spawn(move || {
                let progress = |d: u32, t: u32| {
                    j.done.fetch_max(d, Ordering::Relaxed);
                    j.total.store(t, Ordering::Relaxed);
                };
                let ctl = Control { cancel: &j.cancel, progress: &progress };
                let run = std::panic::AssertUnwindSafe(|| engine.run_job(&request, ctl));
                let r = std::panic::catch_unwind(run).unwrap_or_else(|_| Err(LcoError::invariant("internal error in analysis").into()));
                *lock(&j.outcome) = Some((j.begun.elapsed().as_millis() as u64, r));
            })
            .map_err(|e| EngineError::new(ErrorCode::Io, format!("cannot start a worker: {e}")))?;
        jobs.insert(job.id.clone(), job);
        Ok(info)
    }
    fn job(&self, id: &JobId) -> EngineResult<Arc<Job>> {
        let found = lock(&self.inner.jobs).get(id).cloned();
        found.ok_or_else(|| self.missing("job", &id.0))
    }
    pub fn job_info(&self, id: &JobId) -> EngineResult<JobInfo> {
        Ok(self.job(id)?.info())
    }
    /// stops between two simulated minutes
    ///
    /// conflict jobs stop within a few thousand search states
    /// but certificate jobs run to their limit
    pub fn cancel_job(&self, id: &JobId) -> EngineResult<JobInfo> {
        let j = self.job(id)?;
        j.stop();
        Ok(j.info())
    }
    pub fn job_result(&self, id: &JobId) -> EngineResult<JobResult> {
        let j = self.job(id)?;
        let o = lock(&j.outcome);
        match &*o {
            None => Err(EngineError::state("the job is still running", &id.0)),
            Some((_, r)) => r.clone(),
        }
    }
    pub fn release_job(&self, id: &JobId) -> EngineResult<()> {
        let j = lock(&self.inner.jobs).remove(id).ok_or_else(|| self.missing("job", &id.0))?;
        j.stop();
        Ok(())
    }
}
