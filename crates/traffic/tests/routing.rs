//! T07 legal turns with information and closures
//! also T02 turn restriction semantics
mod common;
use common::*;
use lco_core::scenario::*;
use lco_traffic::kernel::Dest;
use lco_traffic::routing::{Tree, UNREACHABLE, Weights};
use lco_traffic::{NetOptions, Network};

const P0: Dest = Dest::Portal(0);
const FREE: f64 = 1.0e6;

fn path(sc: &Scenario, from: &str, to: &str, class: VehicleClass) -> Option<(Vec<String>, i64)> {
    let net = Network::compile(sc, NetOptions::default()).unwrap();
    let (f, t) = (net.edge(&from.into()).unwrap(), net.edge(&to.into()).unwrap());
    let w = Weights::free_flow(&net);
    let tree = Tree::build(&net, &w, class, t, w.ms[t.idx()]);
    let s = net.edge_states[f.idx()][0];
    tree.path(&net, s).map(|p| (p.iter().map(|e| net.edges[e.idx()].id.0.clone()).collect(), tree.cost[s as usize]))
}
fn car(sc: &Scenario, from: &str, to: &str) -> Option<Vec<String>> {
    path(sc, from, to, VehicleClass::Car).map(|p| p.0)
}

/// from in to out by short or by long1 then long2
fn diamond() -> Scenario {
    scenario(&[
        e("in", "I", "A", 125.0),
        e("short", "A", "B", 250.0),
        e("long1", "A", "C", 250.0),
        e("long2", "C", "B", 250.0),
        e("out", "B", "O", 125.0),
    ])
}

#[test]
fn t07_01_equal_cost_route_is_deterministic() {
    let sc = scenario(&[e("in", "I", "A", 100.0), e("p", "A", "B", 200.0), e("q", "A", "B", 200.0), e("out", "B", "O", 100.0)]);
    let mut rev = sc.clone();
    rev.edge.reverse();
    rev.canonicalise();
    for s in [&sc, &rev] {
        assert_eq!(car(s, "in", "out").unwrap(), ["in", "p", "out"]);
    }
}
#[test]
fn t07_02_disconnected_target_unreachable() {
    let sc = scenario(&[e("a", "A", "B", 100.0), e("z", "Y", "Z", 100.0)]);
    assert_eq!(car(&sc, "a", "z"), None);
    let mut r = Rig::new(&sc, 4.0, &[("z", FREE)]);
    let (a, _) = (r.ix("a"), 0);
    assert_eq!(r.t.route_ms(true, VehicleClass::Car, a, P0), None);
}
#[test]
fn t07_05_forbidden_turn_takes_detour() {
    let mut sc = diamond();
    sc.movement = vec![Movement { restriction: Restriction::Prohibited, ..movement("in", "short") }];
    assert_eq!(car(&diamond(), "in", "out").unwrap(), ["in", "short", "out"]);
    assert_eq!(car(&sc, "in", "out").unwrap(), ["in", "long1", "long2", "out"]);
}
#[test]
fn t07_06_fastest_parallel_edge_selected() {
    let sc = scenario(&[
        e("in", "I", "A", 100.0),
        e("p", "A", "B", 300.0),
        E { v: 25.0, q: 1500.0, ..e("q", "A", "B", 400.0) },
        e("out", "B", "O", 100.0),
    ]);
    assert_eq!(car(&sc, "in", "out").unwrap(), ["in", "q", "out"]);
}
#[test]
fn t02_11_no_left_prohibition_enforced() {
    let mut sc = diamond();
    sc.turn_ban = vec![TurnBan { edges: vec!["in".into(), "short".into()], source_id: None }];
    assert_eq!(car(&sc, "in", "out").unwrap(), ["in", "long1", "long2", "out"]);
}
#[test]
fn t02_13_via_way_restriction_retains_history() {
    // in then short then out is banned as a sequence but other then short then out stays legal
    let mut sc = diamond();
    sc.edge.push(Edge { id: "other".into(), from: "I2".into(), to: "A".into(), ..sc.edge[0].clone() });
    sc.node.push(Node { id: "I2".into(), x_m: 0.0, y_m: 0.0 });
    sc.turn_ban = vec![TurnBan { edges: vec!["in".into(), "short".into(), "out".into()], source_id: None }];
    sc.canonicalise();
    assert_eq!(car(&sc, "in", "out").unwrap(), ["in", "long1", "long2", "out"]);
    assert_eq!(car(&sc, "other", "out").unwrap(), ["other", "short", "out"]);
    assert_eq!(car(&sc, "in", "short").unwrap(), ["in", "short"]);
}
#[test]
fn t02_14_edge_closed_to_class_is_denied() {
    let mut sc = diamond();
    sc.edge.iter_mut().find(|e| e.id.0 == "short").unwrap().classes = vec![VehicleClass::Emergency];
    assert_eq!(car(&sc, "in", "out").unwrap(), ["in", "long1", "long2", "out"]);
    assert_eq!(path(&sc, "in", "out", VehicleClass::Emergency).unwrap().0, ["in", "short", "out"]);
}

