//! versioned scenario schema
//! unknown fields are errors and missing evidence stays explicit
//!
//! units are part of every field name as _m or _mps or _s or _h or _pcu
//! times inside a scenario are integer seconds after run.epoch

use crate::ids::*;
use crate::{ErrorCode, LcoError, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use ts_rs::TS;

macro_rules! model {
    ($($(#[$m:meta])* pub struct $name:ident { $($body:tt)* })*) => {$(
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
        #[serde(deny_unknown_fields)]
        pub struct $name { $($body)* }
    )*};
}
macro_rules! choices {
    ($($(#[$m:meta])* pub enum $name:ident { $($body:tt)* })*) => {$(
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($body)* }
    )*};
}

choices! {
    /// what the outputs may be called
    /// synthetic results can never be labelled historical
    pub enum RunMode { Synthetic, HistoricalHindcast, PartialHindcast }
    pub enum VehicleClass { Car, Van, Bus, Emergency }
    pub enum SignalPhaseKind { Protected, Permitted }
    pub enum Restriction { None, Prohibited }
    pub enum Assistance { None, Ride, Wheelchair }
    pub enum HouseholdPolicy {
        SelfDrive,
        /// waits for a fleet vehicle even if it owns a car
        AwaitRide,
        /// never leaves but stays in every denominator
        Remain,
    }
    pub enum CueKind { Warning, Order, DoorKnock, ObservedSign, SocialContact }
    pub enum Channel { Cellular, Broadcast, InPerson, Visual, Social }
    pub enum HazardKind { FirePerimeter, Hotspot, FinalScar, Smoke }
    pub enum Confidence { High, Medium, Low, Unknown }
    pub enum DisruptionMode {
        /// no new entries but incumbents may clear
        EntryBan,
        /// nothing moves on the edge until it ends
        HardBlock,
        CapacityFactor,
        /// free-flow speed multiplied by factor
        SpeedFactor,
    }
    pub enum PersonKind { Resident, Visitor, Institutional, Background }
    pub enum OutageScope { Channel, All }
}

impl VehicleClass {
    pub const ALL: [Self; 4] = [Self::Car, Self::Van, Self::Bus, Self::Emergency];
    pub fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

model! {
    pub struct Scenario {
        pub schema_version: u32,
        pub run: RunConfig,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        pub tables: BTreeMap<String, String>,
        #[serde(default)] pub behavior: BehaviorConfig,
        #[serde(default)] pub routing: RoutingConfig,
        #[serde(default)] pub dispatch: DispatchConfig,
        #[serde(default)] pub node: Vec<Node>,
        #[serde(default)] pub edge: Vec<Edge>,
        #[serde(default)] pub movement: Vec<Movement>,
        #[serde(default)] pub turn_ban: Vec<TurnBan>,
        #[serde(default)] pub signal: Vec<Signal>,
        #[serde(default)] pub junction: Vec<Junction>,
        #[serde(default)] pub contraflow: Vec<Contraflow>,
        #[serde(default)] pub portal: Vec<Portal>,
        #[serde(default)] pub zone: Vec<Zone>,
        #[serde(default)] pub building: Vec<Building>,
        #[serde(default)] pub household: Vec<Household>,
        #[serde(default)] pub person: Vec<Person>,
        #[serde(default)] pub cue: Vec<Cue>,
        #[serde(default)] pub outage: Vec<Outage>,
        #[serde(default)] pub background: Vec<BackgroundDemand>,
        #[serde(default)] pub hazard: Vec<Hazard>,
        #[serde(default)] pub hazard_rule: Vec<HazardRule>,
        #[serde(default)] pub disruption: Vec<Disruption>,
        #[serde(default)] pub provider: Vec<Provider>,
        /// which provider each facility has booked
        /// facilities without a row may use any vehicle
        #[serde(default)] pub contract: Vec<Contract>,
        #[serde(default)] pub vehicle: Vec<Vehicle>,
        #[serde(default)] pub crew: Vec<Crew>,
        #[serde(default)] pub request: Vec<Request>,
        #[serde(default)] pub destination: Vec<Destination>,
        #[serde(default)] pub intervention: Vec<Intervention>,
        /// named bundles of interventions
        /// base always exists and is empty
        #[serde(default)] pub plan: Vec<Plan>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub cut: Option<CutProblem>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub stress: Option<StressProblem>,
    }

    pub struct RunConfig {
        pub id: String,
        /// rfc 3339 instant with an explicit offset that marks simulation second 0
        pub epoch: String,
        pub tick_ms: i64,
        pub horizon_s: i64,
        /// 0..=2^53-1 so it survives json numbers
        pub seed: u64,
        /// local for synthetic metre grids and EPSG:32611 for palisades
        pub crs: String,
        pub mode: RunMode,
        /// path of the source ledger which only synthetic scenarios may leave out
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub evidence_manifest: Option<String>,
        #[serde(default)]
        pub title: String,
        /// persons and trips not accepted by this second are reported as late
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub deadline_s: Option<i64>,
    }

    pub struct Node { pub id: NodeId, pub x_m: f64, pub y_m: f64 }

    pub struct Edge {
        pub id: EdgeId,
        pub from: NodeId,
        pub to: NodeId,
        /// interior vertices in driving direction as [x_m, y_m]
        #[serde(default)] pub polyline: Vec<[f64; 2]>,
        /// driving length which may exceed the straight line but never fall below it
        pub length_m: f64,
        pub lanes: u32,
        /// free-flow speed
        pub v_mps: f64,
        /// backward wave speed
        #[serde(default = "d_w")] pub w_mps: f64,
        #[serde(default = "d_jam")] pub jam_pcu_per_m_lane: f64,
        #[serde(default = "d_q")] pub q_pcu_h_lane: f64,
        /// allowed classes where empty means none
        #[serde(default = "d_classes")] pub classes: Vec<VehicleClass>,
        #[serde(default)] pub name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")] pub source_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")] pub assumption_id: Option<String>,
    }

    /// replaces the default at a node where every legal turn has weight 1 and shares a lane
    pub struct Movement {
        pub from_edge: EdgeId,
        pub to_edge: EdgeId,
        /// signal phase index and without one it is never red
        #[serde(default, skip_serializing_if = "Option::is_none")] pub phase: Option<u32>,
        #[serde(default = "d_one")] pub weight: f64,
        #[serde(default = "d_restriction")] pub restriction: Restriction,
        /// dedicated lanes for this movement which otherwise shares the approach queue
        #[serde(default, skip_serializing_if = "Option::is_none")] pub dedicated_lanes: Option<u32>,
        /// saturation flow of the movement or the approach's if absent
        #[serde(default, skip_serializing_if = "Option::is_none")] pub saturation_pcu_h: Option<f64>,
    }

    pub struct TurnBan {
        /// two or more edges that may not be driven consecutively
        pub edges: Vec<EdgeId>,
        #[serde(default, skip_serializing_if = "Option::is_none")] pub source_id: Option<String>,
    }

    pub struct Signal {
        pub node: NodeId,
        pub cycle_s: f64,
        #[serde(default)] pub offset_s: f64,
        #[serde(default)] pub lost_s: f64,
        pub green: Vec<Green>,
        /// phase pairs that must never be green together
        #[serde(default)] pub conflicts: Vec<[u32; 2]>,
    }
    pub struct Green { pub phase: u32, pub start_s: f64, pub end_s: f64 }

    pub struct Junction {
        pub node: NodeId,
        pub capacity_pcu_h: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")] pub assumption_id: Option<String>,
    }

    /// lane reversal where open_edge admits traffic only once close_edge was closed
    /// and has emptied and then stayed empty for setup_s
    pub struct Contraflow {
        pub close_edge: EdgeId,
        pub open_edge: EdgeId,
        pub start_s: i64,
        pub setup_s: i64,
    }

    pub struct Portal {
        pub id: PortalId,
        pub edge: EdgeId,
        pub service_pcu_h: f64,
        pub receiving_id: DestinationId,
    }

    pub struct Zone {
        pub id: ZoneId,
        /// rings of [x_m, y_m] with the shell first and then the holes
        #[serde(default)] pub geometry: Vec<Vec<[f64; 2]>>,
        #[serde(default)] pub name: String,
        /// preferred exits and if empty the cheapest reachable one
        #[serde(default)] pub portals: Vec<PortalId>,
        /// extra delay applied to every departure in the zone (staggered release)
        #[serde(default)] pub release_offset_s: i64,
    }

    pub struct Building {
        pub id: BuildingId,
        pub zone: ZoneId,
        #[serde(default = "d_one_u32")] pub units: u32,
        pub entrance: EdgeId,
        #[serde(default)] pub offset_m: f64,
        #[serde(default = "d_one")] pub weight: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")] pub x_m: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")] pub y_m: Option<f64>,
    }

    pub struct Household {
        pub id: HouseholdId,
        pub building: BuildingId,
        /// vehicles available now rather than owned
        pub vehicles: u32,
        pub drivers: u32,
        pub policy: HouseholdPolicy,
        #[serde(default, skip_serializing_if = "Option::is_none")] pub ready_s: Option<i64>,
        /// vehicles the household will actually use and one by default
        #[serde(default = "d_one_u32")] pub vehicles_used: u32,
    }

    pub struct Person {
        pub id: PersonId,
        pub household: HouseholdId,
        #[serde(default, skip_serializing_if = "Option::is_none")] pub initial_site: Option<BuildingId>,
        #[serde(default = "d_assist")] pub assistance: Assistance,
        /// people sharing a care group are never separated
        #[serde(default, skip_serializing_if = "Option::is_none")] pub care_group: Option<String>,
        #[serde(default = "d_kind")] pub kind: PersonKind,
        /// absent people are listed but not in the at-risk denominator
        #[serde(default = "d_true")] pub present: bool,
    }

    pub struct Cue {
        pub id: CueId,
        pub zone: ZoneId,
        pub kind: CueKind,
        pub channel: Channel,
        pub issued_s: i64,
        pub available_s: i64,
        #[serde(default)] pub source: String,
        #[serde(default, skip_serializing_if = "Option::is_none")] pub assumption_id: Option<String>,
        /// overrides the channel's default receipt probability
        #[serde(default, skip_serializing_if = "Option::is_none")] pub p_receive: Option<f64>,
    }

    pub struct Outage {
        pub zone: ZoneId,
        pub scope: OutageScope,
        #[serde(default, skip_serializing_if = "Option::is_none")] pub channel: Option<Channel>,
        pub start_s: i64,
        pub end_s: i64,
        /// probability that the whole zone is out in one shared draw
        #[serde(default = "d_one")] pub probability: f64,
    }

    /// nonresident through traffic that never counts as evacuees
    pub struct BackgroundDemand {
        pub id: String,
        pub from_edge: EdgeId,
        pub to_portal: PortalId,
        pub start_s: i64,
        pub end_s: i64,
        pub vehicles_per_h: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")] pub assumption_id: Option<String>,
    }

    pub struct Hazard {
        pub id: HazardId,
        /// polygons as lists of rings of [x_m, y_m] with the shell first and then the holes
        /// hotspots use rings of one point
        pub geometry: Vec<Vec<Vec<[f64; 2]>>>,
        pub observed_s: i64,
        pub available_s: i64,
        pub kind: HazardKind,
        pub confidence: Confidence,
        #[serde(default, skip_serializing_if = "Option::is_none")] pub source_id: Option<String>,
    }

    /// turns hazard overlap into a road disruption
    /// without such a rule no road closes
    pub struct HazardRule {
        pub id: String,
        pub kind: HazardKind,
        pub mode: DisruptionMode,
        #[serde(default = "d_one")] pub factor: f64,
        #[serde(default)] pub buffer_m: f64,
        #[serde(default)] pub lag_s: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")] pub duration_s: Option<i64>,
        pub assumption_id: String,
    }

    pub struct Disruption {
        pub id: DisruptionId,
        pub edge: EdgeId,
        pub start_s: i64,
        /// exclusive and if absent it lasts until the horizon
        #[serde(default, skip_serializing_if = "Option::is_none")] pub end_s: Option<i64>,
        pub mode: DisruptionMode,
        #[serde(default = "d_one")] pub factor: f64,
        pub reason: String,
        /// drivers cannot react before this second
        pub known_at_s: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")] pub assumption_id: Option<String>,
    }

    pub struct Provider {
        pub id: ProviderId,
        #[serde(default)] pub name: String,
        /// explicit aliases since similar names are never merged automatically
        #[serde(default)] pub aliases: Vec<String>,
    }

    pub struct Contract {
        pub facility: BuildingId,
        /// provider id or alias as written in the facility's plan
        pub provider: String,
    }

    pub struct SeatLayout { pub seats: u32, pub wheelchairs: u32 }

    pub struct Vehicle {
        pub id: VehicleId,
        /// provider id or one of its aliases
        pub provider: String,
        pub depot: BuildingId,
        pub class: VehicleClass,
        pub pcu: f64,
        /// alternative layouts of which each trip uses exactly one
        pub seat_layouts: Vec<SeatLayout>,
        pub shift_start_s: i64,
        pub shift_end_s: i64,
        #[serde(default)] pub required_qualification: String,
        #[serde(default)] pub fictional: bool,
    }

    pub struct Crew {
        pub id: CrewId,
        #[serde(default)] pub qualifications: Vec<String>,
        pub shift_start_s: i64,
        pub shift_end_s: i64,
        #[serde(default)] pub fictional: bool,
    }

    pub struct Request {
        pub id: RequestId,
        /// people who must travel together
        pub party: Vec<PersonId>,
        pub pickup: BuildingId,
        pub eligible_destinations: Vec<DestinationId>,
        pub earliest_s: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")] pub latest_board_s: Option<i64>,
        pub latest_arrival_s: i64,
        #[serde(default)] pub board_s: i64,
        #[serde(default)] pub unload_s: i64,
        /// the party asks for the ride only once its household is ready to leave
        /// and nobody can know of it before
        /// false means booked in advance for earliest_s
        #[serde(default, skip_serializing_if = "is_default")] pub on_ready: bool,
        /// walk from home to the pickup after getting ready and used with on_ready
        #[serde(default, skip_serializing_if = "is_default")] pub access_s: i64,
    }

    pub struct Destination {
        pub id: DestinationId,
        #[serde(default)] pub name: String,
        /// building through which fleet vehicles deliver
        /// without one people only arrive through portals
        #[serde(default, skip_serializing_if = "Option::is_none")] pub site: Option<BuildingId>,
        /// capacity by assistance type
        /// a type that is missing is not accepted and an empty map has no limit
        #[serde(default)] pub capacity_by_type: BTreeMap<Assistance, u32>,
        /// half-open [open, close) acceptance windows and if empty always open
        #[serde(default)] pub open_intervals: Vec<[i64; 2]>,
        #[serde(default, skip_serializing_if = "Option::is_none")] pub loading_bays: Option<u32>,
        /// seconds between crossing a portal and being accepted
        #[serde(default)] pub unload_s: i64,
    }

    pub struct Intervention {
        pub id: InterventionId,
        pub cost: i64,
        #[serde(default)] pub requires: Vec<InterventionId>,
        #[serde(default)] pub excludes: Vec<InterventionId>,
        pub patch: Vec<PatchOp>,
        #[serde(default)] pub title: String,
    }

    pub struct Plan {
        pub name: String,
        #[serde(default)] pub interventions: Vec<InterventionId>,
    }

    pub struct CutProblem {
        pub sources: Vec<CutSource>,
        pub arcs: Vec<CutArc>,
        pub sinks: Vec<CutSink>,
        /// inclusive arrival tick
        pub deadline_tick: u32,
    }
    pub struct CutSource { pub node: String, pub release_tick: u32, pub vehicles: u64 }
    pub struct CutArc {
        pub id: String,
        pub from: String,
        pub to: String,
        pub transit_ticks: u32,
        pub capacity_per_tick: u64,
    }
    pub struct CutSink {
        pub node: String,
        /// cumulative capacity through the deadline and unlimited if absent
        #[serde(default, skip_serializing_if = "Option::is_none")] pub capacity: Option<u64>,
    }

    pub struct StressProblem {
        pub demand: u64,
        pub links: Vec<StressLink>,
        pub failures: Vec<StressFailure>,
    }
    pub struct StressLink { pub id: String, pub capacity: u64 }
    pub struct StressFailure {
        pub id: String,
        #[serde(default)] pub removes: Vec<String>,
        #[serde(default)] pub extra_demand: u64,
        /// goes to the full simulation instead when present
        #[serde(default)] pub patch: Vec<PatchOp>,
    }

    /// bounded triangular distribution in seconds
    pub struct Triangular { pub min_s: f64, pub mode_s: f64, pub max_s: f64 }

    pub struct ChannelModel {
        pub channel: Channel,
        pub p_receive: f64,
        pub delay: Triangular,
        pub p_comprehend: f64,
        pub p_act: f64,
    }

    pub struct BehaviorConfig {
        pub channels: Vec<ChannelModel>,
        pub decision: Triangular,
        pub preparation: Triangular,
        pub second_vehicle: Triangular,
        /// cue kinds the model may respond to
        /// arm a empties this and arm b keeps only order
        pub enabled_kinds: Vec<CueKind>,
        /// scales every scenario's background demand
        #[serde(default = "d_one")] pub background_scale: f64,
        /// seconds a car needs to board before joining the road
        #[serde(default)] pub boarding_s: f64,
        #[serde(default)] pub assumption_id: String,
    }

    pub struct RoutingConfig {
        pub update_s: i64,
        pub information_lag_s: i64,
        pub compliance: f64,
        pub cooldown_s: i64,
        pub hysteresis: f64,
    }

    pub struct DispatchConfig {
        pub replan_s: i64,
        /// allows only one pickup site per trip
        pub single_pickup: bool,
        /// limits heuristic search effort per replan
        pub local_search_moves: u32,
        /// fixed travel times and without them the road network decides
        #[serde(default)] pub travel: Vec<TravelTime>,
        /// return deadhead must also fit in the shift
        #[serde(default)] pub return_to_depot: bool,
        /// most loads of one provider group that a single solve looks at
        /// the rest stays in the backlog and counts as deferred and moves up but is never dropped
        #[serde(default = "d_window", skip_serializing_if = "is_d_window")] pub window: u32,
        /// most solves per dispatch decision
        /// the rest of the backlog waits replan_s
        #[serde(default = "d_solves", skip_serializing_if = "is_d_solves")] pub max_solves: u32,
    }
    pub struct TravelTime { pub from: BuildingId, pub to: BuildingId, pub seconds: i64 }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum PatchOp {
    AddVehicle { vehicle: Vehicle },
    RemoveVehicle { id: VehicleId },
    RemoveProvider { id: ProviderId },
    AddCrew { crew: Crew },
    RemoveCrew { id: CrewId },
    StageVehicle { id: VehicleId, depot: BuildingId },
    AddRequest { request: Request },
    ReleaseOffset { zone: ZoneId, offset_s: i64 },
    AssignPortals { zone: ZoneId, portals: Vec<PortalId> },
    PortalService { id: PortalId, service_pcu_h: f64 },
    EdgeLanes { id: EdgeId, lanes: u32 },
    AddDisruption { disruption: Disruption },
    RemoveDisruption { id: DisruptionId },
    ReplaceSignal { signal: Signal },
    AddCue { cue: Cue },
    AddContraflow { contraflow: Contraflow },
    DestinationOpen { id: DestinationId, open_intervals: Vec<[i64; 2]> },
    DestinationCapacity { id: DestinationId, assistance: Assistance, capacity: u32 },
    BackgroundScale { factor: f64 },
    Compliance { value: f64 },
}

// serde stuff: field defaults and the checks that leave them out when writing
fn is_default<T: Default + PartialEq>(x: &T) -> bool {
    *x == T::default()
}
fn d_window() -> u32 {
    24
}
fn is_d_window(x: &u32) -> bool {
    *x == d_window()
}
fn d_solves() -> u32 {
    4
}
fn is_d_solves(x: &u32) -> bool {
    *x == d_solves()
}
fn d_w() -> f64 {
    5.0
}
fn d_jam() -> f64 {
    0.14
}
fn d_q() -> f64 {
    1800.0
}
fn d_one() -> f64 {
    1.0
}
fn d_one_u32() -> u32 {
    1
}
fn d_true() -> bool {
    true
}
fn d_classes() -> Vec<VehicleClass> {
    VehicleClass::ALL.to_vec()
}
fn d_restriction() -> Restriction {
    Restriction::None
}
fn d_assist() -> Assistance {
    Assistance::None
}
fn d_kind() -> PersonKind {
    PersonKind::Resident
}

impl Triangular {
    pub const ZERO: Self = Self { min_s: 0.0, mode_s: 0.0, max_s: 0.0 };
    pub const fn new(min_s: f64, mode_s: f64, max_s: f64) -> Self {
        Self { min_s, mode_s, max_s }
    }
    /// inverse cdf in milliseconds with u in [0, 1)
    pub fn sample_ms(&self, u: f64) -> i64 {
        let (a, c, b) = (self.min_s, self.mode_s, self.max_s);
        if b <= a {
            return (a * 1000.0).round() as i64;
        }
        let f = (c - a) / (b - a);
        let x = if u < f { a + (u * (b - a) * (c - a)).sqrt() } else { b - ((1.0 - u) * (b - a) * (b - c)).sqrt() };
        (x * 1000.0).round() as i64
    }
}

impl Default for BehaviorConfig {
    /// uncalibrated placeholders so every historical run must name its own assumption_id
    fn default() -> Self {
        let ch = |channel, p_receive, d: (f64, f64, f64), p_comprehend, p_act| ChannelModel {
            channel,
            p_receive,
            delay: Triangular::new(d.0, d.1, d.2),
            p_comprehend,
            p_act,
        };
        Self {
            channels: vec![
                ch(Channel::Cellular, 0.75, (0.0, 60.0, 900.0), 0.95, 0.85),
                ch(Channel::Broadcast, 0.35, (60.0, 600.0, 2400.0), 0.95, 0.7),
                ch(Channel::InPerson, 0.9, (0.0, 600.0, 2400.0), 1.0, 0.95),
                ch(Channel::Visual, 0.6, (0.0, 900.0, 3600.0), 1.0, 0.6),
                ch(Channel::Social, 0.5, (60.0, 900.0, 3600.0), 1.0, 0.6),
            ],
            decision: Triangular::new(0.0, 300.0, 1800.0),
            preparation: Triangular::new(120.0, 900.0, 3600.0),
            second_vehicle: Triangular::new(0.0, 120.0, 900.0),
            enabled_kinds: vec![CueKind::Warning, CueKind::Order, CueKind::DoorKnock, CueKind::ObservedSign, CueKind::SocialContact],
            background_scale: 1.0,
            boarding_s: 0.0,
            assumption_id: "ASSUME-behaviour-defaults".into(),
        }
    }
}
impl Default for RoutingConfig {
    fn default() -> Self {
        Self { update_s: 300, information_lag_s: 300, compliance: 0.5, cooldown_s: 600, hysteresis: 0.1 }
    }
}
impl Default for DispatchConfig {
    fn default() -> Self {
        Self {
            replan_s: 60,
            single_pickup: true,
            local_search_moves: 200,
            travel: vec![],
            return_to_depot: false,
            window: d_window(),
            max_solves: d_solves(),
        }
    }
}

impl Scenario {
    /// parse toml without touching the filesystem
    /// external tables are rejected here
    pub fn from_toml(s: &str) -> Result<Self> {
        let sc: Self = Self::parse(s)?;
        if !sc.tables.is_empty() {
            return Err(LcoError::invalid("scenario uses external tables; load it from a file"));
        }
        Ok(sc)
    }

    fn parse(s: &str) -> Result<Self> {
        // check the version before the shape so an old file fails for the right reason
        let v: toml::Value = toml::from_str(s).map_err(|e| LcoError::invalid(format!("TOML: {e}")))?;
        match v.get("schema_version").and_then(toml::Value::as_integer) {
            Some(n) if n == i64::from(crate::SCENARIO_SCHEMA_VERSION) => {}
            other => {
                return Err(LcoError::new(
                    ErrorCode::UnsupportedSchema,
                    format!(
                        "schema_version {} is not supported; this build reads {}",
                        other.map_or("(missing)".into(), |n| n.to_string()),
                        crate::SCENARIO_SCHEMA_VERSION
                    ),
                ));
            }
        }
        toml::from_str(s).map_err(|e| LcoError::invalid(format!("scenario: {e}")))
    }

    pub fn load(path: &Path) -> Result<Self> {
        let s =
            std::fs::read_to_string(path).map_err(|e| LcoError::new(LcoError::from(e).code, format!("cannot read {}", path.display())))?;
        let mut sc = Self::parse(&s)?;
        let dir = path.parent().unwrap_or(Path::new("."));
        for (name, rel) in std::mem::take(&mut sc.tables) {
            let p = dir.join(rel);
            match name.as_str() {
                "node" => sc.node.extend(read_table(&p)?),
                "edge" => sc.edge.extend(read_table::<EdgeRow>(&p)?.into_iter().map(Edge::try_from).collect::<Result<Vec<_>>>()?),
                "building" => sc.building.extend(read_table(&p)?),
                "household" => sc.household.extend(read_table(&p)?),
                "person" => sc.person.extend(read_table(&p)?),
                "movement" => sc.movement.extend(read_table(&p)?),
                "cue" => sc.cue.extend(read_table(&p)?),
                "background" => sc.background.extend(read_table(&p)?),
                "disruption" => sc.disruption.extend(read_table(&p)?),
                other => return Err(LcoError::invalid(format!("unknown table {other:?}"))),
            }
        }

        Ok(sc)
    }

    pub fn to_toml(&self) -> Result<String> {
        toml::to_string(self).map_err(|e| LcoError::invariant(format!("TOML: {e}")))
    }

    /// canonical content hash that ignores entity order and comments and file layout
    pub fn content_hash(&self) -> Result<String> {
        let mut c = self.clone();
        c.canonicalise();
        let j = serde_json::to_vec(&c).map_err(|e| LcoError::invariant(e.to_string()))?;
        Ok(crate::hash::sha256_hex(&j))
    }

    /// sort every table by id
    /// the simulator runs on this form only
    pub fn canonicalise(&mut self) {
        self.node.sort_by(|a, b| a.id.cmp(&b.id));
        self.edge.sort_by(|a, b| a.id.cmp(&b.id));
        self.movement.sort_by(|a, b| (&a.from_edge, &a.to_edge).cmp(&(&b.from_edge, &b.to_edge)));
        self.turn_ban.sort_by(|a, b| a.edges.cmp(&b.edges));
        self.signal.sort_by(|a, b| a.node.cmp(&b.node));
        self.junction.sort_by(|a, b| a.node.cmp(&b.node));
        self.contraflow.sort_by(|a, b| a.open_edge.cmp(&b.open_edge));
        self.portal.sort_by(|a, b| a.id.cmp(&b.id));
        self.zone.sort_by(|a, b| a.id.cmp(&b.id));
        self.building.sort_by(|a, b| a.id.cmp(&b.id));
        self.household.sort_by(|a, b| a.id.cmp(&b.id));
        self.person.sort_by(|a, b| a.id.cmp(&b.id));
        self.cue.sort_by(|a, b| a.id.cmp(&b.id));
        self.background.sort_by(|a, b| a.id.cmp(&b.id));
        self.hazard.sort_by(|a, b| (a.observed_s, &a.id).cmp(&(b.observed_s, &b.id)));
        self.hazard_rule.sort_by(|a, b| a.id.cmp(&b.id));
        self.disruption.sort_by(|a, b| (a.start_s, &a.id).cmp(&(b.start_s, &b.id)));
        self.provider.sort_by(|a, b| a.id.cmp(&b.id));
        self.contract.sort_by(|a, b| (&a.facility, &a.provider).cmp(&(&b.facility, &b.provider)));
        self.vehicle.sort_by(|a, b| a.id.cmp(&b.id));
        self.crew.sort_by(|a, b| a.id.cmp(&b.id));
        self.request.sort_by(|a, b| a.id.cmp(&b.id));
        self.destination.sort_by(|a, b| a.id.cmp(&b.id));
        self.intervention.sort_by(|a, b| a.id.cmp(&b.id));
        self.plan.sort_by(|a, b| a.name.cmp(&b.name));
    }

    /// apply typed changes in order
    /// the result still needs [Scenario::validate]
    pub fn apply(&mut self, ops: &[PatchOp]) -> Result<()> {
        fn find<'a, T, I: PartialEq + std::fmt::Display>(v: &'a mut [T], id: &I, key: impl Fn(&T) -> &I) -> Result<&'a mut T> {
            v.iter_mut().find(|x| key(x) == id).ok_or_else(|| LcoError::not_found(format!("patch target {id}")))
        }
        fn remove<T>(v: &mut Vec<T>, what: &str, hit: impl Fn(&T) -> bool) -> Result<()> {
            let n = v.len();
            v.retain(|x| !hit(x));
            if v.len() == n {
                return Err(LcoError::not_found(format!("patch target {what}")));
            }
            Ok(())
        }

        for op in ops {
            match op.clone() {
                PatchOp::AddVehicle { vehicle } => self.vehicle.push(vehicle),
                PatchOp::RemoveVehicle { id } => remove(&mut self.vehicle, id.as_str(), |v| v.id == id)?,
                PatchOp::RemoveProvider { id } => {
                    // an alias names the same provider here as it does in a branch
                    let p = self.resolve_provider(id.as_str()).ok_or_else(|| LcoError::not_found(format!("provider {id}")))?.clone();
                    self.vehicle.retain(|v| v.provider != p.id.0 && !p.aliases.contains(&v.provider));
                }
                PatchOp::AddCrew { crew } => self.crew.push(crew),
                PatchOp::RemoveCrew { id } => remove(&mut self.crew, id.as_str(), |c| c.id == id)?,
                PatchOp::StageVehicle { id, depot } => find(&mut self.vehicle, &id, |v| &v.id)?.depot = depot,
                PatchOp::AddRequest { request } => self.request.push(request),
                PatchOp::ReleaseOffset { zone, offset_s } => {
                    find(&mut self.zone, &zone, |z| &z.id)?.release_offset_s = offset_s;
                }
                PatchOp::AssignPortals { zone, portals } => {
                    find(&mut self.zone, &zone, |z| &z.id)?.portals = portals;
                }
                PatchOp::PortalService { id, service_pcu_h } => {
                    find(&mut self.portal, &id, |p| &p.id)?.service_pcu_h = service_pcu_h;
                }
                PatchOp::EdgeLanes { id, lanes } => find(&mut self.edge, &id, |e| &e.id)?.lanes = lanes,
                PatchOp::AddDisruption { disruption } => self.disruption.push(disruption),
                PatchOp::RemoveDisruption { id } => remove(&mut self.disruption, id.as_str(), |d| d.id == id)?,
                PatchOp::ReplaceSignal { signal } => {
                    self.signal.retain(|s| s.node != signal.node);
                    self.signal.push(signal);
                }
                PatchOp::AddCue { cue } => self.cue.push(cue),
                PatchOp::AddContraflow { contraflow } => self.contraflow.push(contraflow),
                PatchOp::DestinationOpen { id, open_intervals } => {
                    find(&mut self.destination, &id, |d| &d.id)?.open_intervals = open_intervals;
                }
                PatchOp::DestinationCapacity { id, assistance, capacity } => {
                    find(&mut self.destination, &id, |d| &d.id)?.capacity_by_type.insert(assistance, capacity);
                }
                PatchOp::BackgroundScale { factor } => self.behavior.background_scale = factor,
                PatchOp::Compliance { value } => self.routing.compliance = value,
            }
        }
        Ok(())
    }

    /// the scenario under a named plan where base needs no declaration
    pub fn with_plan(&self, name: &str) -> Result<Self> {
        let ids: Vec<InterventionId> = match self.plan.iter().find(|p| p.name == name) {
            Some(p) => p.interventions.clone(),
            None if name == "base" => vec![],
            None => return Err(LcoError::not_found(format!("plan {name:?}"))),
        };
        self.with_interventions(&ids)
    }

    pub fn with_interventions(&self, ids: &[InterventionId]) -> Result<Self> {
        self.check_interventions(ids)?;
        let mut s = self.clone();
        for id in ids {
            let iv = self.intervention.iter().find(|i| &i.id == id).expect("checked");
            s.apply(&iv.patch)?;
        }
        s.validate()?;
        Ok(s)
    }

    pub fn check_interventions(&self, ids: &[InterventionId]) -> Result<i64> {
        let mut cost = 0i64;
        for (i, id) in ids.iter().enumerate() {
            if ids[..i].contains(id) {
                return Err(LcoError::invalid(format!("intervention {id} listed twice")));
            }
            let iv = self.intervention.iter().find(|x| &x.id == id).ok_or_else(|| LcoError::not_found(format!("intervention {id}")))?;
            if let Some(m) = iv.requires.iter().find(|r| !ids.contains(r)) {
                return Err(LcoError::invalid(format!("{id} requires {m}")));
            }
            if let Some(x) = iv.excludes.iter().find(|x| ids.contains(x)) {
                return Err(LcoError::invalid(format!("{id} excludes {x}")));
            }
            cost = cost.checked_add(iv.cost).ok_or_else(|| LcoError::overflow("intervention cost"))?;
        }
        Ok(cost)
    }

    /// provider record for an id or alias
    pub fn resolve_provider(&self, name: &str) -> Option<&Provider> {
        self.provider.iter().find(|p| p.id.0 == name || p.aliases.iter().any(|a| a == name))
    }
}

/// csv form of an edge with the polyline as x y;x y and classes as car;bus
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EdgeRow {
    pub id: EdgeId,
    pub from: NodeId,
    pub to: NodeId,
    pub polyline: String,
    pub length_m: f64,
    pub lanes: u32,
    pub v_mps: f64,
    pub w_mps: f64,
    pub jam_pcu_per_m_lane: f64,
    pub q_pcu_h_lane: f64,
    pub classes: String,
    pub name: String,
    pub source_id: Option<String>,
    pub assumption_id: Option<String>,
}

fn class_name(c: VehicleClass) -> &'static str {
    match c {
        VehicleClass::Car => "car",
        VehicleClass::Van => "van",
        VehicleClass::Bus => "bus",
        VehicleClass::Emergency => "emergency",
    }
}

impl TryFrom<EdgeRow> for Edge {
    type Error = LcoError;
    fn try_from(r: EdgeRow) -> Result<Self> {
        let bad = |w: &str| LcoError::invalid(format!("edge {}: {w}", r.id));
        let polyline = r
            .polyline
            .split(';')
            .filter(|s| !s.is_empty())
            .map(|p| {
                let (x, y) = p.split_once(' ').ok_or_else(|| bad("polyline"))?;
                Ok([x.parse().map_err(|_| bad("x"))?, y.parse().map_err(|_| bad("y"))?])
            })
            .collect::<Result<Vec<_>>>()?;
        let classes = r
            .classes
            .split(';')
            .filter(|s| !s.is_empty())
            .map(|c| VehicleClass::ALL.into_iter().find(|k| class_name(*k) == c).ok_or_else(|| bad("vehicle class")))
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            id: r.id,
            from: r.from,
            to: r.to,
            polyline,
            length_m: r.length_m,
            lanes: r.lanes,
            v_mps: r.v_mps,
            w_mps: r.w_mps,
            jam_pcu_per_m_lane: r.jam_pcu_per_m_lane,
            q_pcu_h_lane: r.q_pcu_h_lane,
            classes,
            name: r.name,
            source_id: r.source_id,
            assumption_id: r.assumption_id,
        })
    }
}
impl From<&Edge> for EdgeRow {
    fn from(e: &Edge) -> Self {
        Self {
            id: e.id.clone(),
            from: e.from.clone(),
            to: e.to.clone(),
            polyline: e.polyline.iter().map(|p| format!("{:.3} {:.3}", p[0], p[1])).collect::<Vec<_>>().join(";"),
            length_m: e.length_m,
            lanes: e.lanes,
            v_mps: e.v_mps,
            w_mps: e.w_mps,
            jam_pcu_per_m_lane: e.jam_pcu_per_m_lane,
            q_pcu_h_lane: e.q_pcu_h_lane,
            classes: e.classes.iter().map(|c| class_name(*c)).collect::<Vec<_>>().join(";"),
            name: e.name.clone(),
            source_id: e.source_id.clone(),
            assumption_id: e.assumption_id.clone(),
        }
    }
}

