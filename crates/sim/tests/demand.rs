//! every request stays in the ledger whatever the dispatcher finds time to look at

use lco_core::Scenario;
use lco_core::event::Standing;
use lco_core::scenario::*;
use lco_sim::sim::{Checkpoint, Trace};
use lco_sim::{Model, RequestOutcome, Sim};
use std::collections::BTreeMap;
use std::sync::Arc;

/// yard to stop to site with five minutes of dedicated road per leg
/// boarding takes four minutes and unloading two
/// so a bus delivers at 16 min and again every 16 min
const LEG: i64 = 300;
const ONE_TRIP: i64 = 1500;

fn base(buses: u32, latest: i64) -> Scenario {
    let mut s = Scenario::from_toml(&format!(
        "schema_version = 1\n[run]\nid='demand'\nepoch='2025-01-07T09:00:00-08:00'\ntick_ms=1000\nhorizon_s=7200\ndeadline_s={latest}\nseed=1\ncrs='local'\nmode='synthetic'\n[dispatch]\nreplan_s=60\nsingle_pickup=true\nlocal_search_moves=10\n"
    ))
    .unwrap();
    s.node = [("a", 0.0), ("b", 500.0)].map(|(n, x)| Node { id: n.into(), x_m: x, y_m: 0.0 }).to_vec();
    s.edge = vec![Edge {
        id: "a-b".into(),
        from: "a".into(),
        to: "b".into(),
        polyline: vec![],
        length_m: 500.0,
        lanes: 1,
        v_mps: 13.0,
        w_mps: 5.0,
        jam_pcu_per_m_lane: 0.14,
        q_pcu_h_lane: 1800.0,
        classes: VehicleClass::ALL.to_vec(),
        name: String::new(),
        source_id: None,
        assumption_id: None,
    }];
    s.zone = vec![Zone { id: "Z".into(), geometry: vec![], name: String::new(), portals: vec![], release_offset_s: 0 }];
    let place = |id: &str| Building {
        id: id.into(),
        zone: "Z".into(),
        units: 1,
        entrance: "a-b".into(),
        offset_m: 50.0,
        weight: 1.0,
        x_m: None,
        y_m: None,
    };
    s.building = ["home", "yard", "stop", "site"].map(place).to_vec();
    for a in ["yard", "stop", "site"] {
        for b in ["yard", "stop", "site"] {
            if a != b {
                s.dispatch.travel.push(TravelTime { from: a.into(), to: b.into(), seconds: LEG });
            }
        }
    }
    s.destination = vec![Destination {
        id: "D".into(),
        name: String::new(),
        site: Some("site".into()),
        capacity_by_type: Default::default(),
        open_intervals: vec![],
        loading_bays: None,
        unload_s: 0,
    }];
    s.provider = vec![Provider { id: "T".into(), name: "T".into(), aliases: vec![] }];
    for i in 0..buses {
        s.vehicle.push(bus(i));
        s.crew.push(Crew {
            id: format!("driver-{i:02}").as_str().into(),
            qualifications: vec!["bus".into()],
            shift_start_s: 0,
            shift_end_s: 7200,
            fictional: true,
        });
    }
    s
}
fn bus(i: u32) -> Vehicle {
    Vehicle {
        id: format!("bus-{i:02}").as_str().into(),
        provider: "T".into(),
        depot: "yard".into(),
        class: VehicleClass::Bus,
        pcu: 2.0,
        seat_layouts: vec![SeatLayout { seats: 50, wheelchairs: 0 }],
        shift_start_s: 0,
        shift_end_s: 7200,
        required_qualification: "bus".into(),
        fictional: true,
    }
}
fn party(s: &mut Scenario, id: &str, people: u32, ready_s: Option<i64>, latest: i64) {
    s.household.push(Household {
        id: id.into(),
        building: "home".into(),
        vehicles: 0,
        drivers: 0,
        policy: HouseholdPolicy::AwaitRide,
        ready_s,
        vehicles_used: 1,
    });
    let mut names = vec![];
    for i in 0..people {
        let p = format!("{id}.{i}");
        s.person.push(Person {
            id: p.as_str().into(),
            household: id.into(),
            initial_site: None,
            assistance: Assistance::Ride,
            care_group: None,
            kind: PersonKind::Resident,
            present: true,
        });
        names.push(p.as_str().into());
    }
    s.request.push(Request {
        id: format!("R-{id}").as_str().into(),
        party: names,
        pickup: "stop".into(),
        eligible_destinations: vec!["D".into()],
        earliest_s: 0,
        latest_board_s: None,
        latest_arrival_s: latest,
        board_s: 240,
        unload_s: 120,
        on_ready: true,
        access_s: 0,
    });
}
fn town(parties: &[u32], buses: u32, latest: i64) -> Scenario {
    let mut s = base(buses, latest);
    for (i, n) in parties.iter().enumerate() {
        party(&mut s, &format!("h{i:04}"), *n, Some(0), latest);
    }
    s
}
fn run(s: &Scenario) -> Sim {
    let mut x = Sim::new(Arc::new(Model::new(s.clone(), vec![]).unwrap()), 1, Trace::Events).unwrap();
    x.run_to_end().unwrap();
    check(&x);
    x
}
/// what must hold for every run
/// each person once and each request once
/// both tables are complete and the trips agree with the ledger
fn check(x: &Sim) {
    x.check_invariants().unwrap();
    let (sum, ledger) = (x.summary(), x.request_table());
    assert_eq!(ledger.len(), x.model.sc.request.len(), "a request left the ledger");
    for t in [&sum.standing.at_deadline, &sum.standing.at_horizon] {
        assert_eq!(t.values().sum::<u32>(), sum.persons.total, "{t:?}");
        assert!(!t.contains_key(&Standing::NoRequest));
    }
    let n = |t: &BTreeMap<Standing, u32>| t.get(&Standing::Accepted).copied().unwrap_or(0);
    assert_eq!(n(&sum.standing.at_deadline), sum.persons.accepted_by_deadline);
    assert_eq!(n(&sum.standing.at_horizon), sum.persons.accepted);
    let mut carried: BTreeMap<&str, u32> = BTreeMap::new();
    let size: BTreeMap<&str, u32> = ledger.iter().map(|r| (r.request.as_str(), r.people)).collect();
    for t in &x.st.trips {
        let mut aboard = 0;
        for s in &t.stops {
            for r in &s.requests {
                *carried.entry(r).or_default() += 1;
                aboard += size[r.as_str()];
            }
            assert!(aboard <= 100, "one pickup and one drop-off of at most 50");
        }
    }
    for r in &ledger {
        let want = if r.status == "done" { 2 } else { 0 };
        assert_eq!(carried.get(r.request.as_str()).copied().unwrap_or(0), want, "{r:?}");
    }
}
fn standing(x: &Sim, who: &str) -> (Standing, Standing) {
    let p = x.person_table().into_iter().find(|p| p.person == who).unwrap();
    (p.at_deadline.unwrap(), p.at_horizon.unwrap())
}
fn vehicle<'a>(l: &'a [RequestOutcome], r: &str) -> &'a str {
    l.iter().find(|x| x.request == r).unwrap().vehicle.as_deref().unwrap()
}