fn rig() -> Rig {
    Rig::new(&diamond(), 4.0, &[("out", FREE)])
}
fn closed(r: &Rig, e: &str) -> Vec<bool> {
    let i = r.ix(e).idx();
    (0..r.t.net.edges.len()).map(|k| k == i).collect()
}

#[test]
fn t07_09_unobserved_closure_cannot_change_prior_path() {
    // the ban lands at 50 s and is never announced
    // the car is past that road by then so its path must not change
    let run = |future: bool| {
        let mut r = rig();
        r.car(1, "in", P0);
        for t in 0..60 {
            if t == 50 && future {
                r.control("short").ban = true;
            }
            r.step();
        }
        r.path_of(1)
    };
    assert_eq!(run(false), ["in", "short", "out"]);
    assert_eq!(run(true), run(false));
}
#[test]
fn t07_12_closure_invalidates_cached_path() {
    let mut r = rig();
    r.car(1, "in", P0);
    r.run(2);
    let c = closed(&r, "short");
    r.control("short").ban = true;
    r.t.publish(&c, false);
    r.run(100);
    assert_eq!(r.path_of(1), ["in", "long1", "long2", "out"]);
}
#[test]
fn t07_13_class_specific_trees_isolated() {
    let mut sc = diamond();
    sc.edge.iter_mut().find(|e| e.id.0 == "short").unwrap().classes = vec![VehicleClass::Car];
    let mut r = Rig::new(&sc, 4.0, &[("out", FREE)]);
    r.car(1, "in", P0);
    r.vehicle(2, "in", P0, VehicleClass::Bus, 2.0, true);
    r.run(150);
    assert_eq!(r.path_of(1), ["in", "short", "out"]);
    assert_eq!(r.path_of(2), ["in", "long1", "long2", "out"]);
}

