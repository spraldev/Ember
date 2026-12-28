//! catalogue cases whose assertion crosses subsystems

use lco_core::Scenario;
use lco_core::event::{Event, PersonState, Reason, SubjectKind};
use lco_core::scenario::*;
use lco_sim::experiments::*;
use lco_sim::sim::{Checkpoint, Trace, replay_events};
use lco_sim::{Model, Sim};
use std::sync::Arc;

/// home street then main road then exit
/// two-way with a site beyond the exit
fn town() -> Scenario {
    let mut s = Scenario::from_toml(
        "schema_version = 1\n[run]\nid='town'\nepoch='2025-01-07T09:00:00-08:00'\ntick_ms=1000\nhorizon_s=1800\nseed=1\ncrs='local'\nmode='synthetic'\n",
    )
    .unwrap();
    let xs = [("w", 0.0), ("j", 400.0), ("e", 1200.0), ("x", 1600.0)];
    s.node = xs.iter().map(|(n, x)| Node { id: (*n).into(), x_m: *x, y_m: 0.0 }).collect();
    for w in xs.windows(2) {
        for (a, b) in [(w[0], w[1]), (w[1], w[0])] {
            s.edge.push(road(a.0, b.0, (a.1 - b.1).abs()));
        }
    }
    s.zone = vec![Zone { id: "Z".into(), geometry: vec![], name: String::new(), portals: vec![], release_offset_s: 0 }];
    s.building = vec![building("home", "w-j", 50.0), building("yard", "j-w", 100.0), building("site", "e-x", 200.0)];
    s.destination = vec![Destination {
        id: "D".into(),
        name: String::new(),
        site: Some("site".into()),
        capacity_by_type: Default::default(),
        open_intervals: vec![],
        loading_bays: None,
        unload_s: 0,
    }];
    s.portal = vec![Portal { id: "P".into(), edge: "e-x".into(), service_pcu_h: 1800.0, receiving_id: "D".into() }];
    let sure = |channel| ChannelModel { channel, p_receive: 1.0, delay: Triangular::ZERO, p_comprehend: 1.0, p_act: 1.0 };
    s.behavior.channels = vec![sure(Channel::Cellular), sure(Channel::Visual)];
    (s.behavior.decision, s.behavior.preparation) = (Triangular::ZERO, Triangular::ZERO);
    s
}
fn road(a: &str, b: &str, length_m: f64) -> Edge {
    Edge {
        id: format!("{a}-{b}").as_str().into(),
        from: a.into(),
        to: b.into(),
        polyline: vec![],
        length_m,
        lanes: 1,
        v_mps: 13.0,
        w_mps: 5.0,
        jam_pcu_per_m_lane: 0.14,
        q_pcu_h_lane: 1800.0,
        classes: VehicleClass::ALL.to_vec(),
        name: String::new(),
        source_id: None,
        assumption_id: None,
    }
}
fn building(id: &str, edge: &str, offset_m: f64) -> Building {
    Building { id: id.into(), zone: "Z".into(), units: 1, entrance: edge.into(), offset_m, weight: 1.0, x_m: None, y_m: None }
}
fn house(s: &mut Scenario, id: &str, people: u32, cars: u32, ready_s: Option<i64>) {
    s.household.push(Household {
        id: id.into(),
        building: "home".into(),
        vehicles: cars,
        drivers: cars,
        policy: HouseholdPolicy::SelfDrive,
        ready_s,
        vehicles_used: cars.max(1),
    });
    for i in 0..people {
        s.person.push(person(&format!("{id}.{i}"), id));
    }
}
fn person(id: &str, household: &str) -> Person {
    Person {
        id: id.into(),
        household: household.into(),
        initial_site: None,
        assistance: Assistance::None,
        care_group: None,
        kind: PersonKind::Resident,
        present: true,
    }
}
fn cue(id: &str, kind: CueKind, at: i64) -> Cue {
    Cue {
        id: id.into(),
        zone: "Z".into(),
        kind,
        channel: Channel::Cellular,
        issued_s: at,
        available_s: at,
        source: String::new(),
        assumption_id: None,
        p_receive: None,
    }
}
fn van(s: &mut Scenario, id: &str, provider: &str) {
    s.vehicle.push(Vehicle {
        id: id.into(),
        provider: provider.into(),
        depot: "yard".into(),
        class: VehicleClass::Van,
        pcu: 1.5,
        seat_layouts: vec![SeatLayout { seats: 4, wheelchairs: 0 }],
        shift_start_s: 0,
        shift_end_s: 7200,
        required_qualification: String::new(),
        fictional: true,
    });
    s.crew.push(Crew {
        id: format!("crew-{id}").as_str().into(),
        qualifications: vec![],
        shift_start_s: 0,
        shift_end_s: 7200,
        fictional: true,
    });
}
fn provider(id: &str, aliases: &[&str]) -> Provider {
    Provider { id: id.into(), name: id.into(), aliases: aliases.iter().map(|a| (*a).to_string()).collect() }
}
fn request(id: &str, party: &[&str], latest: i64) -> Request {
    Request {
        id: id.into(),
        party: party.iter().map(|p| (*p).into()).collect(),
        pickup: "home".into(),
        eligible_destinations: vec!["D".into()],
        earliest_s: 0,
        latest_board_s: None,
        latest_arrival_s: latest,
        board_s: 30,
        unload_s: 30,
        on_ready: false,
        access_s: 0,
    }
}
fn disruption(id: &str, edge: &str, start: i64, end: Option<i64>, known: i64) -> Disruption {
    Disruption {
        id: id.into(),
        edge: edge.into(),
        start_s: start,
        end_s: end,
        mode: DisruptionMode::EntryBan,
        factor: 1.0,
        reason: "test".into(),
        known_at_s: known,
        assumption_id: None,
    }
}
fn model(s: &Scenario) -> Arc<Model> {
    Arc::new(Model::new(s.clone(), vec![]).unwrap())
}
fn start(s: &Scenario, trace: Trace) -> Sim {
    Sim::new(model(s), 1, trace).unwrap()
}
fn run(s: &Scenario) -> (Sim, Vec<Event>) {
    let mut x = start(s, Trace::Events);
    while !x.is_finished() {
        x.step().unwrap();
        x.check_invariants().unwrap();
    }
    let ev = x.drain_events();
    replay_events(&ev).unwrap();
    (x, ev)
}
fn path(ev: &[Event], who: &str) -> Vec<String> {
    ev.iter().filter(|e| e.kind == SubjectKind::Person && e.subject == who).map(|e| e.to.clone()).collect()
}
fn row(s: &Sim, who: &str) -> lco_sim::PersonOutcome {
    s.person_table().into_iter().find(|p| p.person == who).unwrap()
}

