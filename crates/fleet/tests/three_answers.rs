//! a limit on the search must never turn "not found" into "impossible" or lose a good schedule

use lco_core::scenario::SeatLayout;
use lco_fleet::conflict::*;
use lco_fleet::exact::{solve_exact, upper_bound};
use lco_fleet::*;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const MIN: i64 = 60;
const DAY: i64 = 86_400;

#[derive(serde::Deserialize)]
struct Frozen {
    vans: usize,
    problem: FleetProblem,
    witness: Schedule,
    old_search_served: u32,
}
fn frozen() -> Vec<Frozen> {
    serde_json::from_str(include_str!("data/studio-fleet-before-repair.json")).unwrap()
}

/// one site per entry of riders with that many wheelchair users
/// four minutes between any two sites and vans carry two
fn town(vans: usize, crews: usize, riders: &[usize], deadline: i64) -> FleetProblem {
    let n = riders.len() + 2;
    let leg = |i: usize, j: usize| Some(if i == j { 0 } else { 4 * MIN });
    FleetProblem {
        sites: (0..n)
            .map(|i| {
                if i == 0 {
                    "depot".into()
                } else if i == n - 1 {
                    "shelter".into()
                } else {
                    format!("site-{i}")
                }
            })
            .collect(),
        travel: (0..n).map(|i| (0..n).map(|j| leg(i, j)).collect()).collect(),
        other_travel: vec![],
        vehicles: (0..vans)
            .map(|i| FVehicle {
                id: format!("V{i}"),
                provider: "P".into(),
                start: 0,
                depot: 0,
                free_at: 0,
                shift_end: DAY,
                layouts: vec![SeatLayout { seats: 0, wheelchairs: 2 }],
                qualification: String::new(),
                roads: 0,
            })
            .collect(),
        crews: (0..crews).map(|i| FCrew { id: format!("D{i}"), qualifications: vec![], start: 0, end: DAY }).collect(),
        requests: riders
            .iter()
            .enumerate()
            .flat_map(|(s, k)| {
                (0..*k).map(move |i| FRequest {
                    id: format!("r{}-{i}", s + 1),
                    need: [0, 0, 1],
                    pickup: s + 1,
                    dests: vec![0],
                    earliest: 0,
                    latest_board: DAY,
                    latest_arrival: deadline * MIN,
                    board: 2 * MIN,
                    unload: 2 * MIN,
                    providers: None,
                })
            })
            .collect(),
        dests: vec![FDest { id: "S".into(), site: n - 1, capacity: [None; 3], open: vec![], bays: None }],
        single_pickup: true,
        return_to_depot: false,
    }
}
fn valid(p: &FleetProblem, r: &ExactResult) {
    verify_schedule(p, &r.schedule).unwrap();
    assert!(r.schedule.persons_served <= r.upper_bound && r.upper_bound <= p.people());
    match &r.answer {
        Answer::Feasible => assert_eq!(r.schedule.persons_served, p.people()),
        Answer::Infeasible { best, at_most, required, .. } => {
            assert_eq!((*best, *required), (r.schedule.persons_served, p.people()));
            assert!(best <= at_most && at_most < required);
        }
        Answer::Unknown { best_found, .. } => assert_eq!((*best_found, r.upper_bound), (r.schedule.persons_served, p.people())),
    }
}

