//! T05 discrete service and T06 junctions with spillback
mod common;
use common::*;
use lco_core::scenario::*;
use lco_traffic::Dest;

const P0: Dest = Dest::Portal(0);
const P1: Dest = Dest::Portal(1);
const FREE: f64 = 1.0e6;

fn signalised(green: &[(u32, f64, f64)], cycle: f64, offset: f64, lost: f64) -> Scenario {
    let mut sc = scenario(&[e("a", "A", "B", 200.0), e("b", "B", "C", 1000.0)]);
    sc.movement = vec![Movement { phase: Some(0), ..movement("a", "b") }];
    sc.signal = vec![Signal {
        node: "B".into(),
        cycle_s: cycle,
        offset_s: offset,
        lost_s: lost,
        green: green.iter().map(|&(phase, start_s, end_s)| Green { phase, start_s, end_s }).collect(),
        conflicts: vec![],
    }];
    sc
}

#[test]
fn t05_11_zero_green_gives_zero_flow() {
    let mut r = Rig::new(&signalised(&[(1, 0.0, 30.0)], 60.0, 0.0, 0.0), 4.0, &[("b", FREE)]);
    for i in 0..10 {
        r.car(i, "a", P0);
    }
    r.run(600);
    assert_eq!(r.count("b"), 0);
    assert!(r.arrived.is_empty());
}

#[test]
fn t05_12_1800_per_hour_serves_30_cars_in_60_eligible_seconds() {
    // 12.5 m cells so service starts on the tick after entry
    // 200 cars keep the queue saturated
    let sc = scenario(&[e("a", "A", "B", 500.0), e("b", "B", "C", 1000.0)]);
    let mut r = Rig::new(&sc, 1.0, &[("b", FREE)]);
    for i in 0..200 {
        r.car(i, "a", P0);
    }
    let b = r.ix("b");
    r.run(300);
    let first = r.entered.iter().find(|x| x.2 == b).unwrap().0;
    let served = r.entered.iter().filter(|x| x.2 == b && x.0 < first + 60).count();
    assert_eq!(served, 30);
}

#[test]
fn t05_13_idle_red_never_accumulates_burst() {
    let mut r = Rig::new(&signalised(&[(0, 100.0, 200.0)], 200.0, 0.0, 0.0), 1.0, &[("b", FREE)]);
    for i in 0..40 {
        r.car(i, "a", P0);
    }
    r.run(100);
    let last = r.t.net.edges[r.ix("a").idx()].slots().last().unwrap();
    assert_eq!(r.t.send_credit(last), 0, "a queue waiting at red has saved service");
    let b = r.ix("b");
    r.run(10);
    // ten green seconds at 0.5/s give five cars and not five plus a stored burst
    assert_eq!(r.entered.iter().filter(|x| x.2 == b).count(), 5);
}

#[test]
fn t05_14_two_pcu_bus_served_after_four_half_credits() {
    let sc = scenario(&[e("a", "A", "B", 50.0), e("b", "B", "C", 1000.0)]);
    let mut r = Rig::new(&sc, 1.0, &[("b", FREE)]);
    r.vehicle(1, "a", P0, VehicleClass::Bus, 2.0, true);
    r.control("a").block = true;
    r.run(20);
    r.control("a").block = false;
    r.run(30);
    let last = r.t.net.edges[r.ix("a").idx()].slots().last().unwrap();
    assert_eq!(r.t.slot_queue(last).count(), 0);

    let mut r = Rig::new(&sc, 4.0, &[("b", FREE)]);
    r.vehicle(1, "a", P0, VehicleClass::Bus, 2.0, true);
    r.run(3);
    r.control("a").block = true;
    r.run(20);
    r.control("a").block = false;
    for k in 1..=3 {
        r.step();
        assert_eq!(r.count("b"), 0, "served after only {k} half credits");
    }
    r.step();
    assert_eq!(r.count("b"), 1);
}

#[test]
fn t05_15_one_pcu_gap_rejects_bus() {
    // the destination cell stores 3 pcu and two stationary cars leave a gap of one
    let sc = scenario(&[e("a", "A", "B", 100.0), e("b", "B", "C", 3.0 / 0.14)]);
    let mut r = Rig::new(&sc, 1.0, &[("b", 0.0)]);
    r.car(1, "b", P0);
    r.car(2, "b", P0);
    r.vehicle(3, "a", P0, VehicleClass::Bus, 2.0, true);
    r.run(200);
    assert_eq!((r.count("a"), r.count("b")), (1, 2));
    r.car(4, "a", P0); // blocked behind the bus even though it alone would fit
    r.run(100);
    assert_eq!((r.count("a"), r.count("b")), (2, 2));
}

