//! map semantics on hand-drawn extracts

use lco_core::geo::{LonLat, Utm};
use lco_core::scenario::VehicleClass;
use lco_core::{ErrorCode, Scenario};
use lco_export::Designation;
use lco_ingest::checkpoint::{Locator, plain_name};
use lco_ingest::network::{Built, Profile, build, check_line, parse_speed, retime, split};
use lco_ingest::osm::Osm;
use lco_ingest::snap::{Snap, Snapper};
use lco_traffic::{NetOptions, Network};
use serde_json::{Value, json};

const Z: Utm = Utm(11);

/// nodes at metre offsets from a point in los angeles
struct Map(Vec<Value>);
impl Map {
    fn new() -> Self {
        Self(vec![])
    }
    fn node(self, id: i64, x: f64, y: f64) -> Self {
        self.tagged(id, x, y, json!({}))
    }
    fn tagged(mut self, id: i64, x: f64, y: f64, tags: Value) -> Self {
        let p = Z.inverse([360_000.0 + x, 3_767_000.0 + y]);
        self.0.push(json!({"type": "node", "id": id, "lat": p.lat, "lon": p.lon, "tags": tags}));
        self
    }
    fn way(mut self, id: i64, nodes: &[i64], tags: Value) -> Self {
        let mut t = json!({"highway": "residential"});
        t.as_object_mut().unwrap().extend(tags.as_object().unwrap().clone());
        self.0.push(json!({"type": "way", "id": id, "nodes": nodes, "tags": t}));
        self
    }
    fn restrict(mut self, id: i64, kind: &str, from: i64, via: &[(&str, i64)], to: i64) -> Self {
        let mut m = vec![json!({"type": "way", "ref": from, "role": "from"}), json!({"type": "way", "ref": to, "role": "to"})];
        m.extend(via.iter().map(|(t, i)| json!({"type": t, "ref": i, "role": "via"})));
        self.0.push(json!({"type": "relation", "id": id, "members": m, "tags": {"type": "restriction", "restriction": kind}}));
        self
    }
    fn osm(&self) -> Osm {
        Osm::parse(json!({"elements": self.0}).to_string().as_bytes()).unwrap()
    }
    fn build(&self) -> Built {
        self.with(&Profile::default())
    }
    fn with(&self, p: &Profile) -> Built {
        let b = build(&self.osm(), p, Z).unwrap();
        network(&b); // every map must give a valid scenario network
        b
    }
}
fn network(b: &Built) -> Network {
    let mut s = Scenario::from_toml(
        "schema_version = 1\n[run]\nid=\"m\"\nepoch=\"2025-01-07T09:00:00-08:00\"\ntick_ms=1000\nhorizon_s=60\nseed=1\ncrs=\"EPSG:32611\"\nmode=\"synthetic\"",
    )
    .unwrap();
    (s.node, s.edge, s.movement) = (b.nodes.clone(), b.edges.clone(), b.movements.clone());
    (s.turn_ban, s.signal, s.junction) = (b.turn_bans.clone(), b.signals.clone(), b.junctions.clone());
    s.canonicalise();
    assert!(s.issues().is_empty(), "{:?}", s.issues());
    Network::compile(&s, NetOptions::default()).unwrap()
}
fn hops(b: &Built) -> Vec<String> {
    let mut v: Vec<_> = b.edges.iter().map(|e| format!("{}>{}", &e.from.as_str()[1..], &e.to.as_str()[1..])).collect();
    v.sort();
    v
}
/// is there a legal drive visiting exactly these ways in order?
/// it may start anywhere on the first
fn drive(b: &Built, ways: &[i64]) -> bool {
    let n = network(b);
    let way = |s: u32| -> Vec<i64> { b.parents[n.edges[n.states[s as usize].edge.idx()].id.as_str()].iter().map(|p| p.way).collect() };
    let mut at: Vec<u32> = (0..n.edges.len() as u32).filter(|e| way(*e).contains(&ways[0])).collect();
    for w in &ways[1..] {
        at = at.iter().flat_map(|s| n.states[*s as usize].succ.iter().map(|x| x.0)).filter(|t| way(*t).contains(w)).collect();
    }
    !at.is_empty()
}
/// nodes: 1 west / 2 centre / 3 east / 4 north / 5 south
/// ways: 10 west to centre / 11 centre to east / 12 centre to north / 13 centre to south
fn cross() -> Map {
    Map::new()
        .node(1, -200.0, 0.0)
        .node(2, 0.0, 0.0)
        .node(3, 200.0, 0.0)
        .node(4, 0.0, 200.0)
        .node(5, 0.0, -200.0)
        .way(10, &[1, 2], json!({"name": "Main St"}))
        .way(11, &[2, 3], json!({"name": "Main St"}))
        .way(12, &[2, 4], json!({"name": "Side Rd"}))
        .way(13, &[2, 5], json!({"name": "Side Rd"}))
}

