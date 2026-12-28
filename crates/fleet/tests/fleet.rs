//! T09 is resources and T10 is conflicts plus exact search
use lco_core::scenario::SeatLayout;
use lco_fleet::calendar::*;
use lco_fleet::conflict::*;
use lco_fleet::exact::*;
use lco_fleet::*;
use proptest::prelude::*;

const LIMIT: u64 = 2_000_000;
const DAY: i64 = 86_400;
const MIN: i64 = 60;

fn van(id: &str, start: usize, layouts: Vec<SeatLayout>) -> FVehicle {
    FVehicle {
        id: id.into(),
        provider: "P".into(),
        start,
        depot: start,
        free_at: 0,
        shift_end: DAY,
        layouts,
        qualification: String::new(),
        roads: 0,
    }
}
fn crew(id: &str) -> FCrew {
    FCrew { id: id.into(), qualifications: vec![], start: 0, end: DAY }
}
fn req(id: &str, pickup: usize, need: [u32; 3], deadline: i64) -> FRequest {
    FRequest {
        id: id.into(),
        need,
        pickup,
        dests: vec![0],
        earliest: 0,
        latest_board: DAY,
        latest_arrival: deadline,
        board: 2 * MIN,
        unload: 2 * MIN,
        providers: None,
    }
}
fn dest(id: &str, site: usize) -> FDest {
    FDest { id: id.into(), site, capacity: [None; 3], open: vec![], bays: None }
}
fn seats(s: u32, w: u32) -> SeatLayout {
    SeatLayout { seats: s, wheelchairs: w }
}

/// depot then A B C then hospital with four minutes between any two
fn flagship(vans: usize, crews: usize, deadline_min: i64) -> FleetProblem {
    let n = 5;
    let travel = (0..n).map(|i| (0..n).map(|j| Some(if i == j { 0 } else { 4 * MIN })).collect()).collect();
    FleetProblem {
        sites: ["DEPOT", "A", "B", "C", "HOSPITAL"].map(String::from).to_vec(),
        travel,
        other_travel: vec![],
        vehicles: (0..vans).map(|i| van(&format!("V{i}"), 0, wheelchair_van(2))).collect(),
        crews: (0..crews).map(|i| crew(&format!("D{i}"))).collect(),
        requests: (1..4)
            .flat_map(|s| (0..4).map(move |k| req(&format!("{}{k}", ["", "A", "B", "C"][s]), s, [0, 0, 1], deadline_min * MIN)))
            .collect(),
        dests: vec![FDest { capacity: [Some(0), Some(0), Some(12)], ..dest("H", 4) }],
        single_pickup: true,
        return_to_depot: false,
    }
}
fn only(p: &FleetProblem, sites: &[usize]) -> u32 {
    let q = p.restrict(|r| sites.contains(&r.pickup));
    let r = solve_exact(&q, LIMIT);
    assert!(!matches!(r.answer, Answer::Unknown { .. }));
    verify_schedule(&q, &r.schedule).unwrap();
    r.schedule.persons_served
}
fn best(p: &FleetProblem) -> u32 {
    let r = solve_exact(p, LIMIT);
    assert!(!matches!(r.answer, Answer::Unknown { .. }), "{:?}", r.answer);
    verify_schedule(p, &r.schedule).unwrap();
    r.schedule.persons_served
}
fn single() -> FleetProblem {
    let mut p = flagship(1, 1, 60);
    p.requests = vec![req("R", 1, [1, 0, 0], 60 * MIN)];
    p.vehicles[0].layouts = vec![seats(4, 0)];
    p.dests[0].capacity = [None; 3];
    p
}

