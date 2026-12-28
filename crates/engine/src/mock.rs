//! built-in fictional datasets that are identical on every machine

use crate::api::MockDataset;
use lco_core::{ErrorCode, LcoError, Result, Scenario};
use std::fmt::Write;

const SHIPPED: [(&str, &str, &str); 5] = [
    (
        "shared-vans",
        "Three care facilities share four vans; each plan works alone, together they fail.",
        include_str!("../../../scenarios/shared-vans.toml"),
    ),
    ("no-ride", "Ten cars get out while four residents without a ride stay behind.", include_str!("../../../scenarios/no-ride.toml")),
    ("cut", "Twelve cars, one narrow road and a deadline; for feasibility certificates.", include_str!("../../../scenarios/cut.toml")),
    (
        "compound",
        "Small resource losses that are harmless alone and serious together; for stress tests.",
        include_str!("../../../scenarios/compound.toml"),
    ),
    (
        "mock-town",
        "About 150 households on a street grid with fire, a closure, warnings, vans and through traffic. For map and replay work.",
        "",
    ),
];

fn text(name: &str) -> Result<String> {
    match SHIPPED.iter().find(|m| m.0 == name) {
        Some(("mock-town", ..)) => Ok(town()),
        Some((_, _, t)) => Ok((*t).to_string()),
        None => Err(LcoError::new(ErrorCode::NotFound, format!("no mock dataset {name:?}"))),
    }
}

pub fn scenario(name: &str) -> Result<Scenario> {
    Scenario::from_toml(&text(name)?)
}

pub fn list() -> Vec<MockDataset> {
    SHIPPED
        .iter()
        .map(|(name, description, _)| MockDataset {
            name: (*name).into(),
            title: scenario(name).map(|s| s.run.title).unwrap_or_default(),
            description: (*description).into(),
        })
        .collect()
}

const COLS: i32 = 8;
const ROWS: i32 = 5;
const BLOCK_M: i32 = 200;
/// utm zone 11 about 100 km off the coast so nobody takes it for a real neighbourhood
const ORIGIN: (i32, i32) = (300_000, 3_650_000);