#[test]
fn t05_16_service_residual_survives_checkpoint() {
    // q = 0.2777... per tick leaves a residual after almost every departure
    let sc = scenario(&[e("a", "A", "B", 200.0).q(1000.0), e("b", "B", "C", 400.0)]);
    let mut r = Rig::new(&sc, 1.0, &[("b", FREE)]);
    for i in 0..60 {
        r.car(i, "a", P0);
    }
    r.control("b").ban = true; // build a standing queue so departures are delayed ones
    r.run(77);
    r.control("b").ban = false;
    while r.t.net.slots.iter().enumerate().all(|(i, _)| r.t.send_credit(i) <= 0) {
        r.step();
        assert!(r.t.st.tick < 200, "no residual to test");
    }
    let s = serde_json::to_string(&r.t.st).unwrap();
    let mut fork = r.t.clone();
    fork.st = serde_json::from_str(&s).unwrap();
    assert_eq!(fork.st, r.t.st);
    let mut out = Default::default();
    for _ in 0..200 {
        r.step();
        fork.step(&mut out);
    }
    assert_eq!(fork.st, r.t.st);
}

#[test]
fn t05_17_head_wait_is_never_negative() {
    let mut r = Rig::new(&signalised(&[(0, 0.0, 20.0)], 60.0, 0.0, 0.0), 4.0, &[("b", FREE)]);
    for i in 0..30 {
        r.car(i, "a", P0);
    }
    let last = r.t.net.edges[r.ix("a").idx()].slots().last().unwrap();
    let mut longest = 0;
    for _ in 0..300 {
        r.step();
        for s in 0..r.t.net.slots.len() {
            assert!(r.t.head_wait_ms(s).unwrap_or(0) >= 0);
        }
        longest = longest.max(r.t.head_wait_ms(last).unwrap_or(0));
    }
    assert!((38_000..=42_000).contains(&longest), "head waits out one 40 s red, got {longest}");
}

#[test]
fn t05_18_outflow_never_exceeds_snapshot_occupancy() {
    let sc = scenario(&[e("a", "A", "B", 100.0).lanes(3), e("b", "B", "C", 300.0).lanes(3)]);
    let mut r = Rig::new(&sc, 1.0, &[("b", FREE)]);
    for i in 0..100 {
        r.car(i, "a", P0);
    }
    for _ in 0..200 {
        let before: Vec<Vec<_>> = (0..r.t.net.slots.len()).map(|s| r.t.slot_queue(s).collect()).collect();
        r.step();
        for (s, q) in before.iter().enumerate() {
            let left = q.iter().filter(|v| r.t.st.vehicles[v.0 as usize].slot != s as u32).count();
            assert!(left <= q.len());
            assert!(q[..left].iter().all(|v| r.t.st.vehicles[v.0 as usize].slot != s as u32));
        }
    }
}

#[test]
fn t05_19_inflows_bounded_by_receiving() {
    // two saturated approaches into one lane
    // arrivals over any window stay within q * t + 1 vehicle
    let sc = scenario(&[e("a1", "A", "M", 200.0), e("a2", "B", "M", 200.0), e("m", "M", "Z", 2000.0)]);
    let mut r = Rig::new(&sc, 1.0, &[("m", FREE)]);
    for i in 0..200 {
        r.car(i, if i % 2 == 0 { "a1" } else { "a2" }, P0);
    }
    r.run(300);
    let m = r.ix("m");
    let t: Vec<u32> = r.entered.iter().filter(|x| x.2 == m).map(|x| x.0).collect();
    assert!(t.len() > 100);
    for i in 0..t.len() {
        for j in i..t.len() {
            assert!((j - i + 1) as f64 <= f64::from(t[j] - t[i] + 1) * 0.5 + 1.0);
        }
    }
}