#[test]
fn more_vans_no_longer_leave_the_old_answer_in_place() {
    let seen: Vec<_> = frozen().iter().map(|f| (f.vans, f.old_search_served, f.witness.persons_served)).collect();
    assert_eq!(seen, [(4, 12, 12), (8, 21, 24), (10, 21, 30), (12, 21, 36)]);

    let mut before = 0;
    for f in frozen() {
        verify_schedule(&f.problem, &f.witness).unwrap();
        for states in [0, 1, 300_000] {
            let r = settle(&f.problem, &[], states, &mut Budget::new(states));
            valid(&f.problem, &r);
            assert!(r.schedule.persons_served >= f.witness.persons_served, "{} vans, {states} states", f.vans);
        }
        let r = settle(&f.problem, &[], 300_000, &mut Budget::new(300_000));
        // every van has time for one trip so the number of riders is settled and not just found
        assert_eq!((r.upper_bound, r.schedule.served.len()), (r.schedule.persons_served, f.vans), "{:?}", r.answer);
        assert!(matches!(r.answer, Answer::Infeasible { .. }));
        assert!(r.schedule.persons_served >= before);
        before = r.schedule.persons_served;
    }
}
#[test]
fn unused_resources_never_cost_a_rider() {
    let f = frozen();
    for (less, more) in f.iter().zip(&f[1..]) {
        // the smaller fleet's schedule holds for the larger fleet and is kept if nothing beats it
        let r = settle(&more.problem, &[&less.witness], 0, &mut Budget::new(0));
        valid(&more.problem, &r);
        assert!(r.schedule.persons_served >= less.witness.persons_served);
    }
    let served = |vans, crews| {
        let p = town(vans, crews, &[3, 2, 4], 16);
        let r = settle(&p, &[], 0, &mut Budget::new(0));
        valid(&p, &r);
        r.schedule.persons_served
    };
    for k in 1..8 {
        assert!(served(k + 1, k + 1) >= served(k, k) && served(k + 1, k) >= served(k, k) && served(k, k + 1) >= served(k, k), "{k}");
    }
}
#[test]
fn no_budget_is_never_reported_as_impossible() {
    for (vans, crews, deadline) in [(1, 1, 60), (2, 2, 30), (3, 3, 40), (3, 2, 24), (0, 0, 60), (2, 0, 60)] {
        let p = town(vans, crews, &[3, 2, 4], deadline);
        let truth = solve_exact(&p, 5_000_000);
        valid(&p, &truth);
        assert_eq!(truth.proof, Proof::Exhausted);
        for states in [0, 1, 2, 10, 100, 1_000] {
            for r in [solve_exact(&p, states), settle(&p, &[], states, &mut Budget::new(states))] {
                valid(&p, &r);
                // whatever it claims must agree with the truth
                assert!(r.schedule.persons_served <= truth.schedule.persons_served);
                assert!(r.upper_bound >= truth.schedule.persons_served);
            }
        }
    }
}
#[test]
fn the_bound_is_never_below_what_can_be_done() {
    for vans in 1..4 {
        for deadline in [10, 12, 15, 24, 33, 60] {
            for capacity in [None, Some(3), Some(100)] {
                let mut p = town(vans, vans, &[3, 1, 2], deadline);
                p.dests[0].capacity[2] = capacity;
                let best = solve_exact(&p, 5_000_000);
                assert_eq!(best.proof, Proof::Exhausted);
                assert!(upper_bound(&p, &mut Budget::new(1_000_000)) >= best.schedule.persons_served, "{vans} {deadline}");
                assert!(upper_bound(&p, &mut Budget::new(0)) >= best.schedule.persons_served);
            }
        }
    }
}
#[test]
fn equal_scores_always_give_the_same_schedule() {
    let p = town(3, 3, &[4, 4, 4], 24);
    let r = solve_exact(&p, 2_000_000);
    assert_eq!(r, solve_exact(&p, 2_000_000));
    // the same schedule under other names is as good but not better
    // so a valid plan already in use is kept as it is
    let mut other = r.schedule.clone();
    other.trips.iter_mut().for_each(|t| t.vehicle = format!("V{}", 2 - t.vehicle[1..].parse::<u32>().unwrap()));
    other = p.schedule(other.trips);
    verify_schedule(&p, &other).unwrap();
    assert_eq!(settle(&p, &[&other], 0, &mut Budget::new(0)).schedule, other);
}
#[test]
fn a_suggested_schedule_is_checked_first() {
    let p = town(2, 2, &[4, 4], 15);
    let good = solve_exact(&p, 1_000_000).schedule;
    let mut early = good.clone();
    early.trips[0].stops[0].arrive_s -= 60;
    let mut twice = good.clone();
    twice.trips.push(good.trips[0].clone());
    let mut other_van = good.clone();
    other_van.trips[0].vehicle = "V9".into();
    let mut braggart = good.clone();
    braggart.persons_served = 8;
    for bad in [&early, &twice, &other_van, &braggart] {
        let r = settle(&p, &[bad], 0, &mut Budget::new(0));
        valid(&p, &r);
        assert_eq!(r.schedule.persons_served, 4);
    }
    // one driver cannot be in two vans at once
    let q = town(2, 1, &[4, 4], 15);
    let r = settle(&q, &[&good], 0, &mut Budget::new(0));
    valid(&q, &r);
    assert_eq!(r.schedule.persons_served, 2);
}

