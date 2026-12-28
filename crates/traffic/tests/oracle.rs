//! independent references
//! nothing here calls the production transition functions except to get the values under test
mod common;
use common::*;
use lco_core::scenario::*;
use lco_traffic::Dest;
use lco_traffic::fractional::FractionalRoad;
use lco_traffic::routing::{Tree, UNREACHABLE, Weights};
use lco_traffic::{NetOptions, Network};
use proptest::prelude::*;

/// scalar fractional ctm written from the equations and not from ctm.rs
fn oracle_step(n: &[f64; 3]) -> ([f64; 3], [f64; 3]) {
    let s = |x: f64| if x < 3.0 { x } else { 3.0 };
    let r = |x: f64| {
        let y = (20.0 - x) * 0.25;
        y.clamp(0.0, 3.0)
    };
    let f = [s(n[0]).min(r(n[1])), s(n[1]).min(r(n[2])), s(n[2])];
    ([n[0] - f[0], n[1] + f[0] - f[1], n[2] + f[1] - f[2]], f)
}

#[test]
fn fractional_reference_matches_published_steps() {
    let mut n = [10.0, 19.0, 0.0];
    let mut road = FractionalRoad::new(n.to_vec(), 20.0, 3.0, 1.0, 0.25);
    let want = [([9.75, 16.25, 3.0], [0.25, 3.0, 0.0]), ([8.8125, 14.1875, 3.0], [0.9375, 3.0, 3.0])];
    for (wn, wf) in want {
        let (next, f) = oracle_step(&n);
        assert_eq!((next, f), (wn, wf), "oracle disagrees with the worked example");
        assert_eq!(road.step(), wf.to_vec());
        assert_eq!(road.n, wn.to_vec());
        n = next;
    }
    assert_eq!(road.discharged, 3.0);
    for _ in 0..200 {
        let (next, f) = oracle_step(&n);
        let g = road.step();
        for i in 0..3 {
            assert!((f[i] - g[i]).abs() < 1e-12 && (next[i] - road.n[i]).abs() < 1e-12);
        }
        n = next;
    }
}

fn cumulative(discrete_cell_s: f64, ticks: u32) -> (Vec<f64>, Vec<f64>) {
    // 1 km fed at 0.4/s into a 0.25/s exit
    let mut r = Rig::new(&scenario(&[e("a", "A", "B", 1000.0)]), discrete_cell_s, &[("a", 900.0)]);
    let cells = r.t.net.edges[0].cells as usize;
    let l = 1000.0 / cells as f64;
    let mut f = FractionalRoad::new(vec![0.0; cells], 0.14 * l, 0.5, 12.5 / l, 5.0 / l);
    f.sink = 0.25;
    let (mut dis, mut fra, mut due, mut uid) = (vec![], vec![], 0.0, 0);

    for _ in 0..ticks {
        due += 0.4;
        f.backlog += 0.4;
        while due >= 1.0 {
            r.car(uid, "a", Dest::Portal(0));
            uid += 1;
            due -= 1.0;
        }
        r.step();
        f.step();
        dis.push(r.arrived.len() as f64);
        fra.push(f.discharged);
    }
    (dis, fra)
}

#[test]
fn discrete_kernel_tracks_fractional_reference() {
    for cell_s in [2.0, 4.0, 8.0] {
        let (d, f) = cumulative(cell_s, 1500);
        let worst = d.iter().zip(&f).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        // a coarse fractional ctm disperses the leading edge and the discrete kernel does not
        assert!(worst <= 6.0, "cell_s {cell_s}: cumulative curves differ by {worst} vehicles");
        let (n, m) = (d.len() - 1, 500);
        let rate = (d[n] - d[m]) / (n - m) as f64;
        assert!((rate - 0.25).abs() < 0.005, "discharge {rate}/s");
    }
}