pub fn read_table<T: serde::de::DeserializeOwned>(p: &Path) -> Result<Vec<T>> {
    let mut r = csv::Reader::from_path(p).map_err(|e| LcoError::new(ErrorCode::NotFound, format!("{}: {e}", p.display())))?;
    r.deserialize().enumerate().map(|(i, x)| x.map_err(|e| LcoError::invalid(format!("{} row {}: {e}", p.display(), i + 1)))).collect()
}

/// columns are in field order while every row has the same fields
/// rows that leave out different optional fields get the union of all columns
/// with id first and the rest alphabetical and empty cells for what is absent
pub fn write_table<T: Serialize>(rows: impl IntoIterator<Item = T>) -> Result<Vec<u8>> {
    let typed: Vec<T> = rows.into_iter().collect();
    use serde_json::Value;
    let bad = |e: &dyn std::fmt::Display| LcoError::invariant(format!("CSV: {e}"));
    let rows = typed
        .iter()
        .map(|r| match serde_json::to_value(r) {
            Ok(Value::Object(m)) => Ok(m),
            Ok(_) => Err(bad(&"a row must be a record")),
            Err(e) => Err(bad(&e)),
        })
        .collect::<Result<Vec<_>>>()?;
    if rows.windows(2).all(|w| w[0].keys().eq(w[1].keys())) {
        let mut w = csv::Writer::from_writer(vec![]);
        for r in &typed {
            w.serialize(r).map_err(|e| bad(&e))?;
        }
        return w.into_inner().map_err(|e| bad(&e));
    }

    let names: std::collections::BTreeSet<&String> = rows.iter().flat_map(|r| r.keys()).collect();
    let mut names: Vec<&String> = names.into_iter().collect();
    names.sort_by_key(|n| *n != "id");
    let mut w = csv::Writer::from_writer(vec![]);
    if !names.is_empty() {
        w.write_record(&names).map_err(|e| bad(&e))?;
    }
    for r in &rows {
        let cells = names
            .iter()
            .map(|n| match r.get(*n) {
                None | Some(Value::Null) => Ok(String::new()),
                Some(Value::String(s)) => Ok(s.clone()),
                Some(v @ (Value::Bool(_) | Value::Number(_))) => Ok(v.to_string()),
                Some(_) => Err(bad(&format!("column {n} is nested"))),
            })
            .collect::<Result<Vec<_>>>()?;
        w.write_record(&cells).map_err(|e| bad(&e))?;
    }
    w.into_inner().map_err(|e| bad(&e))
}

#[cfg(test)]
mod table_tests {
    use super::*;
    #[test]
    fn optional_cells_survive_a_mixed_table() {
        let person = |id: &str, care: Option<&str>| Person {
            id: PersonId::from(id),
            household: HouseholdId::from("h"),
            initial_site: None,
            assistance: Assistance::None,
            care_group: care.map(Into::into),
            kind: PersonKind::Resident,
            present: true,
        };
        let rows = vec![person("a", None), person("b", Some("x, y")), person("c", None)];
        let bytes = write_table(&rows).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.csv");
        std::fs::write(&p, bytes).unwrap();
        let back: Vec<Person> = read_table(&p).unwrap();
        assert_eq!(serde_json::to_value(&rows).unwrap(), serde_json::to_value(&back).unwrap());
        assert!(write_table(Vec::<Person>::new()).unwrap().is_empty());
    }
}
