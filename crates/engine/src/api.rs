//! frontend-facing types
//!
//! - times are seconds after the scenario epoch
//! - distances are metres in the scenario's crs
//! - speeds are metres per second
//!
//! roads and buildings are referred to by index into the static [Geometry] which is sent once
//! while a vehicle has a number that stays the same for the whole run

use lco_core::event::{Event, PersonState};
use lco_core::scenario::{Confidence, HazardKind, PatchOp, RunMode, Scenario};
use lco_core::validate::Issue;
use lco_sim::experiments::{OptimizeConfig, SeedRange};
use lco_sim::{PersonOutcome, RunSummary, Trace};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

pub use crate::error::EngineError;
pub use crate::replay::{Frame, FrameRoad, FrameVehicle, VehicleKind};

pub const API_VERSION: u32 = 1;

macro_rules! dto {
    ($($(#[$m:meta])* pub struct $name:ident { $($body:tt)* })*) => {$(
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
        pub struct $name { $($body)* }
    )*};
}
macro_rules! request {
    ($($(#[$m:meta])* pub struct $name:ident { $($body:tt)* })*) => {$(
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
        #[serde(deny_unknown_fields)]
        pub struct $name { $($body)* }
    )*};
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
pub struct ScenarioHandle(pub String);
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
pub struct RunId(pub String);
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
pub struct JobId(pub String);
pub type GeometryId = String;

dto! {
    pub struct EngineInfo {
        pub engine_version: String,
        pub api_version: u32,
        pub scenario_schema_version: u32,
        pub replay_version: u32,
        pub rng_scheme: String,
        /// must accompany every displayed or exported result
        pub disclaimer: String,
        pub worker_threads: u32,
    }

    pub struct MockDataset {
        pub name: String,
        pub title: String,
        pub description: String,
    }

    pub struct ScenarioInfo {
        pub handle: ScenarioHandle,
        pub id: String,
        pub title: String,
        pub mode: RunMode,
        pub label: String,
        pub disclaimer: String,
        pub content_sha256: String,
        /// rfc 3339 instant of second 0
        pub epoch: String,
        pub tick_ms: u32,
        pub horizon_s: u32,
        pub deadline_s: Option<u32>,
        pub crs: String,
        pub roads: u32,
        pub buildings: u32,
        pub households: u32,
        /// present at the start and not background traffic
        pub persons_at_risk: u32,
        pub vehicles: u32,
        pub requests: u32,
        pub plans: Vec<String>,
        pub interventions: Vec<String>,
        pub has_cut_problem: bool,
        pub has_stress_problem: bool,
    }

    pub struct ValidationReport {
        pub valid: bool,
        pub issues: Vec<Issue>,
    }

    /// static data sent once per scenario
    /// frames only carry indices into it
    pub struct Geometry {
        pub geometry_id: GeometryId,
        pub coordinates: Coordinates,
        pub crs: String,
        /// [min_x, min_y, max_x, max_y]
        pub bounds: Option<[f64; 4]>,
        /// index in this array = road index everywhere else
        pub roads: Vec<RoadGeometry>,
        /// index in this array = building index
        pub buildings: Vec<BuildingGeometry>,
        pub zones: Vec<ZoneGeometry>,
        pub portals: Vec<PortalGeometry>,
    }
    pub struct RoadGeometry {
        pub id: String,
        pub name: String,
        pub line: Vec<[f64; 2]>,
        /// driving length in metres that frame offsets refer to rather than the drawn line
        pub length_m: f64,
        pub lanes: u32,
        pub free_speed_mps: f64,
        pub storage_pcu: f64,
    }
    pub struct BuildingGeometry {
        pub id: String,
        pub zone: String,
        pub road: u32,
        pub offset_m: f64,
        /// null when the source gives no position
        pub position: Option<[f64; 2]>,
    }
    pub struct ZoneGeometry { pub id: String, pub name: String, pub rings: Vec<Vec<[f64; 2]>> }
    pub struct PortalGeometry { pub id: String, pub road: u32, pub destination: String }

    pub struct FireProgression {
        pub observations: Vec<FireObservation>,
        pub roads: Vec<RoadExposure>,
        /// fire never closes a road by itself
        /// true if the scenario has a rule that does
        pub closes_roads: bool,
    }
    pub struct FireObservation {
        pub id: String,
        pub kind: HazardKind,
        pub confidence: Confidence,
        pub observed_s: i64,
        /// when anyone in the simulation could know
        /// never earlier than observed_s
        pub available_s: i64,
        /// polygons then rings with the shell first then points
        pub polygons: Vec<Vec<Vec<[f64; 2]>>>,
    }
    pub struct RoadExposure { pub road: u32, pub first_observed_s: i64 }

    pub struct RunInfo {
        pub run: RunId,
        pub scenario: ScenarioHandle,
        pub seed: u64,
        pub state: RunState,
        pub parent: Option<RunId>,
        /// second at which this run's own record starts which is 0 unless it was branched
        pub start_s: f64,
        pub geometry_id: GeometryId,
        pub error: Option<EngineError>,
    }

    pub struct Progress {
        pub run: RunId,
        pub state: RunState,
        pub tick: u32,
        pub ticks: u32,
        pub t_s: f64,
        pub horizon_s: f64,
        /// 0..=1
        pub fraction: f64,
        /// every state is present and the values sum to the people at risk
        pub people: BTreeMap<PersonState, u32>,
        pub vehicles_on_road: u32,
        pub frames: u32,
        pub next_seq: u64,
        pub elapsed_ms: u64,
        pub simulated_seconds_per_second: f64,
        /// updates discarded because the subscriber was slow
        /// never terminal ones
        pub dropped_updates: u32,
    }

    pub struct IncrementalUpdate {
        pub run: RunId,
        pub state: RunState,
        pub t_s: f64,
        pub people: BTreeMap<PersonState, u32>,
        /// events from since_seq on with the oldest first
        pub events: Vec<Event>,
        pub next_seq: u64,
        /// more events are waiting for a call with next_seq
        pub more: bool,
        /// older events were discarded before they were read
        /// lists built from events are incomplete so read person_outcomes again
        pub gap: bool,
        pub frames: u32,
    }

    pub struct StepResult {
        pub progress: Progress,
        /// state after the last step
        /// its index is always 0 because it is not part of the recording
        pub frame: Option<Frame>,
    }

    pub struct ReplayInfo {
        pub run: RunId,
        pub replay_version: u32,
        pub geometry_id: GeometryId,
        pub frames: u32,
        pub first_s: f64,
        pub frame_interval_s: f64,
        /// every n-th frame is complete and the ones between are deltas
        pub keyframe_every: u32,
        pub bytes: u64,
        /// recording stopped early because of the memory limit
        pub truncated: bool,
    }

    pub struct HouseholdTrajectory {
        pub household: String,
        pub building: u32,
        pub persons: Vec<PersonOutcome>,
        pub vehicles: Vec<VehicleTrajectory>,
    }
    pub struct VehicleTrajectory {
        pub vehicle: u32,
        pub name: String,
        pub riders: Vec<String>,
        pub path: Vec<RoadEntry>,
    }
    pub struct RoadEntry { pub road: u32, pub enter_s: f64 }

    pub struct TrajectoryPage {
        pub total: u32,
        pub items: Vec<HouseholdTrajectory>,
    }
    pub struct PersonPage {
        pub total: u32,
        pub items: Vec<PersonOutcome>,
    }

    pub struct CongestionReport {
        pub run: RunId,
        pub bin_start_s: Vec<f64>,
        pub bin_s: f64,
        pub roads: Vec<RoadCongestion>,
    }
    pub struct RoadCongestion {
        pub road: u32,
        /// edie speed which is distance over time with queues included
        /// null means nobody was there and 0 is a standstill
        pub speed_mps: Vec<Option<f64>>,
        pub mean_vehicles: Vec<f64>,
        /// speed over free speed and null where speed is null
        /// can exceed 1 by the rounding of one tick
        pub relative_speed: Vec<Option<f64>>,
    }

    pub struct ExportedFile { pub path: String, pub bytes: u64, pub sha256: String }
    pub struct ExportResult { pub directory: String, pub files: Vec<ExportedFile> }

    pub struct JobInfo {
        pub job: JobId,
        pub state: JobState,
        pub done: u32,
        pub total: u32,
        pub elapsed_ms: u64,
        pub error: Option<EngineError>,
    }

    pub struct CertificateReport {
        pub certificate: lco_bounds::Certificate,
        /// re-checked by a verifier that does not share code with the solver
        pub independently_verified: bool,
        pub latest_relaxed_pass: Option<u32>,
        /// smallest delay with a proven shortfall
        pub first_certified_failure: Option<u32>,
        /// seconds per step and null for problems stated in abstract ticks
        pub step_s: Option<u32>,
        /// mandatory vehicles that are released only at or after the deadline
        pub released_too_late: u64,
        pub scope: String,
    }
}

request! {
    pub struct ScenarioRef { pub scenario: ScenarioHandle }
    pub struct RunRef { pub run: RunId }
    pub struct JobRef { pub job: JobId }
    pub struct GeometryRequest {
        pub scenario: ScenarioHandle,
        #[serde(default)] #[ts(optional, as = "Option<Coordinates>")] pub coordinates: Coordinates,
    }
    pub struct ReplayFrameRequest { pub run: RunId, pub index: u32 }
    pub struct SeekRequest { pub run: RunId, pub t_s: f64 }

    pub struct CreateScenario {
        /// start from a loaded scenario and change it
        /// exactly one of base and definition
        #[serde(default)] #[ts(optional)] pub base: Option<ScenarioHandle>,
        #[serde(default)] #[ts(optional)] pub definition: Option<Scenario>,
        /// new scenario id or by default the one of the base
        #[serde(default)] #[ts(optional)] pub id: Option<String>,
        #[serde(default)] #[ts(optional)] pub title: Option<String>,
        #[serde(default)] #[ts(optional, as = "Option<Vec<String>>")] pub interventions: Vec<String>,
        /// further changes in the order they apply
        #[serde(default)] #[ts(optional, as = "Option<Vec<PatchOp>>")] pub patch: Vec<PatchOp>,
        #[serde(default)] #[ts(optional)] pub horizon_s: Option<u32>,
        #[serde(default)] #[ts(optional)] pub deadline_s: Option<u32>,
    }

    pub struct StartRun {
        pub scenario: ScenarioHandle,
        /// defaults to the scenario's seed
        /// below 2^53
        #[serde(default)] #[ts(optional)] pub seed: Option<u64>,
        /// create the run without starting it until step_run or resume_run
        #[serde(default)] #[ts(optional, as = "Option<bool>")] pub paused: bool,
        /// simulated seconds between replay frames and 10 by default
        #[serde(default)] #[ts(optional)] pub frame_interval_s: Option<u32>,
        #[serde(default)] #[ts(optional, as = "Option<Trace>")] pub trace: Trace,
        /// simulated seconds between internal checkpoints which speed up branching
        #[serde(default)] #[ts(optional)] pub checkpoint_every_s: Option<u32>,
    }

    pub struct StepRun {
        pub run: RunId,
        /// 1..=100000
        pub ticks: u32,
        #[serde(default)] #[ts(optional, as = "Option<bool>")] pub include_frame: bool,
    }

    pub struct UpdatesSince {
        pub run: RunId,
        pub since_seq: u64,
        /// 1000 by default and at most 10000
        #[serde(default)] #[ts(optional)] pub limit: Option<u32>,
    }

    pub struct FrameRange {
        pub run: RunId,
        pub from: u32,
        /// 1..=2000
        pub count: u32,
    }

    pub struct TrajectoryQuery {
        pub run: RunId,
        /// if empty then all households by id
        #[serde(default)] #[ts(optional, as = "Option<Vec<String>>")] pub households: Vec<String>,
        #[serde(default)] #[ts(optional, as = "Option<u32>")] pub offset: u32,
        /// 1..=1000
        pub limit: u32,
    }

    pub struct PersonQuery {
        pub run: RunId,
        #[serde(default)] #[ts(optional, as = "Option<u32>")] pub offset: u32,
        /// 1..=10000
        pub limit: u32,
    }

    pub struct CongestionQuery {
        pub run: RunId,
        /// empty = all roads
        #[serde(default)] #[ts(optional, as = "Option<Vec<u32>>")] pub roads: Vec<u32>,
        #[serde(default)] #[ts(optional)] pub from_s: Option<f64>,
        #[serde(default)] #[ts(optional)] pub to_s: Option<f64>,
    }

    pub struct BranchRun {
        pub run: RunId,
        /// whole second at which the branch leaves its parent and no later than the parent's clock
        pub at_s: u32,
        #[serde(default)] #[ts(optional, as = "Option<Vec<PatchOp>>")] pub patch: Vec<PatchOp>,
        #[serde(default)] #[ts(optional, as = "Option<bool>")] pub paused: bool,
    }

    pub struct ExportRun {
        pub run: RunId,
        /// new directory since existing paths are refused and never overwritten
        pub directory: String,
    }

    pub struct EnsembleRequest { pub scenario: ScenarioHandle, pub seeds: SeedRange }
    pub struct CompareRequest {
        pub scenario: ScenarioHandle,
        /// first is the reference
        pub plans: Vec<String>,
        pub seeds: SeedRange,
    }
    pub struct OptimizeRequest { pub scenario: ScenarioHandle, pub config: OptimizeConfig }
    pub struct ConflictRequest {
        pub scenario: ScenarioHandle,
        /// search states for one question before it ends as unknown and 5 million by default
        #[serde(default)] #[ts(optional)] pub node_limit: Option<u64>,
        /// search states for all questions together and by default 20 times the limit for one
        #[serde(default)] #[ts(optional)] pub total_limit: Option<u64>,
        /// also simulate the plan and the smallest repair that serves everyone with the scenario's own seed
        /// the simulated dispatcher does not follow the schedules found here
        #[serde(default)] pub replay: bool,
    }
    pub struct CertificateRequest {
        pub scenario: ScenarioHandle,
        pub problem: CertificateProblem,
    }
    pub struct StressRequest {
        pub scenario: ScenarioHandle,
        pub max_order: u32,
        pub seeds: SeedRange,
        #[serde(default)] #[ts(optional)] pub max_cases: Option<u32>,
    }
    pub struct SweepRequest {
        pub scenario: ScenarioHandle,
        pub delays_s: Vec<i64>,
        pub seeds: SeedRange,
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Coordinates {
    /// metres in the scenario's crs
    #[default]
    Metres,
    /// wgs84 degrees with longitude first and only for georeferenced scenarios
    LonLat,
}

/// where a scenario comes from
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DatasetSource {
    File {
        path: String,
    },
    /// scenario toml without external tables
    Toml {
        text: String,
    },
    Mock {
        name: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// waiting for resume_run and the only state in which step_run is allowed
    Paused,
    Running,
    /// terminal because the run reached the horizon
    Finished,
    /// terminal but everything recorded so far stays readable
    Cancelled,
    /// terminal with the reason in the error field
    Failed,
}
impl RunState {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Finished | Self::Cancelled | Self::Failed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Running,
    Finished,
    Cancelled,
    Failed,
}

/// what arrives on a progress channel
/// finished or cancelled or failed comes last and only once
// values are moved once and never stored in bulk
// so boxing would only complicate matching
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RunEvent {
    Progress { progress: Progress },
    StateChanged { run: RunId, state: RunState },
    Finished { run: RunId, summary: RunSummary },
    Cancelled { run: RunId },
    Failed { run: RunId, error: EngineError },
}
impl RunEvent {
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Finished { .. } | Self::Cancelled { .. } | Self::Failed { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CertificateProblem {
    /// the scenario's own [cut] table
    Cut,
    Cohort {
        step_s: u32,
        deadline_s: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JobRequest {
    Ensemble(EnsembleRequest),
    Compare(CompareRequest),
    Optimize(OptimizeRequest),
    Conflicts(ConflictRequest),
    Certificate(CertificateRequest),
    Stress(StressRequest),
    Sweep(SweepRequest),
}

// not boxed for the same reason as RunEvent
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum JobResult {
    Ensemble(lco_sim::experiments::Ensemble),
    Compare(lco_sim::experiments::Comparison),
    Optimize(lco_sim::experiments::PlanSearch),
    Conflicts(lco_fleet::ConflictReport),
    Certificate(CertificateReport),
    Stress(lco_sim::experiments::StressReport),
    Sweep(lco_sim::experiments::DelaySweep),
}

impl JobResult {
    /// false when a search or check stopped before it could answer
    ///
    /// a proven no is conclusive
    pub fn is_conclusive(&self) -> bool {
        match self {
            Self::Conflicts(c) => {
                let unknown = |a: &lco_fleet::Answer| matches!(a, lco_fleet::Answer::Unknown { .. });
                !unknown(&c.joint_answer) && !c.subsets.iter().any(|s| unknown(&s.answer))
            }
            Self::Certificate(c) => c.independently_verified && !matches!(c.certificate.status, lco_bounds::Status::Unverified { .. }),
            Self::Stress(s) => s.complete,
            _ => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(default, deny_unknown_fields)]
pub struct EngineConfig {
    /// runs and jobs kept at once including finished ones until they are released
    pub max_handles: u32,
    /// runs that may compute at the same moment while the others take turns
    /// 0 means one per core
    pub worker_threads: u32,
    /// updates buffered per subscriber
    pub channel_capacity: u32,
    pub keyframe_every: u32,
    /// replay bytes kept per run
    pub max_replay_bytes: u64,
    /// events kept per run
    /// older ones are discarded and reported as a gap
    pub max_events: u32,
    /// fixed prefix for handles
    /// leave empty except to make handles reproducible in tests
    pub instance: String,
}
impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            max_handles: 64,
            worker_threads: 0,
            channel_capacity: 64,
            keyframe_every: 30,
            max_replay_bytes: 512 << 20,
            max_events: 2_000_000,
            instance: String::new(),
        }
    }
}
