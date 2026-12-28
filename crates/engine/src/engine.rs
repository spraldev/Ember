//! handles and background runs and everything a host can ask about them

use crate::api::*;
use crate::artifacts;
use crate::error::{EngineError, EngineResult};
use crate::jobs::Job;
use crate::replay::{Raw, Track};
use crate::statics;
use crate::stream::{Channel, ProgressStream, lock};
use lco_core::event::{Event, PersonState};
use lco_core::rng::RNG_SCHEME;
use lco_core::scenario::RunMode;
use lco_core::{DISCLAIMER, ErrorCode, Scenario};
use lco_sim::outcome::RunSummary;
use lco_sim::sim::{Role, Trace};
use lco_sim::{Checkpoint, Model, PersonOutcome, Sim};
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const SLICE: Duration = Duration::from_millis(4);
const PROGRESS_EVERY: Duration = Duration::from_millis(50);

pub(crate) struct Loaded {
    pub model: Arc<Model>,
    pub geometry_id: String,
}

struct Permits {
    free: Mutex<u32>,
    freed: Condvar,
}
impl Permits {
    fn with<T>(&self, f: impl FnOnce() -> T) -> T {
        struct Back<'a>(&'a Permits);
        impl Drop for Back<'_> {
            fn drop(&mut self) {
                *lock(&self.0.free) += 1;
                self.0.freed.notify_one();
            }
        }
        let mut n = lock(&self.free);
        while *n == 0 {
            n = self.freed.wait(n).unwrap_or_else(PoisonError::into_inner);
        }
        *n -= 1;
        drop(n);
        let _back = Back(self);
        f()
    }
}

/// what the worker has published so that readers never wait for the simulation itself
struct Record {
    state: RunState,
    error: Option<EngineError>,
    tick: u32,
    people: [u32; 8],
    vehicles_on_road: u32,
    track: Track,
    events: VecDeque<Event>,
    next_seq: u64,
    lost_events: bool,
    paths: Vec<Vec<(u32, u32)>>,
    checkpoints: Vec<(u32, Vec<u8>)>,
    summary: Option<RunSummary>,
    busy: Duration,
    listeners: Vec<Weak<Channel>>,
    last_progress: Instant,
}

struct Origin {
    parent: Option<RunId>,
    start_tick: u32,
}

pub(crate) struct Run {
    id: RunId,
    scenario: ScenarioHandle,
    model: Arc<Model>,
    geometry_id: String,
    seed: u64,
    frame_ticks: u32,
    checkpoint_ticks: u32,
    trace: Trace,
    origin: Origin,
    cfg: Arc<EngineConfig>,
    rec: Mutex<Record>,
    wake: Condvar,
    cancel: AtomicBool,
    /// None until the worker has built or restored it
    sim: Mutex<Option<Sim>>,
    waiting: AtomicU32,
    thread: Mutex<Option<JoinHandle<()>>>,
}

type Restore = Box<dyn FnOnce(&AtomicBool) -> lco_core::Result<Sim> + Send>;

pub(crate) struct Inner {
    pub cfg: Arc<EngineConfig>,
    prefix: String,
    next: AtomicU64,
    scenarios: Mutex<BTreeMap<ScenarioHandle, Arc<Loaded>>>,
    runs: Mutex<BTreeMap<RunId, Arc<Run>>>,
    pub jobs: Mutex<BTreeMap<JobId, Arc<Job>>>,
    permits: Arc<Permits>,
    pub pool: rayon::ThreadPool,
}

/// entry point whose clones share the same scenarios and runs and jobs
///
/// dropping the last clone cancels whatever is still running
#[derive(Clone)]
pub struct Engine {
    pub(crate) inner: Arc<Inner>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let runs = std::mem::take(&mut *lock(&self.runs));
        for r in runs.values() {
            r.stop();
        }
        for r in runs.values() {
            r.join();
        }
        for j in std::mem::take(&mut *lock(&self.jobs)).values() {
            j.stop();
        }
    }
}

pub(crate) fn people(c: &[u32; 8]) -> BTreeMap<PersonState, u32> {
    PersonState::ALL.into_iter().map(|s| (s, c[s as usize])).collect()
}

pub(crate) fn label(mode: RunMode) -> &'static str {
    match mode {
        RunMode::Synthetic => "Synthetic scenario",
        RunMode::HistoricalHindcast => "Retrospective hindcast",
        RunMode::PartialHindcast => "Traffic hindcast with partial historical inputs",
    }
}