#[test]
fn t09_01_zero_fleet_serves_nobody() {
    assert_eq!(best(&flagship(0, 4, 15)), 0);
}
#[test]
fn t09_02_absent_driver_immobilises_van() {
    assert_eq!(best(&FleetProblem { crews: vec![], ..single() }), 0);
    assert_eq!(earliest_deadline(&FleetProblem { crews: vec![], ..single() }).persons_served, 0);
}
#[test]
fn t09_03_wrong_qualification_rejected() {
    let mut p = single();
    p.vehicles[0].qualification = "wheelchair_lift".into();
    assert_eq!(best(&p), 0);
    let s = solve_exact(&single(), LIMIT).schedule;
    assert!(verify_schedule(&p, &s).unwrap_err().message.contains("not qualified"));
    p.crews[0].qualifications.push("wheelchair_lift".into());
    assert_eq!(best(&p), 1);
}
#[test]
fn t09_04_shift_ending_before_unloading_rejected() {
    let mut p = single();
    p.crews[0].end = 12 * MIN - 1;
    assert_eq!(best(&p), 0);
    p.crews[0].end = 12 * MIN;
    assert_eq!(best(&p), 1);
}
#[test]
fn t09_05_ordinary_seat_cannot_take_wheelchair() {
    let mut p = single();
    p.requests[0].need = [0, 0, 1];
    assert_eq!(best(&p), 0);
}
#[test]
fn t09_06_convertible_layout_loses_seats() {
    // six seats or two seats and one wheelchair position but never six plus one
    let mut p = single();
    p.vehicles[0].layouts = vec![seats(6, 0), seats(2, 1)];
    p.requests = vec![req("W", 1, [0, 0, 1], 15 * MIN)];
    p.requests.extend((0..4).map(|i| req(&format!("S{i}"), 1, [1, 0, 0], 15 * MIN)));
    assert_eq!(best(&p), 4, "four seated beats one wheelchair plus two seated");
    p.requests.truncate(3);
    let r = solve_exact(&p, LIMIT);
    assert_eq!((r.schedule.persons_served, r.schedule.trips[0].layout), (3, 1));
}
#[test]
fn t09_07_caregiver_consumes_capacity() {
    let mut p = single();
    p.vehicles[0].layouts = vec![seats(0, 1)];
    p.requests[0].need = [1, 0, 1];
    assert_eq!(best(&p), 0);
    p.vehicles[0].layouts = vec![seats(1, 1)];
    assert_eq!(best(&p), 2);
}
#[test]
fn t09_08_inseparable_oversized_party_rejected() {
    let mut p = single();
    p.requests[0].need = [5, 0, 0];
    assert_eq!(best(&p), 0);
    assert_eq!(regret_insertion(&p).unserved, ["R"]);
}
#[test]
fn t09_09_partial_load_is_legal() {
    assert_eq!(best(&single()), 1);
}
#[test]
fn t09_10_vehicle_cannot_depart_before_availability() {
    let mut p = single();
    p.vehicles[0].free_at = 10 * MIN;
    let s = solve_exact(&p, LIMIT).schedule;
    assert_eq!(s.trips[0].depart_s, 10 * MIN);
    let mut early = s;
    early.trips[0].depart_s = 0;
    assert!(verify_schedule(&p, &early).is_err());
}

