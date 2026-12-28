//! sites that fill up or shut and why a car is still on the road at the end

use lco_core::Scenario;
use lco_core::event::{Event, Reason, Standing};
use lco_core::scenario::*;
use lco_sim::sim::{Checkpoint, Trace, replay_events};
use lco_sim::{Model, PersonOutcome, Sim};
use std::sync::Arc;

fn edge(id: &str, from: &str, to: &str, length_m: f64) -> Edge {
    Edge {
        id: id.into(),
        from: from.into(),
        to: to.into(),
        polyline: vec![],
        length_m,
        lanes: 1,
        v_mps: 15.0,
        w_mps: 5.0,
        jam_pcu_per_m_lane: 0.14,
        q_pcu_h_lane: 1800.0,
        classes: VehicleClass::ALL.to_vec(),
        name: String::new(),
        source_id: None,
        assumption_id: None,
    }
}
/// edges holds (id, from, to, metres)
/// exits holds (edge, destination, places) with places for ordinary riders
fn net(edges: &[(&str, &str, &str, f64)], exits: &[(&str, &str, Option<u32>)]) -> Scenario {
    let mut s = Scenario::from_toml(
        "schema_version = 1\n[run]\nid='sites'\nepoch='2025-01-07T09:00:00-08:00'\ntick_ms=1000\nhorizon_s=3600\nseed=1\ncrs='local'\nmode='synthetic'\n[routing]\nupdate_s=60\ninformation_lag_s=60\ncompliance=1.0\ncooldown_s=0\nhysteresis=0.0\n",
    )
    .unwrap();
    s.edge = edges.iter().map(|e| edge(e.0, e.1, e.2, e.3)).collect();
    let mut nodes: Vec<&str> = edges.iter().flat_map(|e| [e.1, e.2]).collect();
    nodes.sort_unstable();
    nodes.dedup();
    s.node = nodes.iter().enumerate().map(|(i, n)| Node { id: (*n).into(), x_m: i as f64, y_m: 0.0 }).collect();
    s.zone = vec![Zone { id: "Z".into(), geometry: vec![], name: String::new(), portals: vec![], release_offset_s: 0 }];
    for (e, d, places) in exits {
        s.portal.push(Portal { id: format!("P-{e}").as_str().into(), edge: (*e).into(), service_pcu_h: 1800.0, receiving_id: (*d).into() });
        if s.destination.iter().all(|x| x.id.as_str() != *d) {
            s.destination.push(Destination {
                id: (*d).into(),
                name: String::new(),
                site: None,
                capacity_by_type: places.map(|n| [(Assistance::None, n)].into_iter().collect()).unwrap_or_default(),
                open_intervals: vec![],
                loading_bays: None,
                unload_s: 0,
            });
        }
    }
    s
}
fn building(s: &mut Scenario, id: &str, zone: &str, entrance: &str) {
    s.building.push(Building {
        id: id.into(),
        zone: zone.into(),
        units: 1,
        entrance: entrance.into(),
        offset_m: 0.0,
        weight: 1.0,
        x_m: None,
        y_m: None,
    });
}
fn house(s: &mut Scenario, id: &str, at: &str, people: u32, ready_s: i64) {
    s.household.push(Household {
        id: id.into(),
        building: at.into(),
        vehicles: 1,
        drivers: 1,
        policy: HouseholdPolicy::SelfDrive,
        ready_s: Some(ready_s),
        vehicles_used: 1,
    });
    for i in 0..people {
        s.person.push(Person {
            id: format!("{id}.{i}").as_str().into(),
            household: id.into(),
            initial_site: None,
            assistance: Assistance::None,
            care_group: None,
            kind: PersonKind::Resident,
            present: true,
        });
    }
}
fn run(s: &Scenario) -> (Sim, Vec<Event>) {
    let model = Arc::new(Model::new(s.clone(), vec![]).unwrap());
    let mut x = Sim::new(model.clone(), 1, Trace::Events).unwrap();
    while !x.is_finished() {
        x.step().unwrap();
        x.check_invariants().unwrap();
        for (d, dest) in x.model.sc.destination.iter().enumerate() {
            let limit = dest.capacity_by_type.get(&Assistance::None);
            assert!(limit.is_none_or(|l| x.st.dests[d].used[0] <= *l), "{} over capacity", dest.id);
        }
        if x.now_ms() == 155_000 {
            let c = Checkpoint::from_bytes(&x.checkpoint().to_bytes().unwrap()).unwrap();
            let mut y = Sim::restore(model.clone(), c, Trace::None).unwrap();
            y.run_to_end().unwrap();
            let mut z = Sim::new(model.clone(), 1, Trace::None).unwrap();
            z.run_to_end().unwrap();
            assert_eq!(y.result_hash().unwrap(), z.result_hash().unwrap());
        }
    }
    let ev = x.drain_events();
    replay_events(&ev).unwrap();
    (x, ev)
}
fn row(x: &Sim, who: &str) -> PersonOutcome {
    x.person_table().into_iter().find(|p| p.person == who).unwrap()
}
fn at(x: &Sim, who: &str) -> Option<String> {
    row(x, who).destination
}
fn refusals(ev: &[Event], who: &str) -> usize {
    ev.iter().filter(|e| e.subject == who && e.reason == Reason::DestinationFull && e.to == "transferring").count()
}

