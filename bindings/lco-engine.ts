// Generated from the Rust types of lco-engine. Do not edit.
// Regenerate: LCO_UPDATE=1 cargo test -p lco-engine --test contract

export const API_VERSION = 1;

export type Answer = { "kind": "feasible" } | { "kind": "infeasible", best: number, at_most: number, required: number, scope: string, } | { "kind": "unknown", reason: string, best_found: number, };

/**
 * flow on one expanded arc which is enough to check it again without solving
 */
export type ArcFlow = { kind: CutKind, id: string, tick: number | null, flow: number, };

export type Assistance = "none" | "ride" | "wheelchair";

/**
 * nonresident through traffic that never counts as evacuees
 */
export type BackgroundDemand = { id: string, from_edge: EdgeId, to_portal: PortalId, start_s: number, end_s: number, vehicles_per_h: number, assumption_id?: string | null, };

export type BehaviorConfig = { channels: Array<ChannelModel>, decision: Triangular, preparation: Triangular, second_vehicle: Triangular, 
/**
 * cue kinds the model may respond to
 * arm a empties this and arm b keeps only order
 */
enabled_kinds: Array<CueKind>, 
/**
 * scales every scenario's background demand
 */
background_scale: number, 
/**
 * seconds a car needs to board before joining the road
 */
boarding_s: number, assumption_id: string, };

export type BranchRun = { run: RunId, 
/**
 * whole second at which the branch leaves its parent and no later than the parent's clock
 */
at_s: number, patch?: Array<PatchOp>, paused?: boolean, };

export type Building = { id: BuildingId, zone: ZoneId, units: number, entrance: EdgeId, offset_m: number, weight: number, x_m?: number | null, y_m?: number | null, };

export type BuildingGeometry = { id: string, zone: string, road: number, offset_m: number, 
/**
 * null when the source gives no position
 */
position: [number, number] | null, };

export type BuildingId = string;

export type Candidate = { interventions: Array<InterventionId>, objective: Objective, };

export type Cause = "destination" | "loading_bay" | "route" | "driver" | "fleet";

export type Certificate = { status: Status, demand: number, max_flow: number, cut_value: number, cut: Array<CutElement>, limiting: Limiting, flow: Array<ArcFlow>, paths: Array<FlowPath>, vertices: number, arcs: number, 
/**
 * always vehicles because a vehicle deficit never counts people
 */
unit: string, };

export type CertificateProblem = { "kind": "cut" } | { "kind": "cohort", step_s: number, deadline_s: number, };

export type CertificateReport = { certificate: Certificate, 
/**
 * re-checked by a verifier that does not share code with the solver
 */
independently_verified: boolean, latest_relaxed_pass: number | null, 
/**
 * smallest delay with a proven shortfall
 */
first_certified_failure: number | null, 
/**
 * seconds per step and null for problems stated in abstract ticks
 */
step_s: number | null, 
/**
 * mandatory vehicles that are released only at or after the deadline
 */
released_too_late: number, scope: string, };

export type CertificateRequest = { scenario: ScenarioHandle, problem: CertificateProblem, };

export type Channel = "cellular" | "broadcast" | "in_person" | "visual" | "social";

export type ChannelModel = { channel: Channel, p_receive: number, delay: Triangular, p_comprehend: number, p_act: number, };

export type CompareRequest = { scenario: ScenarioHandle, 
/**
 * first is the reference
 */
plans: Array<string>, seeds: SeedRange, };

export type Comparison = { seeds: SeedRange, plans: Array<PlanResult>, deltas: Array<PairedDelta>, };

export type Confidence = "high" | "medium" | "low" | "unknown";

export type Conflict = { facilities: Array<string>, request_ids: Array<string>, unresolved_ids: Array<string>, shared_providers: Array<string>, interval_s: [number, number], requested: number, available: number, 
/**
 * most people any joint schedule can serve
 * more than available if the search left a gap
 */
at_most: number, 
/**
 * first cause in the order of Cause whose removal alone resolves the conflict
 * empty if none does or if an earlier one was left undecided
 */
primary_cause: Cause | null, undecided_causes: Array<Cause>, repairs: Array<TestedRepair>, 
/**
 * removing any one facility makes the rest feasible and each case was solved again
 */
deletion_minimal: boolean, minimality_unknown: Array<string>, 
/**
 * true only if every smaller combination was also solved and feasible
 */
globally_smallest: boolean, counting: CountingBound | null, };

export type ConflictReport = { subsets: Array<SubsetResult>, conflict: Conflict | null, joint_schedule: Schedule, joint_answer: Answer, joint_proof: Proof, 
/**
 * facilities whose own plan provably fails and which are not conflicts
 */
infeasible_alone: Array<string>, 
/**
 * facilities whose own plan was left undecided
 * a conflict claims that each plan works alone so none is claimed while this has entries
 */
unknown_alone: Array<string>, 
/**
 * changes tested on all plans together whenever these were not shown to fit
 */
repairs: Array<TestedRepair>, 
/**
 * index in repairs of the smallest tested addition that serves everyone
 * a staffed vehicle counts as two units and a driver as one
 */
smallest_repair: number | null, same_travel: boolean, nodes: number, 
/**
 * the allowance for the whole analysis ran out so later questions got only a quick answer
 */
exhausted: boolean, replays: Array<Replay>, };

export type ConflictRequest = { scenario: ScenarioHandle, 
/**
 * search states for one question before it ends as unknown and 5 million by default
 */
node_limit?: number, 
/**
 * search states for all questions together and by default 20 times the limit for one
 */
total_limit?: number, 
/**
 * also simulate the plan and the smallest repair that serves everyone with the scenario's own seed
 * the simulated dispatcher does not follow the schedules found here
 */
replay: boolean, };