fn use_of(r: Resource, start: i64, end: i64) -> Claim {
    Claim::Use { resource: r, start, end }
}
#[test]
fn t09_11_simultaneous_reservations_forbidden() {
    let mut c = Calendar::default();
    let v = || Resource::Vehicle("V".into());
    c.book(1, &[use_of(v(), 0, 10)]).unwrap();
    assert!(c.book(2, &[use_of(v(), 9, 12)]).is_err());
}
#[test]
fn unloading_may_end_exactly_when_the_door_closes() {
    let mut p = flagship(1, 1, 15);
    p.dests[0].open = vec![[600, 720]];
    assert_eq!(p.open_start(0, 0, 120), Some(600));
    assert_eq!(p.open_start(0, 600, 121), None);
    assert_eq!(p.open_start(0, 601, 120), None);
}
#[test]
fn t09_12_touching_half_open_reservations_allowed() {
    let mut c = Calendar::default();
    let v = || Resource::Vehicle("V".into());
    c.book(1, &[use_of(v(), 0, 10)]).unwrap();
    c.book(2, &[use_of(v(), 10, 12)]).unwrap();
}
#[test]
fn t09_13_staff_double_booking_rejected() {
    let mut c = Calendar::default();
    let d = || Resource::Crew("D".into());
    c.book(1, &[use_of(Resource::Vehicle("V1".into()), 0, 10), use_of(d(), 0, 10)]).unwrap();
    assert!(c.book(2, &[use_of(Resource::Vehicle("V2".into()), 5, 9), use_of(d(), 5, 9)]).is_err());
    let p = FleetProblem { crews: vec![crew("D0"), crew("D1")], ..flagship(2, 2, 15) };
    let mut s = solve_exact(&p, LIMIT).schedule;
    verify_schedule(&p, &s).unwrap();
    s.trips.iter_mut().for_each(|t| t.crew = "D0".into());
    assert!(verify_schedule(&p, &s).unwrap_err().message.contains("two vehicles at once"));
}
#[test]
fn t09_14_one_loading_bay_serialises_visits() {
    let mut p = flagship(2, 2, 60);
    p.requests.retain(|r| ["A0", "B0"].contains(&r.id.as_str()));
    let ends = |p: &FleetProblem| {
        let s = solve_exact(p, LIMIT).schedule;
        verify_schedule(p, &s).unwrap();
        let mut e: Vec<i64> = s.trips.iter().map(|t| t.stops.last().unwrap().end_s / MIN).collect();
        e.sort_unstable();
        e
    };
    assert_eq!(ends(&p), [12, 12]);
    p.dests[0].bays = Some(1);
    assert_eq!(ends(&p), [12, 14]);
}
#[test]
fn t09_15_depot_closure_blocks_departure() {
    let mut p = single();
    p.travel[0] = vec![Some(0), None, None, None, None];
    assert_eq!(best(&p), 0);
}
#[test]
fn t09_16_return_deadhead_included() {
    let mut p = single();
    p.return_to_depot = true;
    p.vehicles[0].shift_end = 15 * MIN;
    assert_eq!(best(&p), 0);
    p.vehicles[0].shift_end = 16 * MIN;
    assert_eq!(best(&p), 1);
}
#[test]
fn t09_17_second_trip_at_exact_deadline_accepted() {
    let p = flagship(1, 1, 24).restrict(|r| r.pickup == 1);
    assert_eq!(best(&p), 4);
}
#[test]
fn t09_18_one_second_late_fails() {
    let mut p = flagship(1, 1, 24).restrict(|r| r.pickup == 1);
    p.requests.iter_mut().for_each(|r| r.latest_arrival -= 1);
    assert_eq!(best(&p), 2);
}
#[test]
fn t09_19_incompatible_destination_type_rejected() {
    let mut p = single();
    p.dests[0].capacity = [Some(0), Some(9), Some(9)];
    assert_eq!(best(&p), 0);
}
#[test]
fn t09_20_last_bed_reserved_once() {
    let mut p = flagship(2, 2, 60);
    p.dests[0].capacity[2] = Some(1);
    assert_eq!(best(&p), 1);
    let bed = || Resource::Place("H".into(), 2);
    let mut c = Calendar::default();
    c.set_limit(bed(), 1);
    c.book(1, &[Claim::Take { resource: bed(), count: 1 }]).unwrap();
    assert!(c.book(2, &[Claim::Take { resource: bed(), count: 1 }]).is_err());
}
#[test]
fn t09_21_failed_booking_rolls_back_everything() {
    let mut c = Calendar::default();
    c.set_limit(Resource::Place("H".into(), 0), 0);
    let before = c.clone();
    let claims = [
        use_of(Resource::Vehicle("V".into()), 0, 5),
        use_of(Resource::Crew("D".into()), 0, 5),
        Claim::Take { resource: Resource::Place("H".into(), 0), count: 1 },
    ];
    assert!(c.book(1, &claims).is_err());
    assert!(c.is_free(&Resource::Vehicle("V".into()), 0, 5));
    assert_eq!(c, before);
}
#[test]
fn t09_22_cancellation_releases_future_slots() {
    let mut c = Calendar::default();
    let v = || Resource::Vehicle("V".into());
    c.book(1, &[use_of(v(), 0, 100)]).unwrap();
    c.cancel(1, 40);
    assert!(!c.is_free(&v(), 30, 50), "time already used stays used");
    c.book(2, &[use_of(v(), 40, 100)]).unwrap();
}