/// the reviewed five-household case
/// near site D1 takes three and D2 takes everybody
fn five(back: bool) -> Scenario {
    let mut roads = vec![("ab", "a", "b", 900.0), ("bc", "b", "c", 900.0), ("bd", "b", "d", 890.0)];
    if back {
        roads.push(("db", "d", "b", 900.0));
    }
    let mut s = net(&roads, &[("bd", "D1", Some(3)), ("bc", "D2", None)]);
    building(&mut s, "B", "Z", "ab");
    for i in 0..5 {
        house(&mut s, &format!("h{i}"), "B", 1, i * 10);
    }
    s
}

#[test]
fn cars_turned_away_drive_on_to_the_open_site_and_pay_for_it() {
    let (x, ev) = run(&five(true));
    let sum = x.summary();
    assert_eq!((sum.persons.accepted, sum.civilian_cars_crossed, sum.civilian_cars), (5, 5, 5));
    let ends: Vec<_> = (0..5).map(|i| at(&x, &format!("h{i}.0")).unwrap()).collect();
    assert_eq!(ends, ["D1", "D1", "D1", "D2", "D2"]);
    for who in ["h3.0", "h4.0"] {
        assert_eq!(refusals(&ev, who), 1, "one refusal, on the record");
        let turned = ev.iter().find(|e| e.subject == who && e.reason == Reason::DestinationFull).unwrap().tick;
        // 900 m back and 900 m on at 15 m/s take two minutes at the very least
        assert!(row(&x, who).accepted_s.unwrap() >= f64::from(turned) + 120.0, "{:?}", row(&x, who));
    }
}

#[test]
fn a_full_site_at_the_end_of_a_one_way_road_leaves_people_there() {
    let (x, _) = run(&five(false));
    assert_eq!(x.summary().persons.accepted, 3);
    for who in ["h3.0", "h4.0"] {
        let r = row(&x, who);
        assert_eq!((r.reason, r.at_horizon), (Reason::DestinationFull, Some(Standing::DestinationRefused)));
    }
}

