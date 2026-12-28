//! random small systems
//! after every tick the ledgers are recomputed from scratch
//! outcomes are rebuilt from the event log and throughput is held against a certified bound

use lco_bounds::{Budget, Status, certify, verify};
use lco_core::Scenario;
use lco_core::event::{PersonState, Reason, SubjectKind};
use lco_core::rng::{Process, draw_below};
use lco_core::scenario::*;
use lco_sim::sim::{Trace, replay_events};
use lco_sim::{Model, Sim};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

struct Gen(u64, u64);
impl Gen {
    fn n(&mut self, n: u64) -> u64 {
        self.1 += 1;
        draw_below(self.0, Process::Generator, 77, self.1, n)
    }
    fn chance(&mut self, pct: u64) -> bool {
        self.n(100) < pct
    }
}

/// a 2x2 or 2x3 grid with two-way streets
/// it has one or two exits and a mixed population
fn system(seed: u64) -> Scenario {
    let mut g = Gen(seed, 0);
    let mut s = Scenario::from_toml(
        "schema_version = 1\n[run]\nid='m'\nepoch='2025-01-07T09:00:00-08:00'\ntick_ms=1000\nhorizon_s=420\nseed=1\ncrs='local'\nmode='synthetic'\n",
    )
    .unwrap();
    let (cols, rows) = (2 + g.n(2), 2);
    let step = 60.0 + g.n(3) as f64 * 40.0;
    let name = |c: u64, r: u64| format!("n{c}{r}");
    for c in 0..cols {
        for r in 0..rows {
            s.node.push(Node { id: name(c, r).as_str().into(), x_m: c as f64 * step, y_m: r as f64 * step });
        }
    }
    let mut roads = vec![];
    for c in 0..cols {
        for r in 0..rows {
            if c + 1 < cols {
                roads.push((name(c, r), name(c + 1, r)));
            }
            if r + 1 < rows {
                roads.push((name(c, r), name(c, r + 1)));
            }
        }
    }
    let exits = 1 + g.n(2);
    for x in 0..exits {
        s.node.push(Node { id: format!("x{x}").as_str().into(), x_m: cols as f64 * step, y_m: x as f64 * step });
        roads.push((name(cols - 1, x), format!("x{x}")));
    }
    for (a, b) in &roads {
        for (p, q) in [(a, b), (b, a)] {
            s.edge.push(Edge {
                id: format!("{p}-{q}").as_str().into(),
                from: p.as_str().into(),
                to: q.as_str().into(),
                polyline: vec![],
                length_m: step,
                lanes: 1 + g.n(2) as u32,
                v_mps: 10.0,
                w_mps: 5.0,
                jam_pcu_per_m_lane: 0.14,
                q_pcu_h_lane: 1200.0 + g.n(3) as f64 * 200.0,
                classes: VehicleClass::ALL.to_vec(),
                name: String::new(),
                source_id: None,
                assumption_id: None,
            });
        }
    }
    s.zone = vec![Zone { id: "Z".into(), geometry: vec![], name: String::new(), portals: vec![], release_offset_s: 0 }];
    let edges: Vec<_> = s.edge.iter().map(|e| e.id.clone()).collect();
    for b in 0..4 {
        let e = edges[g.n(edges.len() as u64) as usize].clone();
        let id = ["b0", "b1", "yard", "refuge"][b];
        let offset_m = g.n(step as u64) as f64;
        s.building.push(Building { id: id.into(), zone: "Z".into(), units: 1, entrance: e, offset_m, weight: 1.0, x_m: None, y_m: None });
    }
    s.destination = vec![Destination {
        id: "D".into(),
        name: String::new(),
        site: Some("refuge".into()),
        capacity_by_type: if g.chance(25) {
            [(Assistance::None, g.n(8) as u32), (Assistance::Ride, 2), (Assistance::Wheelchair, 1)].into()
        } else {
            BTreeMap::new()
        },
        open_intervals: if g.chance(20) { vec![[60, 300]] } else { vec![] },
        loading_bays: g.chance(30).then_some(1),
        unload_s: g.n(3) as i64 * 10,
    }];
    for x in 0..exits {
        let e = format!("{}-x{x}", name(cols - 1, x));
        s.portal.push(Portal {
            id: format!("P{x}").as_str().into(),
            edge: e.as_str().into(),
            service_pcu_h: 300.0 + g.n(4) as f64 * 400.0,
            receiving_id: "D".into(),
        });
    }
    let cohort = seed.is_multiple_of(3);
    if cohort {
        for p in &mut s.portal {
            p.service_pcu_h = 100.0 + g.n(3) as f64 * 100.0;
        }
    }
    for h in 0..if cohort { 25 } else { 4 + g.n(8) } {
        let id = format!("H{h:02}");
        let cars = g.n(3) as u32;
        s.household.push(Household {
            id: id.as_str().into(),
            building: ["b0", "b1"][g.n(2) as usize].into(),
            vehicles: cars,
            drivers: g.n(3) as u32,
            policy: [HouseholdPolicy::SelfDrive, HouseholdPolicy::SelfDrive, HouseholdPolicy::AwaitRide, HouseholdPolicy::Remain]
                [g.n(4) as usize],
            ready_s: (cohort || g.chance(70)).then(|| g.n(200) as i64),
            vehicles_used: 1 + g.n(2) as u32,
        });
        for p in 0..1 + g.n(4) {
            let assistance =
                [Assistance::None, Assistance::None, Assistance::None, Assistance::Ride, Assistance::Wheelchair][g.n(5) as usize];
            s.person.push(Person {
                id: format!("{id}.{p}").as_str().into(),
                household: id.as_str().into(),
                initial_site: None,
                assistance,
                care_group: None,
                kind: PersonKind::Resident,
                present: g.chance(90),
            });
        }
    }
    s.cue = vec![Cue {
        id: "c".into(),
        zone: "Z".into(),
        kind: CueKind::Order,
        channel: Channel::Cellular,
        issued_s: 20,
        available_s: 20,
        source: String::new(),
        assumption_id: None,
        p_receive: None,
    }];
    s.behavior.preparation = Triangular::new(0.0, 30.0, 200.0);
    s.behavior.decision = Triangular::new(0.0, 10.0, 60.0);
    s.behavior.channels[0].delay = Triangular::new(0.0, 5.0, 60.0);
    s.routing = RoutingConfig { update_s: 30, information_lag_s: 30, compliance: 0.5, cooldown_s: 30, hysteresis: 0.1 };
    s.provider = vec![Provider { id: "V".into(), name: String::new(), aliases: vec![] }];
    for v in 0..g.n(3) {
        s.vehicle.push(Vehicle {
            id: format!("v{v}").as_str().into(),
            provider: "V".into(),
            depot: "yard".into(),
            class: if g.chance(20) { VehicleClass::Bus } else { VehicleClass::Van },
            pcu: if g.chance(20) { 2.0 } else { 1.5 },
            seat_layouts: vec![SeatLayout { seats: 2, wheelchairs: 1 }, SeatLayout { seats: 4, wheelchairs: 0 }],
            shift_start_s: g.n(60) as i64,
            shift_end_s: 300 + g.n(200) as i64,
            required_qualification: String::new(),
            fictional: true,
        });
    }
    for c in 0..g.n(3) {
        s.crew.push(Crew {
            id: format!("c{c}").as_str().into(),
            qualifications: vec![],
            shift_start_s: 0,
            shift_end_s: 500,
            fictional: true,
        });
    }
    let needy: Vec<_> = s.person.iter().filter(|p| p.present && p.assistance != Assistance::None).cloned().collect();
    for (i, p) in needy.iter().enumerate().take(5) {
        let pickup = s.household.iter().find(|h| h.id == p.household).unwrap().building.clone();
        s.request.push(Request {
            id: format!("r{i}").as_str().into(),
            party: vec![p.id.clone()],
            pickup,
            eligible_destinations: vec!["D".into()],
            earliest_s: g.n(100) as i64,
            latest_board_s: g.chance(20).then_some(200),
            latest_arrival_s: 420,
            board_s: g.n(30) as i64,
            unload_s: g.n(30) as i64,
            on_ready: false,
            access_s: 0,
        });
    }
    for d in 0..g.n(4) {
        let start_s = g.n(250) as i64;
        s.disruption.push(Disruption {
            id: format!("d{d}").as_str().into(),
            edge: edges[g.n(edges.len() as u64) as usize].clone(),
            start_s,
            end_s: g.chance(70).then(|| start_s + 1 + g.n(150) as i64),
            mode: [DisruptionMode::EntryBan, DisruptionMode::HardBlock, DisruptionMode::CapacityFactor, DisruptionMode::SpeedFactor]
                [g.n(4) as usize],
            factor: 0.3,
            reason: "random".into(),
            known_at_s: start_s + g.n(60) as i64,
            assumption_id: None,
        });
    }
    if g.chance(60) {
        s.background.push(BackgroundDemand {
            id: "bg".into(),
            from_edge: edges[g.n(edges.len() as u64) as usize].clone(),
            to_portal: "P0".into(),
            start_s: 0,
            end_s: 300,
            vehicles_per_h: 100.0 + g.n(600) as f64,
            assumption_id: None,
        });
    }
    s
}