#[test]
fn full_parties_beyond_any_old_limit_are_represented_and_served() {
    for n in [11u32, 12, 13, 30] {
        let x = run(&town(&vec![50; n as usize], n, ONE_TRIP));
        assert_eq!(x.summary().persons.accepted_by_deadline, 50 * n, "{n} parties");
        // one bus fewer leaves one party which is named and counted
        let y = run(&town(&vec![50; n as usize], n - 1, ONE_TRIP));
        let sum = y.summary();
        assert_eq!((sum.persons.total, sum.persons.accepted), (50 * n, 50 * (n - 1)));
        assert_eq!(sum.standing.at_deadline.iter().filter(|(k, _)| **k != Standing::Accepted).map(|(_, n)| n).sum::<u32>(), 50);
    }
}

#[test]
fn single_riders_fill_fourteen_buses_and_thirteen_leave_one_behind() {
    let all = run(&town(&[1; 651], 14, ONE_TRIP));
    assert_eq!((all.summary().persons_in_requests, all.summary().persons.accepted_by_deadline), (651, 651));
    let short = run(&town(&[1; 651], 13, ONE_TRIP)).summary();
    assert_eq!((short.persons_in_requests, short.persons.total), (651, 651));
    assert_eq!(short.persons.accepted, 650, "thirteen full buses, one trip each");
    assert_eq!(run(&town(&[1; 651], 13, 6000)).summary().persons.accepted_by_deadline, 651);
}