#[test]
fn t02_04_bends_make_a_road_longer_than_its_chord() {
    let b = Map::new().node(1, 0.0, 0.0).node(2, 300.0, 0.0).node(3, 300.0, 400.0).way(1, &[1, 2, 3], json!({})).build();
    assert!((b.edges[0].length_m - 700.0).abs() < 0.05, "{}", b.edges[0].length_m);
    assert_eq!(b.edges[0].polyline.len(), 1);
}
#[test]
fn t02_05_roads_without_length_are_rejected() {
    let b = Map::new().node(1, 0.0, 0.0).node(2, 0.0, 0.0).node(3, 50.0, 0.0).way(1, &[1, 2], json!({})).way(2, &[2, 3], json!({})).build();
    assert_eq!((b.edges.len(), b.audit.zero_length_rejected), (2, 1));
    assert_eq!(check_line(&[[1.0, 1.0], [1.0, 1.0]]).unwrap_err().code, ErrorCode::InvalidInput);
    assert_eq!(check_line(&[[0.0, 0.0], [3.0, 4.0]]).unwrap(), 5.0);
}
#[test]
fn t02_06_oneway_minus_one_reverses_the_road() {
    let m = |o: &str| Map::new().node(1, 0.0, 0.0).node(2, 90.0, 0.0).way(7, &[1, 2], json!({"oneway": o})).build();
    assert_eq!(hops(&m("-1")), ["2>1"]);
    assert_eq!(hops(&m("yes")), ["1>2"]);
    assert_eq!(hops(&m("no")), ["1>2", "2>1"]);
    assert_eq!(m("-1").parents["w7.0r"][0].nodes, [2, 1]);
}
#[test]
fn t02_07_roundabouts_run_one_way_as_drawn() {
    let ring = || {
        Map::new()
            .node(1, 30.0, 0.0)
            .node(2, 0.0, 30.0)
            .node(3, -30.0, 0.0)
            .node(4, 0.0, -30.0)
            .node(5, 200.0, 0.0)
            .node(6, -200.0, 0.0)
            .node(7, 0.0, 200.0)
            .way(1, &[1, 2, 3, 4, 1], json!({"junction": "roundabout"}))
            .way(2, &[5, 1], json!({}))
            .way(3, &[6, 3], json!({}))
    };
    let b = ring().way(4, &[7, 2], json!({})).build();
    assert!(
        hops(&b).iter().filter(|h| !h.contains(['5', '6', '7'])).all(|h| ["1>2", "2>3", "3>1"].contains(&h.as_str())),
        "{:?}",
        hops(&b)
    );
    assert!(drive(&b, &[2, 1, 4]) && drive(&b, &[4, 1, 1, 2]) && drive(&b, &[3, 1, 1, 4]));

    let b = ring().build();
    assert_eq!(hops(&b), ["5>6", "6>5"]);
    let mid = |from: &str| {
        let e = b.edges.iter().find(|e| e.from.as_str() == from).unwrap();
        e.polyline.iter().map(|p| p[1] - 3_767_000.0).fold(0.0, |a: f64, y| if y.abs() > a.abs() { y } else { a })
    };
    assert!((mid("n5") - 30.0).abs() < 0.01 && (mid("n6") + 30.0).abs() < 0.01);
}
#[test]
fn t02_08_divided_carriageways_stay_apart() {
    let b = Map::new()
        .node(1, 0.0, 0.0)
        .node(2, 300.0, 0.0)
        .node(3, 300.0, 12.0)
        .node(4, 0.0, 12.0)
        .way(1, &[1, 2], json!({"oneway": "yes", "name": "PCH"}))
        .way(2, &[3, 4], json!({"oneway": "yes", "name": "PCH"}))
        .build();
    assert_eq!(hops(&b), ["1>2", "3>4"]);
    assert!(!drive(&b, &[1, 2]), "no turning across the median");
    assert_eq!(network(&b).components(), [1, 1]);
}
#[test]
fn t02_09_a_bridge_makes_no_junction() {
    let b = Map::new()
        .node(1, -100.0, 0.0)
        .node(2, 100.0, 0.0)
        .node(3, 0.0, -100.0)
        .node(4, 0.0, 100.0)
        .way(1, &[1, 2], json!({}))
        .way(2, &[3, 4], json!({"bridge": "yes", "layer": "1"}))
        .build();
    assert!(!drive(&b, &[1, 2]));
    assert_eq!(b.nodes.len(), 4);
}
#[test]
fn t02_10_a_shared_node_connects() {
    let b = Map::new()
        .node(1, -100.0, 0.0)
        .node(2, 100.0, 0.0)
        .node(3, 0.0, -100.0)
        .node(4, 0.0, 100.0)
        .node(9, 0.0, 0.0)
        .way(1, &[1, 9, 2], json!({}))
        .way(2, &[3, 9, 4], json!({}))
        .build();
    assert!(drive(&b, &[1, 2]) && drive(&b, &[2, 1]));
    assert_eq!(b.edges.len(), 8);
}
#[test]
fn t02_12_only_right_removes_the_alternatives() {
    let b = cross().restrict(90, "only_right_turn", 10, &[("node", 2)], 13).build();
    assert!(drive(&b, &[10, 13]));
    assert!(!drive(&b, &[10, 11]) && !drive(&b, &[10, 12]));
    assert!(drive(&b, &[11, 12]), "other approaches are free");
    let no = cross().restrict(90, "no_left_turn", 10, &[("node", 2)], 12).build();
    assert!(!drive(&no, &[10, 12]) && drive(&no, &[10, 11]) && drive(&no, &[10, 13]));
}
fn via_way(kind: &str) -> Built {
    Map::new()
        .node(1, 0.0, 0.0)
        .node(2, 200.0, 0.0)
        .node(3, 200.0, 30.0)
        .node(4, 0.0, 30.0)
        .node(5, 400.0, 0.0)
        .node(6, 400.0, 30.0)
        .way(1, &[1, 2], json!({}))
        .way(2, &[2, 3], json!({}))
        .way(3, &[3, 4], json!({}))
        .way(5, &[5, 2], json!({}))
        .way(6, &[3, 6], json!({}))
        .restrict(90, kind, 1, &[("way", 2)], 3)
        .build()
}
#[test]
fn t02_13_via_way_restrictions_remember_where_you_came_from() {
    let b = via_way("no_u_turn");
    assert!(!drive(&b, &[1, 2, 3]));
    assert!(drive(&b, &[5, 2, 3]), "the same last turn is legal from elsewhere");
    assert!(drive(&b, &[1, 2, 6]));
    let b = via_way("only_u_turn");
    assert!(drive(&b, &[1, 2, 3]) && !drive(&b, &[1, 2, 6]) && !drive(&b, &[1, 5]) && drive(&b, &[5, 2, 6]));
}
#[test]
fn t02_14_private_roads_are_closed_unless_opened() {
    let m = |t: Value| Map::new().node(1, 0.0, 0.0).node(2, 90.0, 0.0).way(1, &[1, 2], t);
    let count = |t: Value, p: &Profile| m(t).with(p).edges.len();
    let d = Profile::default();
    assert_eq!(count(json!({"access": "private"}), &d), 0);
    assert_eq!(count(json!({"access": "no", "motor_vehicle": "yes"}), &d), 2, "the specific tag wins");
    assert_eq!(count(json!({"motor_vehicle": "no"}), &d), 0);
    let open = Profile { open_private_classes: vec!["residential".into()], ..d };
    assert_eq!(count(json!({"access": "private"}), &open), 2);
    assert_eq!(count(json!({"access": "no"}), &open), 0);
}
#[test]
fn t02_15_narrow_roads_exclude_buses() {
    let bus = |w: &str| {
        let b = Map::new().node(1, 0.0, 0.0).node(2, 90.0, 0.0).way(1, &[1, 2], json!({"maxwidth": w})).build();
        assert!(b.edges[0].classes.contains(&VehicleClass::Car));
        b.edges[0].classes.contains(&VehicleClass::Bus)
    };
    assert!(!bus("2.2") && !bus("7'6\"") && bus("3 m") && bus("11'"));
}
#[test]
fn t02_16_assumed_lanes_are_flagged() {
    let b = Map::new()
        .node(1, 0.0, 0.0)
        .node(2, 90.0, 0.0)
        .node(3, 200.0, 0.0)
        .way(1, &[1, 2], json!({"lanes": "2", "maxspeed": "25 mph"}))
        .way(2, &[2, 3], json!({}))
        .build();
    let of = |w: &str| b.edges.iter().find(|e| e.id.as_str().starts_with(w)).unwrap().assumption_id.clone().unwrap();
    assert_eq!((of("w1."), of("w2.")), ("A-NET-CAPACITY".into(), "A-NET-LANES+A-NET-SPEED+A-NET-CAPACITY".into()));
    assert_eq!(b.audit.lanes_assumed["residential"], 2);
    assert!((parse_speed("25 mph").unwrap() - 11.176).abs() < 1e-9 && (parse_speed("36").unwrap() - 10.0).abs() < 1e-9);
    assert_eq!((parse_speed("signals"), parse_speed("-5")), (None, None));
}
#[test]
fn t02_17_parallel_roads_are_both_kept() {
    let b = Map::new()
        .node(1, 0.0, 0.0)
        .node(2, 90.0, 0.0)
        .node(3, 45.0, 30.0)
        .node(4, 0.0, 80.0)
        .node(5, 90.0, 80.0)
        .way(1, &[1, 2], json!({}))
        .way(2, &[1, 3, 2], json!({}))
        .way(3, &[1, 4], json!({}))
        .way(4, &[2, 5], json!({}))
        .build();
    assert_eq!(b.edges.iter().filter(|e| e.from.as_str() == "n1" && e.to.as_str() == "n2").count(), 2);
}
#[test]
fn t02_18_collapsing_a_chain_keeps_its_length_and_sources() {
    let m = |tags: Value| {
        Map::new()
            .node(1, 0.0, 0.0)
            .node(2, 100.0, 0.0)
            .node(3, 100.0, 50.0)
            .node(4, 300.0, 50.0)
            .way(1, &[1, 2], json!({}))
            .way(2, &[2, 3], tags)
            .way(3, &[4, 3], json!({}))
            .build()
    };
    let b = m(json!({}));
    assert_eq!((hops(&b), b.audit.edges_before_collapse), (vec!["1>4".into(), "4>1".into()], 6));
    for e in &b.edges {
        assert!((e.length_m - 350.0).abs() < 0.03, "{}", e.length_m);
        let p = &b.parents[e.id.as_str()];
        assert_eq!(p.len(), 3);
        assert!((p[2].at_m.last().unwrap() - e.length_m).abs() < 0.01);
        assert!(p.windows(2).all(|w| w[0].at_m.last() == w[1].at_m.first() && w[0].nodes.last() == w[1].nodes.first()));
    }
    assert_eq!(m(json!({"lanes": "4"})).edges.len(), 6, "a change of capacity stays");
}
#[test]
fn t02_19_signals_survive_the_collapse() {
    let m =
        |tags: Value| Map::new().node(1, 0.0, 0.0).tagged(2, 100.0, 0.0, tags).node(3, 200.0, 0.0).way(1, &[1, 2, 3], json!({})).build();
    assert_eq!(m(json!({"highway": "traffic_signals"})).edges.len(), 4);
    assert_eq!(m(json!({})).edges.len(), 2);
    let b = Map::new()
        .node(1, -200.0, 0.0)
        .tagged(9, -15.0, 0.0, json!({"highway": "traffic_signals"}))
        .node(2, 0.0, 0.0)
        .node(3, 200.0, 0.0)
        .node(4, 0.0, 200.0)
        .node(5, 0.0, -200.0)
        .way(1, &[1, 9, 2, 3], json!({}))
        .way(2, &[4, 2, 5], json!({}))
        .build();
    assert_eq!(b.signals.iter().map(|s| s.node.as_str()).collect::<Vec<_>>(), ["n2"]);
    let phases: std::collections::BTreeSet<_> = b.movements.iter().map(|m| m.phase).collect();
    assert_eq!(phases.len(), 2);
}
#[test]
fn greens_follow_ordinary_flow_and_inner_links_never_stop() {
    let p = Profile::default();
    assert_eq!(split([0.0, 0.0], &p), None);
    assert_eq!(split([0.2, 0.2], &p), Some((90.0, 45.0)));
    let (cycle, end) = split([0.6, 0.2], &p).unwrap();
    assert!(cycle == 120.0 && end == 88.0, "{cycle} {end}");
    assert_eq!(split([0.5, 0.0], &p).unwrap().1, 74.0, "a side street keeps a minimum");

    // a median of 20 m gives two signal nodes but one junction
    let light = json!({"highway": "traffic_signals"});
    let b = Map::new()
        .node(1, -300.0, 0.0)
        .tagged(2, 0.0, 0.0, light.clone())
        .node(3, 300.0, 0.0)
        .node(4, 300.0, 20.0)
        .tagged(5, 0.0, 20.0, light)
        .node(6, -300.0, 20.0)
        .node(7, 0.0, 300.0)
        .node(8, 0.0, -300.0)
        .way(1, &[1, 2, 3], json!({"oneway": "yes", "lanes": "2"}))
        .way(2, &[4, 5, 6], json!({"oneway": "yes", "lanes": "2"}))
        .way(3, &[8, 2, 5, 7], json!({}))
        .build();
    assert_eq!(b.signal_group["n2"], b.signal_group["n5"]);
    let phases = |f: &str, t: &str| -> Vec<Option<u32>> {
        let ends = |e: &str| b.edges.iter().find(|x| x.id.as_str() == e).map(|x| (x.from.0.to_string(), x.to.0.to_string())).unwrap();
        b.movements.iter().filter(|m| ends(m.from_edge.as_str()) == (f.into(), t.into())).map(|m| m.phase).collect()
    };
    assert!(phases("n2", "n5").iter().chain(&phases("n5", "n2")).all(Option::is_none));
    assert!(phases("n8", "n2").iter().all(|p| *p == Some(1)) && phases("n1", "n2").iter().all(|p| *p == Some(0)));

    let mut s = b.signals.clone();
    retime(&mut s, &b.movements, &b.edges, &b.signal_group, |e| if e.starts_with("w3") { 0.1 } else { 0.3 }, &p);
    assert_eq!(s[0].green, s[1].green);
    assert!(s[0].green[0].end_s > 60.0, "{:?}", s[0]);
}
/// a motorway with a parallel street 60 m north of it
/// snap one point given from the western end of the motorway and say which class of road it joined
fn snap_near_a_motorway(xy: [f64; 2], radius: f64) -> (Snap, Option<String>) {
    let b = Map::new()
        .node(1, 0.0, 0.0)
        .node(2, 400.0, 0.0)
        .node(3, 0.0, 60.0)
        .node(4, 400.0, 60.0)
        .way(1, &[1, 2], json!({"highway": "motorway"}))
        .way(2, &[3, 4], json!({}))
        .build();
    let at = |id: &str| b.nodes.iter().find(|n| n.id.as_str() == id).map(|n| [n.x_m, n.y_m]).unwrap();
    let lines: Vec<_> = b.edges.iter().map(|e| vec![at(e.from.as_str()), at(e.to.as_str())]).collect();
    let bars: Vec<_> = (0..b.edges.len()).filter(|i| b.class[b.edges[*i].id.as_str()] == "motorway").map(|i| lines[i].clone()).collect();
    let s = Snapper::new(&b.edges, &lines, |i| b.class[b.edges[i].id.as_str()] != "motorway", &bars);
    let r = s.snap([360_000.0 + xy[0], 3_767_000.0 + xy[1]], radius);
    let class = if let Snap::To { edge, .. } = r { Some(b.class[b.edges[edge].id.as_str()].clone()) } else { None };
    (r, class)
}
#[test]
fn t02_20_snap_across_a_barrier_is_denied() {
    let (r, class) = snap_near_a_motorway([100.0, 90.0], 80.0);
    assert_eq!(class.as_deref(), Some("residential"));
    let Snap::To { offset_m, distance_m, .. } = r else { panic!("{r:?}") };
    assert!((distance_m - 30.0).abs() < 0.1 && ((offset_m - 100.0).abs() < 0.1 || (offset_m - 300.0).abs() < 0.1));
    // south of the motorway the street is only 80 m away but on the wrong side
    assert_eq!(snap_near_a_motorway([100.0, -20.0], 90.0).0, Snap::Barrier);
}
#[test]
fn t02_21_entrance_beyond_the_radius_stays_unresolved() {
    assert_eq!(snap_near_a_motorway([100.0, 200.0], 80.0).0, Snap::TooFar);
    assert!(matches!(snap_near_a_motorway([100.0, 139.0], 80.0).0, Snap::To { .. }));
}
#[test]
fn t02_24_a_clipped_side_street_is_no_exit() {
    let (w, e) = (Z.inverse([360_000.0, 3_766_000.0]), Z.inverse([360_300.0, 3_768_000.0]));
    let p = Profile { bbox: Some([w.lon, w.lat, e.lon, e.lat]), ..Default::default() };
    let b = Map::new()
        .node(1, 100.0, 0.0)
        .node(2, 500.0, 0.0)
        .node(3, 100.0, 80.0)
        .node(4, 500.0, 80.0)
        .node(5, 900.0, 0.0)
        .way(1, &[1, 2, 5], json!({"highway": "primary"}))
        .way(2, &[3, 4], json!({}))
        .way(3, &[1, 3], json!({}))
        .with(&p);
    assert_eq!(b.boundary, [("w1.0f".to_string(), true), ("w1.0r".to_string(), false)]);
    assert_eq!(b.audit.clipped_ends, 2);
    assert!(b.nodes.iter().all(|n| n.id.as_str() != "n5"), "clipped at the first node outside");
}
#[test]
fn gates_close_roads_only_when_locked() {
    let m = |t: Value| Map::new().node(1, 0.0, 0.0).tagged(2, 100.0, 0.0, t).node(3, 200.0, 0.0).way(1, &[1, 2, 3], json!({})).build();
    assert_eq!(network(&m(json!({"barrier": "gate", "access": "private"}))).components(), [2, 2]);
    assert_eq!(network(&m(json!({"barrier": "bollard"}))).components(), [2, 2]);
    assert_eq!(network(&m(json!({"barrier": "gate"}))).components(), [2]);
}
#[test]
fn damaged_extracts_are_refused() {
    let bad = |v: Value| Osm::parse(v.to_string().as_bytes()).unwrap_err().code;
    assert_eq!(bad(json!({"elements": [{"type": "way", "id": 1, "nodes": [5, 6], "tags": {}}]})), ErrorCode::CorruptData);
    assert_eq!(bad(json!({"elements": [], "remark": "runtime error: Query timed out"})), ErrorCode::CorruptData);
    let n = |lat: f64| json!({"type": "node", "id": 1, "lat": lat, "lon": -118.0});
    assert_eq!(bad(json!({"elements": [n(34.0), n(34.1)]})), ErrorCode::CorruptData);
    assert_eq!(Osm::parse(json!({"elements": [n(34.0), n(34.0)]}).to_string().as_bytes()).unwrap().repeated, 1);
}

