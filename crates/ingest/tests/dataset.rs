//! the whole path from a source ledger to a compiled dataset on an invented village

use lco_core::geo::Utm;
use lco_core::hash::sha256_file;
use lco_core::scenario::{CueKind, DisruptionMode};
use lco_core::{ErrorCode, Scenario};
use lco_ingest::area::Cover;
use lco_ingest::palisades::{audit, compile};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const Z: Utm = Utm(11);
fn ll(x: f64, y: f64) -> [f64; 2] {
    let p = Z.inverse([360_000.0 + x, 3_767_000.0 + y]);
    [p.lon, p.lat]
}

/// main street runs west to east through the box
/// hill road climbs north from it to a dead end
struct Village {
    dir: tempfile::TempDir,
    gaps: Vec<Value>,
}
impl Village {
    fn new() -> Self {
        let v = Self { dir: tempfile::tempdir().unwrap(), gaps: vec![] };
        let node = |id: i64, x: f64, y: f64, tags: Value| {
            let p = ll(x, y);
            json!({"type": "node", "id": id, "lon": p[0], "lat": p[1], "tags": tags})
        };
        let way = |id: i64, nodes: &[i64], name: &str, class: &str| json!({"type": "way", "id": id, "nodes": nodes, "tags": {"highway": class, "name": name}});
        let map = json!({"elements": [
            node(1, -200.0, 0.0, json!({})), node(5, 300.0, 0.0, json!({})), node(2, 1000.0, 0.0, json!({"highway": "traffic_signals"})),
            node(3, 2200.0, 0.0, json!({})), node(6, 1000.0, 500.0, json!({})), node(4, 1000.0, 900.0, json!({})),
            way(10, &[1, 5, 2], "Main Street", "secondary"), way(11, &[2, 3], "Main Street", "secondary"), way(12, &[2, 6, 4], "Hill Road", "residential"),
        ]});
        v.put("data/village/raw/network.json", &map.to_string());
        v.put("data/village/raw/note.txt", "a source nobody computes with");
        let ring = |x0: f64, y0: f64, x1: f64, y1: f64| vec![ll(x0, y0), ll(x1, y0), ll(x1, y1), ll(x0, y1), ll(x0, y0)];
        let zone = |id: &str, r: Vec<[f64; 2]>| json!({"type": "Feature", "properties": {"zone_id": id, "name": id}, "geometry": {"type": "Polygon", "coordinates": [r]}});
        let zones = json!({"type": "FeatureCollection", "features": [zone("HILL", ring(700.0, 50.0, 1400.0, 1000.0)), zone("QUIET", ring(0.0, 50.0, 700.0, 1000.0))]});
        v.put("data/village/normalized/zones.geojson", &zones.to_string());
        let mut b = String::from("id,lon,lat,tract_geoid,residential,units,zone_id\n");
        for (id, x, y, res, zone) in [
            ("h1", 1020.0, 100.0, true, "HILL"),
            ("h2", 980.0, 300.0, true, "HILL"),
            ("h3", 1030.0, 700.0, true, "HILL"),
            ("far", 1390.0, 900.0, true, "HILL"),
            ("shop", 1010.0, 200.0, false, "HILL"),
            ("west", 300.0, 60.0, true, "QUIET"),
        ] {
            let p = ll(x, y);
            b += &format!("{id},{},{},06037000001,{res},{},{zone}\n", p[0], p[1], if res { "4" } else { "" });
        }
        v.put("data/village/normalized/buildings.csv", &b);
        let mut a = String::from("geoid,hh_size,vehicles,estimate,moe\n");
        for (i, size) in ["1", "2", "3", "4+"].iter().enumerate() {
            for (j, cars) in ["0", "1", "2", "3", "4+"].iter().enumerate() {
                a += &format!(
                    "06037000001,{size},{cars},{},1\n",
                    [[2, 4, 0, 0, 0], [0, 3, 5, 0, 0], [0, 1, 2, 1, 0], [0, 0, 1, 1, 0]][i][j]
                );
            }
        }
        v.put("data/village/normalized/acs_b08201.csv", &a);
        v.put("data/village/normalized/acs_b18105.csv", "geoid,with_difficulty,total\n06037000001,5,50\n");
        v.put(
            "data/village/normalized/cues.csv",
            "id,zone_id,kind,channel,issued,available,source_id,assumption_id\n\
             W1,HILL,warning,WEA,2025-01-07T09:30:00-08:00,2025-01-07T09:30:00-08:00,log,A-CUE\n\
             O1,HILL,order,WEA,2025-01-07T10:00:00-08:00,2025-01-07T10:00:00-08:00,log,A-CUE\n\
             LATE,QUIET,order,WEA,2025-01-07T20:00:00-08:00,2025-01-07T20:00:00-08:00,log,A-CUE\n",
        );
        v.put(
            "data/village/normalized/disruptions.csv",
            "id,description,start,mode,known_at,status,assumption_id\n\
             D1,west side closed,2025-01-07T10:30:00-08:00,entry_ban,2025-01-07T10:40:00-08:00,implemented,A-DIS\n\
             D2,asked for but declined,2025-01-07T10:30:00-08:00,entry_ban,2025-01-07T10:30:00-08:00,declined,A-DIS\n\
             D3,somewhere else,2025-01-07T10:30:00-08:00,entry_ban,2025-01-07T10:30:00-08:00,implemented,A-DIS\n",
        );
        let (s, t) = (ll(500.0, 0.0), ll(1600.0, 0.0));
        v.put(
            "data/village/normalized/counts_aadt.csv",
            &format!(
                "station_id,lon,lat,road,direction,period,volume,quality\n\
                 S1,{0},{1},Main Street,both,annual_average_day,8000,ok\nS2,{2},{3},Main Street,EB,annual_average_day,4200,ok\n\
                 S3,{0},{1},Other Road,both,annual_average_day,900,ok\nS4,{0},{1},Main Street,both,annual_average_day,99999,suspect\n",
                s[0], s[1], t[0], t[1]
            ),
        );
        v.put(
            "data/village/observation_registry.csv",
            "id,local_time,road,cross_street,direction,tmc_hint\nP1,2025-01-07T10:00:00-08:00,Main Street,Hill Road,EB,106+00001\n",
        );
        v.put("experiments/crosswalk/palisades.csv", "id,designation,confidence,reason\nP1,proxy,medium,drawn by hand\n");
        let w = |m: f64| json!({"node_path": [5, 2], "start_offset_into_first_polyline_m": 700.0 - m});
        v.put(
            "experiments/crosswalk/palisades_segments.json",
            &json!({"P1": {"windows": {"150": w(150.0), "250": w(250.0), "400": w(400.0)}}}).to_string(),
        );
        v.put("data/village/compile.toml", COMPILE);
        v.seal();
        v
    }
    fn path(&self, p: &str) -> PathBuf {
        self.dir.path().join(p)
    }
    fn put(&self, p: &str, text: &str) {
        std::fs::create_dir_all(self.path(p).parent().unwrap()).unwrap();
        std::fs::write(self.path(p), text).unwrap();
    }
    fn edit(&self, p: &str, from: &str, to: &str) {
        let t = std::fs::read_to_string(self.path(p)).unwrap();
        assert!(t.contains(from), "{p} has no {from:?}");
        self.put(p, &t.replacen(from, to, 1));
    }
    fn seal(&self) {
        let (a, b) = (ll(0.0, -500.0), ll(2000.0, 1200.0));
        let sha = |p: &str| sha256_file(&self.path(p)).unwrap();
        let mut t = format!(
            "schema_version = 1\ndataset = 'village'\nbbox = [{}, {}, {}, {}]\nsnapshot_time = '2025-01-07T17:00:00Z'\ntimezone = 'America/Los_Angeles'\n",
            a[0], a[1], b[0], b[1]
        );
        for (id, file, critical) in [("osm_20250107", "network.json", true), ("note", "note.txt", false)] {
            let p = format!("data/village/raw/{file}");
            t += &format!("[[source]]\nid = '{id}'\nlocal_path = '{p}'\nsha256 = '{}'\ncritical = {critical}\n", sha(&p));
        }
        for name in ["zones", "buildings", "acs_b08201", "acs_b18105", "cues", "disruptions", "counts_aadt"] {
            let p = format!("data/village/normalized/{name}.{}", if name == "zones" { "geojson" } else { "csv" });
            t += &format!("[[normalized]]\nname = '{name}'\npath = '{p}'\nsha256 = '{}'\nrows = 1\n", sha(&p));
        }
        self.put("data/village/manifest.toml", &t);
        self.put("data/village/missing_data.json", &Value::from(self.gaps.clone()).to_string());
    }
    fn compile(&self, out: &str) -> lco_core::Result<lco_ingest::palisades::CompileReport> {
        compile(&self.path("data/village/manifest.toml"), &self.path(out))
    }
    fn refused(&self) -> lco_core::LcoError {
        let e = self.compile("refused").unwrap_err();
        assert!(!self.path("refused").exists(), "a refused compilation must leave nothing that looks finished");
        e
    }
}