#[test]
fn larger_demand_with_enough_buses_is_served_completely() {
    let sizes: Vec<u32> = (0..1500).map(|i| 1 + i % 4).collect();
    let total: u32 = sizes.iter().sum();
    let s = run(&town(&sizes, 90, 6000)).summary();
    assert_eq!((s.persons.total, s.persons.accepted_by_deadline), (total, total));
}

#[test]
fn a_part_filled_last_load_still_travels() {
    let mut sizes = vec![50; 12];
    sizes.push(7);
    assert_eq!(run(&town(&sizes, 13, ONE_TRIP)).summary().persons.accepted, 607);
}

#[test]
fn a_party_at_the_edge_of_a_load_is_never_split() {
    let mut sizes = vec![1; 49];
    sizes.push(2);
    sizes.extend([1; 49]);
    let x = run(&town(&sizes, 2, ONE_TRIP));
    assert_eq!(x.summary().persons.accepted, 100, "the pair moves to the second bus and a single takes the free seat");
    let l = x.request_table();
    let pair = l.iter().find(|r| r.people == 2).unwrap();
    assert_eq!(pair.status, "done");
    assert_ne!(vehicle(&l, "R-h0000"), pair.vehicle.as_deref().unwrap());
}

#[test]
fn a_party_larger_than_every_vehicle_is_called_incompatible_not_late() {
    let mut sizes = vec![1; 30];
    sizes.push(51);
    let x = run(&town(&sizes, 3, ONE_TRIP));
    assert_eq!(x.summary().persons.accepted, 30);
    assert_eq!(standing(&x, "h0030.0"), (Standing::RideIncompatible, Standing::RideIncompatible));
}

#[test]
fn late_parties_are_collected_or_told_apart_from_the_ones_left_in_the_queue() {
    let mut s = town(&[50, 50, 50], 1, 3000);
    party(&mut s, "in-time", 2, Some(900), 3000);
    party(&mut s, "too-late", 2, Some(2700), 3000);
    let x = run(&s);
    // the bus delivers at 960 and 1920 and 2880 s
    assert_eq!(x.summary().persons.accepted, 150);
    assert_eq!(standing(&x, "too-late.0").1, Standing::RideTooLate, "too late from the moment it asked");
    assert_eq!(standing(&x, "in-time.0").1, Standing::RideRanOutOfTime, "there was time, but the bus was busy");
    let y = run(&{
        let mut s = town(&[48], 1, 3000);
        party(&mut s, "walks-on", 2, Some(200), 3000);
        s
    });
    assert_eq!(y.summary().persons.accepted, 50);
    assert_eq!(y.st.trips.len(), 1, "whoever is at the stop when the bus stands there gets in");
}

#[test]
fn a_small_search_window_delays_people_but_forgets_nobody() {
    // each party has terms of its own so none can be packed with another
    let mut s = base(6, 6600);
    for i in 0..30 {
        party(&mut s, &format!("h{i:02}"), 40, Some(0), 6600);
        s.request.last_mut().unwrap().unload_s = 60 + i;
    }
    (s.dispatch.window, s.dispatch.max_solves) = (2, 1);
    let x = run(&s);
    assert_eq!(x.summary().persons.accepted, 1200, "{:?}", x.summary().standing);
    assert!(x.request_table().iter().all(|r| r.considered > 0));
    // cut off before the search got round
    // the table says so and does not call it impossible
    s.run.horizon_s = 120;
    s.run.deadline_s = Some(60);
    let y = run(&s);
    let t = y.summary().standing.at_deadline;
    assert!(t[&Standing::RideNotSearched] >= 40 * 20, "{t:?}");
    assert!(!t.contains_key(&Standing::RideTooLate) && !t.contains_key(&Standing::RideUnreachable), "{t:?}");
}

#[test]
fn without_vehicles_everybody_is_still_in_the_table() {
    let x = run(&town(&[2; 40], 0, ONE_TRIP));
    let t = x.summary().standing;
    assert_eq!(t.at_deadline, BTreeMap::from([(Standing::RideIncompatible, 80)]));
    assert_eq!(t.at_horizon, t.at_deadline);
}