#[test]
fn queue_tail_moves_at_the_triangular_shock_speed() {
    // arrivals of q1 = 0.4/s at free flow give k1 = 0.032/m
    // a 0.25/s exit gives the congested state k2 = k_jam - q2/w = 0.14 - 0.05 = 0.09/m
    // so the tail moves at (0.25 - 0.4) / (0.09 - 0.032)
    let want = (0.25 - 0.4) / (0.09 - 0.4 / 12.5);
    let mut r = Rig::new(&scenario(&[e("a", "A", "B", 3000.0)]), 4.0, &[("a", 900.0)]);
    let (mut due, mut uid, mut tail) = (0.0, 0, vec![]);
    for t in 0..1100 {
        due += 0.4;
        while due >= 1.0 {
            r.car(uid, "a", Dest::Portal(0));
            uid += 1;
            due -= 1.0;
        }
        r.step();
        // tail = most upstream cell denser than midway between the two states on a 3-cell mean
        let dens: Vec<f64> = r.t.net.slots.iter().enumerate().map(|(s, x)| r.t.slot_occupancy_mpcu(s) as f64 / x.length.0 as f64).collect();
        if let Some(i) = (1..dens.len() - 1).find(|&i| (dens[i - 1] + dens[i] + dens[i + 1]) / 3.0 > 0.061) {
            tail.push((f64::from(t), i as f64 * 50.0));
        }
    }

    let pts: Vec<_> = tail.into_iter().filter(|p| p.0 > 450.0).collect();
    let (mt, mx) = (pts.iter().map(|p| p.0).sum::<f64>() / pts.len() as f64, pts.iter().map(|p| p.1).sum::<f64>() / pts.len() as f64);
    let slope = pts.iter().map(|p| (p.0 - mt) * (p.1 - mx)).sum::<f64>() / pts.iter().map(|p| (p.0 - mt).powi(2)).sum::<f64>();
    assert!((slope / want - 1.0).abs() < 0.15, "tail speed {slope:.3} m/s, theory {want:.3} m/s");
}

#[test]
fn refinement_reports_no_growing_bias() {
    // halving dt and the cell together must not move the clearance time materially
    let clear = |tick_ms: i64, cell_s: f64| {
        let mut sc = scenario(&[e("a1", "A", "M", 400.0), e("a2", "B", "M", 400.0), e("m", "M", "Z", 600.0)]);
        sc.run.tick_ms = tick_ms;
        let mut r = Rig::new(&sc, cell_s, &[("m", 1.0e6)]);
        for i in 0..120 {
            r.car(i, if i % 2 == 0 { "a1" } else { "a2" }, Dest::Portal(0));
        }
        f64::from(r.until_empty(4000)) * tick_ms as f64 / 1000.0
    };
    let t = [clear(1000, 8.0), clear(500, 4.0), clear(250, 2.0)];
    // theory: 32 s to the merge and 48 s beyond it plus 119 headways of 2 s
    for x in t {
        assert!((x - 318.0).abs() / 318.0 < 0.03, "{t:?}");
    }
    // known integer bias: 12.5 m cells hold 1.75 pcu
    // that is room for one car and costs about 4%
    let tiny = clear(250, 1.0);
    assert!((0.0..0.05).contains(&(tiny / 318.0 - 1.0)), "{tiny}");
}