export type CongestionQuery = { run: RunId, 
/**
 * empty = all roads
 */
roads?: Array<number>, from_s?: number, to_s?: number, };

export type CongestionReport = { run: RunId, bin_start_s: Array<number>, bin_s: number, roads: Array<RoadCongestion>, };

export type Contract = { facility: BuildingId, 
/**
 * provider id or alias as written in the facility's plan
 */
provider: string, };

/**
 * lane reversal where open_edge admits traffic only once close_edge was closed
 * and has emptied and then stayed empty for setup_s
 */
export type Contraflow = { close_edge: EdgeId, open_edge: EdgeId, start_s: number, setup_s: number, };

export type Coordinates = "metres" | "lon_lat";

export type CountingBound = { staffed_vehicles: number, places_per_trip: number, first_completion_s: number, cycle_s: number, deadline_s: number, trips_per_vehicle: number, upper_bound: number, };

export type CreateScenario = { 
/**
 * start from a loaded scenario and change it
 * exactly one of base and definition
 */
base?: ScenarioHandle, definition?: Scenario, 
/**
 * new scenario id or by default the one of the base
 */
id?: string, title?: string, interventions?: Array<string>, 
/**
 * further changes in the order they apply
 */
patch?: Array<PatchOp>, horizon_s?: number, deadline_s?: number, };

export type Crew = { id: CrewId, qualifications: Array<string>, shift_start_s: number, shift_end_s: number, fictional: boolean, };

export type CrewId = string;

export type Cue = { id: CueId, zone: ZoneId, kind: CueKind, channel: Channel, issued_s: number, available_s: number, source: string, assumption_id?: string | null, 
/**
 * overrides the channel's default receipt probability
 */
p_receive?: number | null, };

export type CueId = string;

export type CueKind = "warning" | "order" | "door_knock" | "observed_sign" | "social_contact";

export type CutArc = { id: string, from: string, to: string, transit_ticks: number, capacity_per_tick: number, };

export type CutElement = { kind: CutKind, 
/**
 * id of a source node or road or waiting node or sink node
 */
id: string, 
/**
 * release tick for supply and departure tick for roads and waits while sinks have null
 */
tick: number | null, capacity: number, };

export type CutKind = "supply" | "road" | "wait" | "exit" | "destination";

export type CutProblem = { sources: Array<CutSource>, arcs: Array<CutArc>, sinks: Array<CutSink>, 
/**
 * inclusive arrival tick
 */
deadline_tick: number, };

export type CutSink = { node: string, 
/**
 * cumulative capacity through the deadline and unlimited if absent
 */
capacity?: number | null, };

export type CutSource = { node: string, release_tick: number, vehicles: number, };

/**
 * where a scenario comes from
 */
export type DatasetSource = { "kind": "file", path: string, } | { "kind": "toml", text: string, } | { "kind": "mock", name: string, };

/**
 * outcomes over a grid of release delays
 * the whole grid is run because behaviour and congestion need not respond monotonically
 * so bisection would be unsound
 */
export type DelaySweep = { seeds: SeedRange, points: Array<SweepPoint>, latest_observed_pass_s: number | null, first_observed_failure_s: number | null, non_monotone: boolean, };

export type Destination = { id: DestinationId, name: string, 
/**
 * building through which fleet vehicles deliver
 * without one people only arrive through portals
 */
site?: BuildingId | null, 
/**
 * capacity by assistance type
 * a type that is missing is not accepted and an empty map has no limit
 */
capacity_by_type: { [key in Assistance]?: number }, 
/**
 * half-open [open, close) acceptance windows and if empty always open
 */
open_intervals: Array<[number, number]>, loading_bays?: number | null, 
/**
 * seconds between crossing a portal and being accepted
 */
unload_s: number, };

export type DestinationId = string;

export type DispatchConfig = { replan_s: number, 
/**
 * allows only one pickup site per trip
 */
single_pickup: boolean, 
/**
 * limits heuristic search effort per replan
 */
local_search_moves: number, 
/**
 * fixed travel times and without them the road network decides
 */
travel: Array<TravelTime>, 
/**
 * return deadhead must also fit in the shift
 */
return_to_depot: boolean, 
/**
 * most loads of one provider group that a single solve looks at
 * the rest stays in the backlog and counts as deferred and moves up but is never dropped
 */
window?: number, 
/**
 * most solves per dispatch decision
 * the rest of the backlog waits replan_s
 */
max_solves?: number, };

export type Disruption = { id: DisruptionId, edge: EdgeId, start_s: number, 
/**
 * exclusive and if absent it lasts until the horizon
 */
end_s?: number | null, mode: DisruptionMode, factor: number, reason: string, 
/**
 * drivers cannot react before this second
 */
known_at_s: number, assumption_id?: string | null, };

export type DisruptionId = string;

export type DisruptionMode = "entry_ban" | "hard_block" | "capacity_factor" | "speed_factor";

export type Edge = { id: EdgeId, from: NodeId, to: NodeId, 
/**
 * interior vertices in driving direction as [x_m, y_m]
 */
polyline: Array<[number, number]>, 
/**
 * driving length which may exceed the straight line but never fall below it
 */
length_m: number, lanes: number, 
/**
 * free-flow speed
 */
v_mps: number, 
/**
 * backward wave speed
 */
w_mps: number, jam_pcu_per_m_lane: number, q_pcu_h_lane: number, 
/**
 * allowed classes where empty means none
 */
classes: Array<VehicleClass>, name: string, source_id?: string | null, assumption_id?: string | null, };

