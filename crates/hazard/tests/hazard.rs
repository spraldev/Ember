//! T08 hazard evidence and the experimental raster

use lco_core::scenario::*;
use lco_hazard::exposure::*;
use lco_hazard::geometry::*;
use lco_hazard::raster::*;

fn square(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<P> {
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]]
}
fn hazard(id: &str, kind: HazardKind, geometry: Vec<Polygon>, observed_s: i64, available_s: i64) -> Hazard {
    Hazard { id: id.into(), geometry, observed_s, available_s, kind, confidence: Confidence::Medium, source_id: None }
}
fn rule(kind: HazardKind, mode: DisruptionMode, factor: f64) -> HazardRule {
    HazardRule { id: "R".into(), kind, mode, factor, buffer_m: 0.0, lag_s: 0, duration_s: None, assumption_id: "A1".into() }
}
const ROAD: [P; 2] = [[0.0, 5.0], [100.0, 5.0]];
fn road() -> Vec<(lco_core::EdgeId, Vec<P>)> {
    vec![("e".into(), ROAD.to_vec())]
}
fn fire(at: i64, x0: f64) -> Hazard {
    hazard(&format!("F{at}"), HazardKind::FirePerimeter, vec![vec![square(x0, 0.0, x0 + 10.0, 10.0)]], at, at)
}