#[test]
fn t10_03_a_alone_serves_4() {
    assert_eq!(only(&flagship(4, 4, 15), &[1]), 4);
}
#[test]
fn t10_04_b_alone_serves_4() {
    assert_eq!(only(&flagship(4, 4, 15), &[2]), 4);
}
#[test]
fn t10_05_c_alone_serves_4() {
    assert_eq!(only(&flagship(4, 4, 15), &[3]), 4);
}
#[test]
fn t10_06_ab_serves_8() {
    assert_eq!(only(&flagship(4, 4, 15), &[1, 2]), 8);
}
#[test]
fn t10_07_ac_serves_8() {
    assert_eq!(only(&flagship(4, 4, 15), &[1, 3]), 8);
}
#[test]
fn t10_08_bc_serves_8() {
    assert_eq!(only(&flagship(4, 4, 15), &[2, 3]), 8);
}
#[test]
fn t10_09_abc_serves_8_of_12() {
    let p = flagship(4, 4, 15);
    let r = solve_exact(&p, LIMIT);
    assert!(matches!(r.answer, Answer::Infeasible { best: 8, required: 12, .. }), "{:?}", r.answer);
    assert_eq!(r.schedule.unserved.len(), 4);
    let c = counting_bound(&p).unwrap();
    assert_eq!((c.staffed_vehicles, c.places_per_trip, c.trips_per_vehicle, c.upper_bound), (4, 2, 1, 8));
}
#[test]
fn t10_10_first_unloading_at_12() {
    let s = solve_exact(&flagship(4, 4, 15), LIMIT).schedule;
    assert!(s.trips.iter().all(|t| t.stops.last().unwrap().end_s == 12 * MIN));
}
#[test]
fn t10_11_second_unloading_at_24() {
    let p = flagship(1, 1, 60).restrict(|r| r.pickup == 1);
    let s = solve_exact(&p, LIMIT).schedule;
    let e: Vec<i64> = s.trips.iter().map(|t| t.stops.last().unwrap().end_s / MIN).collect();
    assert_eq!(e, [12, 24]);
}
#[test]
fn t10_12_fifteen_minutes_excludes_a_second_trip() {
    let s = solve_exact(&flagship(4, 4, 15), LIMIT).schedule;
    let mut v: Vec<_> = s.trips.iter().map(|t| &t.vehicle).collect();
    v.dedup();
    assert_eq!((s.trips.len(), v.len()), (4, 4));
}
#[test]
fn t10_13_one_extra_staffed_van_serves_10() {
    assert_eq!(best(&flagship(5, 5, 15)), 10);
}
#[test]
fn t10_14_two_extra_staffed_vans_serve_12() {
    assert_eq!(best(&flagship(6, 6, 15)), 12);
}
#[test]
fn t10_15_two_extra_unstaffed_vans_serve_8() {
    assert_eq!(best(&flagship(6, 4, 15)), 8);
}
#[test]
fn t10_16_deadline_24_serves_12() {
    assert_eq!(best(&flagship(4, 4, 24)), 12);
}
#[test]
fn t10_17_removing_any_site_clears_conflict() {
    let r = analyse(&flagship(4, 4, 15), None, LIMIT);
    let c = r.conflict.unwrap();
    assert_eq!(c.facilities, ["A", "B", "C"]);
    assert!(c.deletion_minimal && c.globally_smallest);
    assert_eq!((c.requested, c.available, c.unresolved_ids.len()), (12, 8, 4));
    assert_eq!(c.primary_cause, Some(Cause::Fleet));
    let fix = c.repairs.iter().find(|x| x.resolves).unwrap();
    assert_eq!((fix.cause, fix.added, fix.persons_served), (Cause::Fleet, 2, 12));
    assert_eq!(r.subsets.len(), 7);
}
#[test]
fn t10_18_shared_destination_conflict_identified() {
    let mut p = flagship(8, 8, 15);
    p.dests[0].capacity[2] = Some(9);
    let c = analyse(&p, None, LIMIT).conflict.unwrap();
    assert_eq!(c.primary_cause, Some(Cause::Destination));
    assert!(c.repairs.iter().filter(|x| x.cause == Cause::Fleet).all(|x| !x.resolves));
}
#[test]
fn t10_19_shared_driver_conflict_identified() {
    let c = analyse(&flagship(6, 4, 15), None, LIMIT).conflict.unwrap();
    assert_eq!(c.primary_cause, Some(Cause::Driver));
    assert_eq!(c.repairs.iter().find(|x| x.resolves).unwrap().added, 2);
}
#[test]
fn t10_20_route_conflict_distinguished_from_fleet() {
    // vehicles are plentiful but joint traffic adds four minutes to every approach
    let mut p = flagship(8, 8, 15);
    let alone = p.travel.clone();
    for s in 1..4 {
        p.travel[s][4] = Some(8 * MIN);
    }
    let c = analyse(&p, Some(&alone), LIMIT).conflict.unwrap();
    assert_eq!(c.primary_cause, Some(Cause::Route));
    assert!(c.repairs.iter().filter(|x| x.cause == Cause::Fleet).all(|x| !x.resolves));
}
#[test]
fn t10_21_exhausted_search_returns_unknown() {
    // at most 8 of 12 can be served
    // three states show neither that nor a way to serve them all
    let p = flagship(4, 4, 15);
    let r = solve_exact(&p, 3);
    assert!(matches!(r.answer, Answer::Unknown { .. }), "{:?}", r.answer);
    assert_eq!((r.proof, r.upper_bound), (Proof::Open, p.people()));
    verify_schedule(&p, &r.schedule).unwrap();
    assert!(analyse(&flagship(4, 4, 15), None, 3).conflict.is_none());
    // a complete schedule is proof however small the budget
    assert_eq!(solve_exact(&flagship(4, 4, 24), 3).answer, Answer::Feasible);
}