export type EdgeId = string;

export type EngineConfig = { 
/**
 * runs and jobs kept at once including finished ones until they are released
 */
max_handles: number, 
/**
 * runs that may compute at the same moment while the others take turns
 * 0 means one per core
 */
worker_threads: number, 
/**
 * updates buffered per subscriber
 */
channel_capacity: number, keyframe_every: number, 
/**
 * replay bytes kept per run
 */
max_replay_bytes: number, 
/**
 * events kept per run
 * older ones are discarded and reported as a gap
 */
max_events: number, 
/**
 * fixed prefix for handles
 * leave empty except to make handles reproducible in tests
 */
instance: string, };

export type EngineError = { code: ErrorCode, message: string, 
/**
 * the handle this error is about
 */
subject: string | null, };

export type EngineInfo = { engine_version: string, api_version: number, scenario_schema_version: number, replay_version: number, rng_scheme: string, 
/**
 * must accompany every displayed or exported result
 */
disclaimer: string, worker_threads: number, };

export type Ensemble = { stats: EnsembleStats, runs: Array<RunSummary>, };

export type EnsembleRequest = { scenario: ScenarioHandle, seeds: SeedRange, };

export type EnsembleStats = { seeds: SeedRange, persons_total: number, accepted_by_deadline: Spread, accepted: Spread, persons_crossed: Spread, 
/**
 * people who need assistance and were not accepted by the deadline
 */
assistance_unresolved: Spread, civilian_cars: Spread, civilian_cars_crossed: Spread, civilian_clearance_s: Spread, full_acceptance_s: Spread, p95_accept_s: Spread, 
/**
 * runs in which somebody was not accepted by the deadline
 */
shortfall: Frequency, gridlock: Frequency, };

/**
 * stable machine-readable error class
 * the cli maps each to an exit code
 */
export type ErrorCode = "invalid_input" | "unsupported_schema" | "not_found" | "already_exists" | "stale_lock" | "corrupt_data" | "overflow" | "budget_exceeded" | "cancelled" | "invalid_state" | "stale_handle" | "missing_data" | "invariant_violation" | "io";

/**
 * a person state for people and an edge id for vehicles and free text otherwise
 */
export type Event = { tick: number, seq: number, kind: SubjectKind, subject: string, from: string, to: string, reason: Reason, };

export type ExportResult = { directory: string, files: Array<ExportedFile>, };

export type ExportRun = { run: RunId, 
/**
 * new directory since existing paths are refused and never overwritten
 */
directory: string, };

export type ExportedFile = { path: string, bytes: number, sha256: string, };

export type FireObservation = { id: string, kind: HazardKind, confidence: Confidence, observed_s: number, 
/**
 * when anyone in the simulation could know
 * never earlier than observed_s
 */
available_s: number, 
/**
 * polygons then rings with the shell first then points
 */
polygons: Array<Array<Array<[number, number]>>>, };

export type FireProgression = { observations: Array<FireObservation>, roads: Array<RoadExposure>, 
/**
 * fire never closes a road by itself
 * true if the scenario has a rule that does
 */
closes_roads: boolean, };

export type FlowPath = { vehicles: number, moves: Array<[string, number]>, sink: string, };

/**
 * dynamic state at one moment
 * contains no geometry
 */
export type Frame = { index: number, tick: number, t_s: number, people: { [key in PersonState]?: number }, vehicles: Array<FrameVehicle>, 
/**
 * occupied roads only in ascending order
 */
roads: Array<FrameRoad>, closed_roads: Array<number>, };

export type FrameRange = { run: RunId, from: number, 
/**
 * 1..=2000
 */
count: number, };

export type FrameRoad = { road: number, vehicles: number, 
/**
 * occupied share of jam storage in thousandths
 */
fill_permille: number, };

export type FrameVehicle = { id: number, kind: VehicleKind, road: number, 
/**
 * metres from the start of the road to the nearest 0.1 m
 */
offset_m: number, };

/**
 * share of runs with an event and its 95% wilson interval over seeds
 * this is monte carlo uncertainty of the model and not a calibrated probability about the world
 */
export type Frequency = { events: number, runs: number, wilson95: Interval | null, };

/**
 * static data sent once per scenario
 * frames only carry indices into it
 */
export type Geometry = { geometry_id: string, coordinates: Coordinates, crs: string, 
/**
 * [min_x, min_y, max_x, max_y]
 */
bounds: [number, number, number, number] | null, 
/**
 * index in this array = road index everywhere else
 */
roads: Array<RoadGeometry>, 
/**
 * index in this array = building index
 */
buildings: Array<BuildingGeometry>, zones: Array<ZoneGeometry>, portals: Array<PortalGeometry>, };

export type GeometryRequest = { scenario: ScenarioHandle, coordinates?: Coordinates, };

export type Green = { phase: number, start_s: number, end_s: number, };

/**
 * how many of one group reached safety
 */
export type GroupCount = { total: number, accepted: number, accepted_by_deadline: number, };

export type Hazard = { id: HazardId, 
/**
 * polygons as lists of rings of [x_m, y_m] with the shell first and then the holes
 * hotspots use rings of one point
 */
geometry: Array<Array<Array<[number, number]>>>, observed_s: number, available_s: number, kind: HazardKind, confidence: Confidence, source_id?: string | null, };

export type HazardId = string;

export type HazardKind = "fire_perimeter" | "hotspot" | "final_scar" | "smoke";