#[test]
fn t04_01_warning_and_order_stored_separately() {
    let mut s = town();
    house(&mut s, "H", 1, 1, None);
    s.behavior.preparation = Triangular::new(900.0, 900.0, 900.0);
    s.cue = vec![cue("warn", CueKind::Warning, 100), cue("order", CueKind::Order, 400)];
    let (_, ev) = run(&s);
    let got: Vec<_> = ev.iter().filter(|e| e.reason == Reason::CueReceived).map(|e| (e.tick, e.to.as_str())).collect();
    assert_eq!(got, [(100, "warn"), (400, "order")]);
}
#[test]
fn t04_08_zero_delays_terminate_in_the_same_tick() {
    let mut s = town();
    house(&mut s, "H", 2, 1, None);
    s.cue = vec![cue("order", CueKind::Order, 100)];
    let (x, ev) = run(&s);
    let left = ev.iter().find(|e| e.reason == Reason::Departed).unwrap();
    assert_eq!(left.tick, 100, "received, understood, decided, packed and gone at second 100");
    assert_eq!(row(&x, "H.0").departed_s, Some(100.0));
}
#[test]
fn t04_10_duplicate_cue_creates_one_departure() {
    let mut s = town();
    house(&mut s, "H", 2, 1, None);
    s.cue = vec![cue("a", CueKind::Order, 100), cue("b", CueKind::Order, 100), cue("c", CueKind::Order, 200)];
    let (x, ev) = run(&s);
    assert_eq!(x.summary().civilian_cars, 1);
    assert_eq!(ev.iter().filter(|e| e.subject == "H.0" && e.reason == Reason::Departed).count(), 1);
}
#[test]
fn t04_11_preorder_departure_allowed_with_full_cues() {
    let mut s = town();
    house(&mut s, "H", 1, 1, None);
    s.cue = vec![cue("warn", CueKind::Warning, 100), cue("order", CueKind::Order, 900)];
    let (x, _) = run(&s);
    assert!(row(&x, "H.0").departed_s.unwrap() < 900.0);
    s.behavior.enabled_kinds = vec![CueKind::Order];
    assert_eq!(row(&run(&s).0, "H.0").departed_s, Some(900.0), "order-only arm leaves on the order");
}
#[test]
fn t04_13_never_informed_remains_accounted() {
    let mut s = town();
    house(&mut s, "H", 3, 1, None);
    s.behavior.channels[0].p_receive = 0.0;
    s.cue = vec![cue("order", CueKind::Order, 100)];
    let r = run(&s).0.summary();
    assert_eq!((r.persons.total, r.unresolved[&Reason::NeverInformed]), (3, 3));
}
#[test]
fn t04_14_ready_without_ride_stays_waiting() {
    let mut s = town();
    house(&mut s, "H", 1, 0, Some(50));
    let (x, ev) = run(&s);
    assert_eq!(path(&ev, "H.0"), ["at_origin", "waiting", "unresolved"]);
    assert_eq!((row(&x, "H.0").last_state, row(&x, "H.0").reason), (PersonState::Waiting, Reason::NoVehicle));
}
fn rescue() -> Scenario {
    let mut s = town();
    house(&mut s, "H", 2, 0, Some(0));
    s.provider = vec![provider("V", &[])];
    van(&mut s, "van", "V");
    s.request = vec![request("R", &["H.0", "H.1"], 1800)];
    s
}
#[test]
fn t04_15_boarding_rider_removed_from_waiting() {
    let mut x = start(&rescue(), Trace::Events);
    while x.st.counts[PersonState::Boarding as usize] == 0 {
        assert_eq!(x.st.counts[PersonState::Waiting as usize] + x.st.counts[PersonState::AtOrigin as usize], 2);
        x.step().unwrap();
    }
    assert_eq!(x.st.counts, [0, 0, 2, 0, 0, 0, 0, 0]);
}
#[test]
fn t04_16_transfer_retains_identity() {
    let mut s = town();
    house(&mut s, "H", 2, 1, Some(0));
    s.destination[0].unload_s = 120;
    let (x, ev) = run(&s);
    assert_eq!(path(&ev, "H.0"), ["at_origin", "boarding", "traveling", "transferring", "accepted"]);
    assert_eq!(x.summary().persons.accepted, 2);
}
#[test]
fn t04_17_arrival_needs_unloading() {
    let (x, ev) = run(&rescue());
    assert_eq!(path(&ev, "H.1"), ["at_origin", "waiting", "boarding", "traveling", "unloading", "accepted"]);
    let at = |s: &str| ev.iter().find(|e| e.subject == "H.1" && e.to == s).unwrap().tick;
    assert_eq!(at("accepted") - at("unloading"), 30);
    assert_eq!(row(&x, "H.1").crossed_s, None, "delivered to a site, not across a portal");
}
#[test]
fn t04_18_full_destination_denies_acceptance() {
    let mut s = town();
    house(&mut s, "H", 3, 1, Some(0));
    s.destination[0].capacity_by_type.insert(Assistance::None, 2);
    let r = run(&s).0.summary();
    assert_eq!((r.persons.accepted, r.persons_crossed), (2, 3));
    assert_eq!(r.unresolved[&Reason::DestinationFull], 1);
}
#[test]
fn t04_19_boundary_crossing_distinct_from_acceptance() {
    let mut s = town();
    house(&mut s, "H", 1, 1, Some(0));
    s.destination[0].open_intervals = vec![[900, 1800]];
    let x = row(&run(&s).0, "H.0");
    assert!(x.crossed_s.unwrap() < 300.0);
    assert_eq!(x.accepted_s, Some(900.0));
}
#[test]
fn t04_20_missed_deadline_still_tracked() {
    let mut s = town();
    s.run.deadline_s = Some(60);
    house(&mut s, "H", 1, 1, Some(0));
    let x = run(&s).0;
    let r = x.summary();
    assert_eq!((r.persons.accepted, r.persons.accepted_by_deadline, r.persons_late), (1, 0, 1));
    assert!(row(&x, "H.0").missed_deadline);
}
#[test]
fn t04_22_carer_remains_with_dependant() {
    let mut s = town();
    house(&mut s, "H", 3, 1, Some(0));
    s.person[0].assistance = Assistance::Wheelchair;
    s.person[0].care_group = Some("g".into());
    s.person[1].care_group = Some("g".into());
    let x = run(&s).0;
    let state = |p: &str| row(&x, p).last_state;
    assert_eq!([state("H.0"), state("H.1"), state("H.2")], [PersonState::Waiting, PersonState::Waiting, PersonState::Accepted]);
    // booking only one of the pair is refused outright
    s.request = vec![request("R", &["H.0"], 1800)];
    assert!(Model::new(s, vec![]).unwrap_err().message.contains("care group"));
}
#[test]
fn t04_23_background_drivers_excluded_from_resident_totals() {
    let mut s = town();
    house(&mut s, "H", 2, 1, Some(0));
    s.person.push(Person { kind: PersonKind::Background, ..person("passer-by", "H") });
    s.person.push(Person { present: false, ..person("at-work", "H") });
    s.background = vec![BackgroundDemand {
        id: "through".into(),
        from_edge: "w-j".into(),
        to_portal: "P".into(),
        start_s: 0,
        end_s: 900,
        vehicles_per_h: 400.0,
        assumption_id: None,
    }];
    let r = run(&s).0.summary();
    assert_eq!((r.persons.total, r.persons_absent, r.civilian_cars), (2, 1, 1));
    assert!(r.background_vehicles > 50 && r.background_vehicles_crossed == r.background_vehicles);
}