impl Engine {
    /// panics if the operating system refuses to create threads
    pub fn new(cfg: EngineConfig) -> Self {
        let threads = match cfg.worker_threads {
            0 => std::thread::available_parallelism().map_or(1, |n| n.get() as u32),
            n => n,
        };
        let prefix = if cfg.instance.is_empty() {
            // unique per engine so a handle from an earlier session is recognised as foreign
            use std::hash::{BuildHasher, Hasher};
            format!("{:08x}", std::hash::RandomState::new().build_hasher().finish() as u32)
        } else {
            cfg.instance.clone()
        };
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads as usize)
            .thread_name(|i| format!("lco-job-{i}"))
            .build()
            .expect("thread pool");
        Self {
            inner: Arc::new(Inner {
                cfg: Arc::new(EngineConfig { worker_threads: threads, ..cfg }),
                prefix,
                next: AtomicU64::new(1),
                scenarios: Mutex::default(),
                runs: Mutex::default(),
                jobs: Mutex::default(),
                permits: Arc::new(Permits { free: Mutex::new(threads), freed: Condvar::new() }),
                pool,
            }),
        }
    }

    pub fn info(&self) -> EngineInfo {
        EngineInfo {
            engine_version: env!("CARGO_PKG_VERSION").into(),
            api_version: API_VERSION,
            scenario_schema_version: lco_core::SCENARIO_SCHEMA_VERSION,
            replay_version: u32::from(crate::replay::REPLAY_VERSION),
            rng_scheme: RNG_SCHEME.into(),
            disclaimer: DISCLAIMER.into(),
            worker_threads: self.inner.cfg.worker_threads,
        }
    }

    pub(crate) fn fresh(&self, kind: &str) -> String {
        format!("{kind}-{}-{}", self.inner.prefix, self.inner.next.fetch_add(1, Ordering::Relaxed))
    }

    /// tell a handle that was released from one that never existed
    pub(crate) fn missing(&self, kind: &str, id: &str) -> EngineError {
        let issued = id
            .strip_prefix(&format!("{kind}-{}-", self.inner.prefix))
            .and_then(|n| n.parse::<u64>().ok())
            .is_some_and(|n| n > 0 && n < self.inner.next.load(Ordering::Relaxed));
        let (code, why) = if issued {
            (ErrorCode::StaleHandle, "was released")
        } else if id.starts_with(&format!("{kind}-")) {
            (ErrorCode::StaleHandle, "belongs to another engine instance")
        } else {
            (ErrorCode::NotFound, "is not a known handle")
        };
        EngineError::new(code, format!("{kind} {id:?} {why}")).about(id)
    }

    pub fn list_mock_datasets(&self) -> Vec<MockDataset> {
        crate::mock::list()
    }

    pub fn read_source(&self, src: &DatasetSource) -> EngineResult<Scenario> {
        Ok(match src {
            DatasetSource::File { path } => {
                let p = Path::new(path);
                let file = if p.is_dir() { p.join("scenario.toml") } else { p.to_owned() };
                Scenario::load(&file)?
            }
            DatasetSource::Toml { text } => Scenario::from_toml(text)?,
            DatasetSource::Mock { name } => crate::mock::scenario(name)?,
        })
    }

    /// load and validate and compile a scenario
    ///
    /// takes seconds for a city-sized network so call it off the ui thread
    pub fn load_dataset(&self, src: &DatasetSource) -> EngineResult<ScenarioInfo> {
        self.register(self.read_source(src)?)
    }

    /// check a definition and list every problem instead of just the first
    pub fn validate(&self, src: &DatasetSource) -> EngineResult<ValidationReport> {
        let issues = match self.read_source(src) {
            Ok(sc) => {
                let i = sc.issues();
                if i.is_empty() {
                    // some rules only show when the network is compiled
                    Model::new(sc, vec![])
                        .err()
                        .map(|e| lco_core::validate::Issue { code: e.code, message: e.message })
                        .into_iter()
                        .collect()
                } else {
                    i
                }
            }
            Err(e) if matches!(src, DatasetSource::File { .. }) && e.code == ErrorCode::NotFound => return Err(e),
            Err(e) => vec![lco_core::validate::Issue { code: e.code, message: e.message }],
        };
        Ok(ValidationReport { valid: issues.is_empty(), issues })
    }

    pub fn create_scenario(&self, r: &CreateScenario) -> EngineResult<ScenarioInfo> {
        let bad = |m: &str| EngineError::new(ErrorCode::InvalidInput, m);
        let mut sc = match (&r.base, &r.definition) {
            (Some(b), None) => {
                let ids: Vec<_> = r.interventions.iter().map(|i| i.as_str().into()).collect();
                self.loaded(b)?.model.sc.with_interventions(&ids)?
            }
            (None, Some(d)) => {
                if !d.tables.is_empty() {
                    return Err(bad("an inline definition cannot refer to external tables"));
                }
                let ids: Vec<_> = r.interventions.iter().map(|i| i.as_str().into()).collect();
                d.with_interventions(&ids)?
            }
            _ => return Err(bad("give exactly one of `base` and `definition`")),
        };

        sc.apply(&r.patch)?;
        if let Some(id) = &r.id {
            sc.run.id.clone_from(id);
        }
        if let Some(t) = &r.title {
            sc.run.title.clone_from(t);
        }
        if let Some(h) = r.horizon_s {
            sc.run.horizon_s = i64::from(h);
        }
        if let Some(d) = r.deadline_s {
            sc.run.deadline_s = Some(i64::from(d));
        }
        self.register(sc)
    }

    fn register(&self, sc: Scenario) -> EngineResult<ScenarioInfo> {
        let model = Arc::new(Model::new(sc, vec![])?);
        let loaded = Arc::new(Loaded { geometry_id: statics::geometry_id(&model), model });
        let handle = ScenarioHandle(self.fresh("scenario"));
        lock(&self.inner.scenarios).insert(handle.clone(), loaded.clone());
        Ok(Self::describe(handle, &loaded))
    }

    fn describe(handle: ScenarioHandle, l: &Loaded) -> ScenarioInfo {
        let (m, sc) = (&l.model, &l.model.sc);
        let mut plans = vec!["base".to_string()];
        plans.extend(sc.plan.iter().map(|p| p.name.clone()).filter(|p| p != "base"));
        ScenarioInfo {
            handle,
            id: sc.run.id.clone(),
            title: sc.run.title.clone(),
            mode: sc.run.mode,
            label: label(sc.run.mode).into(),
            disclaimer: DISCLAIMER.into(),
            content_sha256: m.hash.clone(),
            epoch: sc.run.epoch.clone(),
            tick_ms: sc.run.tick_ms as u32,
            horizon_s: sc.run.horizon_s as u32,
            deadline_s: sc.run.deadline_s.map(|d| d as u32),
            crs: sc.run.crs.clone(),
            roads: sc.edge.len() as u32,
            buildings: sc.building.len() as u32,
            households: sc.household.len() as u32,
            persons_at_risk: m.at_risk.iter().filter(|x| **x).count() as u32,
            vehicles: sc.vehicle.len() as u32,
            requests: sc.request.len() as u32,
            plans,
            interventions: sc.intervention.iter().map(|i| i.id.0.clone()).collect(),
            has_cut_problem: sc.cut.is_some(),
            has_stress_problem: sc.stress.is_some(),
        }
    }

    pub(crate) fn loaded(&self, h: &ScenarioHandle) -> EngineResult<Arc<Loaded>> {
        let found = lock(&self.inner.scenarios).get(h).cloned();
        found.ok_or_else(|| self.missing("scenario", &h.0))
    }
    pub fn scenario_info(&self, h: &ScenarioHandle) -> EngineResult<ScenarioInfo> {
        Ok(Self::describe(h.clone(), &*self.loaded(h)?))
    }
    pub fn list_scenarios(&self) -> Vec<ScenarioInfo> {
        lock(&self.inner.scenarios).iter().map(|(h, l)| Self::describe(h.clone(), l)).collect()
    }
    /// the complete definition in canonical order
    pub fn scenario_definition(&self, h: &ScenarioHandle) -> EngineResult<Scenario> {
        Ok(self.loaded(h)?.model.sc.clone())
    }
    pub fn release_scenario(&self, h: &ScenarioHandle) -> EngineResult<()> {
        let gone = lock(&self.inner.scenarios).remove(h);
        gone.map(|_| ()).ok_or_else(|| self.missing("scenario", &h.0))
    }
    /// static map data to fetch once per geometry_id and keep
    pub fn geometry(&self, h: &ScenarioHandle, c: Coordinates) -> EngineResult<Geometry> {
        statics::geometry(&self.loaded(h)?.model, c)
    }
    pub fn fire_progression(&self, h: &ScenarioHandle, c: Coordinates) -> EngineResult<FireProgression> {
        statics::fire(&self.loaded(h)?.model, c)
    }

    pub fn start_run(&self, r: &StartRun) -> EngineResult<RunInfo> {
        let l = self.loaded(&r.scenario)?;
        let seed = r.seed.unwrap_or(l.model.sc.run.seed);
        if seed >= 1 << 53 {
            return Err(EngineError::new(ErrorCode::InvalidInput, "seed must be below 2^53"));
        }
        let (model, trace) = (l.model.clone(), r.trace);
        let make: Restore = Box::new(move |_| Sim::new(model, seed, trace));
        let dt = l.model.clock.ms(1);
        let ticks = |s: u32| -> EngineResult<u32> {
            let t = (i64::from(s) * 1000 / dt).max(1);
            if s == 0 { Err(EngineError::new(ErrorCode::InvalidInput, "intervals must be at least 1 s")) } else { Ok(t as u32) }
        };
        let frame_ticks = ticks(r.frame_interval_s.unwrap_or(10))?;
        let checkpoint_ticks = match r.checkpoint_every_s {
            Some(s) => ticks(s)?,
            None => (l.model.ticks / 8).max(1),
        };
        self.launch(
            r.scenario.clone(),
            &l,
            seed,
            trace,
            frame_ticks,
            checkpoint_ticks,
            Origin { parent: None, start_tick: 0 },
            r.paused,
            make,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn launch(
        &self,
        scenario: ScenarioHandle,
        l: &Loaded,
        seed: u64,
        trace: Trace,
        frame_ticks: u32,
        checkpoint_ticks: u32,
        origin: Origin,
        paused: bool,
        make: Restore,
    ) -> EngineResult<RunInfo> {
        let mut runs = lock(&self.inner.runs);
        self.check_room(runs.len() + lock(&self.inner.jobs).len())?;
        let run = Arc::new(Run {
            id: RunId(self.fresh("run")),
            scenario,
            model: l.model.clone(),
            geometry_id: l.geometry_id.clone(),
            seed,
            frame_ticks,
            checkpoint_ticks,
            trace,
            cfg: self.inner.cfg.clone(),
            rec: Mutex::new(Record {
                state: if paused { RunState::Paused } else { RunState::Running },
                error: None,
                tick: origin.start_tick,
                people: [0; 8],
                vehicles_on_road: 0,
                track: Track::default(),
                events: VecDeque::new(),
                next_seq: 0,
                lost_events: false,
                paths: vec![],
                checkpoints: vec![],
                summary: None,
                busy: Duration::ZERO,
                listeners: vec![],
                last_progress: Instant::now(),
            }),
            origin,
            wake: Condvar::new(),
            cancel: AtomicBool::new(false),
            sim: Mutex::new(None),
            waiting: AtomicU32::new(0),
            thread: Mutex::new(None),
        });

        let info = run.info();
        let (r, permits) = (run.clone(), self.inner.permits.clone());
        let worker = std::thread::Builder::new()
            .name(format!("lco-{}", run.id.0))
            .spawn(move || r.work(&permits, make))
            .map_err(|e| EngineError::new(ErrorCode::Io, format!("cannot start a worker: {e}")))?;
        *lock(&run.thread) = Some(worker);
        runs.insert(run.id.clone(), run);
        Ok(info)
    }

    pub(crate) fn check_room(&self, used: usize) -> EngineResult<()> {
        if used >= self.inner.cfg.max_handles as usize {
            return Err(EngineError::new(ErrorCode::BudgetExceeded, format!("{used} runs and jobs exist; release some first")));
        }
        Ok(())
    }

    fn run(&self, id: &RunId) -> EngineResult<Arc<Run>> {
        let found = lock(&self.inner.runs).get(id).cloned();
        found.ok_or_else(|| self.missing("run", &id.0))
    }

    pub fn run_info(&self, id: &RunId) -> EngineResult<RunInfo> {
        Ok(self.run(id)?.info())
    }
    pub fn list_runs(&self) -> Vec<RunInfo> {
        let runs: Vec<_> = lock(&self.inner.runs).values().cloned().collect();
        runs.iter().map(|r| r.info()).collect()
    }
    /// stop after the current slice and so within a few milliseconds
    ///
    /// pausing twice is fine
    pub fn pause_run(&self, id: &RunId) -> EngineResult<RunInfo> {
        self.run(id)?.switch(RunState::Paused)
    }
    pub fn resume_run(&self, id: &RunId) -> EngineResult<RunInfo> {
        self.run(id)?.switch(RunState::Running)
    }
    /// ask a run to stop for good and return at once
    ///
    /// the cancelled event confirms it while cancelling a finished run changes nothing
    pub fn cancel_run(&self, id: &RunId) -> EngineResult<RunInfo> {
        let r = self.run(id)?;
        r.stop();
        Ok(r.info())
    }
    /// cancel if necessary then wait for the worker and free all memory of the run
    pub fn release_run(&self, id: &RunId) -> EngineResult<()> {
        let r = lock(&self.inner.runs).remove(id).ok_or_else(|| self.missing("run", &id.0))?;
        r.stop();
        r.join();
        Ok(())
    }
    /// advance a paused run by exactly ticks or to its end on the calling thread
    pub fn step_run(&self, s: &StepRun) -> EngineResult<StepResult> {
        let r = self.run(&s.run)?;
        if !(1..=100_000).contains(&s.ticks) {
            return Err(EngineError::new(ErrorCode::InvalidInput, "ticks must be 1..=100000"));
        }
        let state = lock(&r.rec).state;
        if state != RunState::Paused {
            return Err(EngineError::state(format!("cannot step a run that is {state:?}; pause it first"), &r.id.0));
        }
        let frame = r.with_sim(|sim| {
            for _ in 0..s.ticks {
                if sim.is_finished() || r.cancel.load(Ordering::Relaxed) {
                    break;
                }
                r.advance(sim)?;
            }
            Ok(s.include_frame.then(|| r.raw_frame(sim).to_frame()))
        })?;
        r.wake.notify_all();
        Ok(StepResult { progress: r.progress(), frame })
    }

    pub fn progress(&self, id: &RunId) -> EngineResult<Progress> {
        Ok(self.run(id)?.progress())
    }
    /// updates from now on
    ///
    /// a run that already ended delivers its final event immediately
    pub fn subscribe(&self, id: &RunId) -> EngineResult<ProgressStream> {
        let r = self.run(id)?;
        let (weak, stream) = Channel::open(self.inner.cfg.channel_capacity as usize);
        let mut rec = lock(&r.rec);
        if let Some(c) = weak.upgrade() {
            match r.final_event(&rec) {
                Some(e) => c.send(e),
                None => rec.listeners.push(weak),
            }
        }
        Ok(stream)
    }

    /// totals so far which are final once the run has finished
    pub fn run_summary(&self, id: &RunId) -> EngineResult<RunSummary> {
        let r = self.run(id)?;
        if let Some(s) = lock(&r.rec).summary.clone() {
            return Ok(s);
        }
        r.with_sim(|s| Ok(s.summary()))
    }
    pub fn person_outcomes(&self, q: &PersonQuery) -> EngineResult<PersonPage> {
        page_limit(q.limit, 10_000)?;
        let r = self.run(&q.run)?;
        let ids: Vec<usize> = (0..r.model.at_risk.len()).filter(|p| r.model.at_risk[*p]).collect();
        let want: Vec<usize> = ids.iter().skip(q.offset as usize).take(q.limit as usize).copied().collect();
        let items = r.with_sim(|s| Ok(want.iter().map(|p| s.person_outcome(*p)).collect()))?;
        Ok(PersonPage { total: ids.len() as u32, items })
    }
    pub fn updates_since(&self, q: &UpdatesSince) -> EngineResult<IncrementalUpdate> {
        let limit = q.limit.unwrap_or(1000);
        page_limit(limit, 10_000)?;
        let r = self.run(&q.run)?;
        let rec = lock(&r.rec);
        let from = rec.events.partition_point(|e| e.seq < q.since_seq);
        let events: Vec<Event> = rec.events.iter().skip(from).take(limit as usize).cloned().collect();
        let more = rec.events.len() - from > events.len();
        let oldest = rec.events.front().map_or(rec.next_seq, |e| e.seq);

        Ok(IncrementalUpdate {
            run: r.id.clone(),
            state: rec.state,
            t_s: r.seconds(rec.tick),
            people: people(&rec.people),
            next_seq: if more { events.last().map_or(q.since_seq, |e| e.seq + 1) } else { rec.next_seq.max(q.since_seq) },
            more,
            gap: rec.lost_events && q.since_seq < oldest,
            events,
            frames: rec.track.len(),
        })
    }

    pub fn replay_info(&self, id: &RunId) -> EngineResult<ReplayInfo> {
        let r = self.run(id)?;
        let rec = lock(&r.rec);
        Ok(ReplayInfo {
            run: r.id.clone(),
            replay_version: u32::from(crate::replay::REPLAY_VERSION),
            geometry_id: r.geometry_id.clone(),
            frames: rec.track.len(),
            first_s: r.seconds(r.origin.start_tick),
            frame_interval_s: r.seconds(r.frame_ticks),
            keyframe_every: r.cfg.keyframe_every.max(1),
            bytes: rec.track.bytes,
            truncated: rec.track.truncated,
        })
    }
    /// one frame as an object
    ///
    /// [Engine::replay_batch] is the better fit for many frames
    pub fn replay_frame(&self, id: &RunId, index: u32) -> EngineResult<Frame> {
        let r = self.run(id)?;
        let raw = lock(&r.rec).track.frame(index, r.cfg.keyframe_every)?;
        Ok(raw.to_frame())
    }
    pub fn replay_seek(&self, id: &RunId, t_s: f64) -> EngineResult<u32> {
        let r = self.run(id)?;
        let n = lock(&r.rec).track.len();
        let first = r.seconds(r.origin.start_tick);
        if n == 0 || !t_s.is_finite() || t_s < first {
            return Err(EngineError::new(ErrorCode::NotFound, format!("no frame at {t_s} s; recording starts at {first} s")).about(&r.id.0));
        }
        Ok((((t_s - first) / r.seconds(r.frame_ticks)) as u32).min(n - 1))
    }
    pub fn replay_batch(&self, q: &FrameRange) -> EngineResult<Vec<u8>> {
        page_limit(q.count, 2000)?;
        let r = self.run(&q.run)?;
        let rec = lock(&r.rec);
        Ok(rec.track.batch(q.from, q.count, r.cfg.keyframe_every)?)
    }

    pub fn household_trajectories(&self, q: &TrajectoryQuery) -> EngineResult<TrajectoryPage> {
        page_limit(q.limit, 1000)?;
        let r = self.run(&q.run)?;
        let sc = &r.model.sc;
        let all: Vec<usize> = if q.households.is_empty() {
            (0..sc.household.len()).collect()
        } else {
            q.households
                .iter()
                .map(|h| {
                    sc.household
                        .binary_search_by(|x| x.id.as_str().cmp(h))
                        .or_else(|_| sc.household.iter().position(|x| x.id.as_str() == h).ok_or(()))
                        .map_err(|()| EngineError::new(ErrorCode::NotFound, format!("household {h:?}")).about(h.as_str()))
                })
                .collect::<EngineResult<_>>()?
        };
        let want: Vec<usize> = all.iter().skip(q.offset as usize).take(q.limit as usize).copied().collect();
        // people of one household and then the vehicles that carried them
        type Rows = (Vec<PersonOutcome>, Vec<(u32, String, Vec<String>)>);
        let rows: Vec<Rows> = r.with_sim(|s| {
            let mut own: BTreeMap<usize, Vec<u32>> = want.iter().map(|h| (*h, vec![])).collect();
            for (v, role) in s.st.roles.iter().enumerate() {
                if let Role::Household { house, .. } = role
                    && let Some(x) = own.get_mut(&(*house as usize))
                {
                    x.push(v as u32);
                }
            }
            Ok(want
                .iter()
                .map(|h| {
                    let persons = r.model.members[*h].iter().map(|p| s.person_outcome(*p as usize)).collect();
                    let cars = own[h]
                        .iter()
                        .map(|v| {
                            let riders = s.riders(*v).iter().map(|p| sc.person[*p as usize].id.0.clone()).collect();
                            (*v, s.vehicle_name(*v), riders)
                        })
                        .collect();
                    (persons, cars)
                })
                .collect())
        })?;
        let rec = lock(&r.rec);
        let items = want
            .iter()
            .zip(rows)
            .map(|(h, (persons, cars))| HouseholdTrajectory {
                household: sc.household[*h].id.0.clone(),
                building: r.model.house_building[*h],
                persons,
                vehicles: cars
                    .into_iter()
                    .map(|(vehicle, name, riders)| VehicleTrajectory {
                        vehicle,
                        name,
                        riders,
                        path: rec
                            .paths
                            .get(vehicle as usize)
                            .into_iter()
                            .flatten()
                            .map(|(t, e)| RoadEntry { road: *e, enter_s: r.seconds(*t) })
                            .collect(),
                    })
                    .collect(),
            })
            .collect();
        Ok(TrajectoryPage { total: all.len() as u32, items })
    }

    /// space-mean speeds in 15-minute bins including vehicles still on the road
    pub fn road_congestion(&self, q: &CongestionQuery) -> EngineResult<CongestionReport> {
        let r = self.run(&q.run)?;
        let net = &r.model.net;
        if let Some(e) = q.roads.iter().find(|e| **e as usize >= net.edges.len()) {
            return Err(EngineError::new(ErrorCode::NotFound, format!("road {e} of {}", net.edges.len())));
        }
        let (cells, bin_ms, now) = r.with_sim(|s| Ok((s.traffic.measurements().0, s.traffic.bin_ms, s.now_ms())))?;
        let per = cells.len() / net.edges.len().max(1);
        let b = bin_ms as f64 / 1000.0;
        let (from, to) = (q.from_s.unwrap_or(0.0), q.to_s.unwrap_or(f64::INFINITY));
        if from.is_nan() || to.is_nan() || from >= to {
            return Err(EngineError::new(ErrorCode::InvalidInput, "from_s must lie before to_s"));
        }
        let bins: Vec<usize> =
            (0..per).filter(|k| (*k as f64) * b < to && (*k + 1) as f64 * b > from && (*k as i64) * bin_ms < now).collect();
        let pick: Vec<usize> =
            if q.roads.is_empty() { (0..net.edges.len()).collect() } else { q.roads.iter().map(|e| *e as usize).collect() };

        let roads = pick
            .into_iter()
            .filter_map(|e| {
                let row: Vec<_> = bins.iter().map(|k| cells[e * per + k]).collect();
                if row.iter().all(|x| x.time_ms == 0) {
                    return None;
                }
                let speed: Vec<Option<f64>> = row.iter().map(|x| x.speed_mps()).collect();
                Some(RoadCongestion {
                    road: e as u32,
                    relative_speed: speed.iter().map(|v| v.map(|v| v / net.edges[e].v_mps)).collect(),
                    mean_vehicles: bins
                        .iter()
                        .zip(&row)
                        .map(|(k, x)| x.time_ms as f64 / (now - *k as i64 * bin_ms).clamp(1, bin_ms) as f64)
                        .collect(),
                    speed_mps: speed,
                })
            })
            .collect();
        Ok(CongestionReport { run: r.id.clone(), bin_start_s: bins.iter().map(|k| *k as f64 * b).collect(), bin_s: b, roads })
    }

    /// continue a run under changed conditions from an earlier second
    ///
    /// the parent is untouched and with an empty patch the branch repeats it exactly
    pub fn branch_run(&self, b: &BranchRun) -> EngineResult<RunInfo> {
        let p = self.run(&b.run)?;
        let dt = p.model.clock.ms(1);
        let at_ms = i64::from(b.at_s) * 1000;
        if at_ms % dt != 0 {
            return Err(EngineError::new(ErrorCode::InvalidInput, "at_s is not a whole number of ticks"));
        }
        let at = (at_ms / dt) as u32;
        let (start, nearest) = {
            let rec = lock(&p.rec);
            if at > rec.tick || at >= p.model.ticks || at < p.origin.start_tick {
                return Err(EngineError::new(
                    ErrorCode::InvalidInput,
                    format!(
                        "cannot branch at {} s: the run covers {} to {} s",
                        b.at_s,
                        p.seconds(p.origin.start_tick),
                        p.seconds(rec.tick)
                    ),
                )
                .about(&p.id.0));
            }
            (at, rec.checkpoints.iter().rev().find(|c| c.0 <= at).map(|c| c.1.clone()))
        };

        // reject a bad patch now rather than from the worker
        let model = if b.patch.is_empty() { p.model.clone() } else { Arc::new(p.model.amended(&b.patch, i64::from(b.at_s))?) };
        let l = Loaded { geometry_id: p.geometry_id.clone(), model };
        let (parent, seed, trace, patch) = (p.model.clone(), p.seed, p.trace, b.patch.clone());
        let make: Restore = Box::new(move |cancel| {
            let mut s = match nearest {
                Some(c) => Sim::restore(parent, Checkpoint::from_bytes(&c)?, Trace::None)?,
                None => Sim::new(parent, seed, Trace::None)?,
            };
            while s.tick() < start {
                if cancel.load(Ordering::Relaxed) {
                    return Err(lco_core::LcoError::cancelled());
                }
                s.step()?;
            }
            s.branch(&patch, trace)
        });
        let origin = Origin { parent: Some(p.id.clone()), start_tick: start };
        self.launch(p.scenario.clone(), &l, p.seed, p.trace, p.frame_ticks, p.checkpoint_ticks, origin, b.paused, make)
    }

    pub fn export_run(&self, r: &ExportRun) -> EngineResult<ExportResult> {
        let run = self.run(&r.run)?;
        let state = lock(&run.rec).state;
        if state != RunState::Finished {
            return Err(EngineError::state(format!("only finished runs can be exported; this one is {state:?}"), &run.id.0));
        }
        let events: Vec<Event> = lock(&run.rec).events.iter().cloned().collect();
        run.with_sim(|s| artifacts::write_run(s, &events, Path::new(&r.directory), "export_run"))
    }
}

pub(crate) fn page_limit(n: u32, max: u32) -> EngineResult<()> {
    if (1..=max).contains(&n) { Ok(()) } else { Err(EngineError::new(ErrorCode::InvalidInput, format!("limit must be 1..={max}"))) }
}

impl Run {
    fn seconds(&self, tick: u32) -> f64 {
        self.model.clock.ms(tick) as f64 / 1000.0
    }

    fn info(&self) -> RunInfo {
        let rec = lock(&self.rec);
        RunInfo {
            run: self.id.clone(),
            scenario: self.scenario.clone(),
            seed: self.seed,
            state: rec.state,
            parent: self.origin.parent.clone(),
            start_s: self.seconds(self.origin.start_tick),
            geometry_id: self.geometry_id.clone(),
            error: rec.error.clone(),
        }
    }

    fn progress(&self) -> Progress {
        self.progress_of(&lock(&self.rec))
    }
    fn progress_of(&self, rec: &Record) -> Progress {
        let done = self.seconds(rec.tick.saturating_sub(self.origin.start_tick));
        let busy = rec.busy.as_secs_f64();
        Progress {
            run: self.id.clone(),
            state: rec.state,
            tick: rec.tick,
            ticks: self.model.ticks,
            t_s: self.seconds(rec.tick),
            horizon_s: self.seconds(self.model.ticks),
            fraction: f64::from(rec.tick) / f64::from(self.model.ticks.max(1)),
            people: people(&rec.people),
            vehicles_on_road: rec.vehicles_on_road,
            frames: rec.track.len(),
            next_seq: rec.next_seq,
            elapsed_ms: rec.busy.as_millis() as u64,
            simulated_seconds_per_second: if busy > 0.0 { done / busy } else { 0.0 },
            dropped_updates: 0,
        }
    }

    fn publish(&self, rec: &mut Record, e: &RunEvent) {
        rec.listeners.retain(|l| {
            l.upgrade().is_some_and(|c| {
                c.send(e.clone());
                true
            })
        });
        if e.is_terminal() {
            rec.listeners.clear();
        }
    }

    fn final_event(&self, rec: &Record) -> Option<RunEvent> {
        let run = self.id.clone();
        match rec.state {
            RunState::Finished => rec.summary.clone().map(|summary| RunEvent::Finished { run, summary }),
            RunState::Cancelled => Some(RunEvent::Cancelled { run }),
            RunState::Failed => Some(RunEvent::Failed { run, error: rec.error.clone().expect("failed runs have an error") }),
            RunState::Paused | RunState::Running => None,
        }
    }

    fn switch(&self, to: RunState) -> EngineResult<RunInfo> {
        {
            let mut rec = lock(&self.rec);
            if rec.state.is_terminal() || self.cancel.load(Ordering::Relaxed) {
                return Err(EngineError::state(format!("the run is already {:?}", rec.state), &self.id.0));
            }
            if rec.state != to {
                rec.state = to;
                self.publish(&mut rec, &RunEvent::StateChanged { run: self.id.clone(), state: to });
            }
        }
        self.wake.notify_all();
        Ok(self.info())
    }

    fn stop(&self) {
        let rec = lock(&self.rec);
        if !rec.state.is_terminal() {
            self.cancel.store(true, Ordering::Relaxed);
        }
        drop(rec);
        self.wake.notify_all();
    }
    fn join(&self) {
        let t = lock(&self.thread).take();
        if let Some(t) = t.filter(|t| t.thread().id() != std::thread::current().id()) {
            let _ = t.join();
        }
    }

    /// exclusive access between two slices
    /// waits while the worker is still building the run
    fn with_sim<T>(&self, f: impl FnOnce(&mut Sim) -> EngineResult<T>) -> EngineResult<T> {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let out = loop {
            let mut g = lock(&self.sim);
            if let Some(s) = g.as_mut() {
                break f(s);
            }
            drop(g);
            let rec = lock(&self.rec);
            if rec.state.is_terminal() {
                let why = rec.error.clone();
                break Err(why.unwrap_or_else(|| EngineError::state("the run was cancelled before it produced anything", &self.id.0)));
            }
            let _ = self.wake.wait_timeout(rec, Duration::from_millis(5));
        };
        self.waiting.fetch_sub(1, Ordering::SeqCst);
        out
    }

    fn raw_frame(&self, s: &Sim) -> Raw {
        let m = &self.model;
        let mut vehicles = vec![];
        for (v, x) in s.traffic.st.vehicles.iter().enumerate() {
            if !x.active {
                continue;
            }
            let Some((e, at)) = s.traffic.position(lco_traffic::VehIx(v as u32)) else { continue };
            let kind = match s.st.roles[v] {
                Role::Household { .. } => 0,
                Role::Fleet { .. } => 1,
                Role::Background { .. } => 2,
            };
            vehicles.push((v as u32, e.0 << 2 | kind, (at * 10.0).round() as u32)); // decimetres
        }
        let mut roads = vec![];
        for (e, n) in s.traffic.st.edge_count.iter().enumerate().filter(|(_, n)| **n > 0) {
            let room: i64 = m.net.edges[e].slots().map(|k| m.net.slots[k].storage.0).sum();
            let fill = s.traffic.edge_occupancy_mpcu(lco_core::EdgeIx(e as u32)) * 1000 / room.max(1);
            roads.push((e as u32, *n, fill as u32));
        }
        let shut = |c: &lco_traffic::kernel::EdgeControl| c.ban || c.block;
        Raw {
            index: 0,
            tick: s.tick(),
            tick_ms: m.clock.ms(1) as u32,
            people: s.st.counts,
            vehicles,
            roads,
            closed: s.traffic.st.control.iter().enumerate().filter(|(_, c)| shut(c)).map(|(e, _)| e as u32).collect(),
        }
    }

    /// one tick and then publish what changed
    fn advance(&self, s: &mut Sim) -> EngineResult<()> {
        let begun = Instant::now();
        s.step()?;
        let events = s.drain_events();
        let tick = s.tick();
        let since = tick - self.origin.start_tick;
        let done = s.is_finished();
        let frame = (since.is_multiple_of(self.frame_ticks) || done).then(|| self.raw_frame(s));
        let snapshot = (since.is_multiple_of(self.checkpoint_ticks) && !done).then(|| s.checkpoint().to_bytes()).transpose()?;
        let summary = done.then(|| s.summary());

        let mut rec = lock(&self.rec);
        rec.tick = tick;
        rec.people = s.st.counts;
        rec.vehicles_on_road = s.traffic.st.in_network;
        self.keep_events(&mut rec, events, s.st.seq);
        rec.paths.resize(s.st.roles.len(), vec![]);
        for (v, e) in s.last_entered() {
            rec.paths[v.0 as usize].push((tick, e.0));
        }
        if let Some(f) = frame {
            rec.track.push(f, self.cfg.keyframe_every, self.cfg.max_replay_bytes);
        }
        rec.checkpoints.extend(snapshot.map(|c| (tick, c)));
        rec.busy += begun.elapsed();
        if done {
            rec.state = RunState::Finished;
            rec.summary = summary;
            let e = self.final_event(&rec).expect("finished");
            self.publish(&mut rec, &e);
        } else if rec.last_progress.elapsed() >= PROGRESS_EVERY && !rec.listeners.is_empty() {
            rec.last_progress = Instant::now();
            let progress = self.progress_of(&rec);
            self.publish(&mut rec, &RunEvent::Progress { progress });
        }
        Ok(())
    }

    fn keep_events(&self, rec: &mut Record, events: Vec<Event>, next_seq: u64) {
        rec.events.extend(events);
        rec.next_seq = next_seq;
        while rec.events.len() > self.cfg.max_events as usize {
            rec.events.pop_front();
            rec.lost_events = true;
        }
    }

    fn work(self: Arc<Self>, permits: &Permits, make: Restore) {
        let body = std::panic::AssertUnwindSafe(|| self.drive(permits, make));
        let r = std::panic::catch_unwind(body).unwrap_or_else(|p| {
            let what = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| (*s).to_string()));
            Err(EngineError::new(ErrorCode::InvariantViolation, format!("internal error: {}", what.unwrap_or_default())))
        });
        let mut rec = lock(&self.rec);
        if !rec.state.is_terminal() {
            match r {
                Err(e) if e.code != ErrorCode::Cancelled => {
                    rec.state = RunState::Failed;
                    rec.error = Some(e.about(&self.id.0));
                }
                _ => rec.state = RunState::Cancelled,
            }
            let e = self.final_event(&rec).expect("terminal");
            self.publish(&mut rec, &e);
        }
        drop(rec);
        self.wake.notify_all();
    }

    /// worker loop that returns when finished or cancelled
    fn drive(&self, permits: &Permits, make: Restore) -> EngineResult<()> {
        let mut first = permits.with(|| make(&self.cancel))?;
        {
            let events = first.drain_events();
            let frame = self.raw_frame(&first);
            let mut rec = lock(&self.rec);
            rec.people = first.st.counts;
            self.keep_events(&mut rec, events, first.st.seq);
            rec.track.push(frame, self.cfg.keyframe_every, self.cfg.max_replay_bytes);
        }
        *lock(&self.sim) = Some(first);
        self.wake.notify_all();

        loop {
            {
                let mut rec = lock(&self.rec);
                while rec.state == RunState::Paused && !self.cancel.load(Ordering::Relaxed) {
                    rec = self.wake.wait(rec).unwrap_or_else(PoisonError::into_inner);
                }
                if rec.state.is_terminal() {
                    return Ok(());
                }
            }
            if self.cancel.load(Ordering::Relaxed) {
                return Err(EngineError::new(ErrorCode::Cancelled, "cancelled"));
            }
            while self.waiting.load(Ordering::SeqCst) > 0 && !self.cancel.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_micros(50));
            }
            permits.with(|| -> EngineResult<()> {
                let mut g = lock(&self.sim);
                let s = g.as_mut().expect("built above");
                let begun = Instant::now();
                while begun.elapsed() < SLICE {
                    if s.is_finished() || self.cancel.load(Ordering::Relaxed) || lock(&self.rec).state != RunState::Running {
                        break;
                    }
                    self.advance(s)?;
                }
                Ok(())
            })?;
        }
    }
}
