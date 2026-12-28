//! normal_day SCENARIO [SEED] asks whether ordinary traffic flows when nothing happens
//! runs the scenario without people or cues or disruptions and lists where vehicles are stuck
use lco_core::EdgeIx;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut sc = lco_core::Scenario::load(a[1].as_ref()).unwrap();
    sc.cue.clear();
    sc.disruption.clear();
    sc.person.clear();
    sc.household.clear();
    let m = std::sync::Arc::new(lco_sim::Model::new(sc, vec![]).unwrap());
    let mut s = lco_sim::Sim::new(m.clone(), a.get(2).map_or(1, |x| x.parse().unwrap()), lco_sim::Trace::None).unwrap();
    for h in 1..=a.get(3).map_or(7, |x| x.parse().unwrap()) {
        while !s.is_finished() && s.now_ms() < h * 3_600_000 {
            s.step().unwrap();
        }
        let r = s.summary();
        println!(
            "hour {h}: arrived {} inside {} waiting to enter {} reroutes {}",
            r.background_vehicles_crossed, s.traffic.st.in_network, s.traffic.st.in_origin, r.reroutes
        );
        if h != 2 && h != 4 && h != 7 {
            continue;
        }
        let (bins, _) = s.traffic.measurements();
        let n = m.net.edges.len();
        let per_edge = bins.len() / n;
        let last = (s.now_ms() / 900_000 - 1) as usize;
        let v: Vec<_> = (0..n)
            .map(|e| {
                let ix = EdgeIx(e as u32);
                let x = &m.net.edges[e];
                let sc = &m.sc.edge[e];
                assert_eq!(sc.id, x.id);
                // mean over the last quarter hour and not the instant
                // which always falls at the start of a cycle
                let fill =
                    bins[e * per_edge + last].time_ms as f64 / 900_000.0 / (sc.length_m * f64::from(sc.lanes) * sc.jam_pcu_per_m_lane);
                (s.traffic.origin_len(ix), fill, e)
            })
            .collect();
        let full = v.iter().filter(|x| x.1 > 0.6).count();
        println!("  edges over 60% full: {full}; vehicles waiting to enter: {}", v.iter().map(|x| x.0).sum::<usize>());
        let fill: Vec<f64> = v.iter().map(|x| x.1).collect();
        let mut heads: Vec<_> = v
            .iter()
            .filter(|(o, f, e)| {
                let out: Vec<usize> = m.net.edge_states[*e]
                    .iter()
                    .flat_map(|t| m.net.states[*t as usize].succ.iter().map(|x| m.net.states[x.0 as usize].edge.idx()))
                    .collect();
                (*f > 0.6 || *o > 20) && !out.is_empty() && out.iter().all(|x| fill[*x] < 0.4)
            })
            .map(|x| (x.0, x.1, x.2))
            .collect();
        heads.sort_by(|x, y| m.sc.edge[y.2].length_m.total_cmp(&m.sc.edge[x.2].length_m));
        for (o, fill, e) in heads.iter().take(40) {
            let x = &m.sc.edge[*e];
            let signal = m.sc.signal.iter().find(|z| z.node == x.to).map(|z| {
                let k = m.sc.movement.iter().find(|q| q.from_edge == x.id).and_then(|q| q.phase);
                let g: f64 = z.green.iter().filter(|g| Some(g.phase) == k).map(|g| g.end_s - g.start_s).sum();
                format!("green {g:.0}/{:.0}", z.cycle_s)
            });
            let stop = m.sc.junction.iter().any(|j| j.node == x.to);
            let flow = bins[*e * per_edge + last].distance_mm as f64 / 1000.0 / x.length_m * 4.0;
            println!(
                "  {o:>4} waiting {:>4.0}% full, {flow:>5.0}/h of {:>5.0}  {} {} ({} lanes, {:.0} m, -> {}) {} {}",
                fill * 100.0,
                x.q_pcu_h_lane * f64::from(x.lanes),
                x.id,
                x.name,
                x.lanes,
                x.length_m,
                x.to,
                signal.unwrap_or_default(),
                if stop { "all-way stop" } else { "" }
            );
        }
    }
}