/**
 * turns hazard overlap into a road disruption
 * without such a rule no road closes
 */
export type HazardRule = { id: string, kind: HazardKind, mode: DisruptionMode, factor: number, buffer_m: number, lag_s: number, duration_s?: number | null, assumption_id: string, };

export type Household = { id: HouseholdId, building: BuildingId, 
/**
 * vehicles available now rather than owned
 */
vehicles: number, drivers: number, policy: HouseholdPolicy, ready_s?: number | null, 
/**
 * vehicles the household will actually use and one by default
 */
vehicles_used: number, };

export type HouseholdId = string;

export type HouseholdPolicy = "self_drive" | "await_ride" | "remain";

export type HouseholdTrajectory = { household: string, building: number, persons: Array<PersonOutcome>, vehicles: Array<VehicleTrajectory>, };

export type IncrementalUpdate = { run: RunId, state: RunState, t_s: number, people: { [key in PersonState]?: number }, 
/**
 * events from since_seq on with the oldest first
 */
events: Array<Event>, next_seq: number, 
/**
 * more events are waiting for a call with next_seq
 */
more: boolean, 
/**
 * older events were discarded before they were read
 * lists built from events are incomplete so read person_outcomes again
 */
gap: boolean, frames: number, };

export type Interval = { low: number, high: number, };

export type Intervention = { id: InterventionId, cost: number, requires: Array<InterventionId>, excludes: Array<InterventionId>, patch: Array<PatchOp>, title: string, };

export type InterventionId = string;

export type Issue = { code: ErrorCode, message: string, };

export type JobId = string;

export type JobInfo = { job: JobId, state: JobState, done: number, total: number, elapsed_ms: number, error: EngineError | null, };

export type JobRef = { job: JobId, };

export type JobRequest = { "kind": "ensemble" } & EnsembleRequest | { "kind": "compare" } & CompareRequest | { "kind": "optimize" } & OptimizeRequest | { "kind": "conflicts" } & ConflictRequest | { "kind": "certificate" } & CertificateRequest | { "kind": "stress" } & StressRequest | { "kind": "sweep" } & SweepRequest;

export type JobResult = { "kind": "ensemble", "value": Ensemble } | { "kind": "compare", "value": Comparison } | { "kind": "optimize", "value": PlanSearch } | { "kind": "conflicts", "value": ConflictReport } | { "kind": "certificate", "value": CertificateReport } | { "kind": "stress", "value": StressReport } | { "kind": "sweep", "value": DelaySweep };

export type JobState = "running" | "finished" | "cancelled" | "failed";

export type Junction = { node: NodeId, capacity_pcu_h: number, assumption_id?: string | null, };

export type Limiting = "supply" | "road" | "destination" | "mixed" | "disconnected";

export type MockDataset = { name: string, title: string, description: string, };

/**
 * replaces the default at a node where every legal turn has weight 1 and shares a lane
 */
export type Movement = { from_edge: EdgeId, to_edge: EdgeId, 
/**
 * signal phase index and without one it is never red
 */
phase?: number | null, weight: number, restriction: Restriction, 
/**
 * dedicated lanes for this movement which otherwise shares the approach queue
 */
dedicated_lanes?: number | null, 
/**
 * saturation flow of the movement or the approach's if absent
 */
saturation_pcu_h?: number | null, };

export type Node = { id: NodeId, x_m: number, y_m: number, };

export type NodeId = string;

/**
 * mean outcomes in order of priority
 */
export type Objective = { accepted_by_deadline: number, assistance_unresolved: number, 
/**
 * minimise
 * runs that never reach 95% count as the horizon
 */
p95_accept_s: number, cost: number, };

export type OptimizeConfig = { budget: number, search_seeds: SeedRange, evaluation_seeds: SeedRange, max_candidates: number, };

export type OptimizeRequest = { scenario: ScenarioHandle, config: OptimizeConfig, };

export type Outage = { zone: ZoneId, scope: OutageScope, channel?: Channel | null, start_s: number, end_s: number, 
/**
 * probability that the whole zone is out in one shared draw
 */
probability: number, };

export type OutageScope = "channel" | "all";

/**
 * difference to the first plan on the same seed
 */
export type PairedDelta = { plan: string, versus: string, 
/**
 * people accepted by the deadline under the plan minus those under the reference
 */
accepted_by_deadline: Spread, assistance_unresolved: Spread, 
/**
 * seconds and only for seeds where both plans have the value
 */
p95_accept_s: Spread, wins: number, ties: number, losses: number, 
/**
 * assistance groups with fewer people accepted on average than under the reference
 */
groups_worse_off: Array<Assistance>, };

export type PatchOp = { "op": "add_vehicle", vehicle: Vehicle, } | { "op": "remove_vehicle", id: VehicleId, } | { "op": "remove_provider", id: ProviderId, } | { "op": "add_crew", crew: Crew, } | { "op": "remove_crew", id: CrewId, } | { "op": "stage_vehicle", id: VehicleId, depot: BuildingId, } | { "op": "add_request", request: Request, } | { "op": "release_offset", zone: ZoneId, offset_s: number, } | { "op": "assign_portals", zone: ZoneId, portals: Array<PortalId>, } | { "op": "portal_service", id: PortalId, service_pcu_h: number, } | { "op": "edge_lanes", id: EdgeId, lanes: number, } | { "op": "add_disruption", disruption: Disruption, } | { "op": "remove_disruption", id: DisruptionId, } | { "op": "replace_signal", signal: Signal, } | { "op": "add_cue", cue: Cue, } | { "op": "add_contraflow", contraflow: Contraflow, } | { "op": "destination_open", id: DestinationId, open_intervals: Array<[number, number]>, } | { "op": "destination_capacity", id: DestinationId, assistance: Assistance, capacity: number, } | { "op": "background_scale", factor: number, } | { "op": "compliance", value: number, };