const COMPILE: &str = r#"
schema_version = 1
[run]
id = "village"
title = "An invented village"
epoch = "2025-01-07T09:00:00-08:00"
horizon_s = 7200
seed = 0
crs = "EPSG:32611"
[population]
seed = 5
snap_radius_m = 100.0
[population.synthesis]
assumption_id = "A-POP"
day_part = "weekday_midday"
home_share = [1.0, 1.0, 1.0]
large_sizes = [0.62, 0.25, 0.09, 0.04]
p_ride_given_difficulty = 0.0
p_wheelchair_given_difficulty = 0.0
p_second_vehicle = 0.0
occupancy = 1.0
[exits]
assumption_id = "A-EXIT"
evacuee_sides = ["east"]
[behavior]
decision = { min_s = 0, mode_s = 60, max_s = 120 }
preparation = { min_s = 0, mode_s = 60, max_s = 120 }
second_vehicle = { min_s = 0, mode_s = 0, max_s = 0 }
enabled_kinds = ["warning", "order"]
channels = [{ channel = "cellular", p_receive = 1.0, delay = { min_s = 0, mode_s = 0, max_s = 0 }, p_comprehend = 1.0, p_act = 1.0 }]
[[channel]]
name = "WEA"
channel = "cellular"
[[extra_cue]]
id = "X-SMOKE"
kind = "observed_sign"
channel = "visual"
time = "2025-01-07T09:10:00-08:00"
near = [-118.5, 34.0]
radius_m = 1.0
source = "assumed"
assumption_id = "A-DIFFUSION"
[[disruption]]
source = "D1"
road = "Main Street"
cross = "Hill Road"
leg = "after"
direction = "WB"
duration_s = 600
[[disruption]]
source = "D3"
road = "Main Street"
cross = "No Such Road"
leg = "after"
direction = "both"
[background]
assumption_id = "A-BG"
hour_share = [0.05, 0.06]
station_radius_m = 80.0
min_flow_per_h = 1.0
iterations = 100
max_utilisation = 0.85
[[corridor]]
name = "Main Street"
[[corridor]]
name = "Hill Road"
"#;

fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut todo = vec![dir.to_owned()];
    while let Some(d) = todo.pop() {
        for f in std::fs::read_dir(d).unwrap() {
            let p = f.unwrap().path();
            if p.is_dir() { todo.push(p) } else { drop(out.insert(p.strip_prefix(dir).unwrap().to_owned(), std::fs::read(&p).unwrap())) }
        }
    }
    out
}

#[test]
fn a_village_compiles_with_everything_accounted_for() {
    let v = Village::new();
    let r = v.compile("a").unwrap();
    let sc = Scenario::load(&v.path("a/scenario.toml")).unwrap();
    sc.validate().unwrap();

    // homes: 5 residential footprints with 4 units each
    // one is out of reach and one sits in a zone that never got an alert in time
    assert_eq!((r.snapping.buildings, r.snapping.snapped, r.snapping.beyond_radius), (4, 3, 1));
    assert_eq!((r.households, r.snapping.households_unresolved, r.households_outside_alerted_zones), (12, 4, 4));
    assert_eq!(sc.household.len(), 12);
    assert!(sc.building.iter().all(|b| b.zone.as_str() == "HILL"));
    assert_eq!(r.households_cut_off, 0);
    let name = |e: &str| sc.edge.iter().find(|x| x.id.as_str() == e).unwrap().name.clone();
    assert!(sc.building.iter().all(|b| name(b.entrance.as_str()) == "Hill Road"));

    // exits: both ends of main street exist but evacuees may use the east one only
    assert_eq!(r.exits.len(), 2);
    let allowed = &sc.zone[0].portals;
    assert!(allowed.len() == 1 && r.exits[allowed[0].as_str()].starts_with("East"));
    for c in &r.corridors {
        assert!(c.edges > 0 && c.edges_reaching_exit == c.edges, "{c:?}");
    }
    assert_eq!(sc.cue.iter().map(|c| (c.id.as_str(), c.available_s)).collect::<Vec<_>>(), [("O1", 3600), ("W1", 1800)]);

    // closures: one is applied with its separate notice time
    // one was declined and one cannot be placed
    assert!(r.disruptions["D2"].contains("declined") && r.disruptions["D3"].contains("not found"));
    let d = &sc.disruption[0];
    assert_eq!((sc.disruption.len(), d.start_s, d.end_s, d.known_at_s, d.mode), (1, 5400, Some(6000), 6000, DisruptionMode::EntryBan));
    assert!(d.reason.starts_with("HYPOTHETICAL"));
    // ordinary traffic reproduces the counts it can and names the station it cannot place
    assert_eq!(r.stations_unmatched, ["S3"]);
    assert_eq!(r.stations.len(), 3);
    assert!(r.background_mean_relative_error < 0.1 && r.background_count_coverage == 1.0, "{:?}", r.stations);
    assert!(sc.background.iter().all(|b| b.assumption_id.as_deref() == Some("A-BG") && b.end_s <= 7200));

    // the measurement window is the 250 m that end at the junction and is found twice independently
    let w: Value = serde_json::from_slice(&std::fs::read(v.path("a/checkpoints.json")).unwrap()).unwrap();
    assert_eq!((w[0]["t_s"].as_i64(), w[0]["cross_check_agrees"].as_bool()), (Some(3600), Some(true)));
    assert!((w[0]["windows"]["250"]["length_m"].as_f64().unwrap() - 250.0).abs() < 1.0);

    // the same inputs give the same bytes
    // the audit accepts them and notices a change
    v.compile("b").unwrap();
    assert_eq!(files(&v.path("a")), files(&v.path("b")));
    audit(&v.path("a")).unwrap();
    v.edit("a/tables/person.csv", "resident", "visitor");
    assert_eq!(audit(&v.path("a")).unwrap_err().code, ErrorCode::CorruptData);
    assert_eq!(v.compile("b").unwrap_err().code, ErrorCode::AlreadyExists);
}