#[test]
fn of_two_cars_that_ask_for_the_last_place_at_once_one_goes_on() {
    // mirror-image approaches so both ask in the same second
    let mut s = net(
        &[("a1", "a", "d", 900.0), ("b1", "b", "d", 900.0), ("dc", "d", "c", 900.0)],
        &[("a1", "D1", Some(1)), ("b1", "D1", Some(1)), ("dc", "D2", None)],
    );
    building(&mut s, "A", "Z", "a1");
    building(&mut s, "B", "Z", "b1");
    house(&mut s, "left", "A", 1, 0);
    house(&mut s, "right", "B", 1, 0);
    let (x, ev) = run(&s);
    let mut ends = [at(&x, "left.0").unwrap(), at(&x, "right.0").unwrap()];
    ends.sort();
    assert_eq!(ends, ["D1", "D2"]);
    assert_eq!(refusals(&ev, "left.0") + refusals(&ev, "right.0"), 1);
}

#[test]
fn a_car_is_let_in_whole_or_goes_on_whole() {
    let mut s = five(true);
    s.household.clear();
    s.person.clear();
    house(&mut s, "one", "B", 1, 0);
    house(&mut s, "four", "B", 4, 10);
    let (x, _) = run(&s);
    assert_eq!(x.summary().persons.accepted, 5);
    assert!((0..4).all(|i| at(&x, &format!("four.{i}")).as_deref() == Some("D2")), "two places were not enough for four");
}

#[test]
fn a_site_that_shuts_sends_later_cars_on() {
    let mut s = five(true);
    s.destination[0].capacity_by_type.clear();
    s.destination[0].open_intervals = vec![[0, 145]];
    let (x, ev) = run(&s);
    assert_eq!(x.summary().persons.accepted, 5);
    let turned = ev.iter().filter(|e| e.reason == Reason::DestinationClosed && e.to == "transferring").count();
    assert!(turned > 0 && at(&x, "h4.0").as_deref() == Some("D2"));
}

#[test]
fn when_every_site_is_full_the_search_ends() {
    let mut s = five(true);
    s.destination[1].capacity_by_type.insert(Assistance::None, 0);
    let (x, ev) = run(&s);
    assert_eq!(x.summary().persons.accepted, 3);
    assert_eq!(x.summary().unresolved[&Reason::DestinationFull], 2);
    assert!(ev.iter().filter(|e| e.reason == Reason::Reroute).count() == 0, "nobody is sent to a full site");
}

#[test]
fn news_of_a_full_site_turns_cars_before_they_get_there() {
    let mut s = five(false);
    // a long approach so later cars hear the news on the way
    // plus one that leaves after it
    s.edge[0].length_m = 9000.0;
    s.household[3].ready_s = Some(300);
    s.household[4].ready_s = Some(1200);
    let (x, ev) = run(&s);
    assert_eq!(x.summary().persons.accepted, 5, "{:?}", x.summary().unresolved);
    assert_eq!((at(&x, "h3.0").as_deref(), at(&x, "h4.0").as_deref()), (Some("D2"), Some("D2")));
    assert_eq!(refusals(&ev, "h3.0") + refusals(&ev, "h4.0"), 0);
    assert!(ev.iter().any(|e| e.subject == "h3.0" && e.reason == Reason::Reroute), "turned on the road");
}

