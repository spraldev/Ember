//! turns a source ledger and modelling choices into a compiled dataset directory
//!
//! the module is named after its first dataset but nothing in it is specific to the place
//! names and times and assumptions all come from compile.toml next to the manifest

use crate::area::{self, Cover, Rings, cover, within};
use crate::checkpoint::{Approach, Locator, plain_name};
use crate::demand::{self, Pattern};
use crate::manifest::{Gap, Ledger};
use crate::network::{self, Built, NetworkAudit, Profile, build};
use crate::osm::Osm;
use crate::snap::{Snap, Snapper};
use crate::units::{self, Footprint, UnitAudit, UnknownUnits};
use lco_core::geo::{LonLat, Utm};
use lco_core::io::{OutputDir, read_json, verify_dir};
use lco_core::scenario::*;
use lco_core::time::{parse_instant, seconds_since};
use lco_core::units::Mm;
use lco_core::{EdgeIx, ErrorCode, LcoError, Result, ZoneId};
use lco_people::synth::{Census, Estimate, SynthParams, Tract, TractAudit, census, synthesise};
use lco_traffic::{NetOptions, Network};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap};
use std::path::Path;

pub const COMPILED_SCHEMA: u32 = 1;

macro_rules! config {
    ($($(#[$m:meta])* struct $name:ident { $($body:tt)* })*) => {$(
        $(#[$m])*
        #[derive(Debug, Clone, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct $name { $($body)* }
    )*};
}
config! {
    struct Config {
        pub schema_version: u32,
        pub run: RunPart,
        pub population: Population,
        #[serde(default)] pub network: Profile,
        pub exits: Exits,
        pub behavior: BehaviorConfig,
        #[serde(default)] pub channel: Vec<ChannelMap>,
        #[serde(default)] pub extra_cue: Vec<ExtraCue>,
        #[serde(default)] pub disruption: Vec<Applied>,
        pub background: Background,
        #[serde(default)] pub corridor: Vec<Corridor>,
    }
    struct RunPart {
        pub id: String, pub title: String, pub epoch: String, pub horizon_s: i64, pub seed: u64, pub crs: String,
    }
    struct Population {
        pub seed: u64, pub snap_radius_m: f64,
        #[serde(default)] pub unknown_units: UnknownUnits,
        pub synthesis: SynthParams,
    }
    struct Exits {
        pub assumption_id: String,
        pub evacuee_sides: Vec<Side>,
        #[serde(default)] pub background_excluded_classes: Vec<String>,
    }
    struct ChannelMap { pub name: String, pub channel: Channel, #[serde(default)] pub p_receive: Option<f64> }
    struct ExtraCue {
        pub id: String, pub kind: CueKind, pub channel: Channel,
        /// when it was given
        /// who receives it when and who acts on it is drawn per household
        pub time: String,
        /// when somebody could first perceive it or the same moment if not stated
        #[serde(default)] pub available: Option<String>,
        /// longitude then latitude
        pub near: [f64; 2],
        pub radius_m: f64, pub source: String, pub assumption_id: String,
    }
    struct Applied {
        pub source: String,
        pub road: String,
        pub cross: String,
        pub leg: Leg,
        pub direction: String,
        #[serde(default)] pub factor: Option<f64>,
        #[serde(default)] pub duration_s: Option<i64>,
    }
    struct Background {
        pub assumption_id: String,
        pub hour_share: Vec<f64>,
        pub station_radius_m: f64,
        pub min_flow_per_h: f64,
        pub iterations: u32,
        pub max_utilisation: f64,
        #[serde(default)] pub aliases: BTreeMap<String, Vec<String>>,
        #[serde(default)] pub place: Vec<Place>,
    }
    struct Place { pub id: String, pub road: String, pub at: [f64; 2] }
    struct Corridor { pub name: String }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    West,
    South,
    East,
    North,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Leg {
    Before,
    After,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CorridorAudit {
    pub name: String,
    pub edges: usize,
    pub directed_km: f64,
    pub edges_reaching_exit: usize,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapping {
    pub buildings: usize,
    pub snapped: usize,
    pub blocked_by_barrier: usize,
    pub beyond_radius: usize,
    pub households_unresolved: usize,
    pub median_distance_m: f64,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StationFit {
    pub station: String,
    pub edge: String,
    pub counted_per_day: f64,
    pub modelled_per_day: f64,
}
/// whom an assumed local cue can reach
/// decided home by home and never by zone
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CueReach {
    pub issued_s: i64,
    pub available_s: i64,
    pub radius_m: f64,
    /// alerted zones that the disc covers in part or whole whether or not anybody lives there
    pub zones: BTreeMap<ZoneId, Cover>,
    /// per zone the simulated households within the radius and then in the whole zone
    pub households_by_zone: BTreeMap<ZoneId, [usize; 2]>,
    pub buildings: usize,
    pub households: usize,
    /// further households within the radius that are not simulated as evacuees
    /// their zone got no alert before the horizon or their home found no road
    pub households_not_simulated: usize,
    /// set if the cue has no effect
    pub problem: Option<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CompileReport {
    pub schema_version: u32,
    pub disclaimer: String,
    pub dataset: String,
    pub network: NetworkAudit,
    pub components: Vec<usize>,
    pub cells: usize,
    pub short_connectors: usize,
    pub corridors: Vec<CorridorAudit>,
    pub exits: BTreeMap<String, String>,
    pub snapping: Snapping,
    pub census: Census,
    pub households: usize,
    pub households_without_car_or_driver: usize,
    /// households from which no evacuee exit can be reached
    /// they stay in every denominator
    pub households_cut_off: usize,
    /// homes in zones without an alert before the horizon
    /// these are not simulated as evacuees
    pub households_outside_alerted_zones: usize,
    pub tracts: Vec<TractAudit>,
    pub background_vehicles_per_day: f64,
    /// over stations that some modelled trip passes
    /// see background_count_coverage
    pub background_mean_relative_error: f64,
    /// share of all counted vehicles that pass such a station
    /// the others stay in stations with a modelled volume of zero
    pub background_count_coverage: f64,
    pub stations: Vec<StationFit>,
    pub stations_unmatched: Vec<String>,
    pub cues: usize,
    #[serde(default)]
    pub local_cues: BTreeMap<String, CueReach>,
    #[serde(default)]
    pub unknown_units: UnitAudit,
    /// source id to its edges or to why it was not applied
    pub disruptions: BTreeMap<String, String>,
    pub sources_absent: Vec<String>,
    pub gaps: Vec<Gap>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckpointWindows {
    pub id: String,
    pub local_time: String,
    pub t_s: i64,
    pub road: String,
    pub cross_street: String,
    pub direction: String,
    pub confidence: String,
    pub reason: String,
    /// windows by target length in metres
    pub windows: BTreeMap<u32, Approach>,
    /// what an independent walk through the network finds for the 250 m window
    pub cross_check: Approach,
    pub cross_check_agrees: bool,
}

pub fn load_config(l: &Ledger) -> Result<Config> {
    let p = l.dir.join("compile.toml");
    let t = std::fs::read_to_string(&p).map_err(|e| LcoError::new(LcoError::from(e).code, format!("cannot read {}", p.display())))?;
    let cfg: Config = toml::from_str(&t).map_err(|e| LcoError::invalid(format!("{}: {e}", p.display())))?;
    if cfg.schema_version != COMPILED_SCHEMA {
        return Err(LcoError::new(ErrorCode::UnsupportedSchema, format!("compile.toml version {}", cfg.schema_version)));
    }
    Ok(cfg)
}

fn geojson(p: &Path) -> Result<Vec<serde_json::Value>> {
    let v: serde_json::Value = read_json(p)?;
    // geojson is longitude and latitude
    // files with another reference system say so here
    if let Some(crs) = v.get("crs").filter(|c| !c.is_null()) {
        let name = crs["properties"]["name"].as_str().unwrap_or("unnamed");
        if !(name.ends_with(":CRS84") || name.ends_with(":4326")) {
            return Err(LcoError::invalid(format!("{}: coordinates in {name}, longitude and latitude (EPSG:4326) expected", p.display())));
        }
    }
    let f = v.get("features").and_then(|f| f.as_array()).cloned();
    f.ok_or_else(|| LcoError::corrupt(format!("{}: no features", p.display())))
}
/// polygons in metres
fn polygons(f: &serde_json::Value, utm: Utm) -> Result<Vec<Rings>> {
    let g = &f["geometry"];
    let bad = |e: serde_json::Error| LcoError::corrupt(format!("geometry: {e}"));
    let v: Vec<Rings> = match g["type"].as_str() {
        Some("Polygon") => vec![serde_json::from_value(g["coordinates"].clone()).map_err(bad)?],
        Some("MultiPolygon") => serde_json::from_value(g["coordinates"].clone()).map_err(bad)?,
        t => return Err(LcoError::corrupt(format!("unexpected geometry {t:?}"))),
    };
    let v: Vec<Rings> = v
        .into_iter()
        .map(|p| p.into_iter().map(|r| r.into_iter().map(|q| mm(utm.forward(LonLat { lon: q[0], lat: q[1] })?)).collect()).collect())
        .collect::<Result<_>>()?;

    // overlays of published outlines leave slivers that vanish at a millimetre
    // they hold no home but an area made of nothing else is an error
    let kept: Vec<Rings> = v.iter().filter(|p| area::check(p).is_ok()).cloned().collect();
    if kept.is_empty() {
        v.iter().try_for_each(area::check)?;
        return Err(LcoError::corrupt("geometry without a polygon"));
    }
    Ok(kept)
}
fn mm(p: [f64; 2]) -> Result<[f64; 2]> {
    Ok([(p[0] * 1000.0).round() / 1000.0, (p[1] * 1000.0).round() / 1000.0])
}
fn ring_area(r: &[[f64; 2]]) -> f64 {
    let n = r.len();
    (0..n).map(|i| r[i][0] * r[(i + 1) % n][1] - r[(i + 1) % n][0] * r[i][1]).sum::<f64>().abs() / 2.0
}
fn text(f: &serde_json::Value, k: &str) -> Result<String> {
    f["properties"][k].as_str().map(str::to_owned).ok_or_else(|| LcoError::corrupt(format!("feature without {k}")))
}

#[derive(Deserialize)]
struct BuildingIn {
    id: String,
    lon: f64,
    lat: f64,
    tract_geoid: String,
    residential: String,
    /// empty means not recorded and never zero
    units: Option<u32>,
    zone_id: String,
    #[serde(default)]
    area_m2: Option<f64>,
    #[serde(default)]
    units_evidence: String,
}
#[derive(Deserialize)]
struct AcsIn {
    geoid: String,
    hh_size: String,
    vehicles: String,
    estimate: f64,
    moe: f64,
}
#[derive(Deserialize)]
struct DifficultyIn {
    geoid: String,
    with_difficulty: f64,
    total: f64,
}
#[derive(Deserialize)]
struct CueIn {
    id: String,
    zone_id: String,
    kind: CueKind,
    channel: String,
    issued: String,
    available: String,
    source_id: String,
    assumption_id: String,
}
#[derive(Deserialize)]
struct DisruptionIn {
    id: String,
    description: String,
    start: String,
    mode: String,
    known_at: String,
    status: String,
    assumption_id: String,
}
#[derive(Deserialize)]
struct CountIn {
    station_id: String,
    lon: f64,
    lat: f64,
    road: String,
    direction: String,
    period: String,
    volume: f64,
    quality: String,
}
#[derive(Deserialize)]
struct RegistryIn {
    id: String,
    local_time: String,
    road: String,
    cross_street: String,
    direction: String,
    #[serde(rename = "tmc_hint")]
    _tmc: String,
}

/// residential footprints only since no other footprint is a home
fn footprints(rows: &[BuildingIn]) -> Vec<Footprint> {
    let code = |evidence: &str| evidence.split(';').find_map(|x| x.strip_prefix("use_codes=")).unwrap_or("").to_string();
    rows.iter()
        .filter(|b| b.residential == "true")
        .map(|b| Footprint {
            id: b.id.clone(),
            tract: b.tract_geoid.clone(),
            units: b.units,
            area_m2: b.area_m2,
            use_code: code(&b.units_evidence),
        })
        .collect()
}

fn tracts(l: &Ledger) -> Result<Vec<Tract>> {
    let mut t: BTreeMap<String, Tract> = BTreeMap::new();
    let bin = |s: &str, what: &str| -> Result<usize> {
        s.trim_end_matches('+').parse::<usize>().map_err(|_| LcoError::corrupt(format!("{what} {s:?}")))
    };
    for r in read_table::<AcsIn>(&l.table("acs_b08201")?)? {
        let (i, j) = (bin(&r.hh_size, "household size")?.wrapping_sub(1), bin(&r.vehicles, "vehicle count")?);
        if i > 3 || j > 4 {
            return Err(LcoError::corrupt(format!("household table cell {}, {}", r.hh_size, r.vehicles)));
        }
        let e = t.entry(r.geoid.clone()).or_insert_with(|| Tract {
            geoid: r.geoid,
            joint: vec![vec![Estimate { value: None, moe: None }; 5]; 4],
            difficulty: 0.0,
            noninstitutional: 0.0,
        });
        e.joint[i][j] = Estimate::from_acs(r.estimate, r.moe);
    }
    for r in read_table::<DifficultyIn>(&l.table("acs_b18105")?)? {
        if let Some(x) = t.get_mut(&r.geoid) {
            x.difficulty += r.with_difficulty.max(0.0);
            x.noninstitutional += r.total.max(0.0);
        }
    }
    Ok(t.into_values().collect())
}

struct Paths<'a> {
    net: &'a Network,
}
impl Paths<'_> {
    fn from(&self, from: usize) -> (Vec<i64>, Vec<u32>) {
        let n = self.net.states.len();
        let (mut best, mut via) = (vec![i64::MAX; n], vec![u32::MAX; n]);
        let mut q = BinaryHeap::new();
        let s = self.net.edge_states[from][0];
        best[s as usize] = self.net.edges[from].free_ms;
        q.push((std::cmp::Reverse(best[s as usize]), s));
        while let Some((std::cmp::Reverse(c), s)) = q.pop() {
            if c > best[s as usize] {
                continue;
            }
            for (t, _) in &self.net.states[s as usize].succ {
                let e = &self.net.edges[self.net.states[*t as usize].edge.idx()];
                let d = c + e.free_ms;
                if d < best[*t as usize] {
                    best[*t as usize] = d;
                    via[*t as usize] = s;
                    q.push((std::cmp::Reverse(d), *t));
                }
            }
        }
        (best, via)
    }
    fn to(&self, (best, via): &(Vec<i64>, Vec<u32>), to: usize) -> Option<(i64, Vec<usize>)> {
        let s = *self.net.edge_states[to].iter().min_by_key(|s| (best[**s as usize], **s))?;
        let c = best[s as usize];
        if c == i64::MAX {
            return None;
        }

        let (mut path, mut at) = (vec![], s);
        while at != u32::MAX {
            path.push(self.net.states[at as usize].edge.idx());
            at = via[at as usize];
        }
        path.reverse();
        Some((c, path))
    }
    fn reaching(&self, exits: &[usize]) -> Vec<bool> {
        let mut seen = vec![false; self.net.states.len()];
        let mut q: Vec<u32> = exits.iter().flat_map(|e| self.net.edge_states[*e].iter().copied()).collect();
        while let Some(s) = q.pop() {
            if !std::mem::replace(&mut seen[s as usize], true) {
                q.extend(self.net.pred[s as usize].iter().filter(|p| !seen[**p as usize]));
            }
        }
        // a car starts without turn history so it starts in the first state of its edge
        (0..self.net.edges.len()).map(|e| seen[self.net.edge_states[e][0] as usize]).collect()
    }
}

struct Exit {
    id: String,
    edge: usize,
    side: Side,
    class: String,
}

pub fn compile(manifest: &Path, out: &Path) -> Result<CompileReport> {
    let o = OutputDir::create(out)?;
    let l = Ledger::open(manifest)?;
    let absent = l.verify_all()?;
    let cfg = load_config(&l)?;
    let utm = Utm::from_crs(&cfg.run.crs).ok_or_else(|| LcoError::invalid(format!("CRS {:?} is not a northern UTM zone", cfg.run.crs)))?;
    let epoch = parse_instant(&cfg.run.epoch)?;
    let when = |s: &str| seconds_since(epoch, parse_instant(s)?);
    let xy = |p: [f64; 2]| mm(utm.forward(LonLat { lon: p[0], lat: p[1] })?);

    // roads
    let osm = Osm::parse(&std::fs::read(l.file("osm_20250107")?)?)?;
    let profile = Profile { bbox: Some(l.manifest.bbox), ..cfg.network.clone() };
    let b = build(&osm, &profile, utm)?;
    let line_of: Vec<Vec<[f64; 2]>> = {
        let at: HashMap<&str, [f64; 2]> = b.nodes.iter().map(|n| (n.id.as_str(), [n.x_m, n.y_m])).collect();
        b.edges
            .iter()
            .map(|e| std::iter::once(at[e.from.as_str()]).chain(e.polyline.iter().copied()).chain([at[e.to.as_str()]]).collect())
            .collect()
    };
    let ix: HashMap<&str, usize> = b.edges.iter().enumerate().map(|(i, e)| (e.id.as_str(), i)).collect();

    let mut sc = Scenario::from_toml(&format!(
        "schema_version = 1\n[run]\nid = {:?}\nepoch = {:?}\ntick_ms = 1000\nhorizon_s = {}\nseed = {}\ncrs = {:?}\nmode = \"partial_hindcast\"\nevidence_manifest = \"compile_report.json\"\ntitle = {:?}\n",
        cfg.run.id, cfg.run.epoch, cfg.run.horizon_s, cfg.run.seed, cfg.run.crs, cfg.run.title
    ))?;
    sc.behavior = cfg.behavior.clone();
    sc.node = b.nodes.clone();
    sc.edge = b.edges.clone();
    sc.movement = b.movements.clone();
    sc.turn_ban = b.turn_bans.clone();
    sc.signal = b.signals.clone();
    sc.junction = b.junctions.clone();

    let mid = |k: usize| (l.manifest.bbox[k] + l.manifest.bbox[k + 2]) / 2.0;
    let half = |k: usize| (l.manifest.bbox[k + 2] - l.manifest.bbox[k]) / 2.0;
    let side = |p: [f64; 2]| {
        let q = utm.inverse(p);
        let (x, y) = ((q.lon - mid(0)) / half(0), (q.lat - mid(1)) / half(1));
        match (x.abs() >= y.abs(), x > 0.0, y > 0.0) {
            (true, true, _) => Side::East,
            (true, false, _) => Side::West,
            (false, _, true) => Side::North,
            (false, _, false) => Side::South,
        }
    };
    let mut exits: Vec<Exit> = vec![];
    let mut entries: Vec<Exit> = vec![];
    for (id, leaving) in &b.boundary {
        let e = ix[id.as_str()];
        let at = if *leaving { *line_of[e].last().expect("line") } else { line_of[e][0] };
        let x =
            Exit { id: format!("{}-{id}", if *leaving { "exit" } else { "entry" }), edge: e, side: side(at), class: b.class[id].clone() };
        if *leaving { exits.push(x) } else { entries.push(x) }
    }
    if exits.is_empty() {
        return Err(LcoError::invalid("the network has no exit; nobody could leave"));
    }
    sc.destination.push(destination("outside", "Beyond the study area"));
    for x in &exits {
        let e = &b.edges[x.edge];
        sc.portal.push(Portal {
            id: x.id.as_str().into(),
            edge: e.id.clone(),
            service_pcu_h: e.q_pcu_h_lane * f64::from(e.lanes),
            receiving_id: "outside".into(),
        });
    }

    // zones
    // every one names its exits because some portals exist for ordinary trips only
    let evacuee: Vec<&Exit> = exits.iter().filter(|x| cfg.exits.evacuee_sides.contains(&x.side)).collect();
    let evacuee_ids: Vec<_> = evacuee.iter().map(|x| x.id.as_str().into()).collect();
    let mut zone_polys: Vec<(String, Vec<Rings>)> = vec![];
    for f in geojson(&l.table("zones")?)? {
        zone_polys.push((text(&f, "zone_id")?, polygons(&f, utm)?));
        sc.zone.push(Zone {
            id: text(&f, "zone_id")?.as_str().into(),
            // schema polygons have one shell so keep the largest part for display
            geometry: zone_polys
                .last()
                .and_then(|z| z.1.iter().max_by(|a, b| ring_area(&a[0]).total_cmp(&ring_area(&b[0]))))
                .cloned()
                .unwrap_or_default(),
            name: text(&f, "name")?,
            portals: evacuee_ids.clone(),
            release_offset_s: 0,
        });
    }

    // alerts first
    // the assumed local cues follow once homes have places
    let mut first_alert: BTreeMap<String, i64> = BTreeMap::new();
    for c in read_table::<CueIn>(&l.table("cues")?)? {
        let m = cfg
            .channel
            .iter()
            .find(|m| m.name == c.channel)
            .ok_or_else(|| LcoError::invalid(format!("compile.toml maps no channel {:?}", c.channel)))?;
        let (issued_s, available_s) = (when(&c.issued)?, when(&c.available)?);
        if available_s >= cfg.run.horizon_s {
            continue;
        }
        let t = first_alert.entry(c.zone_id.clone()).or_insert(available_s);
        *t = available_s.min(*t);
        sc.cue.push(Cue {
            id: c.id.as_str().into(),
            zone: c.zone_id.as_str().into(),
            kind: c.kind,
            channel: m.channel,
            issued_s,
            available_s,
            source: c.source_id,
            assumption_id: Some(c.assumption_id),
            p_receive: m.p_receive,
        });
    }

    // people: fit whole tracts and then keep the homes in alerted zones
    let rows: Vec<BuildingIn> = read_table(&l.table("buildings")?)?;
    let prints = footprints(&rows);
    let mut homes = units::recorded(&prints);
    let (extra, mut unknown_units) = units::imputed(&prints, cfg.population.unknown_units, cfg.population.seed);
    let units_of: HashMap<String, u32> = homes.iter().chain(&extra).map(|h| (h.building.0.to_string(), h.units)).collect();
    let was_imputed: BTreeSet<String> = extra.iter().map(|h| h.building.0.to_string()).collect();
    homes.extend(extra);
    let pop = synthesise(&tracts(&l)?, &homes, &cfg.population.synthesis, cfg.population.seed)?;
    unknown_units.settle(pop.audit.iter().map(|t| (t.geoid.clone(), t.households, t.units)), cfg.population.synthesis.occupancy);
    unknown_units.households_in_imputed = pop.households.iter().filter(|h| was_imputed.contains(h.building.as_str())).count() as u64;

    let row: HashMap<&str, &BuildingIn> = rows.iter().map(|r| (r.id.as_str(), r)).collect();
    let barriers: Vec<Vec<[f64; 2]>> = (0..b.edges.len())
        .filter(|i| matches!(b.class[b.edges[*i].id.as_str()].as_str(), "motorway" | "trunk"))
        .map(|i| line_of[i].clone())
        .collect();
    let snapper = Snapper::new(
        &b.edges,
        &line_of,
        |i| {
            let c = &b.class[b.edges[i].id.as_str()];
            c != "motorway" && !c.ends_with("_link")
        },
        &barriers,
    );
    let mut snapping = Snapping::default();
    let mut place: HashMap<&str, Option<(usize, f64)>> = HashMap::new();
    let mut dist = vec![];
    let (mut outside_zones, mut household_of) = (0, BTreeSet::new());
    for h in &pop.households {
        let r = row[h.building.as_str()];
        if !first_alert.contains_key(&r.zone_id) {
            outside_zones += 1;
            continue;
        }
        let at = *match place.get(r.id.as_str()) {
            Some(x) => x,
            None => {
                snapping.buildings += 1;
                let p = xy([r.lon, r.lat])?;
                let s = match snapper.snap(p, cfg.population.snap_radius_m) {
                    Snap::To { edge, offset_m, distance_m } => {
                        snapping.snapped += 1;
                        dist.push(distance_m);
                        sc.building.push(Building {
                            id: r.id.as_str().into(),
                            zone: r.zone_id.as_str().into(),
                            units: units_of[r.id.as_str()],
                            entrance: b.edges[edge].id.clone(),
                            offset_m: (offset_m.min(b.edges[edge].length_m) * 10.0).floor() / 10.0,
                            weight: 1.0,
                            x_m: Some(p[0]),
                            y_m: Some(p[1]),
                        });
                        Some((edge, offset_m))
                    }
                    Snap::Barrier => {
                        snapping.blocked_by_barrier += 1;
                        None
                    }
                    Snap::TooFar => {
                        snapping.beyond_radius += 1;
                        None
                    }
                };
                place.entry(&r.id).or_insert(s)
            }
        };
        if at.is_none() {
            snapping.households_unresolved += 1;
            continue;
        }
        household_of.insert(h.id.clone());
        sc.household.push(h.clone());
    }
    dist.sort_by(f64::total_cmp);
    snapping.median_distance_m = dist.get(dist.len() / 2).copied().unwrap_or(0.0);
    sc.person = pop.persons.iter().filter(|p| household_of.contains(&p.household)).cloned().collect();
    unknown_units.households_in_imputed_simulated =
        sc.household.iter().filter(|h| was_imputed.contains(h.building.as_str())).count() as u64;

    // assumed local cues home by home
    let mut spots = vec![];
    for x in &cfg.extra_cue {
        let issued_s = when(&x.time)?;
        let available_s = x.available.as_deref().map_or(Ok(issued_s), &when)?;
        spots.push(Spot { cue: x, at: xy(x.near)?, issued_s, available_s });
    }
    let alerted: Vec<_> = zone_polys.iter().filter(|z| first_alert.contains_key(&z.0)).collect();
    let mut local_cues = local_cues(&mut sc, &spots, &alerted);
    for h in pop.households.iter().filter(|h| !household_of.contains(&h.id)) {
        let r = row[h.building.as_str()];
        let p = xy([r.lon, r.lat])?;
        for s in spots.iter().filter(|s| within(p, s.at, s.cue.radius_m)) {
            local_cues.get_mut(&s.cue.id).expect("one entry per cue").households_not_simulated += 1;
        }
    }

    let locate = Locator::new(&b);
    let mut applied: BTreeMap<String, String> = BTreeMap::new();
    let table: Vec<DisruptionIn> = read_table(&l.table("disruptions")?)?;
    for d in &table {
        let Some(a) = cfg.disruption.iter().find(|a| a.source == d.id) else {
            applied.insert(d.id.clone(), format!("not applied (status {})", d.status));
            continue;
        };
        let start = when(&d.start)?;
        let mode: DisruptionMode = serde_json::from_value(serde_json::Value::String(d.mode.clone()))
            .map_err(|_| LcoError::invalid(format!("disruption {}: mode {:?}", d.id, d.mode)))?;
        let edges = legs(&b, &line_of, &locate, a);
        if edges.is_empty() {
            applied.insert(d.id.clone(), "not applied: place not found in the network".into());
            continue;
        }
        applied.insert(d.id.clone(), edges.iter().map(|e| b.edges[*e].id.0.clone()).collect::<Vec<_>>().join(" "));
        for (k, e) in edges.iter().enumerate() {
            sc.disruption.push(Disruption {
                id: format!("{}-{k}", d.id).as_str().into(),
                edge: b.edges[*e].id.clone(),
                start_s: start.max(0),
                end_s: a.duration_s.map(|x| start.max(0) + x),
                mode,
                factor: a.factor.unwrap_or(1.0),
                reason: format!("HYPOTHETICAL extent and end. {}", d.description),
                known_at_s: when(&d.known_at)?.max(0),
                assumption_id: Some(format!("{}+A-DIS-EXTENT", d.assumption_id)),
            });
        }
    }

    sc.canonicalise();
    let net = Network::compile(&sc, NetOptions::default())?;
    let of = |e: usize| net.edge(&b.edges[e].id).map(EdgeIx::idx);
    let paths = Paths { net: &net };
    let (fitted, stations, unmatched) = background(&l, &cfg, &b, &profile, &line_of, &paths, &of, &exits, &entries, &xy, &mut sc)?;

    let ends: Vec<usize> = evacuee.iter().map(|x| of(x.edge)).collect::<Result<_>>()?;
    let reach = paths.reaching(&ends);
    let entrance: HashMap<&str, usize> =
        sc.building.iter().map(|x| Ok((x.id.as_str(), net.edge(&x.entrance)?.idx()))).collect::<Result<_>>()?;
    let cut_off = sc.household.iter().filter(|h| !reach[entrance[h.building.as_str()]]).count();
    let corridors = cfg
        .corridor
        .iter()
        .map(|c| {
            let want = plain_name(&c.name);
            let own: Vec<usize> = (0..b.edges.len()).filter(|i| plain_name(&b.edges[*i].name) == want).collect();
            Ok(CorridorAudit {
                name: c.name.clone(),
                edges: own.len(),
                directed_km: own.iter().map(|i| b.edges[*i].length_m).sum::<f64>() / 1000.0,
                edges_reaching_exit: own.iter().map(|i| Ok(usize::from(reach[of(*i)?]))).sum::<Result<usize>>()?,
            })
        })
        .collect::<Result<Vec<_>>>()?;

    let report = CompileReport {
        schema_version: COMPILED_SCHEMA,
        disclaimer: lco_core::DISCLAIMER.into(),
        dataset: l.manifest.dataset.clone(),
        components: net.components(),
        cells: net.audit.cells,
        short_connectors: net.audit.short_connectors,
        network: b.audit.clone(),
        corridors,
        exits: exits.iter().map(|x| (x.id.clone(), format!("{:?} side, {} {:?}", x.side, x.class, b.edges[x.edge].name))).collect(),
        snapping,
        census: census(&sc.person)?,
        households: sc.household.len(),
        households_without_car_or_driver: sc.household.iter().filter(|h| h.vehicles == 0 || h.drivers == 0).count(),
        households_cut_off: cut_off,
        households_outside_alerted_zones: outside_zones,
        tracts: pop.audit,
        background_vehicles_per_day: fitted.flow.iter().sum(),
        background_mean_relative_error: fitted.mean_relative_error(),
        background_count_coverage: fitted.coverage(),
        stations,
        stations_unmatched: unmatched,
        cues: sc.cue.len(),
        local_cues,
        unknown_units,
        disruptions: applied,
        sources_absent: absent,
        gaps: l.gaps.clone(),
    };
    sc.validate()?;
    let checkpoints = checkpoints(&l, &locate, &when)?;

    let mut head = sc.clone();
    let put = |name: &str, bytes: Vec<u8>| o.write(name, &bytes);
    put("tables/node.csv", write_table(std::mem::take(&mut head.node))?)?;
    put("tables/edge.csv", write_table(std::mem::take(&mut head.edge).iter().map(EdgeRow::from))?)?;
    put("tables/movement.csv", write_table(std::mem::take(&mut head.movement))?)?;
    put("tables/building.csv", write_table(std::mem::take(&mut head.building))?)?;
    put("tables/household.csv", write_table(std::mem::take(&mut head.household))?)?;
    put("tables/person.csv", write_table(std::mem::take(&mut head.person))?)?;
    put("tables/cue.csv", write_table(std::mem::take(&mut head.cue))?)?;
    put("tables/background.csv", write_table(std::mem::take(&mut head.background))?)?;
    for t in ["node", "edge", "movement", "building", "household", "person", "cue", "background"] {
        head.tables.insert(t.into(), format!("tables/{t}.csv"));
    }
    o.write("scenario.toml", head.to_toml()?.as_bytes())?;
    o.write_json("edge_sources.json", &b.parents)?;
    o.write_json("checkpoints.json", &checkpoints)?;
    o.write_json("compile_report.json", &report)?;
    o.commit()?;
    Ok(report)
}

/// an assumed cue with a place
struct Spot<'a> {
    cue: &'a ExtraCue,
    at: [f64; 2],
    issued_s: i64,
    available_s: i64,
}

/// offer each local cue to the homes within its radius and to nobody else
/// a home counts by the centre of its footprint
///
/// cues address zones so a zone whose homes hear different cues is divided
/// homes that hear the same share a part and every part keeps the exits and alerts of the whole zone
///
/// the disc itself remains an assumption because nobody recorded which doors were knocked on
fn local_cues(sc: &mut Scenario, spots: &[Spot<'_>], alerted: &[&(String, Vec<Rings>)]) -> BTreeMap<String, CueReach> {
    let mut lives: HashMap<&str, usize> = HashMap::new();
    sc.household.iter().for_each(|h| *lives.entry(h.building.as_str()).or_default() += 1);
    let hears = |b: &Building| -> Vec<bool> {
        let p = b.x_m.zip(b.y_m).map(|(x, y)| [x, y]);
        spots.iter().map(|s| p.is_some_and(|p| within(p, s.at, s.cue.radius_m))).collect()
    };
    let mut out: BTreeMap<String, CueReach> = BTreeMap::new();
    for s in spots {
        let mut r = CueReach { issued_s: s.issued_s, available_s: s.available_s, radius_m: s.cue.radius_m, ..Default::default() };
        r.zones = alerted.iter().map(|z| (z.0.as_str().into(), cover(&z.1, s.at, s.cue.radius_m))).filter(|z| z.1 != Cover::None).collect();
        out.insert(s.cue.id.clone(), r);
    }

    // homes by zone and by what they hear
    // sorted so homes that hear nothing come first and keep the id
    let mut parts: BTreeMap<ZoneId, BTreeMap<Vec<bool>, Vec<usize>>> = BTreeMap::new();
    for (i, b) in sc.building.iter().enumerate() {
        let h = hears(b);
        let n = lives.get(b.id.as_str()).copied().unwrap_or(0);
        for (s, _) in spots.iter().zip(&h).filter(|x| *x.1) {
            let r = out.get_mut(&s.cue.id).expect("inserted above");
            r.buildings += 1;
            r.households += n;
            r.households_by_zone.entry(b.zone.clone()).or_default()[0] += n;
        }
        parts.entry(b.zone.clone()).or_default().entry(h).or_default().push(i);
    }
    for (b, n) in sc.building.iter().filter_map(|b| Some((b, lives.get(b.id.as_str())?))) {
        out.values_mut().filter_map(|r| r.households_by_zone.get_mut(&b.zone)).for_each(|x| x[1] += n);
    }
    let alerts = std::mem::take(&mut sc.cue);
    for (zone, groups) in parts {
        for (k, (heard, homes)) in groups.into_iter().enumerate() {
            let id: ZoneId = if k == 0 { zone.clone() } else { format!("{zone}.{k}").as_str().into() };
            let names: Vec<&str> = spots.iter().zip(&heard).filter(|x| *x.1).map(|x| x.0.cue.id.as_str()).collect();
            if k > 0 {
                let whole = sc.zone.iter().find(|z| z.id == zone).expect("validated with the zones").clone();
                sc.zone.push(Zone {
                    id: id.clone(),
                    geometry: vec![],
                    name: format!("{}; homes within {}", whole.name, names.join(", ")),
                    ..whole
                });
                sc.cue.extend(alerts.iter().filter(|c| c.zone == zone).map(|c| Cue {
                    id: format!("{}.{k}", c.id).as_str().into(),
                    zone: id.clone(),
                    ..c.clone()
                }));
                homes.iter().for_each(|i| sc.building[*i].zone = id.clone());
            }
            for s in spots.iter().zip(&heard).filter(|x| *x.1).map(|x| x.0) {
                sc.cue.push(Cue {
                    id: format!("{}-{id}", s.cue.id).as_str().into(),
                    zone: id.clone(),
                    kind: s.cue.kind,
                    channel: s.cue.channel,
                    issued_s: s.issued_s,
                    available_s: s.available_s,
                    source: s.cue.source.clone(),
                    assumption_id: Some(s.cue.assumption_id.clone()),
                    p_receive: None,
                });
            }
        }
    }
    sc.cue.extend(alerts);
    for r in out.values_mut().filter(|r| r.households == 0) {
        r.problem =
            Some(if r.zones.is_empty() { "reaches no alerted zone" } else { "reaches part of an alerted zone, but no home in it" }.into());
    }
    out
}

fn destination(id: &str, name: &str) -> Destination {
    Destination {
        id: id.into(),
        name: name.into(),
        site: None,
        capacity_by_type: BTreeMap::new(),
        open_intervals: vec![],
        loading_bays: None,
        unload_s: 0,
    }
}

fn bearing(l: &[[f64; 2]]) -> f64 {
    let (a, b) = (l[0], l[l.len() - 1]);
    (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees()
}
fn heads(l: &[[f64; 2]], direction: &str) -> bool {
    let want = match direction {
        "EB" => 0.0,
        "NB" => 90.0,
        "WB" => 180.0,
        "SB" => 270.0,
        _ => return true, // unknown or both so every line matches
    };
    ((bearing(l) - want + 540.0).rem_euclid(360.0) - 180.0).abs() < 90.0
}

fn legs(b: &Built, lines: &[Vec<[f64; 2]>], loc: &Locator<'_>, a: &Applied) -> Vec<usize> {
    let at: BTreeSet<&str> = loc.junctions(&a.road, &a.cross).into_iter().collect();
    let road = plain_name(&a.road);
    (0..b.edges.len())
        .filter(|i| {
            let e = &b.edges[*i];
            let (near, far) = match a.leg {
                Leg::Before => (&e.to, &e.from),
                Leg::After => (&e.from, &e.to),
            };
            plain_name(&e.name) == road && at.contains(near.as_str()) && !at.contains(far.as_str()) && heads(&lines[*i], &a.direction)
        })
        .collect()
}

/// vehicles per day that each edge can pass when peak of them come in the busiest hour
/// peak is a share of the day
/// edges that end at an all-way stop get twice their even part of it since two directions dominate
fn day_limits(net: &Network, sc: &Scenario, peak: f64, utilisation: f64) -> Vec<f64> {
    let signal: HashMap<&str, &Signal> = sc.signal.iter().map(|s| (s.node.as_str(), s)).collect();
    let phase: HashMap<&str, u32> = sc.movement.iter().filter_map(|m| Some((m.from_edge.as_str(), m.phase?))).collect();
    let stop: HashMap<&str, f64> = sc.junction.iter().map(|j| (j.node.as_str(), j.capacity_pcu_h)).collect();
    let mut ways_in: HashMap<&str, usize> = HashMap::new();
    for e in &sc.edge {
        *ways_in.entry(e.to.as_str()).or_default() += 1;
    }
    let of: HashMap<&str, &Edge> = sc.edge.iter().map(|e| (e.id.as_str(), e)).collect();
    net.edges
        .iter()
        .map(|x| {
            let e = of[x.id.as_str()];
            let mut c = f64::from(e.lanes) * e.q_pcu_h_lane;
            if let (Some(s), Some(k)) = (signal.get(e.to.as_str()), phase.get(e.id.as_str())) {
                let green: f64 = s.green.iter().filter(|g| g.phase == *k).map(|g| g.end_s - g.start_s - s.lost_s).sum();
                c *= green / s.cycle_s;
            }
            if let Some(q) = stop.get(e.to.as_str()) {
                c = c.min(q * 2.0 / ways_in[e.to.as_str()] as f64);
            }
            c * utilisation / peak
        })
        .collect()
}

type Fitted = (demand::Fit, Vec<StationFit>, Vec<String>);

#[allow(clippy::too_many_arguments)]
fn background(
    l: &Ledger,
    cfg: &Config,
    b: &Built,
    profile: &Profile,
    lines: &[Vec<[f64; 2]>],
    paths: &Paths<'_>,
    of: &dyn Fn(usize) -> Result<usize>,
    exits: &[Exit],
    entries: &[Exit],
    xy: &dyn Fn([f64; 2]) -> Result<[f64; 2]>,
    sc: &mut Scenario,
) -> Result<Fitted> {
    let g = &cfg.background;
    let named = |road: &str| -> Vec<String> { g.aliases.get(road).cloned().unwrap_or_else(|| vec![plain_name(road)]) };
    let gap = |i: usize, p: [f64; 2]| {
        lines[i]
            .windows(2)
            .map(|w| {
                let d = [w[1][0] - w[0][0], w[1][1] - w[0][1]];
                let t = (((p[0] - w[0][0]) * d[0] + (p[1] - w[0][1]) * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-9)).clamp(0.0, 1.0);
                (w[0][0] + t * d[0] - p[0]).hypot(w[0][1] + t * d[1] - p[1])
            })
            .fold(f64::INFINITY, f64::min)
    };
    let nearest = |roads: &[String], p: [f64; 2], direction: &str, radius: f64| {
        (0..b.edges.len())
            .filter(|i| roads.contains(&plain_name(&b.edges[*i].name)) && heads(&lines[*i], direction))
            .map(|i| (gap(i, p), i))
            .filter(|x| x.0 <= radius)
            .min_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)))
            .map(|x| x.1)
    };

    let mut sum: BTreeMap<(String, usize), (f64, u32)> = BTreeMap::new();
    let mut unmatched = BTreeSet::new();
    for c in read_table::<CountIn>(&l.table("counts_aadt")?)? {
        if c.quality != "ok" || !matches!(c.period.as_str(), "count_total_auto" | "annual_average_day") {
            continue;
        }
        let p = xy([c.lon, c.lat])?;
        let both: &[&str] = if c.direction == "both" { &["EB", "WB", "NB", "SB"] } else { &[c.direction.as_str()] };
        let mut hit: Vec<usize> = both.iter().filter_map(|d| nearest(&named(&c.road), p, d, g.station_radius_m)).collect();
        hit.sort_unstable();
        hit.dedup();
        if c.direction == "both" {
            // one edge each way so keep the nearest and the nearest that points against it
            hit.sort_by(|x, y| gap(*x, p).total_cmp(&gap(*y, p)).then(x.cmp(y)));
            if let Some(first) = hit.first().copied() {
                let against = hit
                    .iter()
                    .copied()
                    .find(|e| ((bearing(&lines[*e]) - bearing(&lines[first]) + 540.0).rem_euclid(360.0) - 180.0).abs() > 120.0);
                hit = std::iter::once(first).chain(against).collect();
            }
        }
        if hit.is_empty() {
            unmatched.insert(c.station_id.clone());
        }
        let volume = if c.direction == "both" { c.volume / 2.0 } else { c.volume };
        for e in hit {
            let s = sum.entry((format!("{} {}", c.station_id, c.direction), e)).or_default();
            *s = (s.0 + volume, s.1 + 1);
        }
    }
    // several stations on one edge would be the same constraint twice so average them
    let mut by_edge: BTreeMap<usize, (String, Vec<f64>)> = BTreeMap::new();
    for ((id, e), (v, n)) in sum {
        let x = by_edge.entry(e).or_insert_with(|| (id, vec![]));
        x.1.push(v / f64::from(n));
    }
    let stations: Vec<(String, usize, f64)> =
        by_edge.into_iter().map(|(e, (id, v))| (id, e, v.iter().sum::<f64>() / v.len() as f64)).collect();
    let station_at: HashMap<usize, usize> = stations.iter().enumerate().map(|(i, s)| Ok((of(s.1)?, i))).collect::<Result<_>>()?;

    let free = |x: &&Exit| !cfg.exits.background_excluded_classes.contains(&x.class);
    let mut origins: Vec<(String, usize)> = entries.iter().filter(free).map(|x| (x.id.clone(), x.edge)).collect();
    let mut sinks: Vec<(String, Vec<(String, usize)>)> =
        exits.iter().filter(free).map(|x| (x.id.clone(), vec![(x.id.clone(), x.edge)])).collect();
    sc.destination.push(destination("ordinary-trip-end", "End of an ordinary trip inside the area"));
    for p in &g.place {
        let at = xy(p.at)?;
        let mut pair: Vec<usize> = ["EB", "WB", "NB", "SB"].iter().filter_map(|d| nearest(&named(&p.road), at, d, 400.0)).collect();
        pair.sort_unstable();
        pair.dedup();
        if pair.is_empty() {
            return Err(LcoError::invalid(format!("background place {:?} is not on {}", p.id, p.road)));
        }
        let mut ways = vec![];
        for (k, e) in pair.iter().enumerate() {
            let id = format!("local-{}-{k}", p.id);
            origins.push((format!("from-{}-{k}", p.id), *e));
            sc.portal.push(Portal {
                id: id.as_str().into(),
                edge: b.edges[*e].id.clone(),
                service_pcu_h: 3600.0,
                receiving_id: "ordinary-trip-end".into(),
            });
            ways.push((id, *e));
        }
        sinks.push((p.id.clone(), ways));
    }

    struct Trip {
        from: usize,
        portal: String,
    }
    let (mut patterns, mut trips) = (vec![], vec![]);
    for (name, from) in &origins {
        let tree = paths.from(of(*from)?);
        for (group, ways) in &sinks {
            if name.starts_with(&format!("from-{group}-")) {
                continue;
            }
            let best = ways.iter().map(|(id, e)| Ok(paths.to(&tree, of(*e)?).map(|(c, p)| (c, id, p)))).collect::<Result<Vec<_>>>()?;
            let Some((_, portal, route)) = best.into_iter().flatten().min_by(|x, y| (x.0, x.1).cmp(&(y.0, y.1))) else { continue };
            // in and straight out at the same corner is not a trip through the area
            let (a, z) = (lines[*from][0], *lines[ways[0].1].last().expect("line"));
            if (a[0] - z[0]).hypot(a[1] - z[1]) < 500.0 {
                continue;
            }
            let passed: Vec<usize> = route.iter().filter_map(|e| station_at.get(e).copied()).collect();
            if !passed.is_empty() {
                patterns.push(Pattern { id: format!("{name}>{portal}"), prior: 100.0, stations: passed, limits: route });
                trips.push(Trip { from: *from, portal: portal.clone() });
            }
        }
    }

    let counts: Vec<f64> = stations.iter().map(|s| s.2).collect();
    let peak = g.hour_share.iter().copied().fold(0.0, f64::max);
    // the day must work without an incident
    // signals are timed for the ordinary flow and that flow stays within what roads and junctions can carry
    // the two are settled in turn
    let net = paths.net;
    let mut f = demand::fit(&patterns, &counts, &day_limits(net, sc, peak, g.max_utilisation), g.iterations)?;
    for _ in 0..3 {
        let mut day = vec![0.0; net.edges.len()];
        for (p, x) in patterns.iter().zip(&f.flow) {
            p.limits.iter().for_each(|e| day[*e] += x);
        }
        let ix: HashMap<&str, usize> = net.edges.iter().enumerate().map(|(i, e)| (e.id.as_str(), i)).collect();
        let saturation: Vec<f64> = sc.edge.iter().map(|e| f64::from(e.lanes) * e.q_pcu_h_lane).collect();
        let ratio = |e: &str| day[ix[e]] * peak / saturation[ix[e]];
        network::retime(&mut sc.signal, &sc.movement, &sc.edge, &b.signal_group, ratio, profile);
        f = demand::fit(&patterns, &counts, &day_limits(net, sc, peak, g.max_utilisation), g.iterations)?;
    }
    // drop trickles and then report the fit of what is actually simulated
    f.flow.iter_mut().filter(|x| **x * peak < g.min_flow_per_h).for_each(|x| *x = 0.0);
    let mut volume = vec![0.0; counts.len()];
    for (p, x) in patterns.iter().zip(&f.flow) {
        for s in &p.stations {
            volume[*s] += x;
        }
    }
    f.stations = counts.iter().copied().zip(volume).collect();
    for ((p, t), day) in patterns.iter().zip(&trips).zip(&f.flow).filter(|x| *x.1 > 0.0) {
        for (h, share) in g.hour_share.iter().enumerate() {
            let start_s = h as i64 * 3600;
            sc.background.push(BackgroundDemand {
                id: format!("{}@{h}", p.id),
                from_edge: b.edges[t.from].id.clone(),
                to_portal: t.portal.as_str().into(),
                start_s,
                end_s: start_s + 3600,
                vehicles_per_h: (day * share * 100.0).round() / 100.0,
                assumption_id: Some(g.assumption_id.clone()),
            });
        }
    }

    let table = stations
        .iter()
        .zip(&f.stations)
        .map(|(s, (c, m))| StationFit { station: s.0.clone(), edge: b.edges[s.1].id.0.clone(), counted_per_day: *c, modelled_per_day: *m })
        .collect();
    Ok((f, table, unmatched.into_iter().collect()))
}

fn checkpoints(l: &Ledger, loc: &Locator<'_>, when: &dyn Fn(&str) -> Result<i64>) -> Result<Vec<CheckpointWindows>> {
    let segments: serde_json::Value = read_json(&l.root.join("experiments/crosswalk/palisades_segments.json"))?;
    #[derive(Deserialize)]
    struct Row {
        id: String,
        designation: String,
        confidence: String,
        reason: String,
    }
    let review: Vec<Row> = read_table(&l.root.join("experiments/crosswalk/palisades.csv"))?;
    let mut out = vec![];
    for r in read_table::<RegistryIn>(&l.dir.join("observation_registry.csv"))? {
        let q = review
            .iter()
            .find(|q| q.id == r.id)
            .ok_or_else(|| LcoError::new(ErrorCode::MissingData, format!("crosswalk has no row {}", r.id)))?;
        if q.designation != "proxy" {
            return Err(LcoError::invalid(format!("crosswalk {}: designation {:?} needs licensed geometry", r.id, q.designation)));
        }
        let mut windows = BTreeMap::new();
        for want in [150u32, 250, 400] {
            let w = &segments[&r.id]["windows"][want.to_string()];
            let nodes: Vec<i64> =
                serde_json::from_value(w["node_path"].clone()).map_err(|e| LcoError::corrupt(format!("crosswalk {}: {e}", r.id)))?;
            let skip = w["start_offset_into_first_polyline_m"].as_f64().unwrap_or(0.0);
            windows.insert(want, loc.along(&nodes, skip)?);
        }

        let alias = |s: &str| if s == "CA-1" { "Pacific Coast Highway".to_string() } else { s.to_string() };
        let walk = loc.approach(&alias(&r.road), &alias(&r.cross_street), &r.direction, 250.0);
        let same = |a: &Approach, b: &Approach| {
            a.pieces.len() == b.pieces.len()
                && !a.pieces.is_empty()
                && a.pieces
                    .iter()
                    .zip(&b.pieces)
                    .all(|(x, y)| x.edge == y.edge && (x.from_m - y.from_m).abs() < 2.0 && (x.to_m - y.to_m).abs() < 2.0)
        };
        out.push(CheckpointWindows {
            t_s: when(&r.local_time)?,
            cross_check_agrees: same(&windows[&250], &walk),
            cross_check: walk,
            id: r.id,
            local_time: r.local_time,
            road: r.road,
            cross_street: r.cross_street,
            direction: r.direction,
            confidence: q.confidence.clone(),
            reason: q.reason.clone(),
            windows,
        });
    }
    Ok(out)
}

pub fn audit(dir: &Path) -> Result<(CompileReport, Vec<CheckpointWindows>)> {
    verify_dir(dir)?;
    let sc = Scenario::load(&dir.join("scenario.toml"))?;
    sc.validate()?;
    let r: CompileReport = read_json(&dir.join("compile_report.json"))?;
    let c: Vec<CheckpointWindows> = read_json(&dir.join("checkpoints.json"))?;
    let edges: BTreeMap<&str, &Edge> = sc.edge.iter().map(|e| (e.id.as_str(), e)).collect();

    // whole millimetres as the detectors use them
    // a window that ends one short of the stop line would miss everybody who waits there
    let length = |e: &str| edges.get(e).map(|e| Mm::from_m(e.length_m)).transpose();
    let sources = dir.join("edge_sources.json");
    if sources.exists() {
        let parents: BTreeMap<String, Vec<network::Parent>> = read_json(&sources)?;
        for (e, p) in &parents {
            let end = p.last().and_then(|p| p.at_m.last()).map(|m| Mm::from_m(*m)).transpose()?;
            if end != length(e)? {
                return Err(LcoError::corrupt(format!(
                    "edge {e}: its last node is not at its end, so windows drawn to it miss waiting vehicles; compile the dataset again"
                )));
            }
        }
    }
    for x in &c {
        for w in x.windows.values() {
            for (k, p) in w.pieces.iter().enumerate() {
                let (from, to) = (Mm::from_m(p.from_m)?.0, Mm::from_m(p.to_m)?.0);
                let Some(l) = length(&p.edge)?.filter(|l| 0 <= from && from < to && to <= l.0) else {
                    return Err(LcoError::corrupt(format!("checkpoint {} refers to edge {} outside the network", x.id, p.edge)));
                };
                let joined = w.pieces.get(k + 1).is_none_or(|n| {
                    to == l.0 && n.from_m == 0.0 && edges.get(n.edge.as_str()).is_some_and(|n| n.from == edges[p.edge.as_str()].to)
                });
                if !joined {
                    return Err(LcoError::corrupt(format!("checkpoint {}: the window has a gap after edge {}", x.id, p.edge)));
                }
            }
        }
    }
    if sc.household.len() != r.households || census(&sc.person)? != r.census {
        return Err(LcoError::corrupt("the compile report does not describe this scenario"));
    }
    Ok((r, c))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn t03_12_nonresidential_footprint_is_excluded() {
        let b = |id: &str, residential: &str, units| BuildingIn {
            id: id.into(),
            lon: 0.0,
            lat: 0.0,
            tract_geoid: "T".into(),
            residential: residential.into(),
            units,
            zone_id: String::new(),
            area_m2: None,
            units_evidence: "assessor_roll_2024;records=1;use_codes=0100+010D;lot_units=1".into(),
        };
        let f = footprints(&[
            b("home", "true", Some(3)),
            b("shop", "false", Some(4)),
            b("unclear", "unknown", Some(1)),
            b("no units", "true", None),
            b("empty", "true", Some(0)),
        ]);
        let h = units::recorded(&f);
        assert_eq!(h.iter().map(|h| (h.building.as_str(), h.units)).collect::<Vec<_>>(), [("home", 3)]);
        // only the residential footprint without a count is unknown while the empty one is known
        let a = units::imputed(&f, UnknownUnits::LeaveOut, 1).1;
        assert_eq!((a.recorded_footprints, a.recorded_zero, a.missing_footprints), (2, 1, 1));
        assert_eq!(a.missing_by_use, [("0100+010D".to_string(), 1)].into());
    }
}