fn effort<'a>(each: u64, total: u64, cancel: &'a AtomicBool) -> Effort<'a> {
    Effort { each, total, cancel, progress: &|_, _| {} }
}
/// three sites whose loads do not divide evenly
/// so neither the bound nor a construction settles it
fn hard(riders: &[usize]) -> FleetProblem {
    let mut p = town(3, 3, riders, 34);
    for (i, r) in p.requests.iter_mut().enumerate() {
        r.latest_arrival = (20 + (i as i64 * 7) % 17) * MIN;
        r.earliest = (i as i64 * 5 % 11) * MIN;
    }
    p
}
#[test]
fn a_plan_left_undecided_on_its_own_is_not_called_a_failure() {
    let p = town(3, 3, &[13, 2, 2], 24);
    let off = AtomicBool::new(false);
    let quick = analyse_with(&p, None, effort(1, 20, &off));
    assert!(!quick.unknown_alone.is_empty(), "{:?}", quick.subsets);
    assert!(quick.conflict.is_none());
    let full = analyse_with(&p, None, effort(3_000_000, 60_000_000, &off));
    assert_eq!((full.infeasible_alone.as_slice(), full.unknown_alone.len()), (&["site-1".to_string()][..], 0));
    for s in &quick.infeasible_alone {
        assert!(full.infeasible_alone.contains(s), "{s} was called a failure without proof");
    }
}
#[test]
fn undecided_removals_and_repairs_say_so() {
    let p = hard(&[5, 5, 5]);
    let off = AtomicBool::new(false);
    for total in [0, 50, 2_000, 200_000] {
        let r = analyse_with(&p, None, effort(total, total, &off));
        for x in &r.repairs {
            assert_eq!(x.proven, x.resolves || x.at_most < p.people());
            assert_eq!(x.schedule.is_some(), x.resolves);
        }
        if let Some(c) = &r.conflict {
            assert!(!c.deletion_minimal || c.minimality_unknown.is_empty());
        }
        assert!(r.nodes <= total + 1_000, "{} states for a limit of {total}", r.nodes);
    }
}
#[test]
fn every_resolving_repair_carries_a_schedule_that_holds() {
    let p = town(4, 4, &[4, 4, 4], 15);
    let r = analyse(&p, None, 300_000);
    let i = r.smallest_repair.unwrap() as usize;
    let fix = &r.repairs[i];
    assert_eq!((fix.cause, fix.added, fix.least, fix.like.as_deref()), (Cause::Fleet, 2, true, Some("V0")));
    let mut q = p.clone();
    for k in 1..=2 {
        q.vehicles.push(FVehicle { id: format!("V0+{k}"), ..p.vehicles[0].clone() });
        q.crews.push(FCrew { id: format!("D0+{k}"), qualifications: vec![String::new()], start: 0, end: DAY });
    }
    verify_schedule(&q, fix.schedule.as_ref().unwrap()).unwrap();
    assert_eq!(fix.schedule.as_ref().unwrap().persons_served, 12);

    let drivers = r.repairs.iter().find(|x| x.cause == Cause::Driver).unwrap();
    assert!(!drivers.resolves && drivers.proven);
    assert_eq!((drivers.persons_served, drivers.at_most), (8, 8));
}
#[test]
fn a_shared_destination_and_a_blocked_approach_are_told_apart_from_the_fleet() {
    let mut p = town(9, 9, &[4, 4, 4], 15);
    p.dests[0].capacity[2] = Some(9);
    let r = analyse(&p, None, 300_000);
    let c = r.conflict.unwrap();
    assert_eq!((c.primary_cause, c.available, c.at_most), (Some(Cause::Destination), 9, 9));
    assert_eq!(r.smallest_repair, None);

    // nobody can drive in to the second site so it provably fails alone
    // that means no conflict and no number of vans mends it
    let mut p = town(9, 9, &[4, 4, 4], 15);
    (0..5).filter(|i| *i != 2).for_each(|i| p.travel[i][2] = None);
    let r = analyse(&p, None, 300_000);
    assert_eq!(r.infeasible_alone, ["site-2"]);
    assert!(r.conflict.is_none() && r.unknown_alone.is_empty());
    assert!(r.repairs.iter().all(|x| !x.resolves && x.proven));
    assert_eq!(r.joint_schedule.persons_served, 8);
}
#[test]
fn different_roads_for_single_plans_are_reported() {
    let mut p = town(9, 9, &[4, 4, 4], 15);
    let alone = Roads { travel: p.travel.clone(), other_travel: vec![] };
    (1..4).for_each(|s| p.travel[s][4] = Some(8 * MIN));
    let off = AtomicBool::new(false);
    let r = analyse_with(&p, Some(&alone), effort(300_000, 6_000_000, &off));
    assert!(!r.same_travel);
    let c = r.conflict.unwrap();
    assert_eq!(c.primary_cause, Some(Cause::Route));
    assert!(analyse(&p, Some(&p.travel), 300_000).same_travel);
}
#[test]
fn cancelling_stops_soon_and_keeps_what_was_found() {
    let p = hard(&[5, 5, 5]);
    let cancel = AtomicBool::new(false);
    let asked = AtomicU32::new(0);
    let tell = |_, _| {
        if asked.fetch_add(1, Ordering::Relaxed) == 1 {
            cancel.store(true, Ordering::Relaxed);
        }
    };
    let t = std::time::Instant::now();
    let r = analyse_with(&p, None, Effort { each: u64::MAX, total: u64::MAX, cancel: &cancel, progress: &tell });
    assert!(t.elapsed().as_secs() < 30);
    verify_schedule(&p, &r.joint_schedule).unwrap();
    assert!(matches!(r.joint_answer, Answer::Unknown { .. }) || r.joint_proof == Proof::BoundMet);
}