#[test]
fn t05_20_full_cell_cannot_use_same_tick_outflow() {
    // b stores exactly one car
    // a follower may enter only on the tick after it empties
    let sc = scenario(&[e("a", "A", "B", 100.0), e("b", "B", "C", 12.5).cars(), e("c", "C", "D", 500.0)]);
    let mut r = Rig::new(&sc, 1.0, &[("c", FREE)]);
    for i in 0..5 {
        r.car(i, "a", P0);
    }
    let (b, c) = (r.ix("b"), r.ix("c"));
    r.run(100);

    for i in 1..5u64 {
        let enters = r.entered.iter().find(|x| x.1 == i && x.2 == b).unwrap().0;
        let clears = r.entered.iter().find(|x| x.1 == i - 1 && x.2 == c).unwrap().0;
        assert!(enters > clears, "car {i} entered at {enters}, predecessor left at {clears}");
    }
}

#[test]
fn t05_21_minimum_travel_clock_enforced() {
    // 1000 m at 12.5 m/s is 80 s however it is divided into cells
    for cell_s in [1.0, 4.0, 7.0, 80.0] {
        let mut r = Rig::new(&scenario(&[e("a", "A", "B", 1000.0)]), cell_s, &[("a", FREE)]);
        r.car(1, "a", P0);
        r.run(100);
        let t = r.arrived[0].0 - r.entered[0].0;
        assert!((80..=81).contains(&t), "cell_s {cell_s}: {t}");
    }
}

#[test]
fn t05_22_no_identity_moves_twice_per_tick() {
    let sc = scenario(&[e("a", "A", "B", 12.5), e("b", "B", "C", 12.5), e("c", "C", "D", 12.5)]);
    let mut r = Rig::new(&sc, 1.0, &[("c", FREE)]);
    r.car(1, "a", P0);
    for _ in 0..10 {
        let before = r.entered.len();
        r.step();
        assert!(r.entered.len() - before <= 1);
    }
    let ticks: Vec<u32> = r.entered.iter().map(|x| x.0).collect();
    assert!(ticks.windows(2).all(|w| w[1] > w[0]), "{ticks:?}");
}

#[test]
fn t05_24_fixed_point_long_run_has_no_systematic_loss() {
    // 1000 veh/h is 0.2777... per tick
    // ten hours must serve 10000 cars without rounding losses adding up
    let sc = scenario(&[e("a", "A", "B", 60.0).q(1000.0), e("b", "B", "C", 60.0)]);
    let mut r = Rig::new(&sc, 4.0, &[("b", FREE)]);
    let (b, mut served, mut uid) = (r.ix("b"), 0u32, 0);
    let mut first = 0;
    while r.t.st.tick < 36_050 {
        while r.t.st.in_origin < 3 {
            r.car(uid, "a", P0);
            uid += 1;
        }
        r.t.step(&mut r.out);
        let n = r.out.entered.iter().filter(|x| x.1 == b).count() as u32;
        if n > 0 && first == 0 {
            first = r.t.st.tick;
        }
        if first > 0 && r.t.st.tick < first + 36_000 {
            served += n;
        }
    }
    assert!((9_999..=10_001).contains(&served), "{served}");
}

#[test]
fn t06_01_free_cell_reaches_next_at_expected_tick() {
    let sc = scenario(&[e("a", "A", "B", 50.0), e("b", "B", "C", 50.0)]);
    let mut r = Rig::new(&sc, 4.0, &[("b", FREE)]);
    r.car(1, "a", P0);
    r.run(20);
    // on the road at tick 1 and 50 m at 12.5 m/s is 4 s per edge
    assert_eq!(r.entered, vec![(1, 1, r.ix("a")), (5, 1, r.ix("b"))]);
    assert_eq!(r.arrived, vec![(9, 1)]);
}

#[test]
fn t06_02_three_cells_need_at_least_three_steps() {
    let mut r = Rig::new(&scenario(&[e("a", "A", "B", 37.5)]), 1.0, &[("a", FREE)]);
    assert_eq!(r.t.net.edges[0].cells, 3);
    r.car(1, "a", P0);
    r.run(10);
    assert!(r.arrived[0].0 - r.entered[0].0 >= 3);
}

#[test]
fn t06_03_empty_road_stays_empty() {
    let mut r = Rig::new(&scenario(&[e("a", "A", "B", 500.0)]), 4.0, &[("a", FREE)]);
    r.run(500);
    assert_eq!((r.t.st.moves_total, r.t.st.in_network), (0, 0));
}