export type Person = { id: PersonId, household: HouseholdId, initial_site?: BuildingId | null, assistance: Assistance, 
/**
 * people sharing a care group are never separated
 */
care_group?: string | null, kind: PersonKind, 
/**
 * absent people are listed but not in the at-risk denominator
 */
present: boolean, };

export type PersonId = string;

export type PersonKind = "resident" | "visitor" | "institutional" | "background";

export type PersonOutcome = { person: string, household: string, assistance: Assistance, state: PersonState, last_state: PersonState, reason: Reason, informed_s: number | null, ready_s: number | null, departed_s: number | null, crossed_s: number | null, accepted_s: number | null, destination: string | null, missed_deadline: boolean, possible_exposure: boolean, request: string | null, at_deadline: Standing | null, at_horizon: Standing | null, };

export type PersonPage = { total: number, items: Array<PersonOutcome>, };

export type PersonQuery = { run: RunId, offset?: number, 
/**
 * 1..=10000
 */
limit: number, };

/**
 * where a person is
 * exactly one holds at any tick
 */
export type PersonState = "at_origin" | "waiting" | "boarding" | "traveling" | "transferring" | "unloading" | "accepted" | "unresolved";

export type Plan = { name: string, interventions: Array<InterventionId>, };

export type PlanResult = { plan: string, cost: number, stats: EnsembleStats, runs: Array<RunSummary>, };

export type PlanSearch = { config: OptimizeConfig, exhaustive: boolean, evaluated: number, 
/**
 * bundles within budget and rules or null when there are too many to count
 */
admissible: number | null, 
/**
 * best on the search seeds where the empty baseline is always a candidate
 */
best: Candidate, baseline: Candidate, 
/**
 * not dominated on people or assistance or tail delay or cost
 */
pareto: Array<Candidate>, 
/**
 * best against baseline on seeds never used in the search
 */
evaluation: PairedDelta, claim: string, };

export type Portal = { id: PortalId, edge: EdgeId, service_pcu_h: number, receiving_id: DestinationId, };

export type PortalGeometry = { id: string, road: number, destination: string, };

export type PortalId = string;

export type Progress = { run: RunId, state: RunState, tick: number, ticks: number, t_s: number, horizon_s: number, 
/**
 * 0..=1
 */
fraction: number, 
/**
 * every state is present and the values sum to the people at risk
 */
people: { [key in PersonState]?: number }, vehicles_on_road: number, frames: number, next_seq: number, elapsed_ms: number, simulated_seconds_per_second: number, 
/**
 * updates discarded because the subscriber was slow
 * never terminal ones
 */
dropped_updates: number, };

export type Proof = "exhausted" | "bound_met" | "open";

export type Provider = { id: ProviderId, name: string, 
/**
 * explicit aliases since similar names are never merged automatically
 */
aliases: Array<string>, };

export type ProviderId = string;

export type Reason = "start" | "cue_received" | "cue_missed" | "cue_not_understood" | "decided_to_leave" | "decided_to_stay" | "ready" | "no_vehicle" | "no_driver" | "request_assigned" | "boarded" | "departed" | "entered_edge" | "crossed_boundary" | "arrived_at_site" | "unloaded" | "destination_full" | "destination_closed" | "no_route" | "never_informed" | "chose_to_remain" | "no_ride_available" | "horizon_reached" | "closure" | "reopened" | "reroute" | "gridlock" | "plan_infeasible" | "cancelled" | "road_blocked";

/**
 * one simulated run of the plan or of the plan with a repair
 * the dispatcher decides as it goes on simulated roads
 * so it can fall short of a schedule that exists
 */
export type Replay = { 
/**
 * index in repairs or empty for the plan as it stands
 */
repair: number | null, seed: number, requested: number, in_time: number, requests: number, requests_in_time: number, };

export type ReplayFrameRequest = { run: RunId, index: number, };

export type ReplayInfo = { run: RunId, replay_version: number, geometry_id: string, frames: number, first_s: number, frame_interval_s: number, 
/**
 * every n-th frame is complete and the ones between are deltas
 */
keyframe_every: number, bytes: number, 
/**
 * recording stopped early because of the memory limit
 */
truncated: boolean, };

export type Request = { id: RequestId, 
/**
 * people who must travel together
 */
party: Array<PersonId>, pickup: BuildingId, eligible_destinations: Array<DestinationId>, earliest_s: number, latest_board_s?: number | null, latest_arrival_s: number, board_s: number, unload_s: number, 
/**
 * the party asks for the ride only once its household is ready to leave
 * and nobody can know of it before
 * false means booked in advance for earliest_s
 */
on_ready?: boolean, 
/**
 * walk from home to the pickup after getting ready and used with on_ready
 */
access_s?: number, };

export type RequestId = string;

export type Restriction = "none" | "prohibited";

export type RoadCongestion = { road: number, 
/**
 * edie speed which is distance over time with queues included
 * null means nobody was there and 0 is a standstill
 */
speed_mps: Array<number | null>, mean_vehicles: Array<number>, 
/**
 * speed over free speed and null where speed is null
 * can exceed 1 by the rounding of one tick
 */
relative_speed: Array<number | null>, };

export type RoadEntry = { road: number, enter_s: number, };