fn greedy_trap() -> FleetProblem {
    let mut p = flagship(1, 1, 60);
    p.vehicles[0].layouts = vec![seats(2, 0)];
    p.dests[0].capacity = [None; 3];
    p.requests = vec![req("early", 1, [1, 0, 0], 13 * MIN), req("p1", 2, [2, 0, 0], 14 * MIN)];
    p
}
#[test]
fn t10_22_heuristic_miss_never_proves_infeasibility() {
    let p = greedy_trap();
    let (h, x) = (earliest_deadline(&p), solve_exact(&p, LIMIT));
    assert_eq!((h.persons_served, x.schedule.persons_served), (1, 2), "greedy must lose here");
    // a Schedule carries served and unserved ids
    // only Answer can claim infeasibility
    assert!(matches!(x.answer, Answer::Infeasible { .. }));
    assert_eq!(improve(&p, 50, 1).persons_served, 2);
}
#[test]
fn t10_23_tampered_overlapping_witness_rejected() {
    let p = flagship(4, 4, 24);
    let s = solve_exact(&p, LIMIT).schedule;
    let i = (1..s.trips.len()).find(|i| s.trips[..*i].iter().any(|t| t.vehicle == s.trips[*i].vehicle)).unwrap();
    type Edit = Box<dyn Fn(&mut Schedule)>;
    let edits: Vec<Edit> = vec![
        Box::new(move |s| s.trips[i].depart_s -= 60),
        Box::new(|s| s.trips[0].stops[0].arrive_s -= 1),
        Box::new(|s| s.trips[0].stops[1].end_s -= 1),
        Box::new(|s| {
            let r = s.trips[1].stops[0].requests[0].clone();
            s.trips[0].stops[0].requests.push(r);
        }),
        Box::new(|s| s.persons_served += 1),
        Box::new(|s| {
            s.unserved.push("ghost".into());
        }),
    ];
    for (k, e) in edits.iter().enumerate() {
        let mut m = s.clone();
        e(&mut m);
        assert!(verify_schedule(&p, &m).is_err(), "edit {k} accepted");
    }
}
#[test]
fn t10_24_exact_objective_dominates_heuristic() {
    for p in [flagship(4, 4, 15), flagship(4, 4, 24), greedy_trap(), flagship(3, 2, 40)] {
        let x = solve_exact(&p, LIMIT).schedule.persons_served;
        for s in [earliest_deadline(&p), regret_insertion(&p), improve(&p, 30, 3)] {
            verify_schedule(&p, &s).unwrap();
            assert!(s.persons_served <= x);
        }
    }
}