#[test]
fn t06_04_queue_fills_downstream_before_upstream() {
    let mut r = Rig::new(&scenario(&[e("a", "A", "B", 500.0)]), 4.0, &[("a", 0.0)]);
    for i in 0..100 {
        r.car(i, "a", P0);
    }
    let full = |r: &Rig, s: usize| r.t.slot_occupancy_mpcu(s) + 1000 > r.t.net.slots[s].storage.0;
    let mut when = vec![None; r.t.net.slots.len()];
    for _ in 0..600 {
        r.step();
        for s in 0..when.len() {
            if when[s].is_none() && full(&r, s) {
                when[s] = Some(r.t.st.tick);
            }
        }
    }
    let when: Vec<u32> = when.into_iter().map(Option::unwrap).collect();
    assert!(when.windows(2).all(|w| w[0] > w[1]), "{when:?}");
}

#[test]
fn t06_05_upstream_backlog_conserved() {
    let mut r = Rig::new(&scenario(&[e("a", "A", "B", 100.0)]), 4.0, &[("a", 0.0)]);
    for i in 0..50 {
        r.car(i, "a", P0);
    }
    r.run(300);
    assert_eq!(r.t.st.in_network + r.t.st.in_origin, 50);
    assert_eq!(r.t.origin_len(r.ix("a")) as u32, r.t.st.in_origin);
    assert!(r.t.st.in_origin >= 36);
}

#[test]
fn t06_06_unblocked_queue_drains() {
    let mut r = Rig::new(&scenario(&[e("a", "A", "B", 200.0), e("b", "B", "C", 200.0)]), 4.0, &[("b", FREE)]);
    r.control("b").ban = true;
    for i in 0..20 {
        r.car(i, "a", P0);
    }
    r.run(200);
    assert_eq!(r.count("b"), 0);
    r.control("b").ban = false;
    r.until_empty(200);
    assert_eq!(r.arrived.len(), 20);
}

#[test]
fn t06_07_red_blocks_turn() {
    let mut r = Rig::new(&signalised(&[(0, 30.0, 60.0)], 60.0, 0.0, 0.0), 4.0, &[("b", FREE)]);
    r.car(1, "a", P0);
    r.run(29);
    assert_eq!((r.count("a"), r.count("b")), (1, 0));
    r.run(5);
    assert_eq!(r.count("b"), 1);
}

#[test]
fn t06_08_green_offset_wraps_cycle() {
    // green [0,20) with offset 50 in a 60 s cycle is green during [50,60) and [0,10)
    let sc = signalised(&[(0, 0.0, 20.0)], 60.0, 50.0, 0.0);
    let r = Rig::new(&sc, 4.0, &[("b", FREE)]);
    let n = r.t.net.edges[r.ix("a").idx()].to.idx();
    let s = r.t.net.signals[n].clone().unwrap();
    for (t, g) in [(0, true), (9, true), (10, false), (49, false), (50, true), (69, true), (70, false)] {
        assert_eq!(s.is_green(0, t * 1000), g, "t = {t}");
    }
}

#[test]
fn t06_09_lost_time_blocks_discharge() {
    let served = |lost: f64| {
        let mut r = Rig::new(&signalised(&[(0, 60.0, 90.0)], 90.0, 0.0, lost), 1.0, &[("b", FREE)]);
        for i in 0..40 {
            r.car(i, "a", P0);
        }
        r.run(90);
        let b = r.ix("b");
        r.entered.iter().filter(|x| x.2 == b).count()
    };
    assert_eq!((served(0.0), served(4.0)), (15, 13));
}

#[test]
fn t06_10_overlapping_protected_conflicts_rejected() {
    let mut sc = signalised(&[(0, 0.0, 30.0), (1, 25.0, 60.0)], 60.0, 0.0, 0.0);
    sc.signal[0].conflicts = vec![[0, 1]];
    assert!(sc.validate().unwrap_err().message.contains("conflicting phases"));
    sc.signal[0].green[1].start_s = 30.0;
    sc.validate().unwrap();
}