#[test]
fn changed_or_missing_inputs_stop_the_compilation() {
    let mut v = Village::new();
    v.edit("data/village/normalized/counts_aadt.csv", "8000", "9000");
    let e = v.refused();
    assert!(e.code == ErrorCode::CorruptData && e.message.contains("counts_aadt"), "{e}");
    v.seal();

    // a source that nothing depends on may be absent and is then named in the report
    std::fs::remove_file(v.path("data/village/raw/note.txt")).unwrap();
    assert_eq!(v.compile("c").unwrap().sources_absent, ["note"]);

    v.put("data/village/raw/note.txt", "a source nobody computes with");
    v.gaps = vec![
        json!({"id": "G", "source": "x", "what": "the map", "impact": "", "critical": true, "remedy": "Download it.", "fallback": ""}),
    ];
    v.seal();
    let e = v.refused();
    assert!(e.code == ErrorCode::MissingData && e.message.contains("Download it."), "{e}");
    v.gaps.clear();
    v.seal();
    std::fs::remove_file(v.path("data/village/raw/network.json")).unwrap();
    assert_eq!(v.refused().code, ErrorCode::MissingData);
}

#[test]
fn unusable_choices_are_refused_with_a_reason() {
    let cases = [
        ("data/village/manifest.toml", "schema_version = 1", "schema_version = 9", ErrorCode::UnsupportedSchema),
        ("data/village/compile.toml", "schema_version = 1", "schema_version = 9", ErrorCode::UnsupportedSchema),
        ("data/village/compile.toml", "EPSG:32611", "EPSG:4326", ErrorCode::InvalidInput),
        ("data/village/compile.toml", "seed = 0", "sede = 0", ErrorCode::InvalidInput),
        ("data/village/compile.toml", "name = \"WEA\"", "name = \"Radio\"", ErrorCode::InvalidInput),
        ("experiments/crosswalk/palisades.csv", "proxy", "exact", ErrorCode::InvalidInput),
        ("experiments/crosswalk/palisades.csv", "P1", "P9", ErrorCode::MissingData),
    ];
    for (file, from, to, code) in cases {
        let v = Village::new();
        v.edit(file, from, to);
        let e = v.refused();
        assert_eq!(e.code, code, "{file}, {to}: {e}");
    }
}