#[test]
fn a_van_turned_away_takes_its_riders_to_the_next_eligible_site() {
    let mut s = net(
        &[
            ("ab", "a", "b", 900.0),
            ("ba", "b", "a", 900.0),
            ("bc", "b", "c", 900.0),
            ("cb", "c", "b", 900.0),
            ("in", "x", "b", 900.0),
            ("bn", "b", "n", 900.0),
            ("nb", "n", "b", 900.0),
        ],
        &[("in", "near", Some(2))],
    );
    building(&mut s, "home", "Z", "ab");
    building(&mut s, "near-door", "Z", "bn");
    building(&mut s, "far-door", "Z", "cb");
    building(&mut s, "road", "Z", "in");
    s.destination[0].site = Some("near-door".into());
    s.destination.push(Destination {
        id: "far".into(),
        site: Some("far-door".into()),
        capacity_by_type: Default::default(),
        ..s.destination[0].clone()
    });
    house(&mut s, "rider", "home", 2, 0);
    let h = s.household.last_mut().unwrap();
    (h.vehicles, h.drivers, h.policy) = (0, 0, HouseholdPolicy::AwaitRide);
    house(&mut s, "first", "road", 2, 0);
    s.provider = vec![Provider { id: "V".into(), name: "V".into(), aliases: vec![] }];
    s.vehicle = vec![Vehicle {
        id: "van".into(),
        provider: "V".into(),
        depot: "home".into(),
        class: VehicleClass::Van,
        pcu: 1.5,
        seat_layouts: vec![SeatLayout { seats: 4, wheelchairs: 0 }],
        shift_start_s: 0,
        shift_end_s: 7200,
        required_qualification: String::new(),
        fictional: true,
    }];
    s.crew = vec![Crew { id: "driver".into(), qualifications: vec![], shift_start_s: 0, shift_end_s: 7200, fictional: true }];
    s.request = vec![Request {
        id: "R".into(),
        party: vec!["rider.0".into(), "rider.1".into()],
        pickup: "home".into(),
        eligible_destinations: vec!["near".into(), "far".into()],
        earliest_s: 0,
        latest_board_s: None,
        latest_arrival_s: 3000,
        board_s: 60,
        unload_s: 60,
        on_ready: false,
        access_s: 0,
    }];
    let (x, ev) = run(&s);
    assert_eq!(x.summary().persons.accepted, 4, "{:?}", x.person_table());
    assert_eq!(at(&x, "rider.0").as_deref(), Some("far"));
    assert!(ev.iter().any(|e| e.subject == "rider.0" && e.reason == Reason::DestinationFull));
    assert_eq!(x.st.trips[0].stops.len(), 3, "pickup, refusal and delivery are all on the manifest");
}

fn closure(edge: &str, mode: DisruptionMode, start_s: i64, end_s: Option<i64>, known_at_s: i64) -> Disruption {
    Disruption {
        id: "shut".into(),
        edge: edge.into(),
        start_s,
        end_s,
        mode,
        factor: 1.0,
        reason: "test".into(),
        known_at_s,
        assumption_id: None,
    }
}
fn straight() -> Scenario {
    let mut s = net(&[("a", "n0", "n1", 900.0), ("b", "n1", "n2", 900.0), ("c", "n2", "n3", 900.0)], &[("c", "D", None)]);
    building(&mut s, "B", "Z", "a");
    house(&mut s, "h", "B", 1, 0);
    s
}

#[test]
fn a_dead_end_after_a_closure_is_a_lost_road_and_not_gridlock() {
    let mut s = straight();
    s.disruption = vec![closure("c", DisruptionMode::EntryBan, 100, None, 100)];
    let (x, _) = run(&s);
    assert_eq!((row(&x, "h.0").reason, x.summary().gridlock_s), (Reason::NoRoute, None));
    assert_eq!(row(&x, "h.0").at_horizon, Some(Standing::OwnCar));
}

/// two ways out behind a common road
/// assigned lists the portals of the zone and empty means all of them
fn fork(assigned: &[&str]) -> Scenario {
    let mut s = net(
        &[("a", "n0", "n1", 900.0), ("near", "n1", "n2", 600.0), ("far", "n1", "n3", 3000.0)],
        &[("near", "D", None), ("far", "E", None)],
    );
    s.zone[0].portals = assigned.iter().map(|p| (*p).into()).collect();
    building(&mut s, "B", "Z", "a");
    house(&mut s, "h", "B", 1, 0);
    s
}

