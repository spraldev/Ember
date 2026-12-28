//! detectors on the running kernel checked against vehicle counts that do not use them
mod common;
use common::*;
use lco_core::EdgeIx;
use lco_core::scenario::*;
use lco_traffic::detector::{Edie, Span};
use lco_traffic::kernel::*;
use lco_traffic::{Dest, NetOptions, Network, Traffic, VehicleSpec};
use std::sync::Arc;

/// two edges of awkward length
/// the signal between them is green a third of the time
fn road() -> Scenario {
    let mut sc = scenario(&[e("a", "A", "B", 203.457), e("b", "B", "C", 151.003)]);
    sc.movement = vec![Movement { phase: Some(0), ..movement("a", "b") }];
    sc.signal = vec![Signal {
        node: "B".into(),
        cycle_s: 60.0,
        offset_s: 0.0,
        lost_s: 0.0,
        green: vec![Green { phase: 0, start_s: 40.0, end_s: 60.0 }],
        conflicts: vec![],
    }];
    sc
}
/// detectors as an edge plus from and to in millimetres
fn traffic(spans: &[&[(&str, i64, i64)]], cars: u64) -> Traffic {
    let sc = road();
    sc.validate().unwrap();
    let net = Arc::new(Network::compile(&sc, NetOptions { cell_s: 4.0 }).unwrap());
    let ix = |n: &str| net.edge(&n.into()).unwrap();
    let det = spans.iter().map(|d| d.iter().map(|&(e, from_mm, to_mm)| (ix(e), Span { from_mm, to_mm })).collect()).collect();
    let (from, to) = (ix("a"), ix("b"));
    let routing = RoutingRt { cooldown_ms: 60_000, hysteresis: 0.1, lag_ms: 0 };
    let mut t = Traffic::new(net, vec![PortalRt { edge: to, q_mpcu_h: 1_000_000_000 }], routing, det, vec![], 1_800);
    for uid in 0..cars {
        let pcu = lco_core::units::MilliPcu(1000);
        t.add_vehicle(VehicleSpec { uid, class: VehicleClass::Car, pcu, dest: Dest::Portal(0), compliant: true }, from, 0);
    }
    t
}
fn sum(b: &[Edie]) -> Edie {
    b.iter().fold(Edie::default(), |a, b| a.merge(*b))
}
/// vehicle milliseconds and exits per edge from the counts at every tick alone
fn drive(t: &mut Traffic, ticks: u32) -> ([i64; 2], [i64; 2]) {
    let mut out = StepOut::default();
    let (mut time, mut left) = ([0; 2], [0; 2]);
    let mut entered = [0_i64; 2];

    for _ in 0..ticks {
        t.step(&mut out);
        for (_, e) in &out.entered {
            entered[e.idx()] += 1;
        }
        for k in 0..2 {
            // moves take effect at the end of a tick so this count holds for the whole next one
            time[k] += i64::from(t.st.edge_count[k]) * t.net.dt_ms;
        }
    }
    for k in 0..2 {
        time[k] -= i64::from(t.st.edge_count[k]) * t.net.dt_ms;
        left[k] = entered[k] - i64::from(t.st.edge_count[k]);
    }
    (time, left)
}

const A: i64 = 203_457;
const B: i64 = 151_003;

#[test]
fn speed_is_distance_over_time_with_the_stops_in_it() {
    let mut t = traffic(&[&[("a", 0, A)], &[("b", 0, B)], &[("a", 0, A), ("b", 0, B)]], 12);
    let (time, left) = drive(&mut t, 600);
    assert_eq!((t.st.in_network, left), (0, [12, 12]));
    let d = t.measurements().1;
    for (k, len) in [(0, A), (1, B)] {
        let e = sum(&d[k].bins);
        assert_eq!((e.distance_mm, e.time_ms), (12 * len, time[k]), "edge {k}");
    }
    let both = sum(&d[2].bins);
    assert_eq!((both.distance_mm, both.time_ms), (12 * (A + B), time[0] + time[1]));
    // waiting at red more than doubles the time on the approach and only there
    assert!(sum(&d[0].bins).speed_mps().unwrap() < 12.5 / 2.0 && sum(&d[1].bins).speed_mps().unwrap() > 11.0);
}

#[test]
fn cars_still_waiting_at_the_line_are_measured_while_they_wait() {
    // at 38 s the first cars stand at red
    // one millimetre upstream nobody stands
    let mut t = traffic(&[&[("a", 0, A)], &[("a", 0, A - 1)], &[("a", A - 1, A)], &[("b", 0, B)]], 2);
    let (time, _) = drive(&mut t, 38);
    let d: Vec<Edie> = t.measurements().1.iter().map(|d| sum(&d.bins)).collect();
    assert_eq!(d[0].time_ms, time[0]);
    assert_eq!((d[1].time_ms + d[2].time_ms, d[1].distance_mm + d[2].distance_mm), (d[0].time_ms, d[0].distance_mm));
    assert!(d[2].time_ms > 20_000, "the wait is at the line: {:?}", d[2]);
    assert_eq!(d[3].speed_mps(), None, "nobody has crossed");
}

#[test]
fn adjacent_and_repeated_spans_never_count_a_vehicle_second_twice() {
    let cuts = [0, 1, 40_000, 50_864, 101_728, 180_000, A - 1, A];
    let parts: Vec<Vec<(&str, i64, i64)>> = cuts.windows(2).map(|w| vec![("a", w[0], w[1])]).collect();
    let whole = vec![("a", 0, A)];
    let pieces: Vec<(&str, i64, i64)> = parts.iter().flatten().copied().collect();
    let overlapping = vec![("a", 0, 150_000), ("a", 100_000, A), ("a", 0, A)];
    let mut all: Vec<&[(&str, i64, i64)]> = vec![&whole, &pieces, &overlapping];
    all.extend(parts.iter().map(Vec::as_slice));
    let mut t = traffic(&all, 9);
    drive(&mut t, 100);
    let d = t.measurements().1;
    for k in 0..d[0].bins.len() {
        let pair = |e: Edie| (e.distance_mm, e.time_ms);
        let want = pair(d[0].bins[k]);
        assert_eq!(pair(d[1].bins[k]), want, "one detector made of pieces");
        assert_eq!(pair(d[2].bins[k]), want, "one detector with overlapping pieces");
        assert_eq!(pair(d[3..].iter().fold(Edie::default(), |a, x| a.merge(x.bins[k]))), want, "a detector per piece");
    }
    assert_eq!(t.net.edges[EdgeIx::from_usize(0).idx()].length.0, A);
}