fn merge_counts(w1: f64, w2: f64, slots: usize, n1: u64, n2: u64) -> (usize, usize) {
    let mut sc = scenario(&[e("a1", "A", "M", 400.0), e("a2", "B", "M", 400.0), e("m", "M", "Z", 5000.0)]);
    sc.movement = vec![Movement { weight: w1, ..movement("a1", "m") }, Movement { weight: w2, ..movement("a2", "m") }];
    let mut r = Rig::new(&sc, 4.0, &[("m", FREE)]);
    for i in 0..n1 {
        r.car(i, "a1", P0);
    }
    for i in 0..n2 {
        r.car(1000 + i, "a2", P0);
    }
    r.run(400);
    let m = r.ix("m");
    let first: Vec<u64> = r.entered.iter().filter(|x| x.2 == m).take(slots).map(|x| x.1).collect();
    assert_eq!(first.len(), slots);
    let a = first.iter().filter(|u| **u < 1000).count();
    (a, slots - a)
}

#[test]
fn t06_11_symmetric_saturated_merge_splits_evenly() {
    assert_eq!(merge_counts(1.0, 1.0, 100, 150, 150), (50, 50));
}
#[test]
fn t06_12_two_to_one_merge_splits_60_30() {
    assert_eq!(merge_counts(2.0, 1.0, 90, 150, 150), (60, 30));
}
#[test]
fn t06_13_empty_priority_arm_cedes_unused_share() {
    // the favoured arm has only 10 cars so the other takes everything left
    assert_eq!(merge_counts(9.0, 1.0, 100, 10, 150), (10, 90));
}

/// two saturated arms into one lane of 1800 an hour worked out by hand
/// a car every two seconds puts the last of n through 2 * (n - 1) s after the first
/// no stretch of time passes more and both arms move at the same rate while both queue
/// every car is somewhere at every moment
#[test]
fn a_saturated_merge_passes_its_capacity_fairly_and_loses_nobody() {
    const N: u64 = 120;
    let mut sc = scenario(&[e("a1", "A", "M", 600.0), e("a2", "B", "M", 600.0), e("m", "M", "Z", 600.0)]);
    sc.movement = vec![movement("a1", "m"), movement("a2", "m")];
    let mut r = Rig::new(&sc, 4.0, &[("m", FREE)]);
    for i in 0..N {
        r.car(i, "a1", P0);
        r.car(1000 + i, "a2", P0);
    }
    let (edges, m) = (["a1", "a2", "m"].map(|x| r.ix(x)), r.ix("m"));
    while r.arrived.len() < 2 * N as usize {
        r.step();
        assert!(r.t.st.tick < 2000, "the merge clears");
        let inside: usize = edges.iter().map(|x| r.t.st.edge_count[x.idx()] as usize + r.t.origin_len(*x)).sum();
        assert_eq!(inside + r.arrived.len(), 2 * N as usize, "at {} s", r.t.st.tick);
    }

    let through: Vec<(u32, bool)> = r.entered.iter().filter(|x| x.2 == m).map(|x| (x.0, x.1 < 1000)).collect();
    assert_eq!(through.len(), 2 * N as usize);
    let took = through.last().unwrap().0 - through[0].0;
    assert!(took.abs_diff(2 * (2 * N as u32 - 1)) <= 2, "{took} s");
    for w in through.windows(31) {
        assert!(w[30].0 - w[0].0 >= 59, "31 cars within {} s", w[30].0 - w[0].0);
    }
    for w in through.chunks(20) {
        assert!((9..=11).contains(&w.iter().filter(|x| x.1).count()), "one arm is held back");
    }
}

fn fork(dedicated: bool) -> Rig {
    let mut sc = scenario(&[e("a", "A", "F", 200.0).lanes(2), e("left", "F", "L", 100.0), e("thru", "F", "T", 100.0)]);
    if dedicated {
        sc.movement = vec![Movement { dedicated_lanes: Some(1), ..movement("a", "left") }];
    }
    let mut r = Rig::new(&sc, 4.0, &[("left", FREE), ("thru", FREE)]);
    r.control("left").ban = true;
    r.car(1, "a", P0);
    r.run(3);
    r.car(2, "a", P1);
    r.run(100);
    r
}
#[test]
fn t06_14_shared_fifo_blocked_turn_stops_follower() {
    let r = fork(false);
    assert!(r.arrived.is_empty());
    assert_eq!(r.count("a"), 2);
}
#[test]
fn t06_15_dedicated_through_lane_passes() {
    let r = fork(true);
    assert_eq!(r.arrived.iter().map(|x| x.1).collect::<Vec<_>>(), vec![2]);
    assert_eq!(r.count("a"), 1);
}

