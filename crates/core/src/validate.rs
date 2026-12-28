//! referential and physical checks
//! a scenario that passes can be simulated

use crate::scenario::*;
use crate::time::{Clock, parse_instant};
use crate::units::{finite, non_negative, positive};
use crate::{ErrorCode, LcoError, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Issue {
    pub code: ErrorCode,
    pub message: String,
}

struct Checker {
    issues: Vec<Issue>,
}
impl Checker {
    fn check(&mut self, ctx: impl std::fmt::Display, r: Result<impl Sized>) {
        if let Err(e) = r {
            self.issues.push(Issue { code: e.code, message: format!("{ctx}: {}", e.message) });
        }
    }
    fn require(&mut self, ok: bool, msg: impl FnOnce() -> String) {
        if !ok {
            self.issues.push(Issue { code: ErrorCode::InvalidInput, message: msg() });
        }
    }
    fn unique<'a>(&mut self, what: &str, ids: impl Iterator<Item = &'a str>) -> BTreeSet<&'a str> {
        let mut s = BTreeSet::new();
        for id in ids {
            self.require(!id.is_empty(), || format!("{what} with empty id"));
            self.require(s.insert(id), || format!("duplicate {what} id {id:?}"));
        }
        s
    }
    fn refer(&mut self, set: &BTreeSet<&str>, id: &str, what: impl std::fmt::Display) {
        if !set.contains(id) {
            self.issues.push(Issue { code: ErrorCode::NotFound, message: format!("{what} refers to unknown id {id:?}") });
        }
    }
    fn prob(&mut self, ctx: impl std::fmt::Display, p: f64) {
        self.require((0.0..=1.0).contains(&p), || format!("{ctx}: probability {p} outside [0, 1]"));
    }
    fn tri(&mut self, ctx: &str, t: &Triangular) {
        self.require(t.min_s >= 0.0 && t.min_s <= t.mode_s && t.mode_s <= t.max_s && t.max_s.is_finite(), || {
            format!("{ctx}: need 0 <= min <= mode <= max")
        });
    }
}

/// apex of the triangular diagram so capacity is at most v*w*k/(v+w)
pub fn triangular_capacity_pcu_s(v: f64, w: f64, k: f64) -> f64 {
    v * w * k / (v + w)
}

/// no quantity in a scenario may exceed this in absolute value
/// far beyond anything physical at 31 years in seconds or 25 earth circumferences in metres
/// it keeps all milli-unit arithmetic inside 64 bits
/// even products with a rate and sums over a whole scenario
pub const MAX_QUANTITY: f64 = 1.0e9;
pub const MAX_BACKGROUND_TRIPS: f64 = 1.0e7;

/// report every number beyond [MAX_QUANTITY] wherever it stands apart from the seed
fn magnitudes(at: &mut Vec<String>, v: &serde_json::Value, out: &mut Vec<Issue>) {
    use serde_json::Value;
    match v {
        Value::Number(n) if n.as_f64().is_none_or(|x| x.abs() > MAX_QUANTITY) && at.last().is_none_or(|k| k != "seed") => {
            out.push(Issue { code: ErrorCode::InvalidInput, message: format!("{}: {n} is outside ±{MAX_QUANTITY:.0}", at.join(".")) });
        }
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                if matches!(x, Value::Number(_) | Value::Array(_) | Value::Object(_)) {
                    at.push(i.to_string());
                    magnitudes(at, x, out);
                    at.pop();
                }
            }
        }
        Value::Object(o) => {
            for (k, x) in o {
                if matches!(x, Value::Number(_) | Value::Array(_) | Value::Object(_)) {
                    at.push(k.clone());
                    magnitudes(at, x, out);
                    at.pop();
                }
            }
        }
        _ => {}
    }
}

impl Scenario {
    pub fn validate(&self) -> Result<()> {
        match self.issues().into_iter().next() {
            None => Ok(()),
            Some(i) => Err(LcoError::new(i.code, i.message)),
        }
    }