trait OrFail<T> {
    fn or_fail(self, seed: u64) -> T;
}
impl<T> OrFail<T> for lco_core::Result<T> {
    fn or_fail(self, seed: u64) -> T {
        self.unwrap_or_else(|e| panic!("system {seed}: {e}"))
    }
}

fn exercise(seed: u64) -> (u32, u32, u32) {
    let sc = system(seed);
    let m = Arc::new(Model::new(sc, vec![]).or_fail(seed));
    let mut s = Sim::new(m.clone(), seed, Trace::Full).or_fail(seed);
    let mut crossed = vec![];
    while !s.is_finished() {
        s.step().or_fail(seed);
        s.check_invariants().or_fail(seed);
        crossed.push(s.st.cars_crossed);
        assert!(s.traffic.st.control.len() == m.net.edges.len());
    }

    let ev = s.drain_events();
    let end = replay_events(&ev).or_fail(seed);
    let table = s.person_table();
    assert_eq!(end.len(), table.len(), "system {seed}: log and table list different people");
    for p in &table {
        assert_eq!(end[&p.person], p.state, "system {seed}: {}", p.person);
        assert!(matches!(p.state, PersonState::Accepted | PersonState::Unresolved));
        if let (Some(r), Some(d)) = (p.ready_s, p.departed_s) {
            assert!(
                d >= r || m.sc.request.iter().any(|q| q.party.iter().any(|x| x.as_str() == p.person)),
                "system {seed}: left before ready"
            );
        }
    }
    let mut last: BTreeMap<&str, u32> = BTreeMap::new();
    for e in ev.iter().filter(|e| e.reason == Reason::EnteredEdge) {
        assert!(last.insert(&e.subject, e.tick).is_none_or(|t| t < e.tick), "system {seed}: two roads in one tick");
        for d in
            m.sc.disruption
                .iter()
                .filter(|d| d.edge.as_str() == e.to && matches!(d.mode, DisruptionMode::EntryBan | DisruptionMode::HardBlock))
        {
            let during = i64::from(e.tick) > d.start_s && d.end_s.is_none_or(|x| i64::from(e.tick) <= x);
            assert!(!during, "system {seed}: {} entered {} at {} during {}", e.subject, e.to, e.tick, d.id);
        }
    }
    let subjects: BTreeSet<_> = ev.iter().filter(|e| e.kind == SubjectKind::Person).map(|e| &e.subject).collect();
    assert_eq!(subjects.len() as u32, s.summary().persons.total);

    // fixed cohorts only
    // the relaxed bound may never lie below what the simulator achieved
    let mut bounded = 0;
    if m.sc.household.iter().all(|h| h.ready_s.is_some() || lco_people::cues::departing_cars(h, h.drivers) == 0) {
        for (deadline, step) in [(60, 10), (120, 60), (240, 10), (240, 60), (420, 60)] {
            let p = lco_sim::cohort::cohort_problem(&m, step, deadline).or_fail(seed);
            if p.sources.is_empty() {
                continue;
            }
            let c = certify(&p, Budget::default()).or_fail(seed);
            verify(&p, &c).or_fail(seed);
            let got = u64::from(crossed[deadline as usize - 1]);
            assert!(got <= c.max_flow, "system {seed}: {got} cars crossed by {deadline} s but the bound is {}", c.max_flow);
            bounded += u32::from(matches!(c.status, Status::CertifiedShortfall { .. }));
        }
    }
    let r = s.summary();
    (r.persons.accepted, r.persons.total - r.persons.accepted, bounded)
}

fn part(k: u64) {
    let (mut ok, mut not, mut bounded) = (0, 0, 0);
    for seed in (k * 300)..(k * 300 + 300) {
        let (a, b, c) = exercise(seed);
        ok += a;
        not += b;
        bounded += c;
    }
    assert!(ok > 100 && not > 100 && bounded > 5, "the generator must reach both outcomes: {ok} {not} {bounded}");
}
#[test]
fn random_systems_0_to_299_keep_every_ledger() {
    part(0);
}
#[test]
fn random_systems_300_to_599_keep_every_ledger() {
    part(1);
}
#[test]
fn random_systems_600_to_899_keep_every_ledger() {
    part(2);
}
#[test]
fn random_systems_900_to_1199_keep_every_ledger() {
    part(3);
}