#[test]
fn t07_23_overlapping_bans_union_correctly() {
    let mut s = town();
    for t in 0..12 {
        house(&mut s, &format!("H{t:02}"), 1, 1, Some(t * 100));
    }
    // [100, 400) and [300, 700) overlap
    // the end of the first ban must not reopen the road
    s.disruption = vec![disruption("a", "j-e", 100, Some(400), 100), disruption("b", "j-e", 300, Some(700), 300)];
    let mut x = start(&s, Trace::Full);
    x.run_to_end().unwrap();
    let ev = x.drain_events();
    let entries: Vec<u32> = ev.iter().filter(|e| e.reason == Reason::EnteredEdge && e.to == "j-e").map(|e| e.tick).collect();
    assert!(entries.iter().all(|t| *t <= 100 || *t > 700), "{entries:?}");
    assert_eq!(entries.len(), 12);
    let marks: Vec<_> = ev.iter().filter(|e| e.kind == SubjectKind::Edge).map(|e| (e.tick, e.to.as_str())).collect();
    assert_eq!(marks, [(100, "closed"), (700, "open")]);
}
#[test]
fn t07_24_out_of_order_events_sorted_stably() {
    let mut s = town();
    for t in 0..6 {
        house(&mut s, &format!("H{t}"), 1, 1, Some(t * 150));
    }
    s.disruption = vec![
        disruption("a", "j-e", 100, Some(200), 100),
        disruption("b", "e-x", 100, Some(300), 120),
        disruption("c", "j-e", 500, Some(600), 500),
    ];
    s.cue = vec![cue("p", CueKind::Order, 10), cue("q", CueKind::Order, 10)];
    let (x, ev) = run(&s);
    s.disruption.reverse();
    s.cue.reverse();
    s.household.reverse();
    let (y, ev2) = run(&s);
    assert_eq!(ev, ev2);
    assert_eq!(x.result_hash().unwrap(), y.result_hash().unwrap());
}
#[test]
fn t08_13_official_closure_works_without_fire() {
    let mut s = town();
    house(&mut s, "H", 1, 1, Some(0));
    s.disruption = vec![disruption("police", "e-x", 0, None, 0)];
    assert!(s.hazard.is_empty());
    let r = run(&s).0.summary();
    assert_eq!((r.persons_crossed, r.unresolved[&Reason::NoRoute]), (0, 1));
    assert_eq!(r.persons_possibly_exposed, 0);
}
#[test]
fn fire_needs_a_rule_to_close_a_road_but_marks_exposure() {
    let mut s = town();
    house(&mut s, "H", 1, 1, Some(300));
    let ring = vec![[700.0, -50.0], [900.0, -50.0], [900.0, 50.0], [700.0, 50.0]];
    s.hazard = vec![Hazard {
        id: "f".into(),
        geometry: vec![vec![ring]],
        observed_s: 100,
        available_s: 200,
        kind: HazardKind::FirePerimeter,
        confidence: Confidence::Low,
        source_id: None,
    }];
    let r = run(&s).0.summary();
    assert_eq!((r.persons.accepted, r.persons_possibly_exposed), (1, 1));
    s.hazard_rule = vec![HazardRule {
        id: "close".into(),
        kind: HazardKind::FirePerimeter,
        mode: DisruptionMode::EntryBan,
        factor: 1.0,
        buffer_m: 0.0,
        lag_s: 0,
        duration_s: None,
        assumption_id: "A".into(),
    }];
    let r = run(&s).0.summary();
    assert_eq!((r.persons.accepted, r.persons_possibly_exposed), (0, 0));
}