    /// every problem in table order
    pub fn issues(&self) -> Vec<Issue> {
        let mut c = Checker { issues: vec![] };
        let r = &self.run;
        if self.schema_version != crate::SCENARIO_SCHEMA_VERSION {
            c.check("schema_version", Err::<(), _>(LcoError::new(ErrorCode::UnsupportedSchema, self.schema_version.to_string())));
        }
        c.check("run.epoch", parse_instant(&r.epoch));
        c.check("run", Clock::new(r.tick_ms, r.horizon_s));
        c.require(!r.id.is_empty(), || "run.id is empty".into());
        c.require(r.seed < 1 << 53, || "run.seed must be below 2^53".into());
        c.require(r.mode == RunMode::Synthetic || r.evidence_manifest.is_some(), || "historical modes need run.evidence_manifest".into());

        let nodes = c.unique("node", self.node.iter().map(|x| x.id.as_str()));
        for n in &self.node {
            c.check(format!("node {}", n.id), finite("x_m", n.x_m).and(finite("y_m", n.y_m)));
        }
        let edges = c.unique("edge", self.edge.iter().map(|x| x.id.as_str()));
        let pos: std::collections::BTreeMap<&str, [f64; 2]> = self.node.iter().map(|n| (n.id.as_str(), [n.x_m, n.y_m])).collect();
        for e in &self.edge {
            let ctx = format!("edge {}", e.id);
            c.refer(&nodes, e.from.as_str(), format!("{ctx}.from"));
            c.refer(&nodes, e.to.as_str(), format!("{ctx}.to"));
            c.check(&ctx, positive("length_m", e.length_m));
            c.check(&ctx, positive("v_mps", e.v_mps));
            c.check(&ctx, positive("w_mps", e.w_mps));
            c.check(&ctx, positive("jam_pcu_per_m_lane", e.jam_pcu_per_m_lane));
            c.check(&ctx, positive("q_pcu_h_lane", e.q_pcu_h_lane));
            c.require((1..=20).contains(&e.lanes), || format!("{ctx}: lanes {} outside 1..=20", e.lanes));
            c.require(e.length_m <= 1.0e6, || format!("{ctx}: length {} m is implausible", e.length_m));
            c.require(e.polyline.iter().flatten().all(|v| v.is_finite()), || format!("{ctx}: non-finite polyline"));
            let cap = triangular_capacity_pcu_s(e.v_mps, e.w_mps, e.jam_pcu_per_m_lane) * 3600.0;
            c.require(e.q_pcu_h_lane <= cap * (1.0 + 1e-9), || {
                format!("{ctx}: capacity {} exceeds the triangular limit {cap:.1} pcu/h/lane", e.q_pcu_h_lane)
            });
            if let (Some(a), Some(b)) = (pos.get(e.from.as_str()), pos.get(e.to.as_str())) {
                let chord = (a[0] - b[0]).hypot(a[1] - b[1]);
                c.require(e.length_m >= chord * 0.98 - 0.5, || {
                    format!("{ctx}: length {} m is shorter than its {chord:.1} m chord", e.length_m)
                });
            }
        }
        for m in &self.movement {
            let ctx = format!("movement {}→{}", m.from_edge, m.to_edge);
            c.refer(&edges, m.from_edge.as_str(), &ctx);
            c.refer(&edges, m.to_edge.as_str(), &ctx);
            c.check(&ctx, positive("weight", m.weight));
            let e = |id: &crate::EdgeId| self.edge.iter().find(|e| &e.id == id);
            if self.movement.len() < 5000
                && let (Some(a), Some(b)) = (e(&m.from_edge), e(&m.to_edge))
            {
                c.require(a.to == b.from, || format!("{ctx}: edges do not meet"));
            }
        }
        for m in self.movement.iter().filter(|m| m.saturation_pcu_h.is_some()) {
            c.require(m.dedicated_lanes.is_some(), || {
                format!("movement {}→{}: saturation_pcu_h needs dedicated_lanes", m.from_edge, m.to_edge)
            });
        }
        for j in &self.junction {
            c.refer(&nodes, j.node.as_str(), "junction");
            c.check(format!("junction {}", j.node), positive("capacity_pcu_h", j.capacity_pcu_h));
        }
        for k in &self.contraflow {
            c.refer(&edges, k.close_edge.as_str(), "contraflow");
            c.refer(&edges, k.open_edge.as_str(), "contraflow");
            c.require(k.start_s >= 0 && k.setup_s >= 0 && k.close_edge != k.open_edge, || {
                "contraflow: times must be >= 0 and the edges distinct".into()
            });
        }
        for b in &self.turn_ban {
            c.require(b.edges.len() >= 2, || "turn_ban needs at least two edges".into());
            for e in &b.edges {
                c.refer(&edges, e.as_str(), "turn_ban");
            }
        }
        c.unique("signal", self.signal.iter().map(|x| x.node.as_str()));
        for s in &self.signal {
            let ctx = format!("signal {}", s.node);
            c.refer(&nodes, s.node.as_str(), &ctx);
            c.check(&ctx, positive("cycle_s", s.cycle_s));
            c.check(&ctx, non_negative("lost_s", s.lost_s).and(finite("offset_s", s.offset_s)));
            for g in &s.green {
                c.require(g.start_s >= 0.0 && g.start_s < g.end_s && g.end_s <= s.cycle_s, || {
                    format!("{ctx}: green [{}, {}) outside the cycle", g.start_s, g.end_s)
                });
            }
            for [a, b] in &s.conflicts {
                let hit = s
                    .green
                    .iter()
                    .filter(|g| g.phase == *a)
                    .any(|x| s.green.iter().filter(|g| g.phase == *b).any(|y| x.start_s < y.end_s && y.start_s < x.end_s));
                c.require(!hit, || format!("{ctx}: conflicting phases {a} and {b} are green together"));
            }
        }

        let dests = c.unique("destination", self.destination.iter().map(|x| x.id.as_str()));
        let portals = c.unique("portal", self.portal.iter().map(|x| x.id.as_str()));
        c.unique("portal edge", self.portal.iter().map(|x| x.edge.as_str()));
        for p in &self.portal {
            let ctx = format!("portal {}", p.id);
            c.refer(&edges, p.edge.as_str(), &ctx);
            c.refer(&dests, p.receiving_id.as_str(), &ctx);
            c.check(&ctx, non_negative("service_pcu_h", p.service_pcu_h));
        }
        let zones = c.unique("zone", self.zone.iter().map(|x| x.id.as_str()));
        for z in &self.zone {
            for p in &z.portals {
                c.refer(&portals, p.as_str(), format!("zone {}", z.id));
            }
            c.require(z.release_offset_s >= 0, || format!("zone {}: negative release offset", z.id));
        }
        let buildings = c.unique("building", self.building.iter().map(|x| x.id.as_str()));
        for b in &self.building {
            let ctx = format!("building {}", b.id);
            c.refer(&zones, b.zone.as_str(), &ctx);
            c.refer(&edges, b.entrance.as_str(), &ctx);
            c.check(&ctx, non_negative("offset_m", b.offset_m).and(non_negative("weight", b.weight)));
        }
        let households = c.unique("household", self.household.iter().map(|x| x.id.as_str()));
        for h in &self.household {
            c.refer(&buildings, h.building.as_str(), format!("household {}", h.id));
            c.require(h.ready_s.is_none_or(|t| t >= 0), || format!("household {}: negative ready_s", h.id));
        }
        let persons = c.unique("person", self.person.iter().map(|x| x.id.as_str()));
        for p in &self.person {
            c.refer(&households, p.household.as_str(), format!("person {}", p.id));
            if let Some(b) = &p.initial_site {
                c.refer(&buildings, b.as_str(), format!("person {}", p.id));
            }
        }
        c.unique("cue", self.cue.iter().map(|x| x.id.as_str()));
        for q in &self.cue {
            let ctx = format!("cue {}", q.id);
            c.refer(&zones, q.zone.as_str(), &ctx);
            c.require(q.available_s >= q.issued_s, || format!("{ctx}: available before issued"));
            if let Some(p) = q.p_receive {
                c.prob(&ctx, p);
            }
        }
        for o in &self.outage {
            c.refer(&zones, o.zone.as_str(), "outage");
            c.require(o.start_s < o.end_s, || "outage: empty interval".into());
            c.require(o.scope == OutageScope::All || o.channel.is_some(), || "outage: channel scope needs a channel".into());
            c.prob("outage", o.probability);
        }
        c.unique("background", self.background.iter().map(|x| x.id.as_str()));
        for b in &self.background {
            let ctx = format!("background {}", b.id);
            c.refer(&edges, b.from_edge.as_str(), &ctx);
            c.refer(&portals, b.to_portal.as_str(), &ctx);
            c.require(b.start_s >= 0 && b.start_s < b.end_s, || format!("{ctx}: empty interval"));
            c.check(&ctx, non_negative("vehicles_per_h", b.vehicles_per_h));
        }

        c.unique("hazard", self.hazard.iter().map(|x| x.id.as_str()));
        for h in &self.hazard {
            c.require(h.available_s >= h.observed_s, || format!("hazard {}: available before observed", h.id));
            c.require(h.geometry.iter().flatten().flatten().flatten().all(|v| v.is_finite()), || {
                format!("hazard {}: non-finite geometry", h.id)
            });
        }
        c.unique("hazard_rule", self.hazard_rule.iter().map(|x| x.id.as_str()));
        for r in &self.hazard_rule {
            c.check(format!("hazard_rule {}", r.id), non_negative("buffer_m", r.buffer_m));
            c.prob(format!("hazard_rule {}", r.id), r.factor);
        }
        c.unique("disruption", self.disruption.iter().map(|x| x.id.as_str()));
        for d in &self.disruption {
            let ctx = format!("disruption {}", d.id);
            c.refer(&edges, d.edge.as_str(), &ctx);
            c.require(d.end_s.is_none_or(|e| d.start_s < e), || format!("{ctx}: empty interval"));
            c.prob(&ctx, d.factor);
            c.require(d.mode != DisruptionMode::SpeedFactor || d.factor > 0.0, || {
                format!("{ctx}: speed factor must be > 0; use hard_block")
            });
        }

        let mut names = BTreeSet::new();
        c.unique("provider", self.provider.iter().map(|x| x.id.as_str()));
        for p in &self.provider {
            for a in std::iter::once(&p.id.0).chain(&p.aliases) {
                c.require(names.insert(a.as_str()), || format!("provider name {a:?} is ambiguous"));
            }
        }
        for k in &self.contract {
            c.refer(&names, &k.provider, format!("contract of {}", k.facility));
            c.refer(&buildings, k.facility.as_str(), "contract");
        }
        c.unique("vehicle", self.vehicle.iter().map(|x| x.id.as_str()));
        for v in &self.vehicle {
            let ctx = format!("vehicle {}", v.id);
            c.refer(&names, &v.provider, &ctx);
            c.refer(&buildings, v.depot.as_str(), &ctx);
            c.check(&ctx, positive("pcu", v.pcu));
            c.require(!v.seat_layouts.is_empty(), || format!("{ctx}: no seat layout"));
            c.require(v.shift_start_s < v.shift_end_s, || format!("{ctx}: empty shift"));
        }
        c.unique("crew", self.crew.iter().map(|x| x.id.as_str()));
        for k in &self.crew {
            c.require(k.shift_start_s < k.shift_end_s, || format!("crew {}: empty shift", k.id));
        }
        c.unique("request", self.request.iter().map(|x| x.id.as_str()));
        let mut booked = BTreeSet::new();
        for q in &self.request {
            let ctx = format!("request {}", q.id);
            c.refer(&buildings, q.pickup.as_str(), &ctx);
            c.require(!q.party.is_empty(), || format!("{ctx}: empty party"));
            for p in &q.party {
                c.refer(&persons, p.as_str(), &ctx);
                c.require(booked.insert(p.as_str()), || format!("{ctx}: person {p} is in two requests"));
            }
            for d in &q.eligible_destinations {
                c.refer(&dests, d.as_str(), &ctx);
            }
            c.require(q.board_s >= 0 && q.unload_s >= 0 && q.earliest_s >= 0 && q.access_s >= 0, || format!("{ctx}: negative time"));
            c.require(q.on_ready || q.access_s == 0, || format!("{ctx}: access_s needs on_ready"));
        }
        for d in &self.destination {
            let ctx = format!("destination {}", d.id);
            if let Some(s) = &d.site {
                c.refer(&buildings, s.as_str(), &ctx);
            }
            c.require(d.open_intervals.iter().all(|[a, b]| a < b), || format!("{ctx}: empty opening"));
            c.require(d.loading_bays != Some(0), || format!("{ctx}: zero loading bays"));
            c.require(d.unload_s >= 0, || format!("{ctx}: negative unload_s"));
        }

        let ivs = c.unique("intervention", self.intervention.iter().map(|x| x.id.as_str()));
        for i in &self.intervention {
            let ctx = format!("intervention {}", i.id);
            c.require(i.cost >= 0, || format!("{ctx}: negative cost"));
            for x in i.requires.iter().chain(&i.excludes) {
                c.refer(&ivs, x.as_str(), &ctx);
            }
        }
        c.unique("plan", self.plan.iter().map(|x| x.name.as_str()));
        for p in &self.plan {
            if p.name == "base" {
                c.require(p.interventions.is_empty(), || "plan base must be empty".into());
            }
            c.check(format!("plan {}", p.name), self.check_interventions(&p.interventions));
        }

        let b = &self.behavior;
        for m in &b.channels {
            c.prob("channel p_receive", m.p_receive);
            c.prob("channel p_comprehend", m.p_comprehend);
            c.prob("channel p_act", m.p_act);
            c.tri("channel delay", &m.delay);
        }
        c.tri("decision", &b.decision);
        c.tri("preparation", &b.preparation);
        c.tri("second_vehicle", &b.second_vehicle);
        c.check("behavior", non_negative("background_scale", b.background_scale));
        c.check("behavior", non_negative("boarding_s", b.boarding_s));
        let q = &self.routing;
        c.prob("routing.compliance", q.compliance);
        c.require(q.update_s > 0 && q.information_lag_s >= 0 && q.cooldown_s >= 0, || "routing: update_s must be > 0 and lags >= 0".into());
        c.require((0.0..1.0).contains(&q.hysteresis), || "routing.hysteresis outside [0, 1)".into());
        c.require(self.dispatch.replan_s > 0, || "dispatch.replan_s must be > 0".into());
        c.require(self.dispatch.window > 0 && self.dispatch.max_solves > 0, || "dispatch.window and max_solves must be > 0".into());
        for t in &self.dispatch.travel {
            c.refer(&buildings, t.from.as_str(), "dispatch.travel");
            c.refer(&buildings, t.to.as_str(), "dispatch.travel");
            c.require(t.seconds >= 0, || "dispatch.travel: negative time".into());
        }
        for h in &self.household {
            c.require(h.vehicles_used <= 1000 && h.vehicles <= 1000 && h.drivers <= 1000, || {
                format!("household {}: more than 1000 vehicles or drivers", h.id)
            });
        }
        for d in &self.destination {
            c.require(d.loading_bays.unwrap_or(0) <= 10_000, || format!("destination {}: more than 10000 loading bays", d.id));
        }

        let trips: f64 = self.background.iter().map(|b| b.vehicles_per_h * (b.end_s - b.start_s).max(0) as f64 / 3600.0).sum();
        c.require(trips.is_nan() || trips * b.background_scale <= MAX_BACKGROUND_TRIPS, || {
            format!("background demand asks for {trips:.0} trips; the limit is {MAX_BACKGROUND_TRIPS:.0}")
        });
        match serde_json::to_value(self) {
            Ok(v) => magnitudes(&mut vec![], &v, &mut c.issues),
            Err(e) => c.require(false, || e.to_string()),
        }
        c.issues
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINI: &str = r#"
schema_version = 1
[run]
id = "mini"
epoch = "2025-01-07T09:00:00-08:00"
tick_ms = 1000
horizon_s = 600
seed = 1
crs = "local"
mode = "synthetic"
[[node]]
id = "A"
x_m = 0
y_m = 0
[[node]]
id = "B"
x_m = 100
y_m = 0
[[edge]]
id = "AB"
from = "A"
to = "B"
length_m = 100
lanes = 1
v_mps = 10
q_pcu_h_lane = 1680
"#;

    #[test]
    fn t01_12_duplicate_id_rejected() {
        let s = Scenario::from_toml(&format!("{MINI}\n[[node]]\nid = \"A\"\nx_m = 5\ny_m = 5\n")).unwrap();
        assert!(s.validate().unwrap_err().message.contains("duplicate node id \"A\""));
    }
    #[test]
    fn t01_13_dangling_foreign_key_rejected() {
        let s = Scenario::from_toml(&MINI.replace("to = \"B\"", "to = \"Z\"")).unwrap();
        let e = s.validate().unwrap_err();
        assert_eq!(e.code, ErrorCode::NotFound);
        assert!(e.message.contains("AB.to"), "{}", e.message);
    }
    #[test]
    fn t01_14_unknown_schema_rejected() {
        for bad in ["schema_version = 2", ""] {
            let e = Scenario::from_toml(&MINI.replace("schema_version = 1", bad)).unwrap_err();
            assert_eq!(e.code, ErrorCode::UnsupportedSchema);
        }
    }
    #[test]
    fn t01_15_unknown_config_field_rejected() {
        let e = Scenario::from_toml(&MINI.replace("seed = 1", "seed = 1\nsede = 2")).unwrap_err();
        assert!(e.message.contains("sede"), "{}", e.message);
    }
    #[test]
    fn t01_16_literal_tmc_plus_sign_preserved() {
        #[derive(serde::Deserialize)]
        struct R {
            tmc: String,
        }
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("t.csv");
        std::fs::write(&p, "tmc\n106+12327\n106-31229\n").unwrap();
        let v: Vec<R> = read_table(&p).unwrap();
        assert_eq!(v[0].tmc, "106+12327");
        assert_eq!(v[1].tmc, "106-31229");
    }
    #[test]
    fn t01_17_leading_zero_geoid_preserved() {
        // id columns are strings end to end so csv round-trips keep the leading zero
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("b.csv");
        std::fs::write(&p, "id,zone,units,entrance,offset_m,weight,x_m,y_m\n06037262601,06037,1,AB,0,1,,\n").unwrap();
        let v: Vec<Building> = read_table(&p).unwrap();
        assert_eq!(v[0].id.as_str(), "06037262601");
        let out = String::from_utf8(write_table(&v).unwrap()).unwrap();
        assert!(out.contains("\n06037262601,06037,"), "{out}");
    }
    #[test]
    fn scenario_round_trips_and_hash_ignores_order() {
        let s = Scenario::from_toml(MINI).unwrap();
        s.validate().unwrap();
        assert_eq!(Scenario::from_toml(&s.to_toml().unwrap()).unwrap(), s);
        let mut r = s.clone();
        r.node.reverse();
        assert_eq!(r.content_hash().unwrap(), s.content_hash().unwrap());
        r.node[0].x_m += 1.0;
        assert_ne!(r.content_hash().unwrap(), s.content_hash().unwrap());
    }
    #[test]
    fn non_finite_toml_values_are_rejected() {
        for bad in ["nan", "inf"] {
            let s = Scenario::from_toml(&MINI.replace("length_m = 100", &format!("length_m = {bad}"))).unwrap();
            assert!(s.validate().is_err());
        }
    }
    #[test]
    fn t05_10_triangular_capacity_violation_rejected() {
        // v=10 w=5 k=0.14 gives 0.4667 pcu/s which is 1680 pcu/h
        // so 1800 is impossible
        let mut s = Scenario::from_toml(MINI).unwrap();
        s.validate().unwrap();
        s.edge[0].q_pcu_h_lane = 1800.0;
        assert!(s.validate().unwrap_err().message.contains("triangular limit"));
    }
}