#[test]
fn a_car_under_way_leaves_an_exit_that_closes_before_it_gets_there() {
    for assigned in [&["P-near"][..], &["P-near", "P-far"], &[]] {
        let mut s = fork(assigned);
        assert_eq!(at(&run(&s).0, "h.0").as_deref(), Some("D"));
        // closed while the car is still on the common road and announced 20 s later
        s.disruption = vec![closure("near", DisruptionMode::EntryBan, 20, None, 40)];
        let (x, ev) = run(&s);
        assert_eq!(at(&x, "h.0").as_deref(), Some("E"), "{assigned:?}");
        let turned = ev.iter().find(|e| e.subject == "h.0" && e.reason == Reason::Reroute).expect("a recorded change of plan");
        assert!(turned.tick >= 40, "not before anybody was told: {}", turned.tick);
    }
}

#[test]
fn an_assignment_whose_exits_are_all_closed_does_not_keep_people_in() {
    let mut s = fork(&["P-near"]);
    s.disruption = vec![closure("near", DisruptionMode::EntryBan, 0, None, 0)];
    assert_eq!(at(&run(&s).0, "h.0").as_deref(), Some("E"));
    // while an assigned exit is open the assignment holds even if another one is nearer
    let mut s = fork(&["P-far"]);
    assert_eq!(at(&run(&s).0, "h.0").as_deref(), Some("E"));
    s.disruption = vec![closure("far", DisruptionMode::EntryBan, 0, None, 0)];
    assert_eq!(at(&run(&s).0, "h.0").as_deref(), Some("D"));
}

#[test]
fn a_barrier_that_nobody_announced_is_a_blockage() {
    let mut s = straight();
    s.disruption = vec![closure("c", DisruptionMode::HardBlock, 100, None, 5000)];
    let (x, _) = run(&s);
    assert_eq!((row(&x, "h.0").reason, x.summary().gridlock_s), (Reason::RoadBlocked, None));
}

#[test]
fn a_road_that_reopens_lets_people_out() {
    let mut s = straight();
    s.disruption = vec![closure("c", DisruptionMode::EntryBan, 100, Some(2400), 100)];
    let (x, _) = run(&s);
    assert_eq!((x.summary().persons.accepted, x.summary().gridlock_s), (1, None));
    assert!(row(&x, "h.0").accepted_s.unwrap() > 2400.0);
}

#[test]
fn a_queue_cut_off_by_the_end_of_the_run_is_only_that() {
    let mut s = straight();
    s.run.horizon_s = 600;
    s.portal[0].service_pcu_h = 60.0;
    for i in 0..20 {
        house(&mut s, &format!("q{i:02}"), "B", 1, 0);
    }
    let (x, _) = run(&s);
    let why = x.summary().unresolved;
    assert!(why[&Reason::HorizonReached] > 5 && why.len() == 1, "{why:?}");
}

#[test]
fn cars_that_block_each_other_in_a_ring_are_gridlock() {
    let mut s = net(
        &[
            ("r1", "A", "B", 7.2),
            ("r2", "B", "C", 7.2),
            ("r3", "C", "A", 7.2),
            ("x1", "A", "XA", 100.0),
            ("x2", "B", "XB", 100.0),
            ("x3", "C", "XC", 100.0),
        ],
        &[("x3", "D", None), ("x1", "D", None), ("x2", "D", None)],
    );
    s.edge.iter_mut().take(3).for_each(|e| e.classes = vec![VehicleClass::Car]);
    for (i, exit) in ["x3", "x1", "x2"].iter().enumerate() {
        let (z, b) = (format!("Z{i}"), format!("B{i}"));
        s.zone.push(Zone {
            id: z.as_str().into(),
            geometry: vec![],
            name: String::new(),
            portals: vec![format!("P-{exit}").as_str().into()],
            release_offset_s: 0,
        });
        building(&mut s, &b, &z, &format!("r{}", i + 1));
        house(&mut s, &format!("h{i}"), &b, 1, 0);
    }
    let (x, _) = run(&s);
    assert_eq!(x.summary().unresolved, [(Reason::Gridlock, 3)].into_iter().collect());
    assert!(x.summary().gridlock_s.is_some());
}
