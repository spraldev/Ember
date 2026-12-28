//! T11 feasibility bounds
use lco_bounds::*;
use lco_core::ErrorCode;
use lco_core::scenario::*;
use proptest::prelude::*;

fn src(node: &str, release_tick: u32, vehicles: u64) -> CutSource {
    CutSource { node: node.into(), release_tick, vehicles }
}
fn arc(id: &str, from: &str, to: &str, transit_ticks: u32, capacity_per_tick: u64) -> CutArc {
    CutArc { id: id.into(), from: from.into(), to: to.into(), transit_ticks, capacity_per_tick }
}
fn sink(node: &str, capacity: Option<u64>) -> CutSink {
    CutSink { node: node.into(), capacity }
}
/// twelve cars at A and one road of two ticks accepting two cars per tick
fn road(release: u32, deadline_tick: u32) -> CutProblem {
    CutProblem { sources: vec![src("A", release, 12)], arcs: vec![arc("AB", "A", "B", 2, 2)], sinks: vec![sink("B", None)], deadline_tick }
}
fn solve(p: &CutProblem) -> Certificate {
    let c = certify(p, Budget::default()).unwrap();
    verify(p, &c).unwrap();
    c
}

#[test]
fn t11_01_empty_supply_has_zero_flow() {
    let c = solve(&CutProblem { sources: vec![], ..road(0, 5) });
    assert_eq!((c.demand, c.max_flow), (0, 0));
    assert_eq!(c.status, Status::RelaxedPassInconclusive);
}
#[test]
fn t11_02_no_path_leaves_everyone_deficient() {
    let c = solve(&CutProblem { sinks: vec![sink("Z", None)], ..road(0, 5) });
    assert_eq!(c.status, Status::CertifiedShortfall { deficit: 12 });
    assert_eq!(c.limiting, Limiting::Disconnected);
}
#[test]
fn t11_03_deadline_5_gives_8() {
    let c = solve(&road(0, 5));
    assert_eq!((c.max_flow, &c.status), (8, &Status::CertifiedShortfall { deficit: 4 }));
    let mut t: Vec<u32> = c.paths.iter().flat_map(|p| p.moves.iter().map(|m| m.1)).collect();
    t.sort_unstable();
    assert_eq!(t, [0, 1, 2, 3], "departure ticks of the witness");
    assert_eq!(c.limiting, Limiting::Road);
}
#[test]
fn t11_04_deadline_7_gives_12() {
    assert_eq!(solve(&road(0, 7)).max_flow, 12);
}
#[test]
fn t11_05_release_1_deadline_7_gives_10() {
    assert_eq!(solve(&road(1, 7)).max_flow, 10);
}
#[test]
fn t11_06_deadline_before_first_transit_gives_0() {
    assert_eq!(solve(&road(0, 1)).max_flow, 0);
    assert_eq!(solve(&road(9, 5)).status, Status::CertifiedShortfall { deficit: 12 });
}
#[test]
fn t11_07_holdover_enables_later_departure() {
    // everyone is released at 0 but only two may leave per tick
    let c = solve(&road(0, 7));
    assert!(c.paths.iter().any(|p| p.moves[0].1 > 0));
}
#[test]
fn t11_08_source_supply_is_never_repeated() {
    let mut p = road(0, 1000);
    p.arcs[0].capacity_per_tick = 100;
    assert_eq!(solve(&p).max_flow, 12);
}
#[test]
fn t11_09_cumulative_sink_capacity_counted_once() {
    let mut p = road(0, 50);
    p.sinks[0].capacity = Some(3);
    assert_eq!(solve(&p).max_flow, 3);
}
#[test]
fn t11_10_parallel_arc_capacities_add() {
    let mut p = road(0, 4);
    p.arcs.push(arc("AB2", "A", "B", 2, 1));
    assert_eq!(solve(&p).max_flow, 9);
}
#[test]
fn t11_11_zero_capacity_arc_carries_nothing() {
    let mut p = road(0, 50);
    p.arcs[0].capacity_per_tick = 0;
    assert_eq!(solve(&p).max_flow, 0);
}
#[test]
fn t11_12_residual_reverse_path_fixes_greedy_choice() {
    // unit diamond where the greedy s-a-b-t path must be partly undone
    let mut n = FlowNet::new(4);
    for (a, b) in [(0, 1), (0, 2), (1, 2), (1, 3), (2, 3)] {
        n.add(a, b, 1).unwrap();
    }
    assert_eq!(n.max_flow(0, 3).unwrap(), 2);
    assert_eq!(n.flow_on(2), 0);
}
#[test]
fn t11_13_cut_value_equals_flow() {
    let c = solve(&road(0, 5));
    assert_eq!(c.cut_value, c.max_flow);
    assert_eq!(c.cut.iter().map(|x| x.capacity).sum::<u64>(), 8);
}
#[test]
fn t11_14_altered_cut_rejected() {
    let p = road(0, 5);
    let c = solve(&p);
    type Edit = Box<dyn Fn(&mut Certificate)>;
    let tries: Vec<Edit> = vec![
        Box::new(|c| {
            c.cut.pop();
        }),
        Box::new(|c| c.cut[0].capacity -= 1),
        Box::new(|c| c.cut[0].tick = Some(4)),
        Box::new(|c| c.cut[0] = c.cut[1].clone()),
        Box::new(|c| c.cut_value -= 1),
        Box::new(|c| c.status = Status::CertifiedShortfall { deficit: 5 }),
    ];
    for (i, f) in tries.iter().enumerate() {
        let mut m = c.clone();
        f(&mut m);
        assert!(verify(&p, &m).is_err(), "mutation {i} accepted");
    }
}
/// a proof belongs to the inputs it was made for
#[test]
fn a_proof_of_other_inputs_is_rejected() {
    let c = solve(&road(0, 5));
    let more_cars = CutProblem { sources: vec![src("A", 0, 13)], ..road(0, 5) };
    let wider = CutProblem { arcs: vec![arc("AB", "A", "B", 2, 3)], ..road(0, 5) };
    let another_way = CutProblem { arcs: vec![arc("AB", "A", "B", 2, 2), arc("AB2", "A", "B", 2, 1)], ..road(0, 5) };
    for (what, p) in
        [("later deadline", road(0, 7)), ("later release", road(1, 5)), ("cars", more_cars), ("capacity", wider), ("road", another_way)]
    {
        assert!(verify(&p, &c).is_err(), "{what}");
    }
}
#[test]
fn t11_15_nonconserving_witness_rejected() {
    let p = road(0, 5);
    let c = solve(&p);
    for i in 0..c.flow.len() {
        let mut m = c.clone();
        m.flow[i].flow += 1;
        assert!(verify(&p, &m).is_err(), "flow arc {i} accepted");
    }
}
#[test]
fn t11_16_source_limited_cut_labelled_supply() {
    let c = solve(&road(0, 50));
    assert_eq!(c.limiting, Limiting::Supply);
    assert_eq!(c.cut[0].id, "A");
}
#[test]
fn t11_17_sink_limited_cut_labelled_destination() {
    let mut p = road(0, 50);
    p.sinks[0].capacity = Some(3);
    assert_eq!(solve(&p).limiting, Limiting::Destination);
}
#[test]
fn t11_18_flow_decomposition_recovers_total() {
    let mut p = road(0, 9);
    p.sources.push(src("C", 2, 5));
    p.arcs.push(arc("CB", "C", "B", 1, 1));
    p.arcs.push(arc("CA", "C", "A", 1, 3));
    let c = solve(&p);
    assert_eq!(c.paths.iter().map(|x| x.vehicles).sum::<u64>(), c.max_flow);
    for x in &c.paths {
        assert!(x.moves.windows(2).all(|w| w[0].1 < w[1].1));
    }
}
#[test]
fn t11_19_unsafe_coarsening_disables_proof() {
    assert!(coarsen(&road(0, 5), 3).unwrap_err().message.contains("certification disabled"));
    let mut p = road(0, 5);
    p.arcs[0].transit_ticks = 0;
    assert!(matches!(certify(&p, Budget::default()).unwrap().status, Status::Unverified { .. }));
    // a safe factor only ever weakens the bound
    let c = certify(&coarsen(&road(0, 5), 2).unwrap(), Budget::default()).unwrap();
    assert!(c.max_flow >= 8);
}
#[test]
fn t11_20_overflow_aborts_before_allocation() {
    assert_eq!(certify(&road(0, u32::MAX), Budget::default()).unwrap_err().code, ErrorCode::BudgetExceeded);
    let mut p = road(0, 5);
    p.sources.push(src("A", 0, u64::MAX));
    assert_eq!(certify(&p, Budget::default()).unwrap_err().code, ErrorCode::Overflow);
}
#[test]
fn t11_21_relaxed_pass_is_inconclusive() {
    assert_eq!(solve(&road(0, 7)).status, Status::RelaxedPassInconclusive);
}
#[test]
fn t11_22_vehicle_deficit_is_never_labelled_people() {
    let p = road(0, 5);
    let c = solve(&p);
    assert_eq!(c.unit, "vehicles");
    let mut m = c.clone();
    m.unit = "people".into();
    assert!(verify(&p, &m).is_err());
    assert_eq!(person_shortfall(24, c.max_flow, 2, false), None);
    assert_eq!(person_shortfall(24, c.max_flow, 2, true), Some(8));
    assert_eq!(person_shortfall(24, c.max_flow, 4, true), Some(0));
}
#[test]
fn t11_23_extra_route_cannot_lower_max_flow() {
    let base = solve(&road(0, 5)).max_flow;
    for d in 1..7 {
        let mut p = road(0, 5);
        p.arcs.push(arc("alt", "A", "B", d, 1));
        assert!(solve(&p).max_flow >= base);
    }
}
#[test]
fn t11_24_later_release_cannot_raise_relaxed_flow() {
    let f: Vec<u64> = (0..9).map(|r| solve(&road(r, 7)).max_flow).collect();
    assert!(f.windows(2).all(|w| w[1] <= w[0]), "{f:?}");
    assert_eq!(latest_release(&road(0, 9), Budget::default()).unwrap(), (Some(2), Some(3)));
    assert_eq!(latest_release(&road(0, 5), Budget::default()).unwrap(), (None, Some(0)));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1200, ..ProptestConfig::default() })]
    /// dinic against every split of source from sink on at most nine vertices
    #[test]
    fn max_flow_matches_exhaustive_cuts(
        n in 2usize..=9,
        arcs in prop::collection::vec((0usize..9, 0usize..9, 0u64..12), 0..24),
    ) {
        let arcs: Vec<_> = arcs.into_iter().map(|(a, b, c)| (a % n, b % n, c)).filter(|x| x.0 != x.1).collect();
        let mut g = FlowNet::new(n);
        for &(a, b, c) in &arcs { g.add(a, b, c).unwrap(); }
        let f = g.max_flow(0, n - 1).unwrap();
        let best = (0u32..1 << n)
            .filter(|m| m & 1 == 1 && m >> (n - 1) & 1 == 0)
            .map(|m| arcs.iter().filter(|x| m >> x.0 & 1 == 1 && m >> x.1 & 1 == 0).map(|x| x.2).sum::<u64>())
            .min().unwrap();
        prop_assert_eq!(f, best);
    }
    /// certificates on random time-expanded problems are never left unverified
    #[test]
    fn random_certificates_verify(
        srcs in prop::collection::vec((0usize..4, 0u32..6, 0u64..6), 1..4),
        arcs in prop::collection::vec((0usize..4, 0usize..4, 1u32..4, 0u64..4), 1..7),
        cap in prop::option::of(0u64..9),
        deadline in 0u32..9,
    ) {
        let nm = ["a", "b", "c", "d"];
        let p = CutProblem {
            sources: srcs.iter().map(|s| src(nm[s.0], s.1, s.2)).collect(),
            arcs: arcs.iter().enumerate().map(|(i, a)| arc(&format!("r{i}"), nm[a.0], nm[a.1], a.2, a.3)).collect(),
            sinks: vec![sink("d", cap)],
            deadline_tick: deadline,
        };
        let c = certify(&p, Budget::default()).unwrap();
        prop_assert!(!matches!(c.status, Status::Unverified { .. }), "{:?}", c.status);
        verify(&p, &c).unwrap();
    }
}

#[test]
fn node_names_cannot_collide_with_internal_arcs() {
    // found by the random-system suite
    // a node called gate: plus a name was read as a sink arc
    let p = CutProblem {
        sources: vec![CutSource { node: "gate:A".into(), release_tick: 0, vehicles: 5 }],
        arcs: vec![CutArc { id: "r".into(), from: "gate:A".into(), to: "gate:B".into(), transit_ticks: 1, capacity_per_tick: 1 }],
        sinks: vec![CutSink { node: "gate:B".into(), capacity: None }],
        deadline_tick: 3,
    };
    let c = certify(&p, Budget::default()).unwrap();
    verify(&p, &c).unwrap();
    assert_eq!(c.status, Status::CertifiedShortfall { deficit: 2 });
}
