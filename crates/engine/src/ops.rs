//! one table of all json operations
//! the dispatcher and typescript interface and samples and contract tests all derive from it
//! so they cannot disagree

use crate::api::*;
use crate::bindings::Collector;
use crate::engine::Engine;
use crate::error::{EngineError, EngineResult};
use lco_core::{ErrorCode, Scenario};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use ts_rs::{Config, TS};

pub struct Operation {
    pub name: &'static str,
    pub doc: &'static str,
    /// can take longer than a display frame so call it off the ui thread
    pub slow: bool,
    pub errors: &'static [ErrorCode],
    pub request: fn(&Config) -> String,
    /// declaration of the request type or empty when there is none
    pub request_decl: fn(&Config) -> String,
    pub response: fn(&Config) -> String,
    pub(crate) collect: fn(&mut Collector),
    pub call: fn(&Engine, Value) -> EngineResult<Value>,
}

fn read<T: DeserializeOwned>(v: Value) -> EngineResult<T> {
    serde_json::from_value(v).map_err(|e| EngineError::new(ErrorCode::InvalidInput, format!("request: {e}")))
}
fn write<T: Serialize>(r: EngineResult<T>) -> EngineResult<Value> {
    serde_json::to_value(r?).map_err(|e| EngineError::new(ErrorCode::InvariantViolation, format!("response: {e}")))
}

macro_rules! ops {
    ($($name:ident: $req:ty => $res:ty, $slow:literal, $doc:literal, [$($err:ident),*], |$e:ident, $q:ident| $body:expr;)*) => {
        pub const OPERATIONS: &[Operation] = &[$(Operation {
            name: stringify!($name),
            doc: $doc,
            slow: $slow,
            errors: &[$(ErrorCode::$err),*],
            request: <$req as TS>::name,
            request_decl: |c| if <$req as TS>::output_path().is_some() { <$req as TS>::decl(c) } else { String::new() },
            response: <$res as TS>::name,
            collect: |c| { c.add::<$req>(); c.add::<$res>(); },
            call: |$e, v| {
                #[allow(unused_variables)]
                let $q: $req = read(v)?;
                let r: EngineResult<$res> = $body;
                write(r)
            },
        }),*];
    };
}