/// independent oracle that assigns each request to a van or skips it
/// it orders each van's requests and cuts the order into trips and chooses destinations
/// everything is timed naively on a minute grid
fn oracle(p: &FleetProblem) -> u32 {
    fn best_for_van(p: &FleetProblem, v: usize, set: &[usize]) -> bool {
        // can van v serve exactly set
        // tries permutations times trip breaks times destinations
        fn rec(p: &FleetProblem, v: usize, left: Vec<usize>, site: usize, t: i64) -> bool {
            if left.is_empty() {
                return true;
            }
            let n = left.len();
            for m in 1u32..1 << n {
                let g: Vec<usize> = (0..n).filter(|i| m >> i & 1 == 1).map(|i| left[i]).collect();
                let s0 = p.requests[g[0]].pickup;
                if g.iter().any(|r| p.requests[*r].pickup != s0) {
                    continue;
                }
                let (seats, wc) =
                    g.iter().fold((0, 0), |a, r| (a.0 + p.requests[*r].need[0] + p.requests[*r].need[1], a.1 + p.requests[*r].need[2]));
                if !p.vehicles[v].layouts.iter().any(|l| l.seats >= seats && l.wheelchairs >= wc) {
                    continue;
                }
                let Some(x) = p.travel[site][s0] else { continue };
                let start = g.iter().map(|r| p.requests[*r].earliest).fold(t + x, i64::max);
                let mid = start + g.iter().map(|r| p.requests[*r].board).max().unwrap();
                for d in 0..p.dests.len() {
                    if g.iter().any(|r| !p.requests[*r].dests.contains(&d)) {
                        continue;
                    }
                    let Some(y) = p.travel[s0][p.dests[d].site] else { continue };
                    let end = mid + y + g.iter().map(|r| p.requests[*r].unload).max().unwrap();
                    if end > p.vehicles[v].shift_end || g.iter().any(|r| end > p.requests[*r].latest_arrival) {
                        continue;
                    }
                    let rest = left.iter().copied().filter(|r| !g.contains(r)).collect();
                    if rec(p, v, rest, p.dests[d].site, end) {
                        return true;
                    }
                }
            }
            false
        }
        rec(p, v, set.to_vec(), p.vehicles[v].start, p.vehicles[v].free_at)
    }
    let (nv, nr, nc) = (p.vehicles.len(), p.requests.len(), p.crews.len());
    let mut best = 0;
    for a in 0..(nc + 1).pow(nv as u32) {
        let pick: Vec<usize> = (0..nv).map(|v| a / (nc + 1).pow(v as u32) % (nc + 1)).collect();
        if (0..nv).any(|v| pick[v] < nc && (pick[..v].contains(&pick[v]) || !p.qualified(v, pick[v]))) {
            continue;
        }
        let mut q = p.clone();
        for v in 0..nv {
            if let Some(c) = p.crews.get(pick[v]) {
                q.vehicles[v].free_at = q.vehicles[v].free_at.max(c.start);
                q.vehicles[v].shift_end = q.vehicles[v].shift_end.min(c.end);
            }
        }
        let mut known = std::collections::HashMap::new();
        for code in 0..(nv + 1).pow(nr as u32) {
            let mut sets = vec![vec![]; nv];
            let (mut c, mut people) = (code, 0);
            for r in 0..nr {
                let v = c % (nv + 1);
                c /= nv + 1;
                if v < nv {
                    sets[v].push(r);
                    people += p.requests[r].people();
                }
            }
            let mut can = |v: usize| {
                sets[v].is_empty() || pick[v] < nc && *known.entry((v, sets[v].clone())).or_insert_with(|| best_for_van(&q, v, &sets[v]))
            };
            if people > best && (0..nv).all(&mut can) {
                best = people;
            }
        }
    }
    best
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, ..ProptestConfig::default() })]
    /// at most 3 vans and 6 requests: exact search equals brute force and heuristics are feasible
    #[test]
    fn exact_matches_brute_force(
        coords in prop::collection::vec((0i64..10, 0i64..10), 6),
        vans in prop::collection::vec((0usize..2, 1u32..4, 0u32..2, 0i64..8), 1..4),
        drivers in prop::collection::vec((prop::bool::weighted(0.6), 0i64..12), 3),
        lift in prop::collection::vec(prop::bool::weighted(0.3), 3),
        reqs in prop::collection::vec((2usize..5, 0u32..2, 0u32..2, 0i64..10, 8i64..45, prop::bool::ANY), 1..7),
    ) {
        let n = 6;
        let travel = (0..n).map(|i| (0..n).map(|j| {
            Some(((coords[i].0 - coords[j].0).abs() + (coords[i].1 - coords[j].1).abs()) * MIN)
        }).collect()).collect();
        let p = FleetProblem {
            sites: (0..n).map(|i| format!("s{i}")).collect(),
            travel,
            other_travel: vec![],
            vehicles: vans.iter().enumerate().map(|(i, x)| FVehicle {
                free_at: x.3 / 4 * 4 * MIN,
                qualification: if lift[i] { "lift".into() } else { String::new() },
                ..van(&format!("V{i}"), x.0, vec![seats(x.1, x.2)])
            }).collect(),
            crews: drivers.iter().enumerate().map(|(i, d)| FCrew {
                qualifications: if d.0 { vec!["lift".into()] } else { vec![] },
                start: d.1 / 6 * 6 * MIN,
                ..crew(&format!("D{i}"))
            }).collect(),
            requests: reqs.iter().enumerate().map(|(i, x)| FRequest {
                earliest: x.3 * MIN,
                dests: if x.5 { vec![0, 1] } else { vec![0] },
                ..req(&format!("R{i}"), x.0, [x.1.max(1 - x.2), 0, x.2], x.4 * MIN)
            }).collect(),
            dests: vec![dest("H", 5), dest("K", 1)],
            single_pickup: true,
            return_to_depot: false,
        };
        let x = solve_exact(&p, LIMIT);
        let known = !matches!(x.answer, Answer::Unknown { .. });
        prop_assert!(known);
        verify_schedule(&p, &x.schedule).unwrap();
        prop_assert_eq!(x.schedule.persons_served, oracle(&p));
        for s in [earliest_deadline(&p), regret_insertion(&p)] {
            verify_schedule(&p, &s).unwrap();
            prop_assert!(s.persons_served <= x.schedule.persons_served);
        }
    }
}