#[test]
fn t09_23_reroute_starts_at_the_true_location() {
    let mut s = rescue();
    s.node.push(Node { id: "k".into(), x_m: 800.0, y_m: 300.0 });
    for (a, b) in [("j", "k"), ("k", "e")] {
        s.edge.push(road(a, b, 520.0));
    }
    let drive = |s: &Scenario| {
        let mut x = start(s, Trace::Full);
        x.run_to_end().unwrap();
        let ev = x.drain_events();
        let p: Vec<String> = ev.iter().filter(|e| e.reason == Reason::EnteredEdge && e.subject == "van").map(|e| e.to.clone()).collect();
        (p, x.summary())
    };
    let (free, _) = drive(&s);
    assert_eq!(free, ["j-w", "w-j", "w-j", "j-e", "e-x"]);
    s.disruption = vec![disruption("d", "j-e", 70, None, 70)];
    let (late, r) = drive(&s);
    assert_eq!(late, ["j-w", "w-j", "w-j", "j-k", "k-e", "e-x"]);
    assert_eq!(r.persons.accepted, 2);
    let joined = |a: &str, b: &str| a == b || a.split('-').nth(1) == b.split('-').next();
    assert!(late.windows(2).all(|w| joined(&w[0], &w[1])), "no jump between roads: {late:?}");
}
#[test]
fn accepted_exactly_at_the_deadline_is_on_time() {
    let mut s = town();
    house(&mut s, "H", 1, 1, Some(0));
    let t = row(&run(&s).0, "H.0").accepted_s.unwrap();
    assert_eq!(t.fract(), 0.0, "one-second ticks");
    for (deadline, on_time) in [(t as i64, 1), (t as i64 - 1, 0)] {
        s.run.deadline_s = Some(deadline);
        let x = run(&s).0;
        let r = x.summary();
        assert_eq!((r.persons.accepted_by_deadline, r.persons_late, row(&x, "H.0").missed_deadline), (on_time, 1 - on_time, on_time == 0));
    }
}
/// a later closure is on file from the start
/// nothing a driver does before may depend on it
#[test]
fn a_future_closure_leaves_earlier_choices_unchanged() {
    let roads = |ev: &[Event]| -> Vec<(u32, String)> {
        ev.iter().filter(|e| e.kind == SubjectKind::Person && e.tick < 600).map(|e| (e.tick, format!("{} {}", e.subject, e.to))).collect()
    };
    let mut s = town();
    s.node.push(Node { id: "k".into(), x_m: 800.0, y_m: 100.0 });
    s.edge.push(road("j", "k", 460.0));
    s.edge.push(road("k", "e", 460.0));
    for i in 0..5 {
        house(&mut s, &format!("H{i}"), 1, 1, Some(100 * i));
    }
    let (a, ev) = run(&s);
    let crossed: Vec<_> = a.person_table().iter().map(|p| p.crossed_s).collect();
    assert!(crossed.iter().all(|t| t.is_some_and(|t| t < 600.0)));
    s.disruption = vec![disruption("later", "j-e", 600, None, 600)];
    let (b, ev2) = run(&s);
    assert_eq!(roads(&ev), roads(&ev2));
    assert_eq!(crossed, b.person_table().iter().map(|p| p.crossed_s).collect::<Vec<_>>());
}
#[test]
fn t09_24_congestion_invalidates_the_nominal_schedule() {
    let mut s = rescue();
    let free = row(&run(&s).0, "H.0").accepted_s.unwrap() as i64;
    s.request[0].latest_arrival_s = free + 20;
    assert!(!row(&run(&s).0, "H.0").missed_deadline || free + 20 > s.run.horizon_s);
    s.run.deadline_s = Some(free + 20);
    assert_eq!(run(&s).0.summary().persons.accepted_by_deadline, 2);
    for i in 0..40 {
        house(&mut s, &format!("C{i:02}"), 1, 1, Some(20));
    }
    let x = run(&s).0;
    assert!(row(&x, "H.0").accepted_s.is_some_and(|t| t > (free + 20) as f64), "planned on time, delivered late");
    assert!(row(&x, "H.0").missed_deadline);
}
#[test]
fn t10_01_provider_aliases_share_one_fleet() {
    let mut s = rescue();
    s.building.push(building("home2", "w-j", 150.0));
    house(&mut s, "K", 2, 0, Some(0));
    s.household[1].building = "home2".into();
    s.request.push(Request { pickup: "home2".into(), ..request("R2", &["K.0", "K.1"], 1800) });
    s.provider = vec![provider("V", &["V Inc."]), provider("V Incorporated", &[])];
    s.contract =
        vec![Contract { facility: "home".into(), provider: "V".into() }, Contract { facility: "home2".into(), provider: "V Inc.".into() }];
    let p = lco_fleet::FleetProblem::from_scenario(&s, &mut |_, _, _| Some(60)).unwrap();
    assert_eq!(p.requests[0].providers, p.requests[1].providers);
    assert!(p.may_serve(0, 0) && p.may_serve(0, 1));
    assert_eq!(run(&s).0.summary().persons.accepted, 4);
}
#[test]
fn t10_02_similar_names_stay_separate_providers() {
    let mut s = rescue();
    s.provider = vec![provider("V", &["V Inc."]), provider("V Incorporated", &[])];
    s.contract = vec![Contract { facility: "home".into(), provider: "V Incorporated".into() }];
    let p = lco_fleet::FleetProblem::from_scenario(&s, &mut |_, _, _| Some(60)).unwrap();
    assert!(!p.may_serve(0, 0));
    let r = run(&s).0.summary();
    assert_eq!((r.persons.accepted, r.unresolved[&Reason::NoRideAvailable]), (0, 2));
}