ops! {
    engine_info: () => EngineInfo, false, "Versions, disclaimer and worker count.", [], |e, q| Ok(e.info());
    list_mock_datasets: () => Vec<MockDataset>, false, "Built-in fictional datasets.", [], |e, q| Ok(e.list_mock_datasets());
    load_dataset: DatasetSource => ScenarioInfo, true, "Load, validate and compile a scenario.", [InvalidInput, UnsupportedSchema, NotFound, Io, BudgetExceeded, Overflow], |e, q| e.load_dataset(&q);
    validate_scenario: DatasetSource => ValidationReport, true, "List every problem of a definition without loading it.", [NotFound], |e, q| e.validate(&q);
    create_scenario: CreateScenario => ScenarioInfo, true, "Derive a scenario from a loaded one, or submit a complete definition.", [InvalidInput, UnsupportedSchema, StaleHandle, NotFound, BudgetExceeded], |e, q| e.create_scenario(&q);
    scenario_info: ScenarioRef => ScenarioInfo, false, "Description of a loaded scenario.", [StaleHandle, NotFound], |e, q| e.scenario_info(&q.scenario);
    list_scenarios: () => Vec<ScenarioInfo>, false, "All loaded scenarios.", [], |e, q| Ok(e.list_scenarios());
    scenario_definition: ScenarioRef => Scenario, true, "Complete definition in canonical order.", [StaleHandle, NotFound], |e, q| e.scenario_definition(&q.scenario);
    release_scenario: ScenarioRef => (), false, "Forget a scenario. Its runs keep working.", [StaleHandle, NotFound], |e, q| e.release_scenario(&q.scenario);
    get_geometry: GeometryRequest => Geometry, true, "Static roads, buildings, zones and exits. Fetch once per geometry_id.", [InvalidInput, StaleHandle, NotFound], |e, q| e.geometry(&q.scenario, q.coordinates);
    fire_progression: GeometryRequest => FireProgression, true, "Observed perimeters over time and the roads they reach.", [InvalidInput, StaleHandle, NotFound], |e, q| e.fire_progression(&q.scenario, q.coordinates);

    start_run: StartRun => RunInfo, false, "Start a simulation in the background.", [InvalidInput, BudgetExceeded, Io, StaleHandle, NotFound], |e, q| e.start_run(&q);
    run_info: RunRef => RunInfo, false, "Identity and state of a run.", [StaleHandle, NotFound], |e, q| e.run_info(&q.run);
    list_runs: () => Vec<RunInfo>, false, "All runs not yet released.", [], |e, q| Ok(e.list_runs());
    pause_run: RunRef => RunInfo, false, "Pause within milliseconds. Idempotent.", [InvalidState, StaleHandle, NotFound], |e, q| e.pause_run(&q.run);
    resume_run: RunRef => RunInfo, false, "Continue a paused run. Idempotent.", [InvalidState, StaleHandle, NotFound], |e, q| e.resume_run(&q.run);
    step_run: StepRun => StepResult, true, "Advance a paused run by whole ticks.", [InvalidInput, InvalidState, StaleHandle, NotFound], |e, q| e.step_run(&q);
    cancel_run: RunRef => RunInfo, false, "Request a permanent stop; confirmed by the cancelled event.", [StaleHandle, NotFound], |e, q| e.cancel_run(&q.run);
    release_run: RunRef => (), false, "Cancel if needed and free all memory of the run.", [StaleHandle, NotFound], |e, q| e.release_run(&q.run);
    get_progress: RunRef => Progress, false, "Clock, head counts and speed of a run.", [StaleHandle, NotFound], |e, q| e.progress(&q.run);
    updates_since: UpdatesSince => IncrementalUpdate, false, "Events and head counts since a cursor.", [InvalidInput, StaleHandle, NotFound], |e, q| e.updates_since(&q);
    branch_run: BranchRun => RunInfo, false, "Continue from an earlier second under changed conditions.", [InvalidInput, BudgetExceeded, Io, StaleHandle, NotFound], |e, q| e.branch_run(&q);

    run_summary: RunRef => crate::RunSummary, false, "Totals so far; final once finished.", [InvalidState, StaleHandle, NotFound], |e, q| e.run_summary(&q.run);
    person_outcomes: PersonQuery => PersonPage, false, "Outcome of each person at risk, in pages.", [InvalidInput, InvalidState, StaleHandle, NotFound], |e, q| e.person_outcomes(&q);
    household_trajectories: TrajectoryQuery => TrajectoryPage, false, "People, cars and roads driven by household, in pages.", [InvalidInput, InvalidState, StaleHandle, NotFound], |e, q| e.household_trajectories(&q);
    road_congestion: CongestionQuery => CongestionReport, true, "Space-mean speeds and vehicle numbers per road and 15-minute bin.", [InvalidInput, InvalidState, StaleHandle, NotFound], |e, q| e.road_congestion(&q);
    replay_info: RunRef => ReplayInfo, false, "Frame count, spacing and size of the recording.", [StaleHandle, NotFound], |e, q| e.replay_info(&q.run);
    replay_frame: ReplayFrameRequest => Frame, false, "One frame as JSON. Use replay_batch for playback.", [StaleHandle, NotFound], |e, q| e.replay_frame(&q.run, q.index);
    replay_seek: SeekRequest => u32, false, "Index of the last frame at or before a second.", [StaleHandle, NotFound], |e, q| e.replay_seek(&q.run, q.t_s);
    export_run: ExportRun => ExportResult, true, "Write all result files of a finished run to a new directory.", [InvalidState, AlreadyExists, Io, StaleHandle, NotFound], |e, q| e.export_run(&q);

    start_job: JobRequest => JobInfo, false, "Start an ensemble, comparison, optimisation, conflict, certificate, stress or sweep analysis.", [BudgetExceeded, Io, StaleHandle, NotFound], |e, q| e.start_job(&q);
    job_info: JobRef => JobInfo, false, "State and progress of a job.", [StaleHandle, NotFound], |e, q| e.job_info(&q.job);
    cancel_job: JobRef => JobInfo, false, "Request a stop.", [StaleHandle, NotFound], |e, q| e.cancel_job(&q.job);
    job_result: JobRef => JobResult, false, "Result of a finished job.", [InvalidState, Cancelled, InvalidInput, MissingData, BudgetExceeded, StaleHandle, NotFound], |e, q| e.job_result(&q.job);
    release_job: JobRef => (), false, "Cancel if needed and forget the job.", [StaleHandle, NotFound], |e, q| e.release_job(&q.job);
}

impl Engine {
    /// run any operation by name with json in and out on the calling thread
    ///
    /// this is all a host needs to expose the engine
    /// since the typed methods are there for rust callers
    pub fn call(&self, name: &str, request: Value) -> EngineResult<Value> {
        let op = OPERATIONS.iter().find(|o| o.name == name);
        let op = op.ok_or_else(|| EngineError::new(ErrorCode::NotFound, format!("no operation {name:?}")))?;
        (op.call)(self, request)
    }
}