#[test]
fn a_schedule_of_other_inputs_is_rejected() {
    let schedule = |p: &FleetProblem| solve_exact(p, LIMIT).schedule;
    let six = schedule(&flagship(6, 6, 15));
    let slow = schedule(&flagship(4, 4, 24));
    assert_eq!((six.persons_served, slow.persons_served), (12, 12));
    verify_schedule(&flagship(6, 6, 15), &six).unwrap();
    verify_schedule(&flagship(4, 4, 24), &slow).unwrap();
    for (what, p, s) in
        [("four vans", flagship(4, 6, 15), &six), ("four drivers", flagship(6, 4, 15), &six), ("15 minutes", flagship(4, 4, 15), &slow)]
    {
        assert!(verify_schedule(&p, s).is_err(), "{what}");
    }
}

/// the checker must refuse every kind of broken schedule and each for its own reason
#[test]
fn checker_rejects_each_kind_of_broken_schedule() {
    let good = single();
    let plan = solve_exact(&good, LIMIT).schedule;
    verify_schedule(&good, &plan).unwrap();
    type Break = fn(&mut FleetProblem, &mut Schedule);
    let cases: [(&str, Break); 14] = [
        ("before arrival", |_, s| s.trips[0].stops[0].start_s -= 1),
        ("outside its window", |p, _| p.requests[0].latest_board = 239),
        ("outside its window", |p, _| p.requests[0].earliest = 241),
        ("not contracted", |p, _| p.requests[0].providers = Some(vec!["other".into()])),
        ("ineligible destination", |p, _| p.requests[0].dests.clear()),
        ("without being aboard", |_, s| {
            s.trips[0].stops.remove(0);
        }),
        ("arrives late", |p, _| p.requests[0].latest_arrival = 719),
        ("over capacity", |p, _| p.vehicles[0].layouts = vec![seats(0, 4)]),
        ("is closed", |p, _| p.dests[0].open = vec![[0, 719]]),
        ("left aboard", |_, s| {
            s.trips[0].stops.pop();
        }),
        ("no route back", |p, _| {
            p.return_to_depot = true;
            p.travel[4][0] = None;
        }),
        ("off shift", |p, _| p.vehicles[0].shift_end = 719),
        ("loading bays", |p, _| p.dests[0].bays = Some(0)),
        ("more people than it has places", |p, _| p.dests[0].capacity = [Some(0), None, None]),
    ];
    for (why, change) in cases {
        let (mut p, mut s) = (good.clone(), plan.clone());
        change(&mut p, &mut s);
        let e = verify_schedule(&p, &s).expect_err(why).message;
        assert!(e.contains(why), "expected {why:?}, got {e:?}");
    }

    // the same limits met exactly
    let mut p = good.clone();
    p.requests[0].earliest = 240;
    p.requests[0].latest_board = 240;
    p.requests[0].latest_arrival = 720;
    p.vehicles[0].shift_end = 720;
    p.dests[0].open = vec![[600, 720]];
    p.dests[0].bays = Some(1);
    p.dests[0].capacity = [Some(1), None, None];
    verify_schedule(&p, &plan).unwrap();
}
#[test]
fn checker_rejects_a_second_pickup_when_only_one_is_allowed() {
    let mut p = single();
    p.single_pickup = false;
    p.requests.push(req("S", 2, [1, 0, 0], 60 * MIN));
    let stop = |kind, site: &str, r: &[&str], t: i64| Stop {
        kind,
        site: site.into(),
        destination: (kind == StopKind::Dropoff).then(|| "H".into()),
        requests: r.iter().map(|x| x.to_string()).collect(),
        arrive_s: t,
        start_s: t,
        end_s: t + 120,
    };
    let s = Schedule {
        trips: vec![Trip {
            vehicle: "V0".into(),
            crew: "D0".into(),
            layout: 0,
            depart_s: 0,
            stops: vec![
                stop(StopKind::Pickup, "A", &["R"], 240),
                stop(StopKind::Pickup, "B", &["S"], 600),
                stop(StopKind::Dropoff, "HOSPITAL", &["R", "S"], 960),
            ],
        }],
        served: vec!["R".into(), "S".into()],
        unserved: vec![],
        persons_served: 2,
        persons_total: 2,
    };
    verify_schedule(&p, &s).unwrap();
    p.single_pickup = true;
    assert!(verify_schedule(&p, &s).unwrap_err().message.contains("intermediate pickup"));
}