/// cues and cars and a van plus a closure and through traffic
/// so a checkpoint has something of each
fn busy() -> Scenario {
    let mut s = rescue();
    for i in 0..25 {
        house(&mut s, &format!("C{i:02}"), 2, 1, None);
    }
    s.behavior.channels[0].p_receive = 0.7;
    s.behavior.channels[0].delay = Triangular::new(0.0, 60.0, 600.0);
    s.behavior.preparation = Triangular::new(0.0, 100.0, 400.0);
    s.cue = vec![cue("warn", CueKind::Warning, 50), cue("order", CueKind::Order, 400)];
    s.disruption = vec![disruption("d", "j-e", 200, Some(320), 230)];
    s.background = vec![BackgroundDemand {
        id: "bg".into(),
        from_edge: "w-j".into(),
        to_portal: "P".into(),
        start_s: 0,
        end_s: 1200,
        vehicles_per_h: 300.0,
        assumption_id: None,
    }];
    s
}
fn until(x: &mut Sim, t_s: i64) {
    while x.now_ms() < t_s * 1000 {
        x.step().unwrap();
    }
}

#[test]
fn t12_01_noop_branch_reproduces_the_suffix() {
    for at in [0, 60, 215, 500] {
        let mut a = start(&busy(), Trace::Events);
        until(&mut a, at);
        a.drain_events();
        let bytes = a.checkpoint().to_bytes().unwrap();
        let mut b = Sim::restore(a.model.clone(), Checkpoint::from_bytes(&bytes).unwrap(), Trace::Events).unwrap();
        let mut c = a.branch(&[], Trace::Events).unwrap();
        for s in [&mut a, &mut b, &mut c] {
            s.run_to_end().unwrap();
        }
        let ev = a.drain_events();
        assert_eq!(ev, b.drain_events(), "branch at {at}");
        assert_eq!(ev, c.drain_events());
        assert_eq!(a.st, b.st);
        assert_eq!(a.result_hash().unwrap(), b.result_hash().unwrap());
    }
}
#[test]
fn t12_02_prebranch_patch_rejected() {
    let mut a = start(&busy(), Trace::None);
    until(&mut a, 300);
    let e = |op| a.branch(&[op], Trace::None).err().expect("must be refused").message;
    assert!(e(PatchOp::AddCue { cue: cue("old", CueKind::Order, 299) }).contains("before the branch"));
    assert!(e(PatchOp::AddDisruption { disruption: disruption("old", "j-e", 100, None, 400) }).contains("before the branch"));
    assert!(e(PatchOp::EdgeLanes { id: "j-e".into(), lanes: 2 }).contains("second 0"));
    a.branch(&[PatchOp::AddCue { cue: cue("new", CueKind::Order, 300) }], Trace::None).unwrap();
}
#[test]
fn t12_03_pending_message_restored() {
    let mut s = town();
    house(&mut s, "H", 1, 1, None);
    s.behavior.channels[0].delay = Triangular::new(500.0, 500.0, 500.0);
    s.cue = vec![cue("order", CueKind::Order, 100)];
    let mut a = start(&s, Trace::Events);
    until(&mut a, 300); // issued but not yet received
    let c = Checkpoint::from_bytes(&a.checkpoint().to_bytes().unwrap()).unwrap();
    let mut b = Sim::restore(a.model.clone(), c, Trace::Events).unwrap();
    b.run_to_end().unwrap();
    assert_eq!(row(&b, "H.0").departed_s, Some(600.0));
}
#[test]
fn t12_04_fleet_reservation_restored() {
    let mut a = start(&rescue(), Trace::Events);
    until(&mut a, 10);
    assert!(a.st.vans[0].crew.is_some());
    let c = Checkpoint::from_bytes(&a.checkpoint().to_bytes().unwrap()).unwrap();
    let mut b = Sim::restore(a.model.clone(), c, Trace::Events).unwrap();
    assert_eq!((&b.st.vans, &b.st.requests), (&a.st.vans, &a.st.requests));
    b.run_to_end().unwrap();
    assert_eq!((b.summary().trips, b.summary().persons.accepted), (1, 2));
}
fn draws(s: &Scenario, seed: u64) -> Vec<(String, Option<f64>, Option<f64>)> {
    let mut x = Sim::new(model(s), seed, Trace::None).unwrap();
    x.run_to_end().unwrap();
    x.person_table().into_iter().filter(|p| p.person.starts_with('C')).map(|p| (p.person, p.informed_s, p.ready_s)).collect()
}
#[test]
fn t12_05_unaffected_households_have_identical_draws() {
    let a = busy();
    let mut b = a.clone();
    b.disruption.clear();
    van(&mut b, "van2", "V");
    b.routing.compliance = 0.9;
    assert_eq!(draws(&a, 5), draws(&b, 5));
    assert_ne!(draws(&a, 5), draws(&a, 6));
}
#[test]
fn t12_06_new_entity_does_not_perturb_old_draws() {
    let a = busy();
    let mut b = a.clone();
    house(&mut b, "A-new", 4, 2, None);
    // sorts before the existing cues and can only reach people nothing else has reached
    b.cue.push(cue("aaa-late", CueKind::Order, 1700));
    let (x, y) = (draws(&a, 5), draws(&b, 5));
    assert_eq!(x.len(), y.len());
    for (x, y) in x.iter().zip(&y).filter(|(x, _)| x.1.is_some()) {
        assert_eq!(x, y);
    }
    assert!(y.iter().zip(&x).any(|(y, x)| x.1.is_none() && y.1.is_some_and(|t| t > 1700.0)));
}
fn with_plans() -> Scenario {
    let mut s = busy();
    let iv = |id: &str, cost, patch| Intervention { id: id.into(), cost, requires: vec![], excludes: vec![], patch, title: String::new() };
    s.intervention = vec![
        iv("open", 3, vec![PatchOp::RemoveDisruption { id: "d".into() }]),
        iv("quiet", 2, vec![PatchOp::BackgroundScale { factor: 0.2 }]),
    ];
    s.plan = vec![
        Plan { name: "open".into(), interventions: vec!["open".into()] },
        Plan { name: "quiet".into(), interventions: vec!["quiet".into()] },
        Plan { name: "same".into(), interventions: vec![] },
    ];
    s
}
fn names(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_string()).collect()
}
const FEW: SeedRange = SeedRange { start: 0, end: 4 };