/// the village with one assumed cue around a point and what became of it
fn with_cue(v: &Village, x: f64, y: f64, radius: f64) -> (Scenario, lco_ingest::palisades::CompileReport) {
    let p = ll(x, y);
    v.edit(
        "data/village/compile.toml",
        "near = [-118.5, 34.0]\nradius_m = 1.0",
        &format!("near = [{}, {}]\nradius_m = {radius:?}", p[0], p[1]),
    );
    let r = v.compile("cue").unwrap();
    let sc = Scenario::load(&v.path("cue/scenario.toml")).unwrap();
    sc.validate().unwrap();
    audit(&v.path("cue")).unwrap();
    (sc, r)
}
/// buildings whose households are offered a cue of that name
/// this goes through the code that runs behaviour
fn offered(sc: &Scenario, name: &str) -> Vec<String> {
    let mut sc = sc.clone();
    sc.behavior.enabled_kinds = vec![CueKind::Warning, CueKind::Order, CueKind::ObservedSign];
    let zone: BTreeMap<_, _> = sc.building.iter().map(|b| (b.id.clone(), b.zone.clone())).collect();
    let mut out: Vec<String> = vec![];
    for h in &sc.household {
        let steps = lco_people::cues::respond(&sc, 1, h.id.as_str(), &zone[&h.building]).steps;
        let n = |p: &str| sc.cue.iter().filter(|c| c.zone == zone[&h.building] && c.id.as_str().starts_with(p)).count();
        assert_eq!((n("W1"), n("O1")), (1, 1), "every home keeps each alert of its zone once");
        assert!(!steps.is_empty());
        if n(name) > 0 {
            out.push(h.building.0.to_string());
        }
    }
    out.sort();
    out.dedup();
    out
}

#[test]
fn a_local_cue_reaches_homes_near_it_even_far_from_every_corner_of_the_zone() {
    // 100 m around the house at (980, 300)
    // the nearest corner of the zone is 370 m away
    let v = Village::new();
    let (sc, r) = with_cue(&v, 980.0, 310.0, 100.0);
    assert_eq!(offered(&sc, "X-SMOKE"), ["h2"]);
    let c = &r.local_cues["X-SMOKE"];
    assert_eq!((c.buildings, c.households, c.households_not_simulated, c.problem.as_deref()), (1, 4, 0, None));
    assert_eq!(c.households_by_zone[&"HILL".into()], [4, 12]);
    assert_eq!(sc.zone.iter().map(|z| (z.id.as_str(), z.geometry.len())).collect::<Vec<_>>(), [("HILL", 1), ("HILL.1", 0), ("QUIET", 1)]);
    assert!(sc.zone.iter().all(|z| z.portals == sc.zone[0].portals));
    assert_eq!((r.households, r.cues), (12, 5));
}

#[test]
fn a_local_cue_over_the_whole_zone_leaves_it_undivided() {
    let v = Village::new();
    let (sc, r) = with_cue(&v, 1050.0, 500.0, 5_000.0);
    assert_eq!(offered(&sc, "X-SMOKE"), ["h1", "h2", "h3"]);
    assert_eq!((sc.zone.len(), sc.cue.len()), (2, 3));
    let c = &r.local_cues["X-SMOKE"];
    assert_eq!(c.zones, [("HILL".into(), Cover::Whole)].into());
    // the home without a road and the one in the zone without an alert are near but not simulated
    assert_eq!((c.households, c.households_not_simulated), (12, 8));
}