export type RoadExposure = { road: number, first_observed_s: number, };

export type RoadGeometry = { id: string, name: string, line: Array<[number, number]>, 
/**
 * driving length in metres that frame offsets refer to rather than the drawn line
 */
length_m: number, lanes: number, free_speed_mps: number, storage_pcu: number, };

export type RoutingConfig = { update_s: number, information_lag_s: number, compliance: number, cooldown_s: number, hysteresis: number, };

export type RunConfig = { id: string, 
/**
 * rfc 3339 instant with an explicit offset that marks simulation second 0
 */
epoch: string, tick_ms: number, horizon_s: number, 
/**
 * 0..=2^53-1 so it survives json numbers
 */
seed: number, 
/**
 * local for synthetic metre grids and EPSG:32611 for palisades
 */
crs: string, mode: RunMode, 
/**
 * path of the source ledger which only synthetic scenarios may leave out
 */
evidence_manifest?: string | null, title: string, 
/**
 * persons and trips not accepted by this second are reported as late
 */
deadline_s?: number | null, };

/**
 * what arrives on a progress channel
 * finished or cancelled or failed comes last and only once
 */
export type RunEvent = { "kind": "progress", progress: Progress, } | { "kind": "state_changed", run: RunId, state: RunState, } | { "kind": "finished", run: RunId, summary: RunSummary, } | { "kind": "cancelled", run: RunId, } | { "kind": "failed", run: RunId, error: EngineError, };

export type RunId = string;

export type RunInfo = { run: RunId, scenario: ScenarioHandle, seed: number, state: RunState, parent: RunId | null, 
/**
 * second at which this run's own record starts which is 0 unless it was branched
 */
start_s: number, geometry_id: string, error: EngineError | null, };

/**
 * what the outputs may be called
 * synthetic results can never be labelled historical
 */
export type RunMode = "synthetic" | "historical_hindcast" | "partial_hindcast";

export type RunRef = { run: RunId, };

export type RunState = "paused" | "running" | "finished" | "cancelled" | "failed";

export type RunSummary = { schema_version: number, disclaimer: string, scenario_id: string, scenario_sha256: string, mode: RunMode, seed: number, t_s: number, finished: boolean, persons: GroupCount, by_assistance: { [key in Assistance]?: GroupCount }, 
/**
 * people by current state which sum to persons.total
 */
states: { [key in PersonState]?: number }, 
/**
 * people not accepted by reason once finished
 */
unresolved: { [key in Reason]?: number }, 
/**
 * listed but not present and outside every rate
 */
persons_absent: number, 
/**
 * crossed the boundary whether accepted or not
 */
persons_crossed: number, persons_late: number, 
/**
 * on a road or at a site inside an observed perimeter
 * not an injury estimate
 */
persons_possibly_exposed: number, 
/**
 * household cars that will take part according to decisions made so far
 */
civilian_cars: number, civilian_cars_crossed: number, background_vehicles: number, background_vehicles_crossed: number, 
/**
 * second the last civilian car crossed or null while any is still inside or none ran
 */
civilian_clearance_s: number | null, 
/**
 * second the last at-risk person was accepted or null unless everyone was
 */
full_acceptance_s: number | null, 
/**
 * acceptance-time quantiles over everyone at risk
 * null when that share was never accepted so survivors alone never define a percentile
 */
p50_accept_s: number | null, p95_accept_s: number | null, requests_total: number, requests_done: number, standing: StandingTable, persons_in_requests: number, trips: number, reroutes: number, vehicle_moves: number, 
/**
 * second of the last movement before a network-wide standstill if one occurred
 */
gridlock_s: number | null, };

export type Scenario = { schema_version: number, run: RunConfig, tables?: { [key in string]: string }, behavior: BehaviorConfig, routing: RoutingConfig, dispatch: DispatchConfig, node: Array<Node>, edge: Array<Edge>, movement: Array<Movement>, turn_ban: Array<TurnBan>, signal: Array<Signal>, junction: Array<Junction>, contraflow: Array<Contraflow>, portal: Array<Portal>, zone: Array<Zone>, building: Array<Building>, household: Array<Household>, person: Array<Person>, cue: Array<Cue>, outage: Array<Outage>, background: Array<BackgroundDemand>, hazard: Array<Hazard>, hazard_rule: Array<HazardRule>, disruption: Array<Disruption>, provider: Array<Provider>, 
/**
 * which provider each facility has booked
 * facilities without a row may use any vehicle
 */
contract: Array<Contract>, vehicle: Array<Vehicle>, crew: Array<Crew>, request: Array<Request>, destination: Array<Destination>, intervention: Array<Intervention>, 
/**
 * named bundles of interventions
 * base always exists and is empty
 */
plan: Array<Plan>, cut?: CutProblem | null, stress?: StressProblem | null, };

export type ScenarioHandle = string;

export type ScenarioInfo = { handle: ScenarioHandle, id: string, title: string, mode: RunMode, label: string, disclaimer: string, content_sha256: string, 
/**
 * rfc 3339 instant of second 0
 */
epoch: string, tick_ms: number, horizon_s: number, deadline_s: number | null, crs: string, roads: number, buildings: number, households: number, 
/**
 * present at the start and not background traffic
 */
persons_at_risk: number, vehicles: number, requests: number, plans: Array<string>, interventions: Array<string>, has_cut_problem: boolean, has_stress_problem: boolean, };

export type ScenarioRef = { scenario: ScenarioHandle, };

export type Schedule = { trips: Array<Trip>, served: Array<string>, unserved: Array<string>, persons_served: number, persons_total: number, };

