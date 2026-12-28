//! lco is a thin command line over [lco_engine]
//! it parses arguments then calls the library and prints what the library wrote
//! it computes nothing itself

use clap::{Args, Parser, Subcommand, ValueEnum};
use lco_engine::api::*;
use lco_engine::evidence::Historical;
use lco_engine::historical::{self, Verdict};
use lco_engine::{Control, DISCLAIMER, Engine, EngineError, EngineResult, ErrorCode, OptimizeConfig, SeedRange, Trace};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const CODES: &str = "\
Exit codes:
  0  finished; a scientific miss is a finished result
  1  internal error (a bug)          8  corrupt data
  2  wrong command line              9  required evidence missing
  3  invalid input                  10  size or memory budget exceeded
  4  unsupported schema version     11  cancelled
  5  not found                      12  file system error
  6  output already exists          13  operation not possible in this state
  7  stale or altered lock          14  finished without a complete answer";

/// Compare hypothetical wildfire evacuation plans. Research simulation, synthetic population,
/// unsuitable for live evacuation decisions.
#[derive(Parser)]
#[command(name = "lco", version, after_help = CODES)]
struct Cli {
    #[command(flatten)]
    global: Global,
    #[command(subcommand)]
    command: Command,
}
#[derive(Args)]
struct Global {
    /// Worker threads; 0 uses every core. Results do not depend on it.
    #[arg(long, global = true, default_value_t = 0)]
    threads: u32,
    /// Promise not to use the network. This program never does; the flag is accepted for scripts.
    #[arg(long, global = true)]
    offline: bool,
    /// Accept an output directory finished earlier by the same command and input, and continue
    /// an interrupted predict.
    #[arg(long, global = true)]
    resume: bool,
    /// Print results as JSON instead of text.
    #[arg(long, global = true)]
    json: bool,
}
#[derive(Clone, Copy, ValueEnum)]
enum TraceArg {
    /// Outcomes only.
    None,
    /// Every change of a person, household or vehicle.
    Events,
    /// Also every road entered by every vehicle.
    Full,
}
impl From<TraceArg> for Trace {
    fn from(t: TraceArg) -> Self {
        match t {
            TraceArg::None => Self::None,
            TraceArg::Events => Self::Events,
            TraceArg::Full => Self::Full,
        }
    }
}
fn seeds(s: &str) -> Result<SeedRange, String> {
    let (a, b) = s.split_once("..").ok_or("write a half-open range such as 0..100")?;
    let n = |x: &str| x.trim().parse::<u64>().map_err(|e| format!("{x:?}: {e}"));
    SeedRange::new(n(a)?, n(b)?).map_err(|e| e.message)
}