#[test]
fn t08_01_line_crossing_with_both_endpoints_outside_detected() {
    let p = vec![square(40.0, 0.0, 60.0, 10.0)];
    assert!(!contains(&p, ROAD[0]) && !contains(&p, ROAD[1]));
    assert!(line_hits(&p, &ROAD, 0.0));
}
#[test]
fn t08_02_hole_interior_is_clear() {
    let p = vec![square(-50.0, -50.0, 150.0, 60.0), square(-10.0, -10.0, 110.0, 20.0)];
    assert!(!contains(&p, [50.0, 5.0]));
    assert!(!line_hits(&p, &ROAD, 0.0));
    assert!(line_hits(&p, &ROAD, 11.0), "buffer reaches the hole's edge");
}
#[test]
fn t08_03_tangent_counts_as_affected() {
    let p = vec![square(20.0, 5.0, 30.0, 15.0)];
    assert!(line_hits(&p, &ROAD, 0.0), "closed-set policy: touching is contact");
    assert!(!line_hits(&vec![square(20.0, 5.001, 30.0, 15.0)], &ROAD, 0.0));
}
#[test]
fn t08_04_second_multipolygon_component_detected() {
    let h = hazard("M", HazardKind::FirePerimeter, vec![vec![square(500.0, 0.0, 510.0, 10.0)], vec![square(40.0, 0.0, 60.0, 10.0)]], 0, 0);
    assert!(hits(&h, &ROAD, 0.0));
}
#[test]
fn t08_05_self_intersecting_ring_rejected() {
    let bow = vec![vec![[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 10.0]]];
    assert!(check_polygon(&bow).unwrap_err().message.contains("crosses itself"));
    check_polygon(&vec![square(0.0, 0.0, 1.0, 1.0)]).unwrap();
    let h = hazard("bow", HazardKind::FirePerimeter, vec![bow], 0, 0);
    assert!(derive_disruptions(&[h], &[], &road()).is_err());
}
#[test]
fn t08_06_buffer_is_in_metres() {
    let p = vec![square(40.0, 35.0, 60.0, 50.0)]; // 30 m north of the road
    assert!(!line_hits(&p, &ROAD, 29.9));
    assert!(line_hits(&p, &ROAD, 30.0));
}
#[test]
fn t08_07_unobserved_area_is_unknown() {
    let f = fire(100, 500.0);
    let o = [Observation { hazard: &f, coverage: None }];
    assert_eq!(first_affected(&o, &ROAD, 0.0), FirstAffected::Unknown);
}
#[test]
fn t08_08_clear_through_horizon_is_right_censored() {
    let cover = vec![vec![square(-100.0, -100.0, 900.0, 100.0)]];
    let (a, b) = (fire(100, 500.0), fire(200, 400.0));
    let o = [Observation { hazard: &a, coverage: Some(&cover) }, Observation { hazard: &b, coverage: Some(&cover) }];
    assert_eq!(first_affected(&o, &ROAD, 0.0), FirstAffected::RightCensored { clear_s: 200 });
}
#[test]
fn t08_09_affected_at_first_observation_is_left_censored() {
    let cover = vec![vec![square(-100.0, -100.0, 900.0, 100.0)]];
    let (a, b) = (fire(300, 50.0), fire(100, 500.0));
    let first = [Observation { hazard: &a, coverage: Some(&cover) }];
    assert_eq!(first_affected(&first, &ROAD, 0.0), FirstAffected::LeftCensored { affected_s: 300 });
    let both = [Observation { hazard: &a, coverage: Some(&cover) }, Observation { hazard: &b, coverage: Some(&cover) }];
    let i = first_affected(&both, &ROAD, 0.0);
    assert_eq!(i, FirstAffected::Interval { clear_s: 100, affected_s: 300 });
    assert_eq!(i.assumptions(), Some([100, 200, 300]));
}
#[test]
fn t08_10_publication_lag_blocks_early_knowledge() {
    let mut f = fire(100, 50.0);
    f.available_s = 4000;
    let d = derive_disruptions(&[f], &[rule(HazardKind::FirePerimeter, DisruptionMode::EntryBan, 1.0)], &road()).unwrap();
    assert_eq!((d[0].start_s, d[0].known_at_s), (100, 4000));
}
#[test]
fn t08_11_final_scar_supplies_no_early_closure() {
    let scar = hazard("S", HazardKind::FinalScar, vec![vec![square(0.0, 0.0, 100.0, 10.0)]], 0, 0);
    assert!(
        derive_disruptions(std::slice::from_ref(&scar), &[rule(HazardKind::FinalScar, DisruptionMode::EntryBan, 1.0)], &road()).is_err()
    );
    let d = derive_disruptions(&[scar], &[rule(HazardKind::FirePerimeter, DisruptionMode::EntryBan, 1.0)], &road()).unwrap();
    assert!(d.is_empty());
}
#[test]
fn t08_12_hotspot_alone_does_not_close_a_road() {
    let h = hazard("H", HazardKind::Hotspot, vec![vec![vec![[50.0, 5.0]]]], 0, 0);
    assert!(hits(&h, &ROAD, 1.0));
    assert!(derive_disruptions(std::slice::from_ref(&h), &[], &road()).unwrap().is_empty());
    assert!(derive_disruptions(&[h], &[rule(HazardKind::Hotspot, DisruptionMode::EntryBan, 1.0)], &road()).is_err());
}
#[test]
fn t08_14_smoke_slowdown_is_distinct_from_a_ban() {
    let s = hazard("S", HazardKind::Smoke, vec![vec![square(0.0, 0.0, 100.0, 10.0)]], 60, 60);
    let d = derive_disruptions(std::slice::from_ref(&s), &[rule(HazardKind::Smoke, DisruptionMode::SpeedFactor, 0.4)], &road()).unwrap();
    assert_eq!((d[0].mode, d[0].factor), (DisruptionMode::SpeedFactor, 0.4));
    assert!(derive_disruptions(&[s], &[rule(HazardKind::Smoke, DisruptionMode::EntryBan, 1.0)], &road()).is_err());
}

