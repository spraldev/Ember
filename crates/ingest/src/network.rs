//! directed road network from osm ways with the source of every edge kept

use crate::osm::{Osm, Tags};
use lco_core::geo::Utm;
use lco_core::scenario::{Edge, Green, Junction, Movement, Node, Restriction, Signal, TurnBan, VehicleClass};
use lco_core::{LcoError, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// assumed values where the map is silent with one row per road class
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClassDefault {
    pub class: String,
    /// per direction
    pub lanes: u32,
    pub mph: f64,
    /// saturation flow per lane before the limit that speed implies
    pub q_pcu_h_lane: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    pub defaults: Vec<ClassDefault>,
    pub w_mps: f64,
    pub jam_pcu_per_m_lane: f64,
    pub bus_width_m: f64,
    /// private streets of these classes are open to everyone
    /// empty by default
    pub open_private_classes: Vec<String>,
    pub exit_classes: Vec<String>,
    pub signal_cycle_s: f64,
    pub signal_lost_s: f64,
    pub all_way_stop_pcu_h: f64,
    /// [west, south, east, north]
    /// edges leaving it are clipped at their first outside node
    pub bbox: Option<[f64; 4]>,
    pub assumption_id: String,
}
impl Default for Profile {
    fn default() -> Self {
        let d = |class: &str, lanes, mph, q| ClassDefault { class: class.into(), lanes, mph, q_pcu_h_lane: q };
        Self {
            defaults: vec![
                d("motorway", 4, 65.0, 2000.0),
                d("trunk", 2, 45.0, 1900.0),
                d("primary", 2, 35.0, 1800.0),
                d("secondary", 2, 35.0, 1800.0),
                d("tertiary", 1, 30.0, 1700.0),
                d("unclassified", 1, 25.0, 1500.0),
                d("residential", 1, 25.0, 1500.0),
                d("living_street", 1, 15.0, 1000.0),
                d("motorway_link", 1, 45.0, 1800.0),
                d("trunk_link", 1, 35.0, 1700.0),
                d("primary_link", 1, 30.0, 1700.0),
                d("secondary_link", 1, 30.0, 1700.0),
                d("tertiary_link", 1, 25.0, 1500.0),
            ],
            w_mps: 5.0,
            jam_pcu_per_m_lane: 0.14,
            bus_width_m: 2.6,
            open_private_classes: vec![],
            exit_classes: ["motorway", "trunk", "primary", "secondary"].map(String::from).to_vec(),
            signal_cycle_s: 90.0,
            signal_lost_s: 4.0,
            all_way_stop_pcu_h: 1400.0,
            bbox: None,
            assumption_id: "A-NET".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Parent {
    pub way: i64,
    pub nodes: Vec<i64>,
    /// distance from the start of the edge to each node
    pub at_m: Vec<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NetworkAudit {
    pub ways_used: usize,
    pub ways_excluded: BTreeMap<String, usize>,
    pub edges_before_collapse: usize,
    pub edges: usize,
    pub nodes: usize,
    pub directed_km: f64,
    pub lane_km: f64,
    /// edges by road class whose lane count or speed was assumed
    pub lanes_assumed: BTreeMap<String, usize>,
    pub speed_assumed: BTreeMap<String, usize>,
    pub zero_length_rejected: usize,
    pub signals: usize,
    /// signal nodes with a single road through them: crossings and not junctions
    pub signals_without_conflict: usize,
    pub all_way_stops: usize,
    pub barriers_blocking: usize,
    pub barriers_passable: usize,
    pub turn_bans: usize,
    /// how many restriction relations were not applied for each reason
    pub restrictions_skipped: BTreeMap<String, usize>,
    pub clipped_ends: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Built {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub movements: Vec<Movement>,
    pub turn_bans: Vec<TurnBan>,
    pub signals: Vec<Signal>,
    pub junctions: Vec<Junction>,
    pub signal_group: BTreeMap<String, usize>,
    pub parents: BTreeMap<String, Vec<Parent>>,
    pub class: BTreeMap<String, String>,
    pub boundary: Vec<(String, bool)>,
    pub audit: NetworkAudit,
}

#[derive(Debug, Clone, PartialEq)]
struct Seg {
    way: i64,
    k: usize,
    fwd: bool,
    nodes: Vec<i64>,
    from: String,
    to: String,
    class: usize,
    lanes: u32,
    v_mps: f64,
    bus: bool,
    flags: u8,
    name: String,
}

pub fn parse_speed(s: &str) -> Option<f64> {
    let s = s.trim();
    let (n, f) = match s.strip_suffix("mph") {
        Some(x) => (x, 0.44704),
        None => (s.strip_suffix("km/h").unwrap_or(s), 1.0 / 3.6),
    };
    n.trim().parse::<f64>().ok().filter(|v| (1.0..=130.0).contains(v)).map(|v| v * f)
}
fn metres(s: &str) -> Option<f64> {
    let s = s.trim();
    if let Some((ft, inch)) = s.split_once('\'') {
        let i = inch.trim_end_matches('"').trim();
        let i: f64 = if i.is_empty() { 0.0 } else { i.parse().ok()? };
        return Some((ft.trim().parse::<f64>().ok()? * 12.0 + i) * 0.0254);
    }
    s.trim_end_matches('m').trim().parse().ok()
}

pub fn directions(t: &Tags) -> (bool, bool) {
    let get = |k: &str| t.get(k).map(String::as_str);
    match get("oneway") {
        Some("yes" | "1" | "true") => (true, false),
        Some("-1" | "reverse") => (false, true),
        Some("no" | "0" | "false") => (true, true),
        _ if matches!(get("junction"), Some("roundabout" | "circular")) || get("highway") == Some("motorway") => (true, false),
        _ => (true, true),
    }
}

enum Entry {
    Open,
    Private,
    Closed,
}
fn access(t: &Tags) -> Entry {
    for k in ["motorcar", "motor_vehicle", "vehicle", "access"] {
        match t.get(k).map(String::as_str) {
            Some("no" | "agricultural" | "forestry" | "emergency") => return Entry::Closed,
            Some("private" | "customers" | "permit" | "residents") => return Entry::Private,
            Some(_) => return Entry::Open,
            None => {}
        }
    }
    Entry::Open
}

fn blocks(t: &Tags) -> Option<bool> {
    let b = t.get("barrier")?;
    if b == "kerb" {
        return None;
    }
    let shut = !matches!(access(t), Entry::Open)
        || (matches!(b.as_str(), "bollard" | "chain" | "fence" | "jersey_barrier" | "block" | "log" | "wall")
            && !t.contains_key("access")
            && !t.contains_key("motor_vehicle"));
    Some(shut)
}

/// lanes per direction (forward, backward)
/// None where the map does not say
pub fn lanes(t: &Tags, dirs: (bool, bool)) -> (Option<u32>, Option<u32>) {
    let n = |k: &str| t.get(k).and_then(|v| v.parse::<u32>().ok()).filter(|n| (1..=12).contains(n));
    let total = n("lanes");
    if dirs.0 != dirs.1 {
        return (total, total);
    }
    let (f, b) = (n("lanes:forward"), n("lanes:backward"));
    // an odd total on a two-way road usually hides a centre turn lane so round down
    let half = total.map(|t| (t / 2).max(1));
    let rest = |o: Option<u32>| total.zip(o).map(|(t, o)| t.saturating_sub(o).max(1));
    (f.or(rest(b)).or(half), b.or(rest(f)).or(half))
}

pub fn build(osm: &Osm, p: &Profile, utm: Utm) -> Result<Built> {
    let mut a = NetworkAudit::default();
    let mut skip = |why: &str| *a.ways_excluded.entry(why.into()).or_default() += 1;
    let mut chosen: Vec<(i64, usize)> = vec![];
    for (id, w) in &osm.ways {
        let hw = w.tags.get("highway").map_or("", String::as_str);
        let Some(class) = p.defaults.iter().position(|d| d.class == hw) else {
            skip(&format!("class {hw}"));
            continue;
        };
        let ok = match access(&w.tags) {
            Entry::Open => true,
            Entry::Private => p.open_private_classes.iter().any(|c| c == hw),
            Entry::Closed => false,
        };
        if !ok {
            skip("no public access");
        } else if w.nodes.len() < 2 {
            skip("fewer than two nodes");
        } else {
            chosen.push((*id, class));
        }
    }
    a.ways_used = chosen.len();

    let mut uses: HashMap<i64, u32> = HashMap::new();
    for (id, _) in &chosen {
        let n = &osm.ways[id].nodes;
        for (i, x) in n.iter().enumerate() {
            let end = i == 0 || i + 1 == n.len();
            *uses.entry(*x).or_default() += if end { 2 } else { 1 };
        }
    }
    let tag = |n: i64, k: &str, v: &str| osm.nodes[&n].tags.get(k).is_some_and(|x| x == v);
    let xy: HashMap<i64, [f64; 2]> = uses.keys().map(|n| Ok((*n, utm.forward(osm.nodes[n].at)?))).collect::<Result<_>>()?;
    let outside = |n: i64| {
        let q = osm.nodes[&n].at;
        p.bbox.is_some_and(|[w, s, e, no]| q.lon < w || q.lon > e || q.lat < s || q.lat > no)
    };
    let dist = |a: i64, b: i64| (xy[&a][0] - xy[&b][0]).hypot(xy[&a][1] - xy[&b][1]);

    // split at shared nodes and controls and barriers
    // clip outside the box
    let mut segs: Vec<Seg> = vec![];
    let mut boundary_nodes: BTreeSet<String> = BTreeSet::new();
    let mut blocked: BTreeSet<i64> = BTreeSet::new();
    let mut passable: BTreeSet<i64> = BTreeSet::new();
    for (id, class) in &chosen {
        let w = &osm.ways[id];
        let mut ns = w.nodes.clone();
        ns.dedup();
        let split = |i: usize| {
            let n = ns[i];
            i == 0
                || i + 1 == ns.len()
                || uses[&n] > 1
                || tag(n, "highway", "traffic_signals")
                || blocks(&osm.nodes[&n].tags) == Some(true)
                || (outside(n) != outside(ns[i - 1]) || outside(n) != outside(ns[i + 1]))
        };
        let mut cuts: Vec<usize> = (0..ns.len()).filter(|i| split(*i)).collect();
        let loops: Vec<usize> = cuts.windows(2).filter(|c| ns[c[0]] == ns[c[1]] && c[1] - c[0] >= 2).map(|c| c[0].midpoint(c[1])).collect();
        cuts.extend(loops);
        cuts.sort_unstable();

        let dirs = directions(&w.tags);
        let (lf, lb) = lanes(&w.tags, dirs);
        let speed = w.tags.get("maxspeed").and_then(|s| parse_speed(s));
        let width = w.tags.get("maxwidth").or_else(|| w.tags.get("maxwidth:physical")).and_then(|s| metres(s));
        let bus = !matches!(w.tags.get("bus").map(String::as_str), Some("no")) && width.is_none_or(|x| x >= p.bus_width_m);
        for (k, c) in cuts.windows(2).enumerate() {
            let part = &ns[c[0]..=c[1]];
            if part.iter().skip(1).zip(part).all(|(a, b)| outside(*a) && outside(*b)) {
                continue;
            }
            if part.windows(2).map(|w| dist(w[0], w[1])).sum::<f64>() < 0.05 || part[0] == part[part.len() - 1] {
                a.zero_length_rejected += 1;
                continue;
            }
            // a closed barrier cuts the node in two with one side per way end that touches it
            let mut end = |i: usize, side: &str| {
                let n = ns[i];
                match blocks(&osm.nodes[&n].tags) {
                    Some(true) => {
                        blocked.insert(n);
                        format!("n{n}/{id}{side}")
                    }
                    b => {
                        if b == Some(false) {
                            passable.insert(n);
                        }
                        format!("n{n}")
                    }
                }
            };
            let (from, to) = (end(c[0], "+"), end(c[1], "-"));
            for i in [c[0], c[1]] {
                if outside(ns[i]) {
                    boundary_nodes.insert(format!("n{}", ns[i]));
                }
            }
            for (fwd, open, lane) in [(true, dirs.0, lf), (false, dirs.1, lb)] {
                if !open {
                    continue;
                }
                let d = &p.defaults[*class];
                let (mut nodes, mut from, mut to) = (part.to_vec(), from.clone(), to.clone());
                if !fwd {
                    nodes.reverse();
                    std::mem::swap(&mut from, &mut to);
                }
                segs.push(Seg {
                    way: *id,
                    k,
                    fwd,
                    nodes,
                    from,
                    to,
                    class: *class,
                    lanes: lane.unwrap_or(d.lanes),
                    v_mps: speed.unwrap_or(d.mph * 0.44704),
                    bus,
                    flags: u8::from(lane.is_none()) | u8::from(speed.is_none()) << 1,
                    name: w.tags.get("name").cloned().unwrap_or_default(),
                });
            }
        }
    }
    a.barriers_blocking = blocked.len();
    a.barriers_passable = passable.len();
    a.edges_before_collapse = segs.len();
    a.clipped_ends = boundary_nodes.len();
    segs.sort_by_key(|x| (x.way, x.k, !x.fwd));

    let mut ins: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let mut outs: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, s) in segs.iter().enumerate() {
        ins.entry(&s.to).or_default().push(i);
        outs.entry(&s.from).or_default().push(i);
    }
    let none = vec![];
    let into = |n: &str| ins.get(n).unwrap_or(&none);
    let out = |n: &str| outs.get(n).unwrap_or(&none);

    let bans = restrictions(osm, &segs, &into, &out, &mut a);

    let mut keep: BTreeSet<String> = boundary_nodes.clone();
    for b in &bans {
        keep.extend(b.0.windows(2).map(|w| segs[w[0]].to.clone()));
    }
    let raw = |n: &str| n[1..].split('/').next().and_then(|x| x.parse::<i64>().ok()).expect("own node id");
    let control = |n: &str| tag(raw(n), "highway", "traffic_signals") || tag(raw(n), "highway", "stop");
    let like = |i: usize, j: usize| {
        let (x, y) = (&segs[i], &segs[j]);
        (x.class, x.lanes, x.bus, &x.name, x.v_mps.to_bits(), x.flags) == (y.class, y.lanes, y.bus, &y.name, y.v_mps.to_bits(), y.flags)
    };
    let mut next: Vec<Option<usize>> = vec![None; segs.len()];
    let node_ids: BTreeSet<&str> = ins.keys().chain(outs.keys()).copied().collect();
    for n in &node_ids {
        let (i, o) = (into(n), out(n));
        if keep.contains(*n) || control(n) || i.len() != o.len() {
            continue;
        }
        let links: Vec<(usize, usize)> = match i.len() {
            1 => vec![(i[0], o[0])],
            2 => {
                let a = o.iter().find(|x| segs[**x].to != segs[i[0]].from);
                let b = o.iter().find(|x| segs[**x].to != segs[i[1]].from);
                match (a, b) {
                    // only a plain two-way road where each way out returns to the other way in
                    (Some(a), Some(b)) if segs[*a].to == segs[i[1]].from && segs[*b].to == segs[i[0]].from => {
                        vec![(i[0], *a), (i[1], *b)]
                    }
                    _ => continue,
                }
            }
            _ => continue,
        };
        if links.iter().all(|(x, y)| like(*x, *y) && segs[*x].from != segs[*y].to) {
            for (x, y) in links {
                next[x] = Some(y);
            }
        }
    }
    let mut prev: Vec<Option<usize>> = vec![None; segs.len()];
    for (i, n) in next.iter().enumerate() {
        if let Some(n) = n {
            prev[*n] = Some(i);
        }
    }

    let mut chain_of: Vec<usize> = vec![usize::MAX; segs.len()];
    let mut chains: Vec<Vec<usize>> = vec![];
    // rings have no first member
    // the second pass meets them and cuts them at their lowest id
    for first in (0..segs.len()).filter(|i| prev[*i].is_none()).chain(0..segs.len()) {
        if chain_of[first] != usize::MAX {
            continue;
        }
        let mut c: Vec<usize> = vec![];
        let mut at = Some(first);
        while let Some(i) = at.filter(|i| chain_of[*i] == usize::MAX) {
            // never let a chain close on itself
            if c.first().is_some_and(|f| segs[*f].from == segs[i].to) {
                break;
            }
            chain_of[i] = chains.len();
            c.push(i);
            at = next[i];
        }
        chains.push(c);
        while let Some(i) = at.filter(|i| chain_of[*i] == usize::MAX) {
            chain_of[i] = chains.len();
            chains.push(vec![i]);
            at = next[i];
        }
    }

    let mut b = Built::default();
    let mut ids: Vec<String> = vec![];
    let round = |x: f64| (x * 1000.0).round() / 1000.0;
    let mut used: BTreeSet<String> = BTreeSet::new();
    for c in &chains {
        let s = &segs[c[0]];
        let d = &p.defaults[s.class];
        let id = format!("w{}.{}{}", s.way, s.k, if s.fwd { "f" } else { "r" });
        let mut line: Vec<[f64; 2]> = vec![];
        let mut length = 0.0;
        let mut parents: Vec<Parent> = vec![];
        for i in c {
            let g = &segs[*i];
            let mut par = Parent { way: g.way, nodes: g.nodes.clone(), at_m: vec![] };
            for (k, n) in g.nodes.iter().enumerate() {
                let q = [round(xy[n][0]), round(xy[n][1])];
                if k > 0 || line.is_empty() {
                    if let Some(l) = line.last() {
                        length += (q[0] - l[0]).hypot(q[1] - l[1]);
                    }
                    line.push(q);
                }
                par.at_m.push(length);
            }
            parents.push(par);
        }

        let last = &segs[*c.last().expect("nonempty")];
        used.extend([s.from.clone(), last.to.clone()]);
        let limit = s.v_mps * p.w_mps * p.jam_pcu_per_m_lane / (s.v_mps + p.w_mps) * 3600.0;
        let mut classes = vec![VehicleClass::Car, VehicleClass::Van];
        if s.bus {
            classes.push(VehicleClass::Bus);
        }
        classes.push(VehicleClass::Emergency);
        if s.flags & 1 != 0 {
            *a.lanes_assumed.entry(d.class.clone()).or_default() += 1;
        }
        if s.flags & 2 != 0 {
            *a.speed_assumed.entry(d.class.clone()).or_default() += 1;
        }
        let why: Vec<&str> =
            [(s.flags & 1 != 0, "LANES"), (s.flags & 2 != 0, "SPEED"), (true, "CAPACITY")].iter().filter(|x| x.0).map(|x| x.1).collect();
        let length_m = (length * 1000.0).ceil() / 1000.0; // rounded up so it never undercuts the drawn line
        // the last node is the end of the edge so it takes the same rounding
        // a window drawn to it must reach the vehicles that stand at the stop line
        if let Some(x) = parents.last_mut().and_then(|p| p.at_m.last_mut()) {
            *x = length_m;
        }
        a.directed_km += length_m / 1000.0;
        a.lane_km += length_m * f64::from(s.lanes) / 1000.0;
        b.edges.push(Edge {
            id: id.as_str().into(),
            from: s.from.as_str().into(),
            to: last.to.as_str().into(),
            polyline: line[1..line.len() - 1].to_vec(),
            length_m,
            lanes: s.lanes,
            v_mps: round(s.v_mps),
            w_mps: p.w_mps,
            jam_pcu_per_m_lane: p.jam_pcu_per_m_lane,
            q_pcu_h_lane: (d.q_pcu_h_lane.min(0.98 * limit)).floor(),
            classes,
            name: s.name.clone(),
            source_id: Some(format!("osm:way/{}", s.way)),
            assumption_id: Some(why.iter().map(|w| format!("{}-{w}", p.assumption_id)).collect::<Vec<_>>().join("+")),
        });
        b.class.insert(id.clone(), d.class.clone());
        b.parents.insert(id.clone(), parents);
        let allowed = p.exit_classes.contains(&d.class);
        if allowed && boundary_nodes.contains(&last.to) {
            b.boundary.push((id.clone(), true));
        }
        if allowed && boundary_nodes.contains(&s.from) {
            b.boundary.push((id.clone(), false));
        }
        ids.push(id);
    }
    for n in &used {
        let q = xy[&raw(n)];
        b.nodes.push(Node { id: n.as_str().into(), x_m: round(q[0]), y_m: round(q[1]) });
    }
    for (edges, rel) in &bans {
        let mut e: Vec<_> = edges.iter().map(|i| ids[chain_of[*i]].as_str().into()).collect();
        e.dedup();
        if e.len() >= 2 {
            b.turn_bans.push(TurnBan { edges: e, source_id: Some(format!("osm:relation/{rel}")) });
        }
    }
    b.turn_bans.sort_by(|x, y| x.edges.cmp(&y.edges));
    b.turn_bans.dedup_by(|x, y| x.edges == y.edges);
    a.turn_bans = b.turn_bans.len();
    controls(
        &mut b,
        &mut a,
        p,
        |n| tag(raw(n), "highway", "traffic_signals"),
        |n| {
            let t = &osm.nodes[&raw(n)].tags;
            t.get("highway").is_some_and(|x| x == "stop") || t.get("stop").is_some_and(|x| x == "all")
        },
    );
    a.edges = b.edges.len();
    a.nodes = b.nodes.len();
    b.audit = a;
    Ok(b)
}

#[allow(clippy::type_complexity)]
fn restrictions<'a>(
    osm: &Osm,
    segs: &[Seg],
    into: &dyn Fn(&str) -> &'a Vec<usize>,
    out: &dyn Fn(&str) -> &'a Vec<usize>,
    a: &mut NetworkAudit,
) -> Vec<(Vec<usize>, i64)> {
    let mut bans = vec![];
    for (rel, r) in &osm.relations {
        let mut skip = |why: &str| *a.restrictions_skipped.entry(why.into()).or_default() += 1;
        let Some(kind) = r.tags.get("restriction") else {
            skip(if r.tags.keys().any(|k| k.ends_with(":conditional")) { "applies at certain hours only" } else { "no restriction tag" });
            continue;
        };
        let role = |x: &str, t: &str| r.members.iter().filter(|m| m.role == x && m.kind == t).map(|m| m.id).collect::<Vec<_>>();
        let (from, to, via_way, via_node) = (role("from", "way"), role("to", "way"), role("via", "way"), role("via", "node"));
        if from.len() != 1 || to.len() != 1 || (via_node.len() == 1) == (!via_way.is_empty()) {
            skip("unusual members");
            continue;
        }
        let only = kind.starts_with("only_");
        if !only && !kind.starts_with("no_") {
            skip("unknown kind");
            continue;
        }

        let mut paths: Vec<Vec<usize>> = vec![];
        if let Some(n) = via_node.first() {
            let n = format!("n{n}");
            let u = from == to;
            for i in into(&n).iter().filter(|i| segs[**i].way == from[0]) {
                for o in out(&n).iter().filter(|o| segs[**o].way == to[0]) {
                    // on one way "no u-turn" means back where you came from
                    if !u || segs[*o].to == segs[*i].from {
                        paths.push(vec![*i, *o]);
                    }
                }
            }
        } else {
            let mut open: Vec<Vec<usize>> = (0..segs.len())
                .filter(|i| segs[*i].way == from[0] && out(&segs[*i].to).iter().any(|o| segs[*o].way == via_way[0]))
                .map(|i| vec![i])
                .collect();
            // via ways are short so the bound only guards against malformed data
            for _ in 0..64 {
                let mut more = vec![];
                for p in open.drain(..) {
                    let last = *p.last().expect("nonempty");
                    let on = via_way.iter().position(|w| *w == segs[last].way && p.len() > 1);
                    for o in out(&segs[last].to) {
                        if segs[*o].to == segs[last].from || p.contains(o) {
                            continue;
                        }
                        let w = segs[*o].way;
                        let step = match on {
                            None => w == via_way[0],
                            Some(k) => w == via_way[k] || via_way.get(k + 1) == Some(&w),
                        };
                        let mut q = p.clone();
                        q.push(*o);
                        if step {
                            more.push(q);
                        } else if on == Some(via_way.len() - 1) && w == to[0] {
                            paths.push(q);
                        }
                    }
                }
                open = more;
            }
        }
        if paths.is_empty() {
            skip("ways do not meet in this direction");
            continue;
        }
        if paths.len() > 1 && from != to {
            let same = |f: &dyn Fn(&Vec<usize>) -> usize| paths.iter().all(|p| f(p) == f(&paths[0]));
            if !same(&|p| p[0]) || (only && !same(&|p| p[p.len() - 1])) {
                skip("ambiguous: way not split at the junction");
                continue;
            }
        }
        for p in paths {
            if only {
                for i in 1..p.len() {
                    for o in out(&segs[p[i - 1]].to).iter().filter(|o| **o != p[i]) {
                        let mut q = p[..i].to_vec();
                        q.push(*o);
                        bans.push((q, *rel));
                    }
                }
            } else {
                bans.push((p, *rel));
            }
        }
    }
    bans
}

const SIGNAL_REACH_M: f64 = 45.0;

/// signals with assumed two-phase timing and all-way stops
fn controls(b: &mut Built, a: &mut NetworkAudit, p: &Profile, signal: impl Fn(&str) -> bool, stop: impl Fn(&str) -> bool) {
    let at: HashMap<&str, [f64; 2]> = b.nodes.iter().map(|n| (n.id.as_str(), [n.x_m, n.y_m])).collect();
    let mut ins: BTreeMap<&str, Vec<&Edge>> = BTreeMap::new();
    let mut outs: BTreeMap<&str, Vec<&Edge>> = BTreeMap::new();
    for e in &b.edges {
        ins.entry(e.to.as_str()).or_default().push(e);
        outs.entry(e.from.as_str()).or_default().push(e);
    }
    let banned: BTreeSet<(&str, &str)> =
        b.turn_bans.iter().filter(|t| t.edges.len() == 2).map(|t| (t.edges[0].as_str(), t.edges[1].as_str())).collect();
    // bearing of the last stretch as an axis
    // 0 = towards east or west and 90 = north or south
    let axis = |e: &Edge| {
        let q = at[e.to.as_str()];
        let o = e.polyline.last().copied().unwrap_or(at[e.from.as_str()]);
        (q[1] - o[1]).atan2(q[0] - o[0]).to_degrees().rem_euclid(180.0)
    };
    let gap = |x: f64, y: f64| {
        let d = (x - y).abs();
        d.min(180.0 - d)
    };
    let single = |n: &str| {
        let i = &ins[n];
        i.iter().all(|e| gap(axis(e), axis(i[0])) <= 45.0)
    };

    // mappers put signals on the junction or on the stop lines before it
    // a stop line passes its signal on to the junction it guards
    let mut lit: BTreeSet<&str> = BTreeSet::new();
    for n in ins.keys().copied().filter(|n| signal(n)) {
        if !single(n) {
            lit.insert(n);
            continue;
        }
        let ahead = outs
            .get(n)
            .into_iter()
            .flatten()
            .find(|o| o.length_m <= SIGNAL_REACH_M && ins.contains_key(o.to.as_str()) && !single(o.to.as_str()));
        match ahead {
            Some(o) => {
                lit.insert(o.to.as_str());
            }
            None => a.signals_without_conflict += 1,
        }
    }
    let order: Vec<&str> = lit.iter().copied().collect();
    let mut group: Vec<usize> = (0..order.len()).collect();
    for i in 0..order.len() {
        for j in 0..i {
            let (p, q) = (at[order[i]], at[order[j]]);
            if (p[0] - q[0]).hypot(p[1] - q[1]) <= SIGNAL_REACH_M {
                let (x, y) = (group[i], group[j]);
                let low = x.min(y);
                group.iter_mut().filter(|g| **g == x || **g == y).for_each(|g| *g = low);
            }
        }
    }
    let members = |n: &str| -> Vec<&Edge> {
        let g = group[order.binary_search(&n).expect("lit")];
        order.iter().zip(&group).filter(|(_, k)| **k == g).flat_map(|(m, _)| ins[m].iter().copied()).collect()
    };

    let (mut signals, mut movements, mut junctions) = (vec![], vec![], vec![]);
    let mut groups = BTreeMap::new();
    for (n, i) in &ins {
        let o: Vec<&Edge> = outs.get(n).cloned().unwrap_or_default();
        if lit.contains(n) {
            // the widest approach sets the main axis
            // every approach within 45 degrees of it shares its green
            let all = members(n);
            let main = all.iter().max_by(|x, y| (x.lanes, &y.id).cmp(&(y.lanes, &x.id))).map(|e| axis(e)).expect("has approaches");
            let phase = |e: &Edge| u32::from(gap(axis(e), main) > 45.0);
            let need = |k: u32| all.iter().filter(|e| phase(e) == k).map(|e| e.lanes).max().unwrap_or(0);
            let (l0, l1) = (need(0), need(1)); // never empty since some node of the group has crossing approaches
            // green in proportion to lanes with at least 30% each
            // main roads start together everywhere
            let share = (f64::from(l0) / f64::from((l0 + l1).max(1))).clamp(0.3, 0.7);
            let end = (p.signal_cycle_s * share).round();
            groups.insert((*n).to_string(), group[order.binary_search(n).expect("lit")]);
            signals.push(Signal {
                node: (*n).into(),
                cycle_s: p.signal_cycle_s,
                offset_s: 0.0,
                lost_s: p.signal_lost_s,
                green: vec![Green { phase: 0, start_s: 0.0, end_s: end }, Green { phase: 1, start_s: end, end_s: p.signal_cycle_s }],
                conflicts: vec![[0, 1]],
            });
            for e in i {
                // whoever is inside a wide junction may clear it so its inner links have no second red
                let here = group[order.binary_search(n).expect("lit")];
                let inner = e.length_m <= SIGNAL_REACH_M && order.binary_search(&e.from.as_str()).is_ok_and(|j| group[j] == here);
                let dead_end = o.iter().all(|f| f.to == e.from);
                for f in &o {
                    if (f.to == e.from && !dead_end) || banned.contains(&(e.id.as_str(), f.id.as_str())) {
                        continue;
                    }
                    movements.push(Movement {
                        from_edge: e.id.clone(),
                        to_edge: f.id.clone(),
                        phase: (!inner).then(|| phase(e)),
                        weight: 1.0,
                        restriction: Restriction::None,
                        dedicated_lanes: None,
                        saturation_pcu_h: None,
                    });
                }
            }
        } else if stop(n) && i.len() >= 3 {
            junctions.push(Junction {
                node: (*n).into(),
                capacity_pcu_h: p.all_way_stop_pcu_h,
                assumption_id: Some(format!("{}-STOP", p.assumption_id)),
            });
        }
    }
    a.signals = signals.len();
    a.all_way_stops = junctions.len();
    b.signals = signals;
    b.movements = movements;
    b.junctions = junctions;
    b.signal_group = groups;
}

const MIN_GREEN_S: f64 = 16.0;
/// green between two phases in proportion to their critical flow ratios as in ordinary signal design
/// junctions near capacity get the longer cycle
/// None when neither phase carries any flow
pub fn split(y: [f64; 2], p: &Profile) -> Option<(f64, f64)> {
    let sum = y[0] + y[1];
    if sum <= 0.0 {
        return None;
    }
    let cycle = if sum > 0.6 { p.signal_cycle_s * 4.0 / 3.0 } else { p.signal_cycle_s };
    let green = p.signal_lost_s + (cycle - 2.0 * p.signal_lost_s) * y[0] / sum;
    Some((cycle, green.clamp(MIN_GREEN_S, cycle - MIN_GREEN_S).round()))
}

/// retime every signal for ordinary traffic
/// ratio gives the flow of an approach over its saturation flow in the busiest hour
pub fn retime(
    signals: &mut [Signal],
    movements: &[Movement],
    edges: &[Edge],
    group: &BTreeMap<String, usize>,
    ratio: impl Fn(&str) -> f64,
    p: &Profile,
) {
    let node: HashMap<&str, &str> = edges.iter().map(|e| (e.id.as_str(), e.to.as_str())).collect();
    let mut y: BTreeMap<usize, [f64; 2]> = BTreeMap::new();
    for m in movements {
        if let (Some(k), Some(g)) = (m.phase, group.get(node[m.from_edge.as_str()])) {
            let y = &mut y.entry(*g).or_default()[k as usize];
            *y = y.max(ratio(m.from_edge.as_str()));
        }
    }
    for s in signals {
        if let Some((cycle, end)) = group.get(s.node.as_str()).and_then(|g| y.get(g)).and_then(|y| split(*y, p)) {
            s.cycle_s = cycle;
            s.green = vec![Green { phase: 0, start_s: 0.0, end_s: end }, Green { phase: 1, start_s: end, end_s: cycle }];
        }
    }
}

pub fn check_line(points: &[[f64; 2]]) -> Result<f64> {
    let l: f64 = points.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum();
    if points.len() < 2 || !l.is_finite() || l <= 0.0 { Err(LcoError::invalid("road without length")) } else { Ok(l) }
}