#[test]
fn t06_16_inbound_ambulance_consumes_capacity() {
    let finish = |amb: bool| {
        let mut r = Rig::new(&scenario(&[e("a", "A", "B", 200.0)]), 4.0, &[("a", 900.0)]);
        if amb {
            r.vehicle(99, "a", P0, VehicleClass::Emergency, 2.0, true);
        }
        for i in 0..20 {
            r.car(i, "a", P0);
        }
        r.until_empty(500)
    };
    // two pcu at 0.25 pcu/s delays everyone behind by 8 s
    assert_eq!(finish(true) - finish(false), 8);
}

#[test]
fn t06_17_origin_competes_with_mainline() {
    let sc = scenario(&[e("a", "A", "B", 400.0), e("b", "B", "C", 5000.0)]);
    let mut r = Rig::new(&sc, 4.0, &[("b", FREE)]);
    for i in 0..100 {
        r.car(i, "a", P0);
        r.car(1000 + i, "b", P0);
    }
    r.run(200);
    let b = r.ix("b");
    let both: Vec<u64> = r.entered.iter().filter(|x| x.2 == b && x.0 > 60).map(|x| x.1).take(60).collect();
    assert_eq!(both.iter().filter(|u| **u >= 1000).count(), 30);
}

#[test]
fn t06_18_sink_bottleneck_queues_upstream() {
    let sc = scenario(&[e("a", "A", "B", 200.0), e("b", "B", "C", 100.0)]);
    let mut r = Rig::new(&sc, 4.0, &[("b", 360.0)]);
    for i in 0..60 {
        r.car(i, "a", P0);
    }
    r.run(300);
    assert!((17..=21).contains(&r.count("a")), "queue on a: {}", r.count("a"));
    let n0 = r.arrived.len();
    r.run(100);
    assert_eq!(r.arrived.len() - n0, 10, "0.1 veh/s service");
}

#[test]
fn t06_19_one_way_reversal_waits_until_clear() {
    let mut sc = scenario(&[e("out", "A", "B", 500.0), e("in", "B", "A", 500.0), e("feed", "Z", "A", 50.0)]);
    sc.contraflow = vec![Contraflow { close_edge: "in".into(), open_edge: "out".into(), start_s: 10, setup_s: 5 }];
    let mut r = Rig::new(&sc, 4.0, &[("in", FREE), ("out", FREE)]);
    r.car(1, "in", P0);
    r.run(9);
    r.car(3, "in", P0); // on the road before the closure takes effect at 10 s
    r.run(3);
    r.car(4, "in", P0);
    r.car(2, "out", P1);
    r.run(150);

    let (out, clear) = (r.ix("out"), r.arrived.iter().find(|x| x.1 == 3).unwrap().0);
    let opened = r.entered.iter().find(|x| x.2 == out).unwrap().0;
    assert!(opened >= clear + 5, "opened at {opened}, last opposing car left at {clear}");
    assert!(!r.entered.iter().any(|x| x.1 == 4));
}

#[test]
fn t06_20_lane_loss_preserves_occupants() {
    let mut r = Rig::new(&scenario(&[e("a", "A", "B", 200.0).lanes(2)]), 4.0, &[("a", 0.0)]);
    for i in 0..60 {
        r.car(i, "a", P0);
    }
    r.run(200);
    let n = r.count("a");
    assert!(n > 40);
    r.control("a").capacity_milli = 500;
    r.run(100);
    assert_eq!(r.count("a"), n, "occupants vanished or entered an over-full edge");
}

fn ring() -> Rig {
    // three one-car edges each occupied by a car wanting the next so nobody can move
    let sc = scenario(&[
        e("r1", "A", "B", 7.2).cars(),
        e("r2", "B", "C", 7.2).cars(),
        e("r3", "C", "A", 7.2).cars(),
        e("x1", "A", "XA", 100.0),
        e("x2", "B", "XB", 100.0),
        e("x3", "C", "XC", 100.0),
    ]);
    let mut r = Rig::new(&sc, 1.0, &[("x3", FREE), ("x1", FREE), ("x2", FREE)]);
    r.car(1, "r1", Dest::Portal(0));
    r.car(2, "r2", Dest::Portal(1));
    r.car(3, "r3", Dest::Portal(2));
    r
}
#[test]
fn t06_21_gridlock_emits_diagnostic() {
    let mut r = ring();
    r.run(400);
    assert!(r.arrived.is_empty());
    assert!(r.t.is_deadlocked(300_000));
    assert!(!r.t.is_deadlocked(500_000));
}