#[test]
fn a_thin_overlap_alerts_only_the_homes_in_it_and_an_empty_one_is_reported() {
    let v = Village::new();
    let (sc, r) = with_cue(&v, 700.0, 50.0, 60.0);
    assert!(offered(&sc, "X-SMOKE").is_empty());
    let c = &r.local_cues["X-SMOKE"];
    assert_eq!((c.zones[&"HILL".into()], c.households), (Cover::Part, 0));
    assert!(c.problem.as_deref().unwrap().contains("no home"));

    let v = Village::new();
    let c = v.compile("far").unwrap().local_cues["X-SMOKE"].clone();
    assert!(c.zones.is_empty() && c.problem.as_deref().unwrap().contains("no alerted zone"), "{c:?}");
}

#[test]
fn issue_publication_and_response_times_stay_apart() {
    let v = Village::new();
    v.edit("data/village/compile.toml", "radius_m = 1.0", "radius_m = 1.0\navailable = \"2025-01-07T09:25:00-08:00\"");
    let (sc, r) = with_cue(&v, 1050.0, 500.0, 5_000.0);
    let c = sc.cue.iter().find(|c| c.id.as_str() == "X-SMOKE-HILL").unwrap();
    assert_eq!((c.issued_s, c.available_s), (600, 1500));
    assert_eq!((r.local_cues["X-SMOKE"].issued_s, r.local_cues["X-SMOKE"].available_s), (600, 1500));
    let v = Village::new();
    let p = ll(1050.0, 500.0);
    let near = format!("near = [{}, {}]\nradius_m = 5000.0\navailable = \"2025-01-07T09:05:00-08:00\"", p[0], p[1]);
    v.edit("data/village/compile.toml", "near = [-118.5, 34.0]\nradius_m = 1.0", &near);
    assert!(v.refused().message.contains("before issued"));
}

#[test]
fn zones_with_parts_and_holes_are_covered_and_other_reference_systems_refused() {
    let path = "data/village/normalized/zones.geojson";
    let ring = |x0: f64, y0: f64, x1: f64, y1: f64| json!([ll(x0, y0), ll(x1, y0), ll(x1, y1), ll(x0, y1), ll(x0, y0)]);
    let put = |v: &Village, extra: Value, geometry: Value| {
        let mut z: Value = serde_json::from_str(&std::fs::read_to_string(v.path(path)).unwrap()).unwrap();
        z["features"][0]["geometry"] = geometry;
        z.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v.put(path, &z.to_string());
        v.seal();
    };
    let parts = json!({"type": "MultiPolygon", "coordinates": [
        [ring(700.0, 50.0, 900.0, 60.0)],
        [ring(900.0, 60.0, 1400.0, 1000.0), ring(1100.0, 200.0, 1300.0, 600.0)],
    ]});
    let v = Village::new();
    put(&v, json!({"crs": {"type": "name", "properties": {"name": "urn:ogc:def:crs:OGC:1.3:CRS84"}}}), parts.clone());
    let (sc, r) = with_cue(&v, 980.0, 310.0, 50.0);
    assert_eq!((offered(&sc, "X-SMOKE"), r.local_cues["X-SMOKE"].zones[&"HILL".into()]), (vec!["h2".to_string()], Cover::Part));
    let v = Village::new();
    put(&v, json!({}), parts.clone());
    let c = with_cue(&v, 1200.0, 400.0, 90.0).1.local_cues["X-SMOKE"].clone();
    assert!(c.zones.is_empty() && c.problem.is_some());

    let v = Village::new();
    put(&v, json!({"crs": {"type": "name", "properties": {"name": "urn:ogc:def:crs:EPSG::3857"}}}), parts);
    let e = v.refused();
    assert!(e.code == ErrorCode::InvalidInput && e.message.contains("3857"), "{e}");
    // metres without saying so and then a cue whose place is in metres
    let v = Village::new();
    put(
        &v,
        json!({}),
        json!({"type": "Polygon", "coordinates": [[[360_700.0, 3_767_050.0], [361_400.0, 3_767_050.0], [361_400.0, 3_768_000.0]]]}),
    );
    assert_eq!(v.refused().code, ErrorCode::InvalidInput);
    let v = Village::new();
    v.edit("data/village/compile.toml", "[-118.5, 34.0]", "[360980.0, 3767310.0]");
    assert_eq!(v.refused().code, ErrorCode::InvalidInput);
    for empty in
        [json!({"type": "MultiPolygon", "coordinates": []}), json!({"type": "Polygon", "coordinates": [[ll(0.0, 0.0), ll(5.0, 5.0)]]})]
    {
        let v = Village::new();
        put(&v, json!({}), empty);
        assert_eq!(v.refused().code, ErrorCode::CorruptData);
    }
}