#[derive(Subcommand)]
enum Command {
    /// Check a scenario and list every problem.
    Validate { scenario: PathBuf },
    /// Run one seed.
    Simulate {
        scenario: PathBuf,
        /// Defaults to the scenario's own seed.
        #[arg(long)]
        seed: Option<u64>,
        #[arg(long, value_enum, default_value_t = TraceArg::Events)]
        trace: TraceArg,
        #[arg(long)]
        out: PathBuf,
    },
    /// Continue a finished run from an earlier second with changes.
    Branch {
        /// Directory written by simulate or branch.
        run: PathBuf,
        #[arg(long)]
        at_s: u32,
        /// TOML file with a [[patch]] list. Without it the branch repeats its parent.
        #[arg(long)]
        patch: Option<PathBuf>,
        #[arg(long, value_enum, default_value_t = TraceArg::Events)]
        trace: TraceArg,
        #[arg(long)]
        out: PathBuf,
    },
    /// Many seeds of one scenario.
    Ensemble {
        scenario: PathBuf,
        #[arg(long, value_parser = seeds, default_value = "0..100")]
        seeds: SeedRange,
        #[arg(long)]
        out: PathBuf,
    },
    /// Do plans that work alone fail together?
    Conflicts {
        scenario: PathBuf,
        /// Search until the answer is proven, and fail with code 14 if it cannot be.
        #[arg(long)]
        exact: bool,
        /// Search states before giving up.
        #[arg(long)]
        node_limit: Option<u64>,
        /// Also simulate the plan and its smallest working repair.
        #[arg(long)]
        replay: bool,
        #[arg(long)]
        out: PathBuf,
    },
    /// Upper bound on the vehicles any plan can deliver, with its proof.
    Bound {
        scenario: PathBuf,
        /// Fail with code 14 unless the independent verifier accepts the certificate.
        #[arg(long)]
        verify: bool,
        /// Bound the scenario's own cars at this time step instead of its [cut] table.
        #[arg(long, requires = "deadline_s")]
        step_s: Option<u32>,
        #[arg(long, requires = "step_s")]
        deadline_s: Option<u32>,
        #[arg(long)]
        out: PathBuf,
    },
    /// Plans on the same seeds. The first one is the reference.
    Compare {
        scenario: PathBuf,
        #[arg(long, value_delimiter = ',', required = true)]
        plans: Vec<String>,
        #[arg(long, value_parser = seeds, default_value = "0..100")]
        seeds: SeedRange,
        #[arg(long)]
        out: PathBuf,
    },
    /// Combinations of failures, smallest first.
    Stress {
        scenario: PathBuf,
        #[arg(long, default_value_t = 2)]
        max_order: u32,
        /// Used by failures that need the full simulation.
        #[arg(long, value_parser = seeds, default_value = "0..10")]
        seeds: SeedRange,
        #[arg(long)]
        max_cases: Option<u32>,
        #[arg(long)]
        out: PathBuf,
    },
    /// Best bundle of interventions within a budget.
    Optimize {
        scenario: PathBuf,
        #[arg(long)]
        budget: i64,
        #[arg(long, value_parser = seeds, default_value = "1000..1100")]
        search_seeds: SeedRange,
        /// Never used during the search.
        #[arg(long, value_parser = seeds, default_value = "2000..2200")]
        evaluation_seeds: SeedRange,
        /// Above this many bundles a bounded local search replaces enumeration.
        #[arg(long, default_value_t = 512)]
        max_candidates: u32,
        #[arg(long)]
        out: PathBuf,
    },
    /// Outcomes over a grid of common release delays.
    Sweep {
        scenario: PathBuf,
        #[arg(long, value_delimiter = ',', required = true)]
        delays_s: Vec<i64>,
        #[arg(long, value_parser = seeds, default_value = "0..20")]
        seeds: SeedRange,
        #[arg(long)]
        out: PathBuf,
    },
    /// Compile verified source files into a dataset.
    Ingest {
        manifest: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Check a compiled dataset and print what it contains.
    Audit { dataset: PathBuf },
    /// Fix code, inputs, seeds, windows and targets before any score.
    Freeze {
        experiment: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Simulate under a lock. Never reads an observed value.
    Predict {
        lock: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// One report: historical test, controlled proof, human accounting.
    Evidence {
        /// Directory written by predict.
        #[arg(long, requires = "score")]
        run: Option<PathBuf>,
        /// Directory written by score.
        #[arg(long, requires = "run")]
        score: Option<PathBuf>,
        #[arg(long)]
        out: PathBuf,
    },
    /// Compare finished predictions with observations.
    Score {
        run: PathBuf,
        observations: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
}

fn exit_code(c: ErrorCode) -> u8 {
    use ErrorCode::*;
    match c {
        InvariantViolation | Overflow => 1,
        InvalidInput => 3,
        UnsupportedSchema => 4,
        NotFound => 5,
        AlreadyExists => 6,
        StaleLock => 7,
        CorruptData => 8,
        MissingData => 9,
        BudgetExceeded => 10,
        Cancelled => 11,
        Io => 12,
        InvalidState | StaleHandle => 13,
    }
}
const INCOMPLETE: u8 = 14;

/// Ok with an exit code for finished work whatever the science says
type Outcome = EngineResult<u8>;

struct Shell {
    engine: Engine,
    resume: bool,
    json: bool,
}

struct Meter {
    last: AtomicU32,
    live: bool,
}
impl Meter {
    fn new() -> Self {
        Self { last: AtomicU32::new(0), live: std::io::stderr().is_terminal() }
    }
    fn show(&self, done: u32, total: u32) {
        if self.live && self.last.fetch_max(done, Ordering::Relaxed) < done {
            let _ = write!(std::io::stderr(), "\r{done} of {total} runs ");
            if done == total {
                let _ = writeln!(std::io::stderr());
            }
        }
    }
}

fn free(out: &Path) -> EngineResult<()> {
    if out.exists() {
        return Err(EngineError::new(ErrorCode::AlreadyExists, format!("{} already exists; outputs are never overwritten", out.display())));
    }
    Ok(())
}
fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

impl Shell {
    fn say(&self, s: &str) {
        let mut o = std::io::stdout().lock();
        // a closed pipe is the reader's choice and not an error
        let _ = writeln!(o, "{}", s.trim_end());
    }
    fn show(&self, dir: &Path, file: &str) -> EngineResult<()> {
        let read = |n: &str| std::fs::read_to_string(dir.join(n)).map_err(EngineError::from);
        self.say(&if self.json { read(file)? } else { format!("{}\nWritten to {}", read("report.md")?, dir.display()) });
        Ok(())
    }
    fn load(&self, p: &Path) -> EngineResult<ScenarioInfo> {
        self.engine.load_dataset(&DatasetSource::File { path: text(p) })
    }
    fn done(&self, out: &Path, scenario: &ScenarioInfo) -> EngineResult<bool> {
        if !self.resume {
            // fail before computing and not after
            return free(out).map(|()| false);
        }
        if !out.exists() {
            return Ok(false);
        }
        let m = lco_engine::artifacts::verified_manifest(out)?;
        if m.scenario_sha256 != scenario.content_sha256 {
            return Err(EngineError::new(ErrorCode::AlreadyExists, format!("{} holds results for another scenario", out.display())));
        }
        Ok(true)
    }
    fn analysis(&self, path: &Path, out: &Path, request: impl FnOnce(ScenarioHandle) -> JobRequest) -> EngineResult<JobResult> {
        let sc = self.load(path)?;
        if !self.done(out, &sc)? {
            let (never, meter) = (AtomicBool::new(false), Meter::new());
            let progress = |d, t| meter.show(d, t);
            let r = self.engine.run_job(&request(sc.handle.clone()), Control { cancel: &never, progress: &progress })?;
            self.engine.save_result(&sc.handle, &r, out)?;
        }
        self.show(out, "result.json")?;
        lco_engine::artifacts::read_result(out)
    }
    fn finish(&self, run: &RunId) -> EngineResult<()> {
        for e in self.engine.subscribe(run)? {
            match e {
                RunEvent::Failed { error, .. } => return Err(error),
                RunEvent::Cancelled { .. } => return Err(EngineError::new(ErrorCode::Cancelled, "the run was cancelled")),
                _ => {}
            }
        }
        Ok(())
    }
    fn start(&self, sc: &ScenarioInfo, seed: Option<u64>, trace: TraceArg, paused: bool) -> EngineResult<RunId> {
        let r =
            StartRun { scenario: sc.handle.clone(), seed, paused, frame_interval_s: None, trace: trace.into(), checkpoint_every_s: None };
        Ok(self.engine.start_run(&r)?.run)
    }

    fn run(&self, c: Command) -> Outcome {
        match c {
            Command::Validate { scenario } => {
                let r = self.engine.validate(&DatasetSource::File { path: text(&scenario) })?;
                if self.json {
                    self.say(&serde_json::to_string_pretty(&r).unwrap_or_default());
                } else if r.valid {
                    self.say(&format!("{}: valid", scenario.display()));
                } else {
                    let lines: Vec<String> = r.issues.iter().map(|i| format!("  {}", i.message)).collect();
                    self.say(&format!("{}: {} problems\n{}", scenario.display(), lines.len(), lines.join("\n")));
                }
                Ok(r.issues.first().map_or(0, |i| exit_code(i.code)))
            }
            Command::Simulate { scenario, seed, trace, out } => {
                let sc = self.load(&scenario)?;
                if !self.done(&out, &sc)? {
                    let run = self.start(&sc, seed, trace, false)?;
                    self.finish(&run)?;
                    self.engine.export_run(&ExportRun { run, directory: text(&out) })?;
                }
                self.show(&out, "summary.json")?;
                Ok(0)
            }
            Command::Branch { run, at_s, patch, trace, out } => {
                free(&out)?;
                let m = lco_engine::artifacts::verified_manifest(&run)?;
                let sc = self.load(&run.join("scenario.toml"))?;
                let patch = patch.map(|p| lco_engine::artifacts::read_patch(&p)).transpose()?.unwrap_or_default();
                // the parent is replayed up to the branch point from its own scenario and seed
                let parent = self.start(&sc, m.seed, trace, true)?;
                let mut left = u64::from(at_s) * 1000 / u64::from(sc.tick_ms);
                while left > 0 {
                    let ticks = left.min(100_000) as u32;
                    self.engine.step_run(&StepRun { run: parent.clone(), ticks, include_frame: false })?;
                    left -= u64::from(ticks);
                }

                let child = self.engine.branch_run(&BranchRun { run: parent, at_s, patch, paused: false })?.run;
                self.finish(&child)?;
                self.engine.export_run(&ExportRun { run: child, directory: text(&out) })?;
                self.show(&out, "summary.json")?;
                Ok(0)
            }
            Command::Ensemble { scenario, seeds, out } => {
                self.analysis(&scenario, &out, |scenario| JobRequest::Ensemble(EnsembleRequest { scenario, seeds }))?;
                Ok(0)
            }
            Command::Conflicts { scenario, exact, node_limit, replay, out } => {
                let limit = node_limit.or(exact.then_some(u64::MAX));
                let r = self.analysis(&scenario, &out, |scenario| {
                    JobRequest::Conflicts(ConflictRequest { scenario, node_limit: limit, total_limit: None, replay })
                })?;
                Ok(if exact && !r.is_conclusive() { INCOMPLETE } else { 0 })
            }
            Command::Bound { scenario, verify, step_s, deadline_s, out } => {
                let problem = match step_s.zip(deadline_s) {
                    Some((step_s, deadline_s)) => CertificateProblem::Cohort { step_s, deadline_s },
                    None => CertificateProblem::Cut,
                };
                let r = self.analysis(&scenario, &out, |scenario| JobRequest::Certificate(CertificateRequest { scenario, problem }))?;
                Ok(if verify && !r.is_conclusive() { INCOMPLETE } else { 0 })
            }
            Command::Compare { scenario, plans, seeds, out } => {
                self.analysis(&scenario, &out, |scenario| JobRequest::Compare(CompareRequest { scenario, plans, seeds }))?;
                Ok(0)
            }
            Command::Stress { scenario, max_order, seeds, max_cases, out } => {
                let r =
                    self.analysis(&scenario, &out, |scenario| JobRequest::Stress(StressRequest { scenario, max_order, seeds, max_cases }))?;
                Ok(if r.is_conclusive() { 0 } else { INCOMPLETE })
            }
            Command::Optimize { scenario, budget, search_seeds, evaluation_seeds, max_candidates, out } => {
                let config = OptimizeConfig { budget, search_seeds, evaluation_seeds, max_candidates };
                self.analysis(&scenario, &out, |scenario| JobRequest::Optimize(OptimizeRequest { scenario, config }))?;
                Ok(0)
            }
            Command::Sweep { scenario, delays_s, seeds, out } => {
                self.analysis(&scenario, &out, |scenario| JobRequest::Sweep(SweepRequest { scenario, delays_s, seeds }))?;
                Ok(0)
            }
            Command::Ingest { manifest, out } => {
                let r = self.engine.with_workers(|| historical::compile(&manifest, &out))?;
                self.dataset(&r, &out)
            }
            Command::Audit { dataset } => {
                let (r, windows) = historical::audit(&dataset)?;
                self.dataset(&r, &dataset)?;
                if !self.json {
                    for w in windows {
                        let agree = if w.cross_check_agrees { "confirmed by a second method" } else { "NOT confirmed by a second method" };
                        self.say(&format!(
                            "  {} {} {} at {}: confidence {}, {agree}",
                            w.id, w.road, w.direction, w.cross_street, w.confidence
                        ));
                    }
                }
                Ok(0)
            }
            Command::Freeze { experiment, out } => {
                let l = historical::freeze(&experiment, &out)?;
                self.say(&if self.json {
                    serde_json::to_string_pretty(&l).unwrap_or_default()
                } else {
                    format!(
                        "{DISCLAIMER}\nLocked {} ({}), {} arms and cases, seeds {}..{}\nWritten to {}",
                        l.digest(),
                        l.status,
                        l.arms.len(),
                        l.seeds[0],
                        l.seeds[1],
                        out.display()
                    )
                });
                Ok(0)
            }
            Command::Predict { lock, out } => {
                let (never, meter) = (AtomicBool::new(false), Meter::new());
                let progress = |d, t| meter.show(d, t);
                self.engine
                    .with_workers(|| historical::predict(&lock, &out, self.resume, Control { cancel: &never, progress: &progress }))?;
                self.show(&out, "summary.json")?;
                Ok(0)
            }
            Command::Evidence { run, score, out } => {
                let h = run.as_deref().zip(score.as_deref()).map(|(run_dir, score_dir)| Historical { run_dir, score_dir });
                self.say(&self.engine.evidence_report(h, &out)?);
                Ok(0)
            }
            Command::Score { run, observations, out } => {
                let r = historical::score(&run, &observations, &out)?;
                self.show(&out, "score.json")?;
                Ok(if r.verdict == Verdict::Incomplete { INCOMPLETE } else { 0 })
            }
        }
    }

    fn dataset(&self, r: &historical::CompileReport, dir: &Path) -> Outcome {
        if self.json {
            self.say(&serde_json::to_string_pretty(r).unwrap_or_default());
            return Ok(0);
        }
        let n = &r.network;
        let s = &r.snapping;
        self.say(&format!(
            "{}\nDataset {} in {}\n  roads: {} edges, {:.0} lane-km, {} signals, largest connected part {} edges\n  buildings: {} of {} joined to a road, {} blocked by a barrier, {} too far\n  people: {} present, {} away; {} households, {} without a usable car, {} cut off from every exit\n  ordinary traffic: {:.0} vehicles a day, mean count error {:.1}%, stations covering {:.0}% of counted traffic\n  {} cues, {} sources missing, {} known gaps in the evidence",
            r.disclaimer, r.dataset, dir.display(),
            n.edges, n.lane_km, n.signals, r.components.first().copied().unwrap_or(0),
            s.snapped, s.buildings, s.blocked_by_barrier, s.beyond_radius,
            r.census.residents_present, r.census.residents_absent, r.households, r.households_without_car_or_driver, r.households_cut_off,
            r.background_vehicles_per_day, r.background_mean_relative_error * 100.0, r.background_count_coverage * 100.0,
            r.cues, r.sources_absent.len(), r.gaps.len(),
        ));
        for c in &r.corridors {
            self.say(&format!("  {}: {:.1} km, {} of {} edges reach an exit", c.name, c.directed_km, c.edges_reaching_exit, c.edges));
        }
        Ok(0)
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let engine = Engine::new(EngineConfig { worker_threads: cli.global.threads, ..Default::default() });
    let shell = Shell { engine, resume: cli.global.resume, json: cli.global.json };
    match shell.run(cli.command) {
        Ok(c) => ExitCode::from(c),
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "error: {}", e.message);
            ExitCode::from(exit_code(e.code))
        }
    }
}