#[test]
fn a_standstill_is_called_a_ring_only_if_full_roads_wait_for_each_other() {
    use lco_traffic::kernel::Hold;
    let mut r = ring();
    r.run(400);
    assert_eq!(r.t.holds(), [Hold::Ring; 3]);
    // the same three cars held by a barrier on one of the roads
    // that is a blockage and it can reopen
    let mut r = ring();
    r.control("r2").block = true;
    r.run(400);
    assert!(r.t.is_deadlocked(300_000));
    assert_eq!(r.t.holds(), [Hold::Closed; 3]);
    let mut r = Rig::new(&scenario(&[e("a", "A", "B", 200.0)]), 4.0, &[("a", 600.0)]);
    for i in 0..10 {
        r.car(i, "a", P0);
    }
    r.run(8);
    assert!(r.t.holds().iter().all(|h| *h == Hold::Free));
}

#[test]
fn t06_22_reopening_permits_recovery() {
    let mut r = Rig::new(&scenario(&[e("a", "A", "B", 200.0)]), 4.0, &[("a", FREE)]);
    for i in 0..10 {
        r.car(i, "a", P0);
    }
    r.run(5);
    r.control("a").block = true;
    let n = r.count("a");
    r.run(100);
    assert_eq!((r.count("a"), r.arrived.len()), (n, 0));
    r.control("a").block = false;
    r.until_empty(200);
    assert_eq!(r.arrived.len(), 10);
}

#[test]
fn t06_23_road_iteration_order_is_irrelevant() {
    let build = |rev: bool| {
        let mut sc = scenario(&[
            e("a1", "A", "M", 200.0),
            e("a2", "B", "M", 200.0),
            e("m", "M", "N", 200.0),
            e("n1", "N", "Y", 200.0),
            e("n2", "N", "Z", 200.0),
        ]);
        if rev {
            sc.edge.reverse();
            sc.node.reverse();
        }
        sc.canonicalise();
        let mut r = Rig::new(&sc, 4.0, &[("n1", FREE), ("n2", 600.0)]);
        for i in 0..80 {
            r.car(i, if i % 3 == 0 { "a1" } else { "a2" }, if i % 2 == 0 { P0 } else { P1 });
        }
        r.run(600);
        r.arrived
    };
    let a = build(false);
    assert_eq!(a.len(), 80);
    assert_eq!(a, build(true));
}

#[test]
fn t06_24_two_sources_cannot_claim_the_final_slot() {
    // m stores one car and never discharges
    let sc = scenario(&[e("a1", "A", "M", 50.0), e("a2", "B", "M", 50.0), e("m", "M", "Z", 7.2).cars()]);
    let mut r = Rig::new(&sc, 1.0, &[("m", 0.0)]);
    r.car(1, "a1", P0);
    r.car(2, "a2", P0);
    r.run(100);
    assert_eq!((r.count("m"), r.count("a1") + r.count("a2")), (1, 1));
}

/// not in the catalogue: quantisation must not cost throughput or free-flow time
#[test]
fn saturation_flow_and_free_flow_time_do_not_depend_on_cell_size() {
    for (cell_s, short) in [1.0, 2.0, 4.0, 6.0, 8.0].into_iter().flat_map(|c| [6.0, 12.5, 40.0].map(|s| (c, s))) {
        for lanes in [1u32, 2, 3] {
            let sc = scenario(&[
                e("a", "A", "B", 500.0).lanes(lanes),
                e("s", "B", "C", short).lanes(lanes),
                e("b", "C", "D", 500.0).lanes(lanes),
            ]);
            let mut r = Rig::new(&sc, cell_s, &[("b", FREE)]);
            for i in 0..u64::from(lanes) * 400 {
                r.car(i, "a", P0);
            }
            r.run(200);
            let n0 = r.arrived.len();
            r.run(400);
            let got = (r.arrived.len() - n0) as f64 / 400.0;
            let want = 0.5 * f64::from(lanes);
            assert!((got / want - 1.0).abs() < 0.02, "cell_s {cell_s}, connector {short} m, {lanes} lanes: {got} vs {want}");
        }
    }
}