#[test]
fn homes_without_a_unit_count_are_estimated_or_left_visible() {
    let p = ll(1030.0, 700.0);
    let row = |units: &str| format!("h3,{},{},06037000001,true,{units},HILL", p[0], p[1]);
    let blank = |v: &Village| {
        v.edit("data/village/normalized/buildings.csv", &row("4"), &row(""));
        v.seal();
    };
    // every similar building has 4 units so no other number changes
    let v = Village::new();
    blank(&v);
    let r = v.compile("a").unwrap();
    let u = &r.unknown_units;
    assert_eq!((u.missing_footprints, u.imputed_units, u.unallocated_footprints), (1, 4, 0));
    assert_eq!((u.households_in_imputed, u.households_in_imputed_simulated), (4, 4));
    assert_eq!((r.households, r.tracts[0].unplaced), (12, 0));
    let sc = Scenario::load(&v.path("a/scenario.toml")).unwrap();
    assert_eq!(sc.building.iter().find(|b| b.id.as_str() == "h3").unwrap().units, 4);

    let v = Village::new();
    blank(&v);
    v.edit("data/village/compile.toml", "snap_radius_m", "unknown_units = \"leave_out\"\nsnap_radius_m");
    let r = v.compile("a").unwrap();
    assert_eq!((r.tracts[0].households, r.tracts[0].placed, r.tracts[0].unplaced), (20, 16, 4));
    assert_eq!((r.unknown_units.unallocated_footprints, r.unknown_units.imputed_units), (1, 0));
    let t = r.unknown_units.tracts["06037000001"];
    assert_eq!((t.placed_if_none, t.placed, t.placed_if_all), (16, 16, 17));

    // a recorded zero is not a missing count
    let v = Village::new();
    v.edit("data/village/normalized/buildings.csv", &row("4"), &row("0"));
    v.seal();
    let r = v.compile("a").unwrap();
    assert_eq!((r.unknown_units.recorded_zero, r.unknown_units.missing_footprints, r.tracts[0].unplaced), (1, 0, 4));
}

#[test]
fn published_speeds_cannot_change_the_compiled_inputs() {
    let v = Village::new();
    v.compile("without").unwrap();
    let head = "id,local_time,road,cross_street,direction,tmc_hint,observed_mph,slide\n";
    for (out, mph) in [("low", 1), ("high", 99)] {
        v.put("evaluation/palisades.csv", &format!("{head}P1,2025-01-07T10:00:00-08:00,Main Street,Hill Road,EB,106+00001,{mph},1\n"));
        v.compile(out).unwrap();
        assert_eq!(files(&v.path(out)), files(&v.path("without")), "{out}");
    }
}

#[test]
fn the_audit_refuses_a_window_that_misses_the_stop_line() {
    // what earlier versions wrote: the last node a millimetre before the end of its edge
    let v = Village::new();
    v.compile("a").unwrap();
    let mut p: Value = serde_json::from_slice(&std::fs::read(v.path("a/edge_sources.json")).unwrap()).unwrap();
    let e = p.as_object_mut().unwrap().values_mut().next().unwrap();
    let last = e.as_array_mut().unwrap().last_mut().unwrap()["at_m"].as_array_mut().unwrap().last_mut().unwrap();
    *last = json!(last.as_f64().unwrap() - 0.001);
    v.put("a/edge_sources.json", &p.to_string());

    let sums = std::fs::read_to_string(v.path("a/SHA256SUMS")).unwrap();
    let new = sha256_file(&v.path("a/edge_sources.json")).unwrap();
    let sums: Vec<String> =
        sums.lines().map(|l| if l.ends_with("edge_sources.json") { format!("{new}{}", &l[64..]) } else { l.into() }).collect();
    v.put("a/SHA256SUMS", &(sums.join("\n") + "\n"));
    let e = audit(&v.path("a")).unwrap_err();
    assert!(e.message.contains("compile the dataset again"), "{e}");
}