/// main st from x = -400 to 400 crossing side rd at 0 and far ave at 300
fn town() -> Built {
    Map::new()
        .node(1, -400.0, 0.0)
        .node(2, 0.0, 0.0)
        .node(3, 300.0, 0.0)
        .node(4, 400.0, 0.0)
        .node(5, 0.0, 200.0)
        .node(6, 0.0, -149.0)
        .node(7, 300.0, 200.0)
        .node(8, 300.0, -200.0)
        .way(1, &[1, 2, 3, 4], json!({"name": "West Main Street"}))
        .way(2, &[5, 2, 6], json!({"name": "Side Road"}))
        .way(3, &[7, 3, 8], json!({"name": "Far Avenue"}))
        .build()
}
fn xs(b: &Built, edge: &str) -> (f64, f64) {
    let e = b.edges.iter().find(|e| e.id.as_str() == edge).unwrap();
    let x = |n: &str| b.nodes.iter().find(|m| m.id.as_str() == n).unwrap().x_m - 360_000.0;
    (x(e.from.as_str()), x(e.to.as_str()))
}
#[test]
fn t13_06_the_opposite_direction_is_excluded() {
    let b = town();
    let l = Locator::new(&b);
    let (east, west) = (l.approach("Main St", "Side Rd", "EB", 250.0), l.approach("Main St", "Side Rd", "WB", 250.0));
    let (a, z) = xs(&b, &east.pieces[0].edge);
    assert!(a < z && z.abs() < 0.01, "arrives from the west");
    let (a, z) = xs(&b, &west.pieces[0].edge);
    assert!(a > z && z.abs() < 0.01, "arrives from the east");
    // a stated chain against a one-way street is not a drive
    let m = Map::new().node(1, 0.0, 0.0).node(2, 300.0, 0.0).way(1, &[1, 2], json!({"oneway": "yes"})).build();
    assert!(Locator::new(&m).along(&[1, 2], 0.0).is_ok());
    assert!(Locator::new(&m).along(&[2, 1], 0.0).is_err());
}
#[test]
fn t13_07_the_right_name_at_the_wrong_junction_is_rejected() {
    let b = town();
    let l = Locator::new(&b);
    let end = |cross: &str| xs(&b, &l.approach("Main St", cross, "EB", 200.0).pieces.last().unwrap().edge).1;
    assert!(end("Side Road").abs() < 0.01 && (end("Far Ave") - 300.0).abs() < 0.01);
    let none = l.approach("Main St", "Elsewhere Blvd", "EB", 200.0);
    assert_eq!(none.designation, Designation::Unmatched);
    assert_eq!(plain_name("W. Sunset Blvd"), plain_name("West Sunset Boulevard"));
    assert_ne!(plain_name("West Road"), plain_name("Road"));
}
#[test]
fn t13_08_an_ambiguous_approach_is_unmatched_and_a_fork_clips() {
    let two = Map::new()
        .node(1, -300.0, 0.0)
        .node(2, 0.0, 0.0)
        .node(3, -300.0, 20.0)
        .node(4, 0.0, 20.0)
        .node(5, 0.0, 200.0)
        .node(6, 200.0, 0.0)
        .way(1, &[1, 2, 6], json!({"name": "Main Street"}))
        .way(2, &[3, 4], json!({"name": "Main Street", "oneway": "yes"}))
        .way(3, &[2, 4, 5], json!({"name": "Side Road"}))
        .build();
    let a = Locator::new(&two).approach("Main St", "Side Rd", "EB", 250.0);
    assert_eq!(a.designation, Designation::Unmatched);
    assert!(a.reason.contains("2 possible"), "{}", a.reason);

    // one approach that splits 200 m upstream
    // the window stops there instead of guessing
    let fork = Map::new()
        .node(1, -500.0, 50.0)
        .node(2, -500.0, -50.0)
        .node(3, -200.0, 0.0)
        .node(4, 0.0, 0.0)
        .node(5, 0.0, 200.0)
        .node(6, 0.0, -200.0)
        .way(1, &[1, 3], json!({"name": "Main Street"}))
        .way(2, &[2, 3], json!({"name": "Main Street"}))
        .way(3, &[3, 4], json!({"name": "Main Street"}))
        .way(4, &[5, 4, 6], json!({"name": "Side Road"}))
        .build();
    let a = Locator::new(&fork).approach("Main St", "Side Rd", "EB", 250.0);
    assert!(a.designation == Designation::Proxy && (a.length_m - 200.0).abs() < 0.1 && a.reason.starts_with("clipped"), "{a:?}");
}
#[test]
fn t13_09_149_metres_are_not_enough() {
    let b = town();
    let a = Locator::new(&b).approach("Side Rd", "Main St", "NB", 250.0);
    assert_eq!(a.designation, Designation::Unmatched, "{a:?}");
    assert!(a.pieces.is_empty() && a.reason.contains("149"));
    assert_eq!(Locator::new(&b).approach("Side Rd", "Main St", "SB", 150.0).designation, Designation::Proxy);
}
#[test]
fn t13_10_a_250_metre_window_is_only_ever_a_proxy() {
    let b = town();
    let l = Locator::new(&b);
    let a = l.approach("Main St", "Side Rd", "EB", 250.0);
    assert_eq!(a.designation, Designation::Proxy);
    assert!((a.length_m - 250.0).abs() < 1e-6);
    let p = &a.pieces[0];
    assert!((p.from_m - 150.0).abs() < 0.05 && (p.to_m - 400.0).abs() < 0.05, "the last 250 m: {p:?}");
    let s = l.along(&[1, 2], 150.0).unwrap();
    assert!((s.pieces[0].from_m - p.from_m).abs() < 0.05 && s.designation == Designation::Proxy);
    assert_eq!(LonLat { lon: 0.0, lat: 0.0 }, LonLat { lon: 0.0, lat: 0.0 });
}