#[test]
fn t12_07_plan_order_does_not_change_results() {
    let s = with_plans();
    let a = compare(&s, &names(&["base", "open", "quiet"]), FEW, Control::none()).unwrap();
    let b = compare(&s, &names(&["quiet", "base", "open"]), FEW, Control::none()).unwrap();
    for p in &a.plans {
        assert_eq!(Some(p), b.plans.iter().find(|q| q.plan == p.plan));
    }
}
#[test]
fn t12_08_one_and_eight_threads_match() {
    let m = model(&busy());
    let run = |n| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap();
        pool.install(|| replicate(&m, SeedRange { start: 0, end: 12 }, Control::none(), |s| s.result_hash()).unwrap())
    };
    assert_eq!(run(1), run(8));
}
#[test]
fn t12_09_seed_range_excludes_its_end() {
    let e = ensemble(&model(&town()), SeedRange::parse("3..6").unwrap(), Control::none()).unwrap();
    assert_eq!(e.runs.iter().map(|r| r.seed).collect::<Vec<_>>(), [3, 4, 5]);
    for bad in ["3..3", "6..3", "3", "a..b"] {
        assert!(SeedRange::parse(bad).is_err());
    }
}
fn cfg(budget: i64) -> OptimizeConfig {
    OptimizeConfig {
        budget,
        search_seeds: SeedRange { start: 1000, end: 1002 },
        evaluation_seeds: SeedRange { start: 2000, end: 2002 },
        max_candidates: 64,
    }
}
#[test]
fn t12_10_overlapping_search_and_test_seeds_rejected() {
    let mut c = cfg(0);
    c.evaluation_seeds = SeedRange { start: 1001, end: 1100 };
    assert!(optimize(&with_plans(), &c, Control::none()).unwrap_err().message.contains("overlap"));
    assert!(!SEARCH_SEEDS.overlaps(&EVALUATION_SEEDS));
}
#[test]
fn t12_11_baseline_is_always_a_candidate() {
    let mut s = with_plans();
    s.intervention.clear();
    s.plan.clear();
    let p = optimize(&s, &cfg(100), Control::none()).unwrap();
    assert!(p.best.interventions.is_empty() && p.evaluated == 1);
    let p = optimize(&with_plans(), &cfg(100), Control::none()).unwrap();
    assert!(p.baseline.interventions.is_empty());
}
#[test]
fn t12_12_zero_budget_excludes_paid_changes() {
    let p = optimize(&with_plans(), &cfg(0), Control::none()).unwrap();
    assert_eq!((p.admissible, p.best.interventions.len()), (Some(1), 0));
}
#[test]
fn t12_13_exact_cost_is_affordable() {
    let v = admissible(&with_plans(), 5, 100).unwrap();
    assert!(v.contains(&vec!["open".into(), "quiet".into()]));
}
#[test]
fn t12_14_over_budget_rejected() {
    let v = admissible(&with_plans(), 4, 100).unwrap();
    assert_eq!(v.len(), 3);
    assert!(!v.iter().any(|b| b.len() == 2));
}
#[test]
fn t12_15_incompatible_projects_excluded() {
    let mut s = with_plans();
    s.intervention[0].excludes = vec!["quiet".into()];
    assert!(!admissible(&s, 100, 100).unwrap().iter().any(|b| b.len() == 2));
}
#[test]
fn t12_16_missing_prerequisite_excluded() {
    let mut s = with_plans();
    s.intervention[0].requires = vec!["quiet".into()];
    let v = admissible(&s, 100, 100).unwrap();
    assert!(!v.contains(&vec!["open".into()]) && v.contains(&vec!["open".into(), "quiet".into()]));
}
#[test]
fn t12_21_nonmonotone_delay_uses_a_sweep() {
    // leaving at once beats the blockage
    // leaving a little later drives into it
    // leaving later still benefits from the announcement and takes the detour
    let mut s = town();
    house(&mut s, "H", 1, 1, Some(0));
    s.run.deadline_s = Some(1000);
    s.node.push(Node { id: "k".into(), x_m: 800.0, y_m: 300.0 });
    s.edge.extend([road("j", "k", 520.0), road("k", "e", 520.0)]);
    s.disruption = vec![Disruption { mode: DisruptionMode::HardBlock, ..disruption("d", "j-e", 100, None, 100) }];
    let r = delay_sweep(&s, &[0, 60, 200, 1700], SeedRange { start: 0, end: 2 }, Control::none()).unwrap();
    assert_eq!(r.points.iter().map(|p| p.all_pass).collect::<Vec<_>>(), [true, false, true, false]);
    assert!(r.non_monotone);
    assert_eq!((r.first_observed_failure_s, r.latest_observed_pass_s), (Some(60), Some(200)));
}
#[test]
fn t12_22_identical_plans_have_zero_delta() {
    let c = compare(&with_plans(), &names(&["base", "same"]), FEW, Control::none()).unwrap();
    let d = &c.deltas[0];
    assert_eq!((d.wins, d.ties, d.losses), (0, 4, 0));
    assert_eq!((d.accepted_by_deadline.mean, d.accepted_by_deadline.p95), (Some(0.0), Some(0.0)));
    assert!(d.groups_worse_off.is_empty());
}
#[test]
fn t12_23_all_censored_gives_null_clearance() {
    let mut s = town();
    house(&mut s, "H", 1, 1, Some(0));
    s.disruption = vec![Disruption { mode: DisruptionMode::HardBlock, ..disruption("d", "j-e", 0, None, 1700) }];
    let e = ensemble(&model(&s), FEW, Control::none()).unwrap();
    assert!(e.runs.iter().all(|r| r.civilian_cars == 1 && r.civilian_clearance_s.is_none()));
    let c = e.stats.civilian_clearance_s;
    assert_eq!((c.mean, c.p50, c.undefined, c.runs), (None, None, 4, 4));
}
#[test]
fn ensemble_reports_a_wilson_interval_without_events() {
    let e = ensemble(&model(&town()), FEW, Control::none()).unwrap();
    let f = e.stats.gridlock;
    assert_eq!((f.events, f.runs), (0, 4));
    let w = f.wilson95.unwrap();
    assert!(w.low == 0.0 && w.high > 0.0 && w.high < 1.0);
}
#[test]
fn cancelled_ensembles_report_cancellation() {
    let stop = std::sync::atomic::AtomicBool::new(true);
    let c = Control { cancel: &stop, progress: &|_, _| {} };
    assert_eq!(ensemble(&model(&busy()), FEW, c).unwrap_err().code, lco_core::ErrorCode::Cancelled);
}
#[test]
fn damaged_checkpoints_are_errors_not_panics() {
    let mut a = start(&busy(), Trace::None);
    until(&mut a, 200);
    let b = a.checkpoint().to_bytes().unwrap();
    assert!(Checkpoint::from_bytes(&b).is_ok());
    for cut in [0, 3, 11, 12, b.len() / 2, b.len() - 1] {
        assert!(Checkpoint::from_bytes(&b[..cut]).is_err(), "cut at {cut}");
    }
    let mut huge = b.clone();
    huge[4..12].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(Checkpoint::from_bytes(&huge).is_err());
    let other = model(&town());
    assert!(Sim::restore(other, Checkpoint::from_bytes(&b).unwrap(), Trace::None).is_err());
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig { cases: 300, failure_persistence: None, ..Default::default() })]

    /// a damaged checkpoint is refused or it is still exactly the saved state
    #[test]
    fn damaged_checkpoints_never_panic(at in 0..1_000_000usize, bit in 0..8u8, cut in proptest::option::of(0..1_000_000usize), raw in proptest::bool::ANY) {
        use std::sync::OnceLock;
        static BASE: OnceLock<(Arc<Model>, Vec<u8>)> = OnceLock::new();
        let (m, good) = BASE.get_or_init(|| {
            let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scenarios/no-ride.toml");
            let m = Arc::new(Model::new(Scenario::load(std::path::Path::new(path)).unwrap(), vec![]).unwrap());
            let mut s = Sim::new(m.clone(), 1, Trace::None).unwrap();
            for _ in 0..60 { s.step().unwrap(); }
            (m, s.checkpoint().to_bytes().unwrap())
        });
        let mut b = good.clone();
        if raw {
            // damage the content behind the compression so the decoder itself is exercised
            let mut x = zstd::stream::decode_all(&b[44..]).unwrap();
            let i = at % x.len();
            x[i] ^= 1 << bit;
            x.truncate(cut.map_or(x.len(), |c| c % x.len()));
            b = b"LCOC".to_vec();
            b.extend((x.len() as u64).to_le_bytes());
            b.extend(&good[12..44]);
            b.extend(zstd::bulk::compress(&x, 1).unwrap());
        } else {
            let i = at % b.len();
            b[i] ^= 1 << bit;
            b.truncate(cut.map_or(b.len(), |c| c % b.len()));
        }
        // only damage that leaves the content intact may pass (spare bits of the frame)
        match Checkpoint::from_bytes(&b) {
            Ok(c) => proptest::prop_assert!(c == Checkpoint::from_bytes(good).unwrap() && Sim::restore(m.clone(), c, Trace::None).is_ok()),
            Err(e) => proptest::prop_assert!(e.code == lco_core::ErrorCode::CorruptData, "{e}"),
        }
    }
}

