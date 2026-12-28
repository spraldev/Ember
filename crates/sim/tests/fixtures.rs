//! the shipped scenarios run end to end

use lco_core::Scenario;
use lco_core::event::{PersonState, Reason};
use lco_core::scenario::PatchOp;
use lco_sim::experiments::*;
use lco_sim::sim::{Trace, replay_events};
use lco_sim::{Model, Sim};
use std::sync::Arc;

pub fn scenario(name: &str) -> Scenario {
    Scenario::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios").join(name)).unwrap()
}
fn patch() -> Vec<PatchOp> {
    #[derive(serde::Deserialize)]
    struct P {
        patch: Vec<PatchOp>,
    }
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios/branch.toml");
    toml::from_str::<P>(&std::fs::read_to_string(p).unwrap()).unwrap().patch
}
fn sim(sc: Scenario, seed: u64) -> Sim {
    Sim::new(Arc::new(Model::new(sc, vec![]).unwrap()), seed, Trace::Events).unwrap()
}
fn run(sc: Scenario, seed: u64) -> Sim {
    let mut s = sim(sc, seed);
    while !s.is_finished() {
        s.step().unwrap();
        s.check_invariants().unwrap();
    }
    s
}

#[test]
fn t04_24_all_civilian_cars_out_with_four_waiting() {
    let mut s = run(scenario("no-ride.toml"), 7);
    let r = s.summary();
    assert_eq!((r.civilian_cars, r.civilian_cars_crossed), (10, 10));
    assert_eq!((r.persons.total, r.persons.accepted), (24, 20));
    assert_eq!(r.unresolved.get(&Reason::NoRideAvailable), Some(&4));
    assert!(r.civilian_clearance_s.is_some(), "the last car did leave");
    assert_eq!((r.full_acceptance_s, r.p95_accept_s), (None, None), "but not everyone was accepted");
    assert_eq!(r.p50_accept_s.map(|t| t > 0.0), Some(true));
    let end = replay_events(&s.drain_events()).unwrap();
    assert_eq!(end.values().filter(|x| **x == PersonState::Accepted).count(), 20);
    for p in s.person_table() {
        assert_eq!(end[&p.person], p.state, "{}", p.person);
        if p.state == PersonState::Unresolved {
            assert_eq!((p.last_state, p.reason), (PersonState::Waiting, Reason::NoRideAvailable));
        }
    }
}

#[test]
fn one_staffed_van_brings_everybody() {
    let mut sc = scenario("no-ride.toml");
    sc.apply(&patch()).unwrap();
    let s = run(sc, 7);
    let r = s.summary();
    assert_eq!((r.persons.total, r.persons.accepted_by_deadline), (24, 24), "{r:?}");
    assert_eq!((r.civilian_cars, r.civilian_cars_crossed), (10, 10));
    assert_eq!((r.trips, r.requests_done), (1, 4));
    assert!(r.full_acceptance_s.unwrap() > r.civilian_clearance_s.unwrap(), "people are not done when cars are");
}

#[test]
fn branching_adds_the_van_mid_run() {
    let mut s = sim(scenario("no-ride.toml"), 7);
    while s.now_ms() < 60_000 {
        s.step().unwrap();
    }
    let mut b = s.branch(&patch(), Trace::Events).unwrap();
    s.run_to_end().unwrap();
    while !b.is_finished() {
        b.step().unwrap();
        b.check_invariants().unwrap();
    }
    assert_eq!((s.summary().persons.accepted, b.summary().persons.accepted), (20, 24));
    let who = |s: &Sim| s.person_table().into_iter().find(|p| p.person == "resident-1").unwrap();
    assert_eq!((who(&s).last_state, who(&b).state), (PersonState::Waiting, PersonState::Accepted));
    let cars = |s: &Sim| s.person_table().into_iter().filter(|p| p.person.starts_with("family")).map(|p| p.departed_s).collect::<Vec<_>>();
    assert_eq!(cars(&s), cars(&b), "paired households leave at the same moment");
}

#[test]
fn flagship_simulation_serves_eight_ten_and_twelve() {
    let sc = scenario("shared-vans.toml");
    let served = |ids: &[&str]| {
        let ids: Vec<_> = ids.iter().map(|i| (*i).into()).collect();
        let s = run(sc.with_interventions(&ids).unwrap(), 1);
        let r = s.summary();
        (r.persons.accepted_by_deadline, r.full_acceptance_s, r.unresolved.values().sum::<u32>())
    };
    assert_eq!(served(&[]), (8, None, 4));
    assert_eq!(served(&["empty-van-7"]).0, 8, "a van without a driver changes nothing");
    assert_eq!(served(&["staffed-van-5"]).0, 10);
    assert_eq!(served(&["staffed-van-5", "staffed-van-6"]), (12, Some(720.0), 0));
}

#[test]
fn flagship_trips_replay_through_the_verifier() {
    let sc = scenario("shared-vans.toml");
    let s = run(sc.clone(), 1);
    let p = lco_fleet::FleetProblem::from_scenario(&s.model.sc, &mut |_, _, _| None).unwrap();
    let actual = p.schedule(s.st.trips.clone());
    lco_fleet::verify_schedule(&p, &actual).unwrap();
    assert_eq!((actual.persons_served, actual.unserved.len()), (8, 4));
    assert!(s.st.trips.iter().all(|t| t.stops.last().unwrap().end_s == 720));
}