fn random_scenario(n: usize, links: &[(usize, usize, u32)]) -> Scenario {
    const NAMES: [&str; 9] = ["n0", "n1", "n2", "n3", "n4", "n5", "n6", "n7", "n8"];
    const IDS: [&str; 24] = [
        "e00", "e01", "e02", "e03", "e04", "e05", "e06", "e07", "e08", "e09", "e10", "e11", "e12", "e13", "e14", "e15", "e16", "e17",
        "e18", "e19", "e20", "e21", "e22", "e23",
    ];
    let es: Vec<E> =
        links.iter().take(IDS.len()).enumerate().map(|(i, &(a, b, l))| e(IDS[i], NAMES[a % n], NAMES[b % n], f64::from(l))).collect();
    scenario(&es)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1000, ..ProptestConfig::default() })]

    #[test]
    fn shortest_paths_match_floyd_warshall(
        n in 2usize..8,
        links in prop::collection::vec((0usize..8, 0usize..8, 10u32..900), 2..18),
    ) {
        let links: Vec<_> = links.into_iter().filter(|l| l.0 % n != l.1 % n).collect();
        prop_assume!(links.len() >= 2);
        let sc = random_scenario(n, &links);
        let net = Network::compile(&sc, NetOptions::default()).unwrap();
        let w = Weights::free_flow(&net);
        let m = net.edges.len();
        const BIG: i64 = 1 << 50;
        // d[i][j] is the cost from the start of i to the start of j over legal turns
        let mut d = vec![vec![BIG; m]; m];
        for (i, row) in d.iter_mut().enumerate() {
            row[i] = 0;
            let ei = &net.edges[i];
            let outs: Vec<usize> = (0..m).filter(|&j| net.edges[j].from == ei.to).collect();
            let dead_end = outs.iter().all(|&j| net.edges[j].to == ei.from);
            for j in outs {
                if dead_end || net.edges[j].to != ei.from {
                    row[j] = row[j].min(w.ms[i]);
                }
            }
        }
        for k in 0..m { for i in 0..m { for j in 0..m {
            d[i][j] = d[i][j].min(d[i][k] + d[k][j]);
        }}}
        for t in 0..m {
            let tree = Tree::build(&net, &w, VehicleClass::Car, lco_core::EdgeIx(t as u32), w.ms[t]);
            for i in 0..m {
                let want = if d[i][t] >= BIG { UNREACHABLE } else { d[i][t] + w.ms[t] };
                let got = tree.cost[net.edge_states[i][0] as usize];
                prop_assert_eq!(got, want, "edge {} to {}", i, t);
                prop_assert_eq!(tree.path(&net, net.edge_states[i][0]).is_some(), want < UNREACHABLE);
            }
        }
    }

    /// conservation and storage and identity on random systems with mixed classes and closures
    /// Rig::step recomputes every redundant quantity after each tick
    #[test]
    fn random_systems_conserve_vehicles(
        n in 2usize..7,
        links in prop::collection::vec((0usize..7, 0usize..7, 8u32..300), 2..14),
        cars in prop::collection::vec((0usize..14, 0u32..60, prop::bool::weighted(0.2)), 1..40),
        shut in prop::collection::vec((0usize..14, 0u32..80, 1u32..60, prop::bool::ANY), 0..4),
        sink in 0usize..14,
    ) {
        let links: Vec<_> = links.into_iter().filter(|l| l.0 % n != l.1 % n).collect();
        prop_assume!(links.len() >= 2);
        let sc = random_scenario(n, &links);
        let ids: Vec<String> = sc.edge.iter().map(|e| e.id.0.clone()).collect();
        let m = ids.len();
        let sink_id = ids[sink % m].clone();
        let mut r = Rig::new(&sc, 4.0, &[(sink_id.as_str(), 700.0)]);
        for t in 0..160u32 {
            for (i, c) in cars.iter().enumerate().filter(|(_, c)| c.1 == t) {
                let (class, pcu) = if c.2 { (VehicleClass::Bus, 2.0) } else { (VehicleClass::Car, 1.0) };
                r.vehicle(i as u64, &ids[c.0 % m], Dest::Portal(0), class, pcu, i % 2 == 0);
            }
            for &(eix, start, len, hard) in &shut {
                let on = (start..start + len).contains(&t);
                let c = r.control(&ids[eix % m]);
                if hard { c.block = on } else { c.ban = on }
            }
            if t % 30 == 0 { r.t.publish(&[], true); }
            r.step();
        }
        let added = cars.iter().filter(|c| c.1 < 160).count() as u32;
        prop_assert_eq!(r.t.st.in_network + r.t.st.in_origin + r.arrived.len() as u32, added);
        let mut ids: Vec<u64> = r.arrived.iter().map(|a| a.1).collect();
        ids.sort_unstable();
        ids.dedup();
        prop_assert_eq!(ids.len(), r.arrived.len());
    }
}