#[test]
fn reopening_a_road_in_a_branch_matches_a_closure_that_ends_then() {
    let mut s = town();
    house(&mut s, "h", 2, 1, Some(10));
    s.disruption = vec![disruption("d", "j-e", 0, None, 0)];
    let out = |mut x: Sim| {
        x.run_to_end().unwrap();
        x.check_invariants().unwrap();
        row(&x, "h.0").accepted_s
    };
    assert_eq!(out(start(&s, Trace::None)), None, "closed for good");
    let reopen = [PatchOp::RemoveDisruption { id: "d".into() }];
    let mut a = start(&s, Trace::None);
    until(&mut a, 600);
    let branched = out(a.branch(&reopen, Trace::None).unwrap());
    s.disruption[0].end_s = Some(600);
    assert!(branched.is_some_and(|t| t > 600.0));
    assert_eq!(branched, out(start(&s, Trace::None)));

    // a closure that lies ahead simply never happens
    // one that is over cannot be removed
    s.disruption = vec![disruption("d", "j-e", 20, None, 20)];
    let ahead = out(start(&s, Trace::None).branch(&reopen, Trace::None).unwrap());
    s.disruption[0].end_s = Some(40);
    let mut over = start(&s, Trace::None);
    until(&mut over, 50);
    assert!(over.branch(&reopen, Trace::None).err().unwrap().message.contains("already ended"));
    s.disruption.clear();
    assert!(ahead.is_some());
    assert_eq!(ahead, out(start(&s, Trace::None)));
}