/// congest the short road behind a banned exit then reopen it
fn congested() -> Rig {
    let mut r = rig();
    for i in 100..115 {
        r.car(i, "short", P0);
    }
    r.control("out").ban = true;
    r.run(120);
    r.control("out").ban = false;
    r
}
#[test]
fn t07_14_stale_costs_expire() {
    let mut r = congested();
    r.t.publish(&[], true);
    let (i, w0) = (r.ix("in"), r.t.route_ms(true, VehicleClass::Car, r.ix("in"), P0).unwrap());
    r.run(200);
    r.t.publish(&[], true);
    let w1 = r.t.route_ms(true, VehicleClass::Car, i, P0).unwrap();
    assert!(w0 > w1, "{w0} then {w1}");
    assert_eq!(w1, 40_000); // 500 m at 12.5 m/s
}
#[test]
fn t07_15_cooldown_stops_oscillation() {
    // the information flips every tick
    // with a 60 s cooldown the driver switches at most once
    let sc = scenario(&[
        e("a0", "A", "B", 125.0),
        e("b0", "B", "A", 125.0),
        e("p", "A", "O", 6000.0),
        e("q", "A", "O", 6000.0),
        e("out", "O", "Z", 100.0),
    ]);
    let mut r = Rig::new(&sc, 4.0, &[("out", FREE)]);
    let (p, q) = (r.ix("p").idx(), r.ix("q").idx());
    let v = r.car(1, "b0", P0);
    let mut switches = vec![];
    for t in 0..8 {
        // announce one route as closed and then the other
        let c: Vec<bool> = (0..r.t.net.edges.len()).map(|k| k == if t % 2 == 0 { p } else { q }).collect();
        r.t.publish(&c, false);
        let n = r.t.st.reroutes;
        r.run(1);
        switches.push(r.t.st.reroutes - n);
        let _ = v;
    }
    assert!(switches.iter().sum::<u64>() <= 1, "{switches:?}");
}
#[test]
fn t07_16_mandatory_detour_overrides_cooldown() {
    let mut r = rig();
    r.car(1, "in", P0);
    // two announcements seconds apart
    // the second closes the chosen road
    let long = closed(&r, "long1");
    r.t.publish(&long, false);
    r.run(3);
    let short = closed(&r, "short");
    r.control("short").ban = true;
    r.t.publish(&short, false);
    r.run(100);
    assert_eq!(r.path_of(1), ["in", "long1", "long2", "out"]);
}
#[test]
fn t07_17_no_reroute_mid_cell() {
    let mut r = rig();
    r.car(1, "in", P0);
    r.run(40);
    assert_eq!(r.count("short") + r.count("out"), 1, "should be past the fork");
    let c = closed(&r, "short");
    r.t.publish(&c, false);
    let before = r.path_of(1);
    r.run(100);
    let after = r.path_of(1);
    assert!(after.starts_with(&before));
    assert_eq!(after, ["in", "short", "out"], "no teleport to the other branch");
}

fn entry_tick(ban: std::ops::Range<u32>) -> Option<u32> {
    // one edge into another with free arrival at b on tick 11
    // that is on the road at 1 and then 125 m in 10 s
    let sc = scenario(&[e("a", "A", "B", 125.0), e("b", "B", "C", 125.0)]);
    let mut r = Rig::new(&sc, 4.0, &[("b", FREE)]);
    r.car(1, "a", P0);
    for _ in 0..60 {
        let t = r.t.st.tick;
        r.control("b").ban = ban.contains(&t);
        r.step();
    }
    let b = r.ix("b");
    r.entered.iter().find(|x| x.2 == b).map(|x| x.0)
}
#[test]
fn t07_18_entry_just_before_ban_allowed() {
    // the transfer decided during [10, 11) completes at 11 although the ban starts at 11
    assert_eq!(entry_tick(11..40), Some(11));
}
#[test]
fn t07_19_entry_at_ban_forbidden() {
    assert_eq!(entry_tick(10..60), None);
}
#[test]
fn t07_20_entry_at_reopen_allowed() {
    assert_eq!(entry_tick(10..30), Some(31));
}
#[test]
fn t07_21_entry_ban_lets_incumbents_exit() {
    let mut r = Rig::new(&scenario(&[e("a", "A", "B", 200.0)]), 4.0, &[("a", FREE)]);
    r.car(1, "a", P0);
    r.run(3);
    r.control("a").ban = true;
    r.car(2, "a", P0);
    r.run(100);
    assert_eq!(r.arrived.iter().map(|x| x.1).collect::<Vec<_>>(), [1]);
    assert_eq!(r.t.st.in_origin, 1);
}
#[test]
fn t07_22_hard_blockage_retains_occupant() {
    let mut r = Rig::new(&scenario(&[e("a", "A", "B", 200.0)]), 4.0, &[("a", FREE)]);
    r.car(1, "a", P0);
    r.run(3);
    r.control("a").block = true;
    r.run(500);
    assert_eq!((r.count("a"), r.arrived.len()), (1, 0));
}

#[test]
fn unreachable_weight_never_overflows() {
    let net = Network::compile(&diamond(), NetOptions::default()).unwrap();
    let mut w = Weights::free_flow(&net);
    w.ms.iter_mut().for_each(|x| *x = UNREACHABLE);
    let t = net.edge(&"out".into()).unwrap();
    let tree = Tree::build(&net, &w, VehicleClass::Car, t, UNREACHABLE);
    assert!(tree.cost.iter().all(|c| *c == UNREACHABLE));
}