fn calm() -> Vec<Weather> {
    vec![Weather { start_s: 0.0, wind_mps: 0.0, wind_from_deg: 0.0, moisture: 0.0 }]
}
fn run(r: &Raster, ign: &[(usize, f64)], w: &[Weather], p: SpreadParams, s: Option<&Spotting>) -> Spread {
    r.spread(ign, w, &p, s, 1.0e9).unwrap()
}
#[test]
fn t08_15_no_ignition_leaves_raster_untouched() {
    let s = run(&Raster::uniform(5, 5, 10.0, 1.0), &[], &calm(), SpreadParams::default(), None);
    assert!(s.arrival_s.iter().all(|a| a.is_infinite()));
}
#[test]
fn t08_16_constant_2_mps_reaches_100_m_in_50_s() {
    let s = run(&Raster::uniform(11, 1, 10.0, 2.0), &[(0, 0.0)], &calm(), SpreadParams::default(), None);
    assert!((s.arrival_s[10] - 50.0).abs() < 1e-9);
}
#[test]
fn t08_17_unit_diagonal_costs_sqrt_2() {
    let s = run(&Raster::uniform(2, 2, 1.0, 1.0), &[(0, 0.0)], &calm(), SpreadParams::default(), None);
    assert!((s.arrival_s[3] - 2f64.sqrt()).abs() < 1e-12);
}
#[test]
fn t08_18_blocked_corners_are_impassable() {
    let mut r = Raster::uniform(2, 2, 1.0, 1.0);
    r.base_mps[1] = 0.0;
    r.base_mps[2] = 0.0;
    assert!(run(&r, &[(0, 0.0)], &calm(), SpreadParams::default(), None).arrival_s[3].is_infinite());
}
#[test]
fn t08_19_earliest_of_two_ignitions_wins() {
    let s = run(&Raster::uniform(11, 1, 10.0, 1.0), &[(0, 0.0), (10, 30.0)], &calm(), SpreadParams::default(), None);
    assert_eq!((s.arrival_s[2], s.arrival_s[9]), (20.0, 40.0));
}
#[test]
fn t08_20_zero_rate_is_impassable() {
    let mut r = Raster::uniform(5, 1, 10.0, 1.0);
    r.base_mps[2] = 0.0;
    let s = run(&r, &[(0, 0.0)], &calm(), SpreadParams::default(), None);
    assert!(s.arrival_s[2..].iter().all(|a| a.is_infinite()));
}
#[test]
fn t08_21_wind_from_north_favours_south() {
    let w = [Weather { start_s: 0.0, wind_mps: 5.0, wind_from_deg: 0.0, moisture: 0.0 }];
    let p = SpreadParams { wind_gain: 0.1, ..Default::default() };
    let s = run(&Raster::uniform(1, 5, 10.0, 1.0), &[(2, 0.0)], &w, p, None);
    let (north, south) = (s.arrival_s[1], s.arrival_s[3]);
    assert!((south - 10.0 / 1.5).abs() < 1e-9 && (north - 20.0).abs() < 1e-9, "{north} {south}");
}
#[test]
fn t08_22_weather_change_integrates_remaining_distance() {
    // 10 m with 4 s at 1 m/s and the rest at 0.5 m/s
    // 4 + 6 / 0.5 = 16 s
    let w = [calm()[0], Weather { start_s: 4.0, moisture: 0.15, ..calm()[0] }];
    let s = run(&Raster::uniform(2, 1, 10.0, 1.0), &[(0, 0.0)], &w, SpreadParams::default(), None);
    assert!((s.arrival_s[1] - 16.0).abs() < 1e-9, "{}", s.arrival_s[1]);
}

fn embers(p: f64) -> Spotting {
    Spotting { seed: 4, probability: p, max_distance_m: 200.0, min_delay_s: 1.0, max_delay_s: 30.0 }
}
#[test]
fn t08_23_disabled_spotting_creates_no_ignitions() {
    let r = Raster::uniform(40, 40, 10.0, 0.05);
    assert!(run(&r, &[(820, 0.0)], &calm(), SpreadParams::default(), None).spots.is_empty());
    assert!(run(&r, &[(820, 0.0)], &calm(), SpreadParams::default(), Some(&embers(0.0))).spots.is_empty());
}
#[test]
fn t08_24_spot_ignition_strictly_later_than_launch() {
    let r = Raster::uniform(40, 40, 10.0, 0.05);
    let s = run(&r, &[(820, 0.0)], &calm(), SpreadParams::default(), Some(&embers(0.5)));
    assert!(s.spots.len() > 10);
    assert!(s.spots.iter().all(|x| x.ignite_s > x.launch_s));
    let zero = Spotting { min_delay_s: 0.0, ..embers(0.5) };
    assert!(r.spread(&[(0, 0.0)], &calm(), &SpreadParams::default(), Some(&zero), 1e9).is_err());
}
#[test]
fn octagonal_bias_stays_within_the_documented_limit() {
    let r = Raster::uniform(201, 201, 1.0, 1.0);
    let c = 100 * 201 + 100;
    let s = run(&r, &[(c, 0.0)], &calm(), SpreadParams::default(), None);
    for y in 0..201usize {
        for x in 0..201usize {
            let d = (x as f64 - 100.0).hypot(y as f64 - 100.0);
            let a = s.arrival_s[y * 201 + x];
            assert!(a >= d - 1e-9 && a <= d * 1.0824 + 1e-9, "{x},{y}: {a} vs {d}");
        }
    }
}