#[test]
fn losing_a_bus_puts_its_share_back_into_the_queue() {
    let s = town(&[50; 6], 3, 4000);
    let mut x = Sim::new(Arc::new(Model::new(s, vec![]).unwrap()), 1, Trace::Events).unwrap();
    while x.now_ms() < 600_000 {
        x.step().unwrap();
    }
    let gone = |id: &str| PatchOp::RemoveVehicle { id: id.into() };
    let mut two = x.branch(&[gone("bus-00"), gone("bus-01")], Trace::Events).unwrap();
    two.run_to_end().unwrap();
    check(&two);
    // trips under way are finished
    // the last bus then makes three more by second 4000
    assert_eq!(two.summary().persons.accepted, 50 * 6);
    let late: Vec<_> = two.st.trips.iter().filter(|t| t.depart_s > 600).map(|t| t.vehicle.as_str()).collect();
    assert_eq!(late, ["bus-02"; 3]);
}

#[test]
fn people_who_never_ask_are_not_counted_as_refused_a_ride() {
    let mut s = town(&[2], 1, ONE_TRIP);
    party(&mut s, "unaware", 3, None, ONE_TRIP);
    let x = run(&s);
    assert_eq!(standing(&x, "unaware.0"), (Standing::NotInformed, Standing::NotInformed));
    assert_eq!(x.request_table()[1].status, "pending");
}

#[test]
fn stopping_and_going_on_changes_nothing() {
    let mut s = base(4, 6000);
    for i in 0..130 {
        party(&mut s, &format!("h{i:03}"), 1 + i % 3, Some(i64::from(i) * 17), 6000);
    }
    (s.dispatch.window, s.dispatch.max_solves) = (3, 2);
    let model = Arc::new(Model::new(s, vec![]).unwrap());
    let mut whole = Sim::new(model.clone(), 7, Trace::Events).unwrap();
    whole.run_to_end().unwrap();
    check(&whole);
    let want = whole.result_hash().unwrap();
    let mut again = Sim::new(model.clone(), 7, Trace::None).unwrap();
    again.run_to_end().unwrap();
    assert_eq!(again.result_hash().unwrap(), want, "same seed, same run");
    let mut x = Sim::new(model.clone(), 7, Trace::Events).unwrap();
    for stop_s in [300, 720, 1500, 2900] {
        while x.now_ms() < stop_s * 1000 {
            x.step().unwrap();
        }
        let saved = Checkpoint::from_bytes(&x.checkpoint().to_bytes().unwrap()).unwrap();
        let mut resumed = Sim::restore(model.clone(), saved, Trace::Events).unwrap();
        resumed.run_to_end().unwrap();
        assert_eq!(resumed.result_hash().unwrap(), want, "resumed at {stop_s} s");
        assert_eq!(resumed.request_table(), whole.request_table());
        let mut branch = x.branch(&[], Trace::Events).unwrap();
        branch.run_to_end().unwrap();
        assert_eq!(branch.result_hash().unwrap(), want, "branched without a change at {stop_s} s");
    }
}

#[test]
fn an_older_checkpoint_is_refused_by_name() {
    let mut x = Sim::new(Arc::new(Model::new(town(&[2], 1, ONE_TRIP), vec![]).unwrap()), 1, Trace::None).unwrap();
    x.step().unwrap();
    let mut c = x.checkpoint();
    c.version = 1;
    let e = Checkpoint::from_bytes(&c.to_bytes().unwrap()).unwrap_err();
    assert!(e.message.contains("checkpoint version 1"), "{}", e.message);
}

#[test]
fn a_bus_is_not_planned_on_the_roads_of_a_van() {
    // the stop lies on a street that only cars and vans may use
    let mut s = town(&[4], 1, 6000);
    s.dispatch.travel.clear();
    let mut narrow = s.edge[0].clone();
    (narrow.id, narrow.from, narrow.to) = ("b-a".into(), "b".into(), "a".into());
    narrow.classes = vec![VehicleClass::Car, VehicleClass::Van];
    s.edge.push(narrow);
    let stop = s.building.iter_mut().find(|b| b.id.as_str() == "stop").unwrap();
    stop.entrance = "b-a".into();
    let x = run(&s);
    assert_eq!(standing(&x, "h0000.0").0, Standing::RideUnreachable);
    s.vehicle[0].class = VehicleClass::Van;
    assert_eq!(run(&s).summary().persons.accepted, 4, "a van gets there");
}