#[test]
fn validation_names_the_problem() {
    let mut good = rescue();
    good.movement = vec![Movement {
        from_edge: "w-j".into(),
        to_edge: "j-e".into(),
        phase: None,
        weight: 1.0,
        restriction: Restriction::None,
        dedicated_lanes: Some(1),
        saturation_pcu_h: Some(900.0),
    }];
    good.junction = vec![Junction { node: "j".into(), capacity_pcu_h: 900.0, assumption_id: None }];
    good.signal = vec![Signal {
        node: "e".into(),
        cycle_s: 60.0,
        offset_s: 0.0,
        lost_s: 0.0,
        green: vec![Green { phase: 0, start_s: 0.0, end_s: 30.0 }],
        conflicts: vec![],
    }];
    good.contraflow = vec![Contraflow { close_edge: "j-w".into(), open_edge: "e-j".into(), start_s: 0, setup_s: 0 }];
    good.cue = vec![cue("c", CueKind::Order, 0)];
    good.disruption = vec![disruption("d", "x-e", 10, None, 10)];
    good.intervention =
        vec![Intervention { id: "i".into(), title: String::new(), cost: 1, patch: vec![], requires: vec![], excludes: vec![] }];
    assert!(good.issues().is_empty(), "{:?}", good.issues());
    type Break = fn(&mut Scenario);
    let cases: [(&str, Break); 17] = [
        ("schema_version", |s| s.schema_version = 99),
        ("needs dedicated_lanes", |s| s.movement[0].dedicated_lanes = None),
        ("unknown id \"nowhere\"", |s| s.junction[0].node = "nowhere".into()),
        ("capacity_pcu_h", |s| s.junction[0].capacity_pcu_h = 0.0),
        ("edges distinct", |s| s.contraflow[0].open_edge = "j-w".into()),
        ("edges distinct", |s| s.contraflow[0].setup_s = -1),
        ("outside the cycle", |s| s.signal[0].green[0].end_s = 61.0),
        ("person H.0 refers to unknown id", |s| s.person[0].initial_site = Some("nowhere".into())),
        ("outside [0, 1]", |s| s.cue[0].p_receive = Some(1.1)),
        ("use hard_block", |s| (s.disruption[0].mode, s.disruption[0].factor) = (DisruptionMode::SpeedFactor, 0.0)),
        ("intervention i refers to unknown id", |s| s.intervention[0].requires = vec!["ghost".into()]),
        ("intervention i refers to unknown id", |s| s.intervention[0].excludes = vec!["ghost".into()]),
        ("min <= mode <= max", |s| s.behavior.decision = Triangular::new(5.0, 1.0, 9.0)),
        ("more than 1000 vehicles", |s| s.household[0].vehicles = 1001),
        ("zero loading bays", |s| s.destination[0].loading_bays = Some(0)),
        ("empty shift", |s| s.vehicle[0].shift_end_s = s.vehicle[0].shift_start_s),
        ("the limit is", |s| {
            s.background = vec![BackgroundDemand {
                id: "b".into(),
                from_edge: "w-j".into(),
                to_portal: "P".into(),
                start_s: 0,
                end_s: 1_000_000,
                vehicles_per_h: 1.0e6,
                assumption_id: None,
            }];
        }),
    ];
    for (why, change) in cases {
        let mut s = good.clone();
        change(&mut s);
        let found: Vec<String> = s.issues().into_iter().map(|i| i.message).collect();
        assert!(found.iter().any(|m| m.contains(why)), "expected {why:?}, got {found:?}");
        assert!(Model::new(s, vec![]).is_err(), "{why}: must not run");
    }
}