export type SeatLayout = { seats: number, wheelchairs: number, };

/**
 * half-open seed range [start, end)
 */
export type SeedRange = { start: number, end: number, };

export type SeekRequest = { run: RunId, t_s: number, };

export type Signal = { node: NodeId, cycle_s: number, offset_s: number, lost_s: number, green: Array<Green>, 
/**
 * phase pairs that must never be green together
 */
conflicts: Array<[number, number]>, };

/**
 * distribution over seeds where null runs are counted and never averaged away
 */
export type Spread = { runs: number, 
/**
 * runs in which the quantity was undefined such as a clearance that never happened
 */
undefined: number, mean: number | null, 
/**
 * standard error of the mean
 */
std_error: number | null, 
/**
 * 95% confidence interval of the mean by student's t which says how well the mean is known
 * min and p05 and p95 and max say where single runs lie
 */
mean95: Interval | null, min: number | null, p05: number | null, p50: number | null, p95: number | null, max: number | null, };

/**
 * where one person stood at a given second
 * a person is in exactly one place so a table over everyone adds up to the people at risk
 */
export type Standing = "accepted" | "arriving" | "own_car" | "ride_under_way" | "ride_assigned" | "ride_planned" | "ride_all_busy" | "ride_not_found" | "ride_not_searched" | "ride_ran_out_of_time" | "ride_too_late" | "ride_incompatible" | "ride_unreachable" | "no_request" | "not_informed" | "not_understood" | "declined" | "preparing" | "no_route" | "destination_refused";

/**
 * people at risk by where they stood
 * each table counts everybody exactly once
 * the two are taken at different times and must not be added together
 * empty until that second is reached
 */
export type StandingTable = { at_deadline: { [key in Standing]?: number }, at_horizon: { [key in Standing]?: number }, };

export type StartRun = { scenario: ScenarioHandle, 
/**
 * defaults to the scenario's seed
 * below 2^53
 */
seed?: number, 
/**
 * create the run without starting it until step_run or resume_run
 */
paused?: boolean, 
/**
 * simulated seconds between replay frames and 10 by default
 */
frame_interval_s?: number, trace?: Trace, 
/**
 * simulated seconds between internal checkpoints which speed up branching
 */
checkpoint_every_s?: number, };

export type Status = { "kind": "certified_shortfall", deficit: number, } | { "kind": "relaxed_pass_inconclusive" } | { "kind": "unverified", reason: string, };

export type StepResult = { progress: Progress, 
/**
 * state after the last step
 * its index is always 0 because it is not part of the recording
 */
frame: Frame | null, };

export type StepRun = { run: RunId, 
/**
 * 1..=100000
 */
ticks: number, include_frame?: boolean, };

export type Stop = { kind: StopKind, site: string, destination: string | null, requests: Array<string>, arrive_s: number, start_s: number, end_s: number, };

export type StopKind = "pickup" | "dropoff";

export type StressCase = { failures: Array<string>, served: number, demand: number, fails: boolean, };

export type StressFailure = { id: string, removes: Array<string>, extra_demand: number, 
/**
 * goes to the full simulation instead when present
 */
patch: Array<PatchOp>, };

export type StressLink = { id: string, capacity: number, };

export type StressProblem = { demand: number, links: Array<StressLink>, failures: Array<StressFailure>, };

export type StressReport = { max_order: number, cases: Array<StressCase>, minimal_failures: Array<Array<string>>, 
/**
 * size of the smallest failing set and only if every smaller set was tested
 */
minimum_cardinality: number | null, complete: boolean, claim: string, };

export type StressRequest = { scenario: ScenarioHandle, max_order: number, seeds: SeedRange, max_cases?: number, };

export type SubjectKind = "person" | "household" | "vehicle" | "edge" | "run";

export type SubsetResult = { facilities: Array<string>, persons_requested: number, persons_served: number, requests: number, requests_served: number, answer: Answer, proof: Proof, };

export type SweepPoint = { delay_s: number, accepted_by_deadline: Spread, 
/**
 * everyone was accepted by the deadline on every seed
 */
all_pass: boolean, };

export type SweepRequest = { scenario: ScenarioHandle, delays_s: Array<number>, seeds: SeedRange, };

/**
 * a relaxation that was actually solved and not just a suggestion
 */
export type TestedRepair = { cause: Cause, description: string, 
/**
 * vehicles or drivers added and 0 for removed limits
 */
added: number, like: string | null, persons_served: number, at_most: number, resolves: boolean, 
/**
 * whether resolves is settled
 * false when the search ran out first so the repair may well work
 */
proven: boolean, 
/**
 * one unit fewer was shown to be too little
 * false if that was left undecided
 */
least: boolean, 
/**
 * checked schedule that serves everyone if there is one
 */
schedule: Schedule | null, };

export type Trace = "none" | "events" | "full";

export type TrajectoryPage = { total: number, items: Array<HouseholdTrajectory>, };

export type TrajectoryQuery = { run: RunId, 
/**
 * if empty then all households by id
 */
households?: Array<string>, offset?: number, 
/**
 * 1..=1000
 */
limit: number, };

export type TravelTime = { from: BuildingId, to: BuildingId, seconds: number, };

/**
 * bounded triangular distribution in seconds
 */
export type Triangular = { min_s: number, mode_s: number, max_s: number, };

export type Trip = { vehicle: string, crew: string, layout: number, depart_s: number, stops: Array<Stop>, };

export type TurnBan = { 
/**
 * two or more edges that may not be driven consecutively
 */
edges: Array<EdgeId>, source_id?: string | null, };