#[test]
fn t12_17_compound_intact_serves_3() {
    let r = report();
    assert_eq!(r.cases[0].failures.len(), 0);
    assert_eq!((r.cases[0].served, r.cases[0].fails), (3, false));
}
fn report() -> StressReport {
    stress(&scenario("compound.toml"), 3, SeedRange { start: 0, end: 1 }, 1000, Control::none()).unwrap()
}
fn case<'a>(r: &'a StressReport, f: &[&str]) -> &'a StressCase {
    r.cases.iter().find(|c| c.failures == f).unwrap()
}
#[test]
fn t12_18_one_two_unit_link_loss_still_serves_3() {
    let r = report();
    assert_eq!(case(&r, &["lose-north"]).served, 3);
    assert_eq!(case(&r, &["lose-south"]).served, 3);
}
#[test]
fn t12_19_both_two_unit_links_lost_serve_1() {
    let r = report();
    assert_eq!(case(&r, &["lose-north", "lose-south"]).served, 1);
    assert_eq!(r.minimum_cardinality, Some(2));
    assert_eq!(r.cases.len(), 8);
    assert!(r.minimal_failures.contains(&vec!["lose-north".to_string(), "lose-south".into()]));
    assert!(!r.minimal_failures.iter().any(|m| m.len() == 3));
}
#[test]
fn t12_20_truncated_search_never_claims_a_minimum() {
    let sc = scenario("compound.toml");
    let r = stress(&sc, 3, SeedRange { start: 0, end: 1 }, 4, Control::none()).unwrap();
    assert!(!r.complete && r.minimum_cardinality.is_none());
    assert!(r.claim.contains("incomplete"), "{}", r.claim);
    let found = stress_search(&sc, 50, 1).unwrap().unwrap();
    assert_eq!(found.len(), 2);

    let mut sc = scenario("shared-vans.toml");
    let cfg = OptimizeConfig {
        budget: 2,
        search_seeds: SeedRange { start: 0, end: 1 },
        evaluation_seeds: SeedRange { start: 5, end: 6 },
        max_candidates: 3,
    };
    let p = optimize(&sc, &cfg, Control::none()).unwrap();
    assert!(!p.exhaustive && p.claim.contains("not proven best"), "{}", p.claim);
    sc.intervention.clear();
    sc.plan.clear();
    assert!(optimize(&sc, &cfg, Control::none()).unwrap().exhaustive);
}
#[test]
fn optimiser_finds_the_two_van_repair() {
    let cfg = OptimizeConfig {
        budget: 2,
        search_seeds: SeedRange { start: 1000, end: 1002 },
        evaluation_seeds: SeedRange { start: 2000, end: 2002 },
        max_candidates: 64,
    };
    let p = optimize(&scenario("shared-vans.toml"), &cfg, Control::none()).unwrap();
    assert!(p.exhaustive);
    assert_eq!(p.best.interventions, ["staffed-van-5".into(), "staffed-van-6".into()]);
    assert_eq!((p.best.objective.accepted_by_deadline, p.baseline.objective.accepted_by_deadline), (12.0, 8.0));
    assert_eq!((p.evaluation.wins, p.evaluation.accepted_by_deadline.mean), (2, Some(4.0)));
    assert!(p.pareto.iter().any(|c| c.interventions.is_empty()), "doing nothing is the cheapest choice");
    assert!(p.pareto.iter().all(|c| !c.interventions.contains(&"empty-van-7".into())));
}

/// taking a resource away in a branch gives the same people as a run that never had it
#[test]
fn removals_in_a_branch_match_a_run_without_the_resource() {
    let sc = scenario("shared-vans.toml");
    let served = |s: &Sim| s.summary().persons.accepted_by_deadline;
    for (op, want) in [
        (PatchOp::RemoveVehicle { id: "van-1".into() }, 6),
        (PatchOp::RemoveCrew { id: "driver-1".into() }, 6),
        (PatchOp::RemoveProvider { id: "valley-access".into() }, 0),
        // an alias names the same provider either way
        (PatchOp::RemoveProvider { id: "VAT".into() }, 0),
    ] {
        let mut fresh = sc.clone();
        fresh.apply(std::slice::from_ref(&op)).unwrap();
        let mut b = sim(sc.clone(), 1).branch(std::slice::from_ref(&op), Trace::Events).unwrap();
        while !b.is_finished() {
            b.step().unwrap();
            b.check_invariants().unwrap();
        }
        assert_eq!((served(&run(fresh, 1)), served(&b)), (want, want), "{op:?}");
    }
    let missing = |op| sim(sc.clone(), 1).branch(&[op], Trace::None).err().unwrap().code;
    for op in [
        PatchOp::RemoveVehicle { id: "ghost".into() },
        PatchOp::RemoveCrew { id: "ghost".into() },
        PatchOp::RemoveProvider { id: "ghost".into() },
        PatchOp::RemoveDisruption { id: "ghost".into() },
    ] {
        assert_eq!(missing(op), lco_core::ErrorCode::NotFound);
    }
}

/// a van taken away while people are aboard must not lose them
#[test]
fn removing_a_van_mid_trip_keeps_every_rider_accounted_for() {
    for at in [100, 250, 300, 400, 500, 610, 700] {
        let mut s = sim(scenario("shared-vans.toml"), 1);
        while s.now_ms() < at * 1000 {
            s.step().unwrap();
        }
        let mut b = s.branch(&[PatchOp::RemoveVehicle { id: "van-1".into() }], Trace::Events).unwrap();
        while !b.is_finished() {
            b.step().unwrap();
            b.check_invariants().unwrap();
        }
        let r = b.summary();
        assert_eq!(r.persons.total, 12);
        assert!((6..=8).contains(&r.persons.accepted_by_deadline), "at {at}: {r:?}");
        assert_eq!(r.persons.accepted + r.unresolved.values().sum::<u32>(), 12, "at {at}");
    }
}