/// lengths are whole millimetres rounded up
/// positions along the edge must use the same scale
/// otherwise a window drawn to the stop line ends short of the cars that stand there
#[test]
fn a_window_to_the_junction_ends_at_the_edge_end_to_the_millimetre() {
    use lco_core::units::Mm;
    for k in 0..40 {
        // slanted so that the length has a fraction of a millimetre
        // two ways so that the edge is a collapsed chain with a node inside
        let y = 100.0 + 7.0 * f64::from(k);
        let b = Map::new()
            .node(1, 0.0, 0.0)
            .node(2, 150.0, y / 2.0 + 3.0)
            .node(3, 300.0, y)
            .node(4, 300.0, y + 200.0)
            .node(5, 300.0, y - 90.0)
            .node(6, 500.0, y)
            .way(1, &[1, 2], json!({"name": "Main Street"}))
            .way(2, &[2, 3], json!({"name": "Main Street"}))
            .way(4, &[3, 6], json!({"name": "Main Street"}))
            .way(3, &[4, 3, 5], json!({"name": "Side Road"}))
            .build();
        let l = Locator::new(&b);
        let stated = l.along(&[1, 2, 3], 20.0).unwrap();
        let walked = l.approach("Main St", "Side Rd", "EB", 250.0);
        for a in [&stated, &walked] {
            let p = a.pieces.last().unwrap();
            let e = b.edges.iter().find(|e| e.id.0 == p.edge).unwrap();
            assert_eq!(Mm::from_m(p.to_m).unwrap(), Mm::from_m(e.length_m).unwrap(), "case {k}: {p:?} on {} m", e.length_m);
        }

        let inner = l.along(&[1, 2], 0.0).unwrap();
        let bend = 150.0_f64.hypot(y / 2.0 + 3.0);
        assert!((inner.pieces[0].to_m - bend).abs() < 0.01 && inner.pieces.len() == 1, "{inner:?}");
    }
}