/// an 8 by 5 grid with one exit in the east and one in the south
/// everything is a fixed function of indices
fn town() -> String {
    let (ox, oy) = ORIGIN;
    let at = |c: i32, r: i32| (ox + c * BLOCK_M, oy + r * BLOCK_M);
    let mut t = String::from(
        r#"schema_version = 1
[run]
id = "mock-town"
title = "Mock town (fictional)"
epoch = "2025-01-07T09:00:00-08:00"
tick_ms = 1000
horizon_s = 5400
seed = 11
crs = "EPSG:32611"
mode = "synthetic"
deadline_s = 3600
[behavior]
enabled_kinds = ["warning", "order", "door_knock"]
decision = { min_s = 0, mode_s = 180, max_s = 900 }
preparation = { min_s = 60, mode_s = 300, max_s = 1200 }
second_vehicle = { min_s = 0, mode_s = 60, max_s = 300 }
boarding_s = 20
assumption_id = "FICTION-mock-town"
channels = [
  { channel = "cellular", p_receive = 0.8, delay = { min_s = 0, mode_s = 30, max_s = 300 }, p_comprehend = 0.95, p_act = 0.9 },
  { channel = "in_person", p_receive = 0.9, delay = { min_s = 60, mode_s = 300, max_s = 900 }, p_comprehend = 1.0, p_act = 0.95 },
]
[routing]
update_s = 120
information_lag_s = 120
compliance = 0.6
cooldown_s = 300
hysteresis = 0.1
[dispatch]
replan_s = 60
single_pickup = false
local_search_moves = 100
"#,
    );
    let mut w = |s: String| t.push_str(&s);
    for r in 0..ROWS {
        for c in 0..COLS {
            let (x, y) = at(c, r);
            w(format!("[[node]]\nid = \"n{c}{r}\"\nx_m = {x}\ny_m = {y}\n"));
        }
    }
    let mut road = |a: (i32, i32), b: (i32, i32), name: &str, lanes: u32| {
        for (p, q) in [(a, b), (b, a)] {
            w(format!(
                "[[edge]]\nid = \"n{}{}-n{}{}\"\nfrom = \"n{}{}\"\nto = \"n{}{}\"\nlength_m = {BLOCK_M}\nlanes = {lanes}\nv_mps = 11.0\nq_pcu_h_lane = 1700\nname = \"{name}\"\n",
                p.0, p.1, q.0, q.1, p.0, p.1, q.0, q.1
            ));
        }
    };
    let avenue = ["Alder", "Birch", "Cedar", "Dogwood", "Elm", "Fir", "Ginkgo", "Hazel"];
    for r in 0..ROWS {
        for c in 0..COLS - 1 {
            road(
                (c, r),
                (c + 1, r),
                &format!("{} Street", ["First", "Second", "Third", "Fourth", "Fifth"][r as usize]),
                if r == 2 { 2 } else { 1 },
            );
        }
    }
    for c in 0..COLS {
        for r in 0..ROWS - 1 {
            road((c, r), (c, r + 1), &format!("{} Avenue", avenue[c as usize]), 1);
        }
    }
    let mut w = |s: &str| t.push_str(s);
    let (east, south) = (at(COLS, 2), at(2, -1));
    w(&format!(
        r#"[[node]]
id = "east-exit"
x_m = {}
y_m = {}
[[node]]
id = "south-exit"
x_m = {}
y_m = {}
[[edge]]
id = "east-highway"
from = "n72"
to = "east-exit"
length_m = {BLOCK_M}
lanes = 2
v_mps = 15.0
name = "Harbour Highway"
[[edge]]
id = "east-highway-back"
from = "east-exit"
to = "n72"
length_m = {BLOCK_M}
lanes = 1
v_mps = 15.0
name = "Harbour Highway"
[[edge]]
id = "south-road"
from = "n20"
to = "south-exit"
length_m = {BLOCK_M}
lanes = 1
v_mps = 11.0
q_pcu_h_lane = 1700
name = "Quarry Road"
"#,
        east.0, east.1, south.0, south.1
    ));
    let (x0, y0) = at(0, 0);
    let ring = |a: i32, b: i32| {
        let (lo, hi) = (y0 - 60, y0 + (ROWS - 1) * BLOCK_M + 60);
        format!("[[[{a}, {lo}], [{b}, {lo}], [{b}, {hi}], [{a}, {hi}], [{a}, {lo}]]]")
    };
    let mid = x0 + 7 * BLOCK_M / 2;
    w(&format!(
        r#"[[destination]]
id = "shelter"
name = "Fictional shelter"
site = "shelter-dock"
unload_s = 120
[[portal]]
id = "east"
edge = "east-highway"
service_pcu_h = 1500
receiving_id = "shelter"
[[portal]]
id = "south"
edge = "south-road"
service_pcu_h = 600
receiving_id = "shelter"
[[zone]]
id = "west"
name = "West side"
geometry = {}
[[zone]]
id = "east"
name = "East side"
geometry = {}
[[cue]]
id = "warning"
zone = "west"
kind = "warning"
channel = "cellular"
issued_s = 300
available_s = 300
source = "fictional"
[[cue]]
id = "order-west"
zone = "west"
kind = "order"
channel = "cellular"
issued_s = 900
available_s = 900
source = "fictional"
[[cue]]
id = "order-east"
zone = "east"
kind = "order"
channel = "cellular"
issued_s = 1200
available_s = 1200
source = "fictional"
[[cue]]
id = "doors-west"
zone = "west"
kind = "door_knock"
channel = "in_person"
issued_s = 1500
available_s = 1500
source = "fictional"
[[outage]]
zone = "west"
scope = "channel"
channel = "cellular"
start_s = 850
end_s = 1100
probability = 0.3
[[background]]
id = "through-traffic"
from_edge = "n02-n12"
to_portal = "east"
start_s = 0
end_s = 1800
vehicles_per_h = 120
[[disruption]]
id = "fallen-tree"
edge = "n52-n62"
start_s = 1800
end_s = 2700
mode = "capacity_factor"
factor = 0.4
reason = "fictional fallen tree"
known_at_s = 1800
[[hazard_rule]]
id = "fire-closes-road"
kind = "fire_perimeter"
mode = "entry_ban"
assumption_id = "FICTION-fire-closes-road"
[[building]]
id = "shelter-dock"
zone = "east"
entrance = "east-highway"
offset_m = 120
x_m = {}
y_m = {}
[[building]]
id = "care-home"
zone = "west"
entrance = "n11-n21"
offset_m = 100
x_m = {}
y_m = {}
[[building]]
id = "bus-yard"
zone = "east"
entrance = "n63-n53"
offset_m = 100
x_m = {}
y_m = {}
"#,
        ring(x0 - 60, mid),
        ring(mid, x0 + (COLS - 1) * BLOCK_M + 60),
        east.0 - 80,
        east.1 + 15,
        x0 + 300,
        y0 + 185,
        x0 + 1100,
        y0 + 585,
    ));

    for (k, (t_s, reach, conf)) in [(0, -250, "medium"), (900, -40, "high"), (1800, 120, "high"), (3600, 330, "low")].iter().enumerate() {
        let (l, r, b, u) = (x0 - 700, x0 + reach, y0 + 250, y0 + 1000);
        w(&format!(
            "[[hazard]]\nid = \"fire-{k}\"\nkind = \"fire_perimeter\"\nconfidence = \"{conf}\"\nobserved_s = {t_s}\navailable_s = {}\ngeometry = [[[[{l}, {b}], [{}, {}], [{r}, {}], [{}, {u}], [{l}, {}], [{l}, {b}]]]]\n",
            t_s + 300,
            r - 120,
            b - 60,
            (b + u) / 2,
            r - 200,
            u - 80,
        ));
    }
    let mut n = 0;
    for r in 0..ROWS {
        for c in 0..COLS - 1 {
            for k in 0..4 + (c + r) % 2 {
                let (x, y) = at(c, r);
                let off = 30 + k * 35;
                let zone = if x + off < mid { "west" } else { "east" };
                let (cars, drivers) = match n % 10 {
                    0 => (0, 1),
                    3 | 7 => (2, 2),
                    _ => (1, 1 + n % 2),
                };
                w(&format!(
                    "[[building]]\nid = \"home-{n:03}\"\nzone = \"{zone}\"\nentrance = \"n{c}{r}-n{}{r}\"\noffset_m = {off}\nx_m = {}\ny_m = {}\n\
                     [[household]]\nid = \"household-{n:03}\"\nbuilding = \"home-{n:03}\"\nvehicles = {cars}\ndrivers = {drivers}\nvehicles_used = {}\npolicy = \"{}\"\n",
                    c + 1,
                    x + off,
                    y - 18,
                    cars.clamp(1, 2),
                    if cars == 0 { "await_ride" } else { "self_drive" },
                ));
                for p in 0..1 + (n * 7 + 3) % 4 {
                    w(&format!("[[person]]\nid = \"person-{n:03}-{p}\"\nhousehold = \"household-{n:03}\"\n"));
                }
                n += 1;
            }
        }
    }
    w(
        "[[household]]\nid = \"care-residents\"\nbuilding = \"care-home\"\nvehicles = 0\ndrivers = 0\npolicy = \"await_ride\"\nready_s = 900\n",
    );
    for i in 1..=8 {
        let need = if i <= 3 { "wheelchair" } else { "ride" };
        w(&format!(
            "[[person]]\nid = \"resident-{i}\"\nhousehold = \"care-residents\"\nassistance = \"{need}\"\nkind = \"institutional\"\n\
             [[request]]\nid = \"ride-{i}\"\nparty = [\"resident-{i}\"]\npickup = \"care-home\"\neligible_destinations = [\"shelter\"]\nearliest_s = 900\nlatest_arrival_s = 3600\nboard_s = {}\nunload_s = 60\n",
            if i <= 3 { 180 } else { 60 }
        ));
    }

    let van = |id: &str| {
        format!(
            "id = \"{id}\"\nprovider = \"dial-a-ride\"\ndepot = \"bus-yard\"\nclass = \"van\"\npcu = 1.5\nseat_layouts = [{{ seats = 4, wheelchairs = 0 }}, {{ seats = 1, wheelchairs = 2 }}]\nshift_start_s = 0\nshift_end_s = 7200\nfictional = true\n"
        )
    };
    w(&format!(
        "[[provider]]\nid = \"dial-a-ride\"\nname = \"Dial-a-ride (fictional)\"\n[[vehicle]]\n{}[[crew]]\nid = \"driver-1\"\nshift_start_s = 0\nshift_end_s = 7200\nfictional = true\n\
         [[intervention]]\nid = \"second-van\"\ntitle = \"Second staffed van\"\ncost = 2\n[[intervention.patch]]\nop = \"add_vehicle\"\n[intervention.patch.vehicle]\n{}\
         [[intervention.patch]]\nop = \"add_crew\"\n[intervention.patch.crew]\nid = \"driver-2\"\nshift_start_s = 0\nshift_end_s = 7200\nfictional = true\n\
         [[intervention]]\nid = \"hold-east\"\ntitle = \"Release the east side ten minutes later\"\ncost = 0\n[[intervention.patch]]\nop = \"release_offset\"\nzone = \"east\"\noffset_s = 600\n\
         [[plan]]\nname = \"second-van\"\ninterventions = [\"second-van\"]\n[[plan]]\nname = \"both\"\ninterventions = [\"second-van\", \"hold-east\"]\n",
        van("van-1"),
        van("van-2"),
    ));
    let _ = writeln!(t);
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_mock_is_valid_and_reproducible() {
        for m in list() {
            let s = scenario(&m.name).unwrap();
            assert!(s.issues().is_empty(), "{}: {:?}", m.name, s.issues());
            assert_eq!(s.content_hash().unwrap(), scenario(&m.name).unwrap().content_hash().unwrap());
            assert!(!m.title.is_empty());
        }
        assert_eq!(scenario("nope").unwrap_err().code, ErrorCode::NotFound);
    }
}