export type UpdatesSince = { run: RunId, since_seq: number, 
/**
 * 1000 by default and at most 10000
 */
limit?: number, };

export type ValidationReport = { valid: boolean, issues: Array<Issue>, };

export type Vehicle = { id: VehicleId, 
/**
 * provider id or one of its aliases
 */
provider: string, depot: BuildingId, class: VehicleClass, pcu: number, 
/**
 * alternative layouts of which each trip uses exactly one
 */
seat_layouts: Array<SeatLayout>, shift_start_s: number, shift_end_s: number, required_qualification: string, fictional: boolean, };

export type VehicleClass = "car" | "van" | "bus" | "emergency";

export type VehicleId = string;

export type VehicleKind = "household" | "fleet" | "background";

export type VehicleTrajectory = { vehicle: number, name: string, riders: Array<string>, path: Array<RoadEntry>, };

export type Zone = { id: ZoneId, 
/**
 * rings of [x_m, y_m] with the shell first and then the holes
 */
geometry: Array<Array<[number, number]>>, name: string, 
/**
 * preferred exits and if empty the cheapest reachable one
 */
portals: Array<PortalId>, 
/**
 * extra delay applied to every departure in the zone (staggered release)
 */
release_offset_s: number, };

export type ZoneGeometry = { id: string, name: string, rings: Array<Array<[number, number]>>, };

export type ZoneId = string;

/** Every operation: call(name, request) resolves to response or rejects with EngineError. */
export interface LcoOperations {
  /** Versions, disclaimer and worker count. */
  engine_info: { request: null; response: EngineInfo };
  /** Built-in fictional datasets. */
  list_mock_datasets: { request: null; response: Array<MockDataset> };
  /** Load, validate and compile a scenario. */
  load_dataset: { request: DatasetSource; response: ScenarioInfo };
  /** List every problem of a definition without loading it. */
  validate_scenario: { request: DatasetSource; response: ValidationReport };
  /** Derive a scenario from a loaded one, or submit a complete definition. */
  create_scenario: { request: CreateScenario; response: ScenarioInfo };
  /** Description of a loaded scenario. */
  scenario_info: { request: ScenarioRef; response: ScenarioInfo };
  /** All loaded scenarios. */
  list_scenarios: { request: null; response: Array<ScenarioInfo> };
  /** Complete definition in canonical order. */
  scenario_definition: { request: ScenarioRef; response: Scenario };
  /** Forget a scenario. Its runs keep working. */
  release_scenario: { request: ScenarioRef; response: null };
  /** Static roads, buildings, zones and exits. Fetch once per geometry_id. */
  get_geometry: { request: GeometryRequest; response: Geometry };
  /** Observed perimeters over time and the roads they reach. */
  fire_progression: { request: GeometryRequest; response: FireProgression };
  /** Start a simulation in the background. */
  start_run: { request: StartRun; response: RunInfo };
  /** Identity and state of a run. */
  run_info: { request: RunRef; response: RunInfo };
  /** All runs not yet released. */
  list_runs: { request: null; response: Array<RunInfo> };
  /** Pause within milliseconds. Idempotent. */
  pause_run: { request: RunRef; response: RunInfo };
  /** Continue a paused run. Idempotent. */
  resume_run: { request: RunRef; response: RunInfo };
  /** Advance a paused run by whole ticks. */
  step_run: { request: StepRun; response: StepResult };
  /** Request a permanent stop; confirmed by the cancelled event. */
  cancel_run: { request: RunRef; response: RunInfo };
  /** Cancel if needed and free all memory of the run. */
  release_run: { request: RunRef; response: null };
  /** Clock, head counts and speed of a run. */
  get_progress: { request: RunRef; response: Progress };
  /** Events and head counts since a cursor. */
  updates_since: { request: UpdatesSince; response: IncrementalUpdate };
  /** Continue from an earlier second under changed conditions. */
  branch_run: { request: BranchRun; response: RunInfo };
  /** Totals so far; final once finished. */
  run_summary: { request: RunRef; response: RunSummary };
  /** Outcome of each person at risk, in pages. */
  person_outcomes: { request: PersonQuery; response: PersonPage };
  /** People, cars and roads driven by household, in pages. */
  household_trajectories: { request: TrajectoryQuery; response: TrajectoryPage };
  /** Space-mean speeds and vehicle numbers per road and 15-minute bin. */
  road_congestion: { request: CongestionQuery; response: CongestionReport };
  /** Frame count, spacing and size of the recording. */
  replay_info: { request: RunRef; response: ReplayInfo };
  /** One frame as JSON. Use replay_batch for playback. */
  replay_frame: { request: ReplayFrameRequest; response: Frame };
  /** Index of the last frame at or before a second. */
  replay_seek: { request: SeekRequest; response: number };
  /** Write all result files of a finished run to a new directory. */
  export_run: { request: ExportRun; response: ExportResult };
  /** Start an ensemble, comparison, optimisation, conflict, certificate, stress or sweep analysis. */
  start_job: { request: JobRequest; response: JobInfo };
  /** State and progress of a job. */
  job_info: { request: JobRef; response: JobInfo };
  /** Request a stop. */
  cancel_job: { request: JobRef; response: JobInfo };
  /** Result of a finished job. */
  job_result: { request: JobRef; response: JobResult };
  /** Cancel if needed and forget the job. */
  release_job: { request: JobRef; response: null };
  /** Replay frames in the binary format described in FRONTEND_CONTRACT.md. */
  replay_batch: { request: FrameRange; response: ArrayBuffer };
}
