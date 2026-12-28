//! a real place read from map data
//! that covers streets and homes plus land cover and terrain and public buildings
//!
//! [Source] is what was downloaded in a compact form that is kept on disk
//! [Place] is what the scenario builder and the map picture need and follows from it by fixed rules
//! streets go through the library's own openstreetmap reader
//! so lanes and speeds follow the same code as the palisades study
//! and so do signals and turn bans and one-way rules

use crate::fetch::{self, Hit, say};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use lco_core::geo::{LonLat, Utm};
use lco_core::scenario::Scenario;
use lco_ingest::network::{Built, Profile, build};
use lco_ingest::osm::Osm;
use lco_ingest::snap::{Snap, Snapper};
use lco_traffic::{NetOptions, Network};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub type P = [f64; 2];
/// longitude and latitude in 1e-7 degrees
type L = [i32; 2];

const ASPECT: f64 = 1.6;
pub const WIDTHS_KM: [f64; 4] = [5.0, 8.0, 11.0, 14.0];
const MAX_SCHOOLS: usize = 24; // schools that take part starting with the nearest to the fire
const SAFE_M: f64 = 2500.0; // shelters lie at least this far from the example fire if possible
pub const CELL_M: f64 = 50.0;
const RELIEF_M: f64 = 25.0;
const SEA_M: f64 = 40.0;
const FORMAT: u32 = 1;
pub const HOME: &str = "altadena";
macro_rules! bundled {
    ($($id:literal)*) => { &[$(($id, include_bytes!(concat!("../places/", $id, ".json.gz")))),*] };
}
/// maps that ship with the app by id
/// examples/place.rs makes them and the index with their names
static BUNDLED: &[(&str, &[u8])] = bundled!(
    "altadena" "pacific-palisades" "malibu" "topanga" "calabasas" "hollywood-hills" "sunland-tujunga" "la-canada-flintridge"
    "sierra-madre" "santa-clarita" "rancho-palos-verdes" "big-bear-lake" "laguna-beach" "mill-valley" "montecito" "oakland-hills"
    "ojai" "paradise" "ramona" "santa-rosa" "south-lake-tahoe"
);
static INDEX: &str = include_str!("../places/index.json");
fn shipped(id: &str) -> Option<&'static [u8]> {
    BUNDLED.iter().find(|b| b.0 == id).map(|b| b.1)
}

fn dist(a: P, b: P) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// metres on the ground
/// world coordinates are utm
/// map coordinates start at the north-west corner of the area with x to the east and y to the south
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    zone: u8,
    south: bool,
    corner: P,
    pub w: f64,
    pub h: f64,
}
/// the library projects the northern hemisphere only
/// turning the globe half way round the axis through 0 north 0 east maps the southern half onto it
/// nothing is distorted or mirrored by that
/// turning the result back gives ordinary southern utm coordinates
fn turned(p: LonLat, south: bool) -> LonLat {
    if south { LonLat { lon: -p.lon, lat: -p.lat } } else { p }
}
fn back(p: P, south: bool) -> P {
    if south { [1e6 - p[0], 1e7 - p[1]] } else { p }
}
impl Frame {
    /// the area and the longitude-latitude box [w, s, e, n] around it
    pub fn around(lat: f64, lon: f64, width_m: f64) -> Result<(Self, [f64; 4]), String> {
        if !(lat.abs() <= 80.0 && lon.abs() <= 179.5) {
            return Err("This position is too close to a pole or to the date line.".into());
        }
        let (dlat, dlon) = (width_m / ASPECT / 2.0 / 111_200.0, width_m / 2.0 / (111_320.0 * lat.to_radians().cos()));
        let b = [lon - dlon, lat - dlat, lon + dlon, lat + dlat];
        let south = lat < 0.0;
        let zone = (((turned(LonLat { lon, lat }, south).lon + 180.0) / 6.0).floor() as i32 + 1).clamp(1, 60) as u8;
        let mut f = Self { zone, south, corner: [0.0, 0.0], w: 0.0, h: 0.0 };
        // the box is slightly tilted on the utm grid so keep the upright part
        let at = |x, y| f.world(LonLat { lon: x, lat: y });
        let (nw, ne, sw, se) = (at(b[0], b[3])?, at(b[2], b[3])?, at(b[0], b[1])?, at(b[2], b[1])?);
        let (left, right) = (nw[0].max(sw[0]).ceil(), ne[0].min(se[0]).floor());
        let (top, bottom) = (nw[1].min(ne[1]).floor(), sw[1].max(se[1]).ceil());
        (f.corner, f.w, f.h) = ([left, top], right - left, top - bottom);
        Ok((f, b))
    }
    fn world(&self, p: LonLat) -> Result<P, String> {
        let q = Utm(self.zone).forward(turned(p, self.south)).map_err(|e| e.message)?;
        Ok(back(q, self.south))
    }
    pub fn to_map(&self, world: P) -> P {
        [world[0] - self.corner[0], self.corner[1] - world[1]]
    }
    pub fn to_world(&self, map: P) -> P {
        [self.corner[0] + map[0], self.corner[1] - map[1]]
    }
    pub fn lon_lat(&self, map: P) -> P {
        let q = turned(Utm(self.zone).inverse(back(self.to_world(map), self.south)), self.south);
        [q.lon, q.lat]
    }
    pub fn crs(&self) -> String {
        if self.south { format!("EPSG:327{:02}", 61 - self.zone) } else { format!("EPSG:326{:02}", self.zone) }
    }
    fn read(&self, p: L) -> Option<P> {
        self.world(LonLat { lon: f64::from(p[0]) / 1e7, lat: f64::from(p[1]) / 1e7 }).ok().map(|q| self.to_map(q))
    }
    pub fn holds(&self, p: P) -> bool {
        (0.0..=self.w).contains(&p[0]) && (0.0..=self.h).contains(&p[1])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cover {
    Town,
    Farm,
    Park,
    Grass,
    Scrub,
    Wood,
    Bare,
    Water,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LineKind {
    River,
    Stream,
    Rail,
    Coast,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SiteKind {
    Care,
    School,
    Shelter,
    FireStation,
    Park,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Area {
    kind: Cover,
    rings: Vec<Vec<L>>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Way {
    kind: LineKind,
    line: Vec<L>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct House {
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    levels: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    flats: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    other_use: bool,
    ring: Vec<L>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Spot {
    kind: SiteKind,
    name: String,
    at: L,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Label {
    kind: String,
    name: String,
    at: L,
}
/// heights in decimetres from the north-west corner row by row
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Relief {
    cols: usize,
    rows: usize,
    dm: Vec<i32>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Source {
    format: u32,
    pub id: String,
    pub hit: Hit,
    pub width_km: f64,
    pub fetched: String,
    #[serde(default)]
    ignition: Option<(String, P)>,
    roads: Value,
    areas: Vec<Area>,
    ways: Vec<Way>,
    houses: Vec<House>,
    spots: Vec<Spot>,
    labels: Vec<Label>,
    relief: Relief,
}

fn geometry(v: &Value) -> Vec<L> {
    let to = |x: &Value| Some((x.as_f64()? * 1e7).round() as i32);
    v.as_array().into_iter().flatten().filter_map(|p| Some([to(&p["lon"])?, to(&p["lat"])?])).collect()
}
/// joins the pieces of a multipolygon end to end
/// pieces that do not close are dropped
fn joined(mut parts: Vec<Vec<L>>) -> Vec<Vec<L>> {
    let mut rings = vec![];
    parts.retain(|p| p.len() > 1);
    while let Some(mut r) = parts.pop() {
        while r.first() != r.last() {
            let end = r[r.len() - 1];
            let Some(i) = parts.iter().position(|p| p[0] == end || p[p.len() - 1] == end) else { break };
            let mut p = parts.swap_remove(i);
            if p[0] != end {
                p.reverse();
            }
            r.extend(p.into_iter().skip(1));
        }
        if r.len() > 3 && r.first() == r.last() {
            rings.push(r);
        }
    }
    rings
}
fn cover(tag: impl Fn(&str) -> String) -> Option<Cover> {
    Some(match (tag("natural").as_str(), tag("landuse").as_str(), tag("leisure").as_str()) {
        ("water", ..) | (_, "reservoir" | "basin", _) => Cover::Water,
        _ if tag("waterway") == "riverbank" => Cover::Water,
        ("wetland", ..) => Cover::Grass,
        ("bare_rock" | "scree" | "shingle" | "sand" | "beach" | "glacier", ..) | (_, "quarry", _) => Cover::Bare,
        ("wood", ..) | (_, "forest", _) => Cover::Wood,
        ("scrub" | "heath", ..) => Cover::Scrub,
        ("grassland" | "fell" | "tundra", ..) | (_, "meadow", _) => Cover::Grass,
        (_, "farmland" | "farmyard" | "orchard" | "vineyard" | "allotments", _) => Cover::Farm,
        (_, "grass" | "cemetery" | "recreation_ground" | "village_green", _)
        | (.., "park" | "golf_course" | "pitch" | "garden" | "common") => Cover::Park,
        (_, "residential" | "commercial" | "retail" | "industrial" | "railway" | "military", _) => Cover::Town,
        // a reserve says who looks after the land and not what grows there
        _ => return None,
    })
}
fn site(tag: impl Fn(&str) -> String) -> Option<SiteKind> {
    Some(match tag("amenity").as_str() {
        "nursing_home" => SiteKind::Care,
        "social_facility" if matches!(tag("social_facility").as_str(), "nursing_home" | "assisted_living" | "group_home" | "hospice") => {
            SiteKind::Care
        }
        "school" => SiteKind::School,
        "community_centre" | "townhall" | "college" => SiteKind::Shelter,
        "fire_station" => SiteKind::FireStation,
        _ if matches!(tag("healthcare").as_str(), "nursing" | "hospice") => SiteKind::Care,
        _ => match tag("leisure").as_str() {
            "park" => SiteKind::Park,
            "stadium" => SiteKind::Shelter,
            _ => return None,
        },
    })
}

impl Source {
    pub fn fetch(hit: &Hit, width_km: f64, today: &str) -> Result<Self, String> {
        let width_m = width_km * 1000.0;
        let (frame, b) = Frame::around(hit.lat, hit.lon, width_m)?;
        say("Downloading streets");
        let roads = fetch::roads(b)?;
        say("Downloading buildings, vegetation and water");
        let all = fetch::surroundings(b)?;
        say("Downloading elevation");
        let margin = 0.002;
        let terrain = fetch::Terrain::fetch([b[0] - margin, b[1] - margin, b[2] + margin, b[3] + margin])?;
        say("Reading the map");
        let slug: String = hit.name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let slug = slug.split('-').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-");
        let id =
            format!("{}_{:.4}_{:.4}_{width_km}", if slug.is_empty() { "place" } else { &slug[..slug.len().min(40)] }, hit.lat, hit.lon);
        let (cols, rows) = ((frame.w / RELIEF_M).ceil() as usize + 1, (frame.h / RELIEF_M).ceil() as usize + 1);
        let dm = (0..cols * rows)
            .map(|i| {
                let q = frame.lon_lat([(i % cols) as f64 * RELIEF_M, (i / cols) as f64 * RELIEF_M]);
                (terrain.at(q[0], q[1]) * 10.0).round() as i32
            })
            .collect();

        let mut s = Self {
            format: FORMAT,
            id,
            hit: hit.clone(),
            width_km,
            fetched: today.into(),
            ignition: None,
            roads,
            areas: vec![],
            ways: vec![],
            houses: vec![],
            spots: vec![],
            labels: vec![],
            relief: Relief { cols, rows, dm },
        };
        s.read(&all);
        Ok(s)
    }

    fn read(&mut self, all: &[Value]) {
        let mut seen = HashSet::new();
        for e in all {
            let tag = |k: &str| e["tags"][k].as_str().unwrap_or("").to_string();
            let name = || if tag("name:en").is_empty() { tag("name") } else { tag("name:en") };
            let middle = || geometry(&Value::Array(vec![if e["center"].is_object() { e["center"].clone() } else { e.clone() }])).pop();
            let relation = e["type"] == "relation";
            if !tag("place").is_empty() {
                if let Some(at) = middle() {
                    self.labels.push(Label { kind: tag("place"), name: name(), at });
                }
                continue;
            }
            if e["type"] == "node" || e["center"].is_object() {
                if let (Some(kind), Some(at)) = (site(tag), middle())
                    && seen.insert((kind, name()))
                {
                    self.spots.push(Spot { kind, name: name(), at });
                }
                continue;
            }
            let line = if relation { vec![] } else { geometry(&e["geometry"]) };
            if !relation && line.len() < 2 {
                continue;
            }
            if !tag("building").is_empty() {
                let other_use = ["shop", "office", "amenity"].iter().any(|k| !tag(k).is_empty());
                let (levels, flats) = (tag("building:levels").parse().ok(), tag("building:flats").parse().ok());
                self.houses.push(House { kind: tag("building"), levels, flats, other_use, ring: line });
                continue;
            }
            let way = match (tag("natural").as_str(), tag("waterway").as_str(), tag("railway").as_str()) {
                _ if relation || !tag("tunnel").is_empty() => None,
                ("coastline", ..) => Some(LineKind::Coast),
                (_, "river" | "canal", _) => Some(LineKind::River),
                (_, "stream", _) => Some(LineKind::Stream),
                (.., "rail") => Some(LineKind::Rail),
                _ => None,
            };
            if let Some(kind) = way {
                self.ways.push(Way { kind, line });
            } else if let Some(kind) = cover(tag) {
                let rings = if relation {
                    let part = |m: &Value| (m["type"] == "way").then(|| geometry(&m["geometry"]));
                    joined(e["members"].as_array().into_iter().flatten().filter_map(part).collect())
                } else {
                    joined(vec![line])
                };
                if !rings.is_empty() {
                    self.areas.push(Area { kind, rings });
                }
            }
        }
    }

    pub fn pack(&self) -> Result<Vec<u8>, String> {
        let mut z = GzEncoder::new(vec![], Compression::new(7));
        serde_json::to_writer(&mut z, self).map_err(|e| e.to_string())?;
        z.flush().and_then(|()| z.finish()).map_err(|e| e.to_string())
    }
    pub fn unpack(bytes: &[u8]) -> Result<Self, String> {
        let mut text = vec![];
        GzDecoder::new(bytes).take(1 << 30).read_to_end(&mut text).map_err(|e| format!("The saved map is damaged: {e}"))?;
        let s: Self = serde_json::from_slice(&text).map_err(|e| format!("The saved map is damaged: {e}"))?;
        if s.format == FORMAT { Ok(s) } else { Err("The saved map comes from another version of the app.".into()) }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stop {
    pub edge: usize,
    pub offset_m: f64,
    pub at: P,
}
#[derive(Debug, Clone)]
pub struct Home {
    pub stop: Stop,
    pub dwellings: f64,
    pub sector: usize,
}
#[derive(Debug, Clone)]
pub struct Site {
    pub name: String,
    pub stop: Stop,
    pub mapped: bool,
}
/// one road out of the area which may be several parallel edges
#[derive(Debug, Clone)]
pub struct Exit {
    pub id: String,
    pub name: String,
    pub edges: Vec<usize>,
    pub pcu_h: Vec<f64>,
    pub at: P,
}
impl Exit {
    pub fn capacity(&self) -> f64 {
        self.pcu_h.iter().sum()
    }
}
pub struct Fuel {
    pub cols: usize,
    pub rows: usize,
    /// relative rate of spread where 0 does not burn
    pub rate: Vec<f64>,
    pub elevation_m: Vec<f64>,
}
pub struct Place {
    pub source: Source,
    pub frame: Frame,
    pub net: Built,
    pub lines: Vec<Vec<P>>,
    pub homes: Vec<Home>,
    /// homes on the map that no street within reach leads to
    /// nobody lives there in the exercise
    pub homes_left_out: f64,
    /// the map has too few houses so homes stand along the streets instead
    pub homes_invented: bool,
    pub exits: Vec<Exit>,
    pub through: Vec<(usize, usize, f64)>,
    pub schools: Vec<Site>,
    pub care: Vec<Site>,
    pub shelter: Site,
    pub centre: Site,
    pub depot: Site,
    pub park: Site,
    pub fuel: Fuel,
    pub ignition: P,
    pub ignition_name: String,
    pub second: P,
    /// compass eighth of the wind that carries the default fire towards the homes
    pub wind_from: u8,
    sea: Vec<bool>,
    sea_cols: usize,
    houses: Vec<(Vec<P>, f64)>,
}

pub const SECTORS: [&str; 9] = ["Northwest", "North", "Northeast", "West", "Centre", "East", "Southwest", "South", "Southeast"];

fn area_m2(r: &[P]) -> f64 {
    (0..r.len()).map(|i| (r[i], r[(i + 1) % r.len()])).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum::<f64>().abs() / 2.0
}
fn middle(r: &[P]) -> P {
    let n = r.len().max(1) as f64;
    r.iter().fold([0.0, 0.0], |a, p| [a[0] + p[0] / n, a[1] + p[1] / n])
}
/// homes in a building from its tags and size
/// zero for anything that is not lived in
fn dwellings(h: &House, m2: f64) -> f64 {
    let levels = f64::from(h.levels.unwrap_or(0.0)).clamp(0.0, 80.0);
    let flats =
        |per_home: f64, assumed: f64| (m2 * if levels > 0.0 { levels } else { assumed } * 0.75 / per_home).round().clamp(1.0, 600.0);
    if let Some(n) = h.flats {
        return f64::from(n.min(2000));
    }
    match h.kind.as_str() {
        "house" | "detached" | "bungalow" | "semidetached_house" | "terrace" | "cabin" | "static_caravan" | "farm" | "villa" | "hut" => 1.0,
        "apartments" | "dormitory" => flats(85.0, 2.0),
        "residential" if m2 > 300.0 => flats(85.0, 2.0),
        "residential" => 1.0,
        "yes" if h.other_use || m2 < 35.0 => 0.0,
        "yes" if m2 <= 350.0 => {
            if levels >= 3.0 {
                flats(85.0, 1.0)
            } else {
                1.0
            }
        }
        "yes" if levels >= 3.0 => flats(110.0, 1.0),
        _ => 0.0,
    }
}
/// calls hit(column, row) for every cell whose centre lies inside by the even-odd rule
pub fn cells_inside(rings: &[Vec<P>], cell: f64, cols: usize, rows: usize, mut hit: impl FnMut(usize, usize)) {
    let ys = rings.iter().flatten().map(|p| p[1]);
    let (lo, hi) = ys.fold((f64::INFINITY, f64::NEG_INFINITY), |a, y| (a.0.min(y), a.1.max(y)));
    let first = (lo / cell - 0.5).ceil().max(0.0) as usize;
    let mut xs = vec![];
    for row in first..rows {
        let y = (row as f64 + 0.5) * cell;
        if y > hi {
            break;
        }
        xs.clear();
        for r in rings {
            for i in 0..r.len() {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                if (a[1] > y) != (b[1] > y) {
                    xs.push(a[0] + (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]));
                }
            }
        }
        xs.sort_by(f64::total_cmp);
        for s in xs.as_chunks::<2>().0 {
            let from = (s[0] / cell - 0.5).ceil().max(0.0) as usize;
            for col in from..cols {
                if (col as f64 + 0.5) * cell >= s[1] {
                    break;
                }
                hit(col, row);
            }
        }
    }
}
/// compass eighth of a direction in map coordinates counted clockwise from 0 at north
fn eighth(from: P, to: P) -> u8 {
    let a = (to[0] - from[0]).atan2(from[1] - to[1]).to_degrees();
    ((a / 45.0).round() as i32).rem_euclid(8) as u8
}

/// legal ways through the streets as the simulation will see them
/// turn bans and signals and dead ends are included
struct Ways {
    net: Network,
    /// the library's number of each edge in the order of Built::edges
    of: Vec<usize>,
}
impl Ways {
    fn new(b: &Built) -> Result<Self, String> {
        let head = "schema_version = 1\n[run]\nid = \"streets\"\nepoch = \"2025-01-01T00:00:00Z\"\ntick_ms = 1000\nhorizon_s = 60\nseed = 1\ncrs = \"local\"\nmode = \"synthetic\"\n";
        let mut sc = Scenario::from_toml(head).map_err(|e| e.message)?;
        (sc.node, sc.edge, sc.movement) = (b.nodes.clone(), b.edges.clone(), b.movements.clone());
        (sc.turn_ban, sc.signal, sc.junction) = (b.turn_bans.clone(), b.signals.clone(), b.junctions.clone());
        sc.canonicalise();
        let net = Network::compile(&sc, NetOptions::default()).map_err(|e| e.message)?;
        let of = b.edges.iter().map(|e| net.edge(&e.id).map(|i| i.idx())).collect::<Result<_, _>>().map_err(|e| e.message)?;
        Ok(Self { net, of })
    }
    fn from(&self, edge: usize) -> Vec<bool> {
        let first = self.net.edge_states[self.of[edge]][0];
        spread_over(first, self.net.states.len(), |s| self.net.states[s as usize].succ.iter().map(|x| x.0).collect())
    }
    fn arrives(&self, seen: &[bool], edge: usize) -> bool {
        self.net.edge_states[self.of[edge]].iter().any(|s| seen[*s as usize])
    }
    fn heart(&self) -> Vec<bool> {
        let n = self.net.states.len();
        let mut prev = vec![vec![]; n];
        for (i, s) in self.net.states.iter().enumerate() {
            s.succ.iter().for_each(|x| prev[x.0 as usize].push(i as u32));
        }
        let mut best = vec![false; self.of.len()];
        let mut size = 0;
        let mut tried = best.clone();
        for e in 0..self.of.len() {
            if tried[e] || size * 2 > self.of.len() {
                continue;
            }
            let ahead = self.from(e);
            let behind = spread_over(self.net.edge_states[self.of[e]][0], n, |s| prev[s as usize].clone());
            let both: Vec<bool> =
                (0..self.of.len()).map(|i| self.arrives(&ahead, i) && behind[self.net.edge_states[self.of[i]][0] as usize]).collect();
            both.iter().zip(&mut tried).for_each(|(x, t)| *t |= x);
            let k = both.iter().filter(|x| **x).count();
            if k > size {
                (best, size) = (both, k);
            }
        }
        best
    }
}
fn spread_over(from: u32, n: usize, step: impl Fn(u32) -> Vec<u32>) -> Vec<bool> {
    let (mut seen, mut todo) = (vec![false; n], vec![from]);
    seen[from as usize] = true;
    while let Some(i) = todo.pop() {
        for j in step(i) {
            if !std::mem::replace(&mut seen[j as usize], true) {
                todo.push(j);
            }
        }
    }
    seen
}

impl Place {
    pub fn new(source: Source) -> Result<Self, String> {
        let (frame, b) = Frame::around(source.hit.lat, source.hit.lon, source.width_km * 1000.0)?;
        let ring = |r: &[L]| r.iter().filter_map(|p| frame.read(*p)).collect::<Vec<P>>();

        // streets in the turned frame and then back again
        let mut osm = Osm::parse(source.roads.to_string().as_bytes()).map_err(|e| e.message)?;
        let mut bbox = b;
        if frame.south {
            osm.nodes.values_mut().for_each(|n| n.at = turned(n.at, true));
            bbox = [-b[2], -b[3], -b[0], -b[1]];
        }
        let class = |s: &[&str]| s.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        let mut profile = Profile {
            bbox: Some(bbox),
            open_private_classes: class(&["residential", "unclassified", "living_street"]),
            exit_classes: class(&["motorway", "trunk", "primary", "secondary", "tertiary"]),
            assumption_id: "ASSUME-studio-streets".into(),
            ..Profile::default()
        };
        let few = "There are not enough streets here for an evacuation exercise. Choose a larger area or a place with roads.";
        let mut net = build(&osm, &profile, Utm(frame.zone)).map_err(|e| e.message)?;
        if net.edges.len() < 20 {
            return Err(few.into());
        }
        if net.boundary.iter().filter(|b| b.1).count() < 3 {
            profile.exit_classes.extend(class(&["unclassified", "residential"]));
            net = build(&osm, &profile, Utm(frame.zone)).map_err(|e| e.message)?;
        }
        // the engine numbers roads by id and so does everything here
        net.edges.sort_by(|a, b| a.id.cmp(&b.id));
        for n in &mut net.nodes {
            [n.x_m, n.y_m] = back([n.x_m, n.y_m], frame.south);
        }
        for e in &mut net.edges {
            e.polyline.iter_mut().for_each(|p| *p = back(*p, frame.south));
        }
        let at: HashMap<&str, P> = net.nodes.iter().map(|n| (n.id.as_str(), [n.x_m, n.y_m])).collect();
        let world: Vec<Vec<P>> = net
            .edges
            .iter()
            .map(|e| std::iter::once(at[e.from.as_str()]).chain(e.polyline.iter().copied()).chain([at[e.to.as_str()]]).collect())
            .collect();
        let lines: Vec<Vec<P>> = world.iter().map(|l| l.iter().map(|p| frame.to_map(*p)).collect()).collect();

        for e in &mut net.edges {
            if e.name.is_empty() {
                let way = &osm.ways[&net.parents[e.id.as_str()][0].way].tags;
                let kind = way["highway"].replace("_link", " ramp").replace('_', " ");
                e.name = way.get("ref").map_or_else(|| format!("Unnamed {kind}"), |r| r.split(';').next().unwrap_or(r).trim().to_string());
            }
        }
        let ix: HashMap<&str, usize> = net.edges.iter().enumerate().map(|(i, e)| (e.id.as_str(), i)).collect();
        let class_of: Vec<&str> = net.edges.iter().map(|e| net.class[e.id.as_str()].as_str()).collect();
        let ways = Ways::new(&net)?;
        let core = ways.heart();
        let reached = ways.from(core.iter().position(|c| *c).ok_or(few)?);

        let mut groups: BTreeMap<(String, usize), Vec<usize>> = BTreeMap::new();
        for (id, _) in net.boundary.iter().filter(|b| b.1) {
            let i = ix[id.as_str()];
            if ways.arrives(&reached, i) {
                let p = lines[i][lines[i].len() - 1];
                let side =
                    [p[1], frame.w - p[0], frame.h - p[1], p[0]].iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |x| x.0);
                groups.entry((net.edges[i].name.clone(), side)).or_default().push(i);
            }
        }
        let twice: Vec<&String> = groups.keys().map(|k| &k.0).collect();
        let mut exits: Vec<Exit> = groups
            .iter()
            .map(|((name, side), edges)| {
                let both = twice.iter().filter(|n| **n == name).count() > 1;
                let service = |i: &usize| {
                    let e = &net.edges[*i];
                    let lane = if matches!(class_of[*i], "motorway" | "trunk") { e.q_pcu_h_lane } else { e.q_pcu_h_lane.min(1150.0) };
                    (lane * f64::from(e.lanes)).round()
                };
                let ends: Vec<P> = edges.iter().map(|i| lines[*i][lines[*i].len() - 1]).collect();
                Exit {
                    id: String::new(),
                    name: if both { format!("{name} {}", ["north", "east", "south", "west"][*side]) } else { name.clone() },
                    edges: edges.clone(),
                    pcu_h: edges.iter().map(service).collect(),
                    at: middle(&ends),
                }
            })
            .collect();
        exits.sort_by(|a, b| b.capacity().total_cmp(&a.capacity()).then_with(|| a.name.cmp(&b.name)));
        exits.iter_mut().enumerate().for_each(|(i, x)| x.id = format!("exit-{:02}", i + 1));
        if exits.is_empty() {
            return Err(few.into());
        }

        let bars: Vec<Vec<P>> =
            (0..lines.len()).filter(|i| matches!(class_of[*i], "motorway" | "trunk")).map(|i| lines[i].clone()).collect();
        let street = |i: usize| core[i] && !class_of[i].starts_with("motorway") && !class_of[i].ends_with("_link");
        let snapper = Snapper::new(&net.edges, &lines, street, &bars);
        let edge_m = |i: usize| net.edges[i].length_m;
        let snap = |p: P, r: f64| match snapper.snap(p, r) {
            Snap::To { edge, offset_m, .. } => Some(Stop { edge, offset_m: (offset_m.min(edge_m(edge)) * 10.0).floor() / 10.0, at: p }),
            _ => None,
        };
        let sector = |p: P| {
            let third = |v: f64, of: f64| ((v / of * 3.0) as usize).min(2);
            third(p[1].max(0.0), frame.h) * 3 + third(p[0].max(0.0), frame.w)
        };

        let houses: Vec<(Vec<P>, f64)> = source
            .houses
            .iter()
            .map(|h| (ring(&h.ring), h))
            .filter(|(r, _)| r.len() > 2 && frame.holds(middle(r)))
            .map(|(r, h)| {
                let n = dwellings(h, area_m2(&r));
                (r, n)
            })
            .collect();
        let mut homes: Vec<Home> = houses
            .iter()
            .filter(|h| h.1 > 0.0)
            .filter_map(|(r, n)| {
                let stop = snap(middle(r), 180.0)?;
                Some(Home { sector: sector(stop.at), stop, dwellings: *n })
            })
            .collect();
        let on_map: f64 = houses.iter().map(|h| h.1).sum();
        let homes_left_out = on_map - homes.iter().map(|h| h.dwellings).sum::<f64>();
        let living: f64 =
            (0..lines.len()).filter(|i| street(*i) && matches!(class_of[*i], "residential" | "living_street")).map(edge_m).sum::<f64>()
                / 2.0;
        let homes_invented = (homes.len() as f64) < living / 200.0 || homes.len() < 30;
        if homes_invented {
            homes.clear();
            for i in (0..lines.len()).filter(|i| street(*i)) {
                let near_town = matches!(class_of[i], "residential" | "living_street") || (living < 3000.0 && class_of[i] != "trunk");
                let mut d = 30.0;
                while near_town && d < edge_m(i) - 10.0 {
                    let p = along(&lines[i], d);
                    if frame.holds(p) {
                        homes.push(Home { stop: Stop { edge: i, offset_m: d, at: p }, dwellings: 1.0, sector: sector(p) });
                    }
                    d += 60.0;
                }
            }
        }
        if homes.len() < 10 {
            return Err(few.into());
        }

        let (sea, sea_cols) = sea(&source, &frame, &ring);
        let fuel = fuel(&source, &frame, &ring, &houses, &sea, sea_cols, &lines, &class_of);
        let known =
            source.ignition.as_ref().and_then(|(n, p)| Some((n.clone(), frame.to_map(frame.world(LonLat { lon: p[0], lat: p[1] }).ok()?))));
        let (ignition_name, ignition) = known.unwrap_or_else(|| ("Ignition".into(), start(&fuel, &homes, &frame, None)));
        let second = start(&fuel, &homes, &frame, Some(ignition));
        let total: f64 = homes.iter().map(|h| h.dwellings).sum();
        let town = homes.iter().fold([0.0, 0.0], |a, h| {
            let k = h.dwellings / total;
            [a[0] + h.stop.at[0] * k, a[1] + h.stop.at[1] * k]
        });
        let wind_from = eighth(town, ignition);

        let sites = |kind: SiteKind| -> Vec<Site> {
            let of = source.spots.iter().filter(|s| s.kind == kind && !s.name.is_empty());
            of.filter_map(|s| {
                let at = frame.read(s.at).filter(|p| frame.holds(*p))?;
                Some(Site { name: s.name.clone(), stop: snap(at, 400.0)?, mapped: true })
            })
            .collect()
        };
        let stand_in = |name: &str, near: P| -> Site {
            let h = homes.iter().min_by(|a, b| dist(a.stop.at, near).total_cmp(&dist(b.stop.at, near))).expect("there are homes");
            Site { name: name.into(), stop: h.stop.clone(), mapped: false }
        };
        let toward = |f: f64| [ignition[0] + (town[0] - ignition[0]) * f, ignition[1] + (town[1] - ignition[1]) * f];
        let nearest = |mut v: Vec<Site>, p: P| {
            v.sort_by(|a, b| dist(a.stop.at, p).total_cmp(&dist(b.stop.at, p)));
            v
        };

        let mut care = nearest(sites(SiteKind::Care), ignition);
        care.truncate(3);
        for (i, f) in [(0, 0.55), (1, 0.8), (2, 1.05)] {
            if care.len() <= i {
                care.push(stand_in(&format!("Example care home {}", i + 1), toward(f)));
            }
        }
        let mut schools = nearest(sites(SiteKind::School), ignition);
        schools.truncate(MAX_SCHOOLS);
        if schools.is_empty() {
            schools.push(stand_in("Example school", toward(0.9)));
        }
        // central but not next to the fire
        let safe = |p: P| dist(p, ignition) >= SAFE_M;
        let mut halls = nearest(sites(SiteKind::Shelter), town);
        let shelter = match halls.iter().position(|x| safe(x.stop.at)) {
            Some(i) => halls.swap_remove(i),
            None => halls.pop().unwrap_or_else(|| {
                let d = dist(ignition, town).max(1.0);
                stand_in("Example shelter", toward((SAFE_M / d).max(1.2)))
            }),
        };
        let depot =
            nearest(sites(SiteKind::FireStation), toward(1.4)).first().cloned().unwrap_or_else(|| stand_in("Example depot", toward(1.4)));
        let park =
            nearest(sites(SiteKind::Park), toward(0.6)).first().cloned().unwrap_or_else(|| stand_in("Example staging area", toward(0.6)));
        // buses end near one of the larger ways out
        // take the one closest to the homes that is still safely away from the fire
        let mut out: Vec<P> = exits.iter().take(6).map(|x| x.at).collect();
        out.sort_by(|a, b| dist(*a, town).total_cmp(&dist(*b, town)));
        let end = out.iter().copied().find(|p| safe(*p)).unwrap_or(out[out.len() - 1]);
        let centre = Site { name: "Evacuation centre".into(), ..stand_in("", end) };

        let through = through(&net, &ix, &ways, &exits, &lines, &class_of);
        Ok(Self {
            source,
            frame,
            net,
            lines,
            homes,
            homes_left_out,
            homes_invented,
            exits,
            through,
            schools,
            care,
            shelter,
            centre,
            depot,
            park,
            fuel,
            ignition,
            ignition_name,
            second,
            wind_from,
            sea,
            sea_cols,
            houses,
        })
    }

    pub fn name(&self) -> &str {
        &self.source.hit.name
    }
    pub fn dwellings(&self) -> f64 {
        self.homes.iter().map(|h| h.dwellings).sum()
    }
    pub fn nearest_street(&self, p: P) -> Stop {
        let h = self.homes.iter().min_by(|a, b| dist(a.stop.at, p).total_cmp(&dist(b.stop.at, p))).expect("there are homes");
        Stop { at: p, ..h.stop.clone() }
    }
    pub fn sector(&self, p: P) -> usize {
        let third = |v: f64, of: f64| ((v / of * 3.0) as usize).min(2);
        third(p[1].max(0.0), self.frame.h) * 3 + third(p[0].max(0.0), self.frame.w)
    }
}

/// the point d metres along a line
fn along(line: &[P], mut d: f64) -> P {
    for w in line.windows(2) {
        let l = dist(w[0], w[1]);
        if d <= l && l > 0.0 {
            return [w[0][0] + (w[1][0] - w[0][0]) * d / l, w[0][1] + (w[1][1] - w[0][1]) * d / l];
        }
        d -= l;
    }
    line[line.len() - 1]
}

/// sea by the side of the nearest coastline
/// openstreetmap draws it with water on the right
fn sea(s: &Source, f: &Frame, ring: &dyn Fn(&[L]) -> Vec<P>) -> (Vec<bool>, usize) {
    let (cols, rows) = ((f.w / SEA_M).ceil() as usize, (f.h / SEA_M).ceil() as usize);
    let coast: Vec<[P; 2]> = s
        .ways
        .iter()
        .filter(|w| w.kind == LineKind::Coast)
        .flat_map(|w| ring(&w.line).windows(2).map(|x| [x[0], x[1]]).collect::<Vec<_>>())
        .collect();
    if coast.is_empty() {
        return (vec![false; cols * rows], cols);
    }

    let wet = |p: P| {
        let mut best = (f64::INFINITY, 0.0, 0.0);
        for [a, b] in &coast {
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let l2 = dx * dx + dy * dy;
            if l2 == 0.0 {
                continue;
            }
            let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0);
            let d = dist(p, [a[0] + t * dx, a[1] + t * dy]);
            // y points down so a positive product is on the right
            let side = (dx * (p[1] - a[1]) - dy * (p[0] - a[0])) / l2.sqrt();
            if d < best.0 - 1e-6 || (d < best.0 + 1e-6 && side.abs() > best.1) {
                best = (d, side.abs(), side);
            }
        }
        best.2 > 0.0
    };
    ((0..cols * rows).map(|i| wet([((i % cols) as f64 + 0.5) * SEA_M, ((i / cols) as f64 + 0.5) * SEA_M])).collect(), cols)
}

#[allow(clippy::too_many_arguments)]
fn fuel(
    s: &Source,
    f: &Frame,
    ring: &dyn Fn(&[L]) -> Vec<P>,
    houses: &[(Vec<P>, f64)],
    sea: &[bool],
    sea_cols: usize,
    lines: &[Vec<P>],
    class: &[&str],
) -> Fuel {
    let (cols, rows) = ((f.w / CELL_M).ceil() as usize, (f.h / CELL_M).ceil() as usize);
    let cell = |p: P| f.holds(p).then(|| (p[1] / CELL_M) as usize * cols + (p[0] / CELL_M) as usize).filter(|c| *c < cols * rows);
    let mut rate = vec![0.9_f64; cols * rows];
    let mut areas: Vec<&Area> = s.areas.iter().collect();
    areas.sort_by_key(|a| a.kind);
    for a in areas {
        let v = match a.kind {
            Cover::Town => 0.4,
            Cover::Farm => 0.6,
            Cover::Park => 0.35,
            Cover::Grass => 1.2,
            Cover::Scrub => 1.3,
            Cover::Wood => 0.9,
            Cover::Bare | Cover::Water => 0.0,
        };
        let rings: Vec<Vec<P>> = a.rings.iter().map(|r| ring(r)).collect();
        cells_inside(&rings, CELL_M, cols, rows, |x, y| rate[y * cols + x] = v);
    }
    for (r, _) in houses {
        if let Some(c) = cell(middle(r)) {
            rate[c] = rate[c].min(0.35);
        }
    }
    for l in lines.iter().zip(class).filter(|x| *x.1 == "motorway").map(|x| x.0) {
        let length: f64 = l.windows(2).map(|w| dist(w[0], w[1])).sum();
        for i in 0..(length / 25.0) as usize {
            if let Some(c) = cell(along(l, i as f64 * 25.0)) {
                rate[c] = rate[c].min(0.15);
            }
        }
    }
    let mut elevation_m = vec![0.0; cols * rows];
    for (i, (r, e)) in rate.iter_mut().zip(&mut elevation_m).enumerate() {
        let p = [((i % cols) as f64 + 0.5) * CELL_M, ((i / cols) as f64 + 0.5) * CELL_M];
        if sea.get((p[1] / SEA_M) as usize * sea_cols + ((p[0] / SEA_M) as usize).min(sea_cols - 1)) == Some(&true) {
            *r = 0.0;
        }
        let (x, y) = ((p[0] / RELIEF_M) as usize, (p[1] / RELIEF_M) as usize);
        *e = f64::from(s.relief.dm[y.min(s.relief.rows - 1) * s.relief.cols + x.min(s.relief.cols - 1)]) / 10.0;
    }
    Fuel { cols, rows, rate, elevation_m }
}

/// where the example fire starts
/// open country with many homes within a few kilometres but not among them
fn start(fuel: &Fuel, homes: &[Home], f: &Frame, not_near: Option<P>) -> P {
    const K: usize = 5;
    let (w, h) = (fuel.cols / K, fuel.rows / K);
    let side = K as f64 * CELL_M;
    let mut people = vec![0.0; w * h];
    for home in homes {
        let (x, y) = ((home.stop.at[0] / side) as usize, (home.stop.at[1] / side) as usize);
        if x < w && y < h {
            people[y * w + x] += home.dwellings;
        }
    }
    let mut best = (f64::NEG_INFINITY, [f.w / 2.0, f.h * 0.06]);
    for y in 0..h {
        for x in 0..w {
            let p = [(x as f64 + 0.5) * side, (y as f64 + 0.5) * side];
            if p[0] < f.w * 0.06 || p[0] > f.w * 0.94 || p[1] < f.h * 0.06 || p[1] > f.h * 0.94 {
                continue;
            }
            if not_near.is_some_and(|q| dist(p, q) < 1500.0) {
                continue;
            }
            let cell = (y * K + K / 2) * fuel.cols + x * K + K / 2;
            if fuel.rate[cell] <= 0.0 {
                continue;
            }
            let (mut wild, mut n, mut close, mut around) = (0.0, 0.0, 0.0, 0.0);
            for v in 0..h {
                for u in 0..w {
                    let d = (u as f64 - x as f64).hypot(v as f64 - y as f64) * side;
                    if d <= 600.0 {
                        wild += f64::from(u8::from(fuel.rate[(v * K + K / 2) * fuel.cols + u * K + K / 2] >= 0.6));
                        n += 1.0;
                    }
                    if d <= 500.0 {
                        close += people[v * w + u];
                    } else if d <= 3000.0 {
                        around += people[v * w + u] * (1.0 - d / 3500.0);
                    }
                }
            }
            let score = (wild / n) * (1.0 + around).ln() - 0.35 * (1.0 + close).ln();
            if score > best.0 {
                best = (score, p);
            }
        }
    }
    best.1
}

fn through(
    net: &Built,
    ix: &HashMap<&str, usize>,
    ways: &Ways,
    exits: &[Exit],
    lines: &[Vec<P>],
    class: &[&str],
) -> Vec<(usize, usize, f64)> {
    let mut entries: Vec<usize> = net.boundary.iter().filter(|b| !b.1).map(|b| ix[b.0.as_str()]).collect();
    let size = |i: usize| net.edges[i].q_pcu_h_lane * f64::from(net.edges[i].lanes);
    entries.sort_by(|a, b| size(*b).total_cmp(&size(*a)).then(a.cmp(b)));
    let mut out = vec![];
    let mut used = BTreeSet::new();
    for e in entries {
        if out.len() == 4 || !used.insert(net.edges[e].name.clone() + &(lines[e][0][0] as i64 / 500).to_string()) {
            continue;
        }
        let seen = ways.from(e);
        let fast = |i: usize| class[i] == "motorway";
        let to = exits.iter().enumerate().take(12);
        let to = to.filter(|(_, x)| ways.arrives(&seen, x.edges[0]) && x.edges[0] != e && (!fast(e) || fast(x.edges[0])));
        let best = to.max_by(|a, b| {
            let far = |x: &Exit| dist(x.at, lines[e][0]) * if x.name.starts_with(&net.edges[e].name) { 1.5 } else { 1.0 };
            (far(a.1) * a.1.capacity().sqrt()).total_cmp(&(far(b.1) * b.1.capacity().sqrt()))
        });
        if let Some((k, _)) = best {
            out.push((e, k, if class[e] == "motorway" { 900.0 } else { 160.0 }));
        }
    }
    out
}

/// everything the page draws in map metres
/// long lists are flattened to keep the message small
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Picture {
    pub w: f64,
    pub h: f64,
    pub areas: Vec<(Cover, Vec<Vec<i32>>)>,
    pub ways: Vec<(LineKind, Vec<i32>)>,
    /// outlines in decimetres
    pub houses: Vec<Vec<i32>>,
    /// class and name and line of every street once per street and not per direction
    pub roads: Vec<(String, String, Vec<i32>)>,
    pub labels: Vec<(String, String, [i32; 2])>,
    pub relief_m: f64,
    pub relief_cols: usize,
    /// heights in decimetres
    pub relief: Vec<i32>,
    pub sea_m: f64,
    pub sea_cols: usize,
    pub sea: Vec<u32>,
}
impl Place {
    pub fn picture(&self) -> Picture {
        let f = &self.frame;
        let flat = |l: &[P], k: f64| l.iter().flat_map(|p| p.map(|v| (v * k).round() as i32)).collect::<Vec<i32>>();
        let read = |r: &[L]| flat(&r.iter().filter_map(|p| f.read(*p)).collect::<Vec<_>>(), 1.0);
        let mut areas: Vec<_> = self.source.areas.iter().map(|a| (a.kind, a.rings.iter().map(|r| read(r)).collect())).collect();
        areas.sort_by_key(|a: &(Cover, Vec<Vec<i32>>)| a.0);
        let mut seen = HashSet::new();
        let roads = self
            .net
            .edges
            .iter()
            .zip(&self.lines)
            .filter(|(e, _)| {
                let id = e.id.as_str();
                seen.insert(id[..id.len() - 1].to_string())
            })
            .map(|(e, l)| (self.net.class[e.id.as_str()].clone(), e.name.clone(), flat(l, 1.0)))
            .collect();
        let mut sea = vec![0u32];
        let mut wet = false;
        for c in &self.sea {
            if *c != wet {
                wet = *c;
                sea.push(0);
            }
            *sea.last_mut().expect("starts with one run") += 1;
        }
        let label = |l: &Label| Some((l.kind.clone(), l.name.clone(), f.read(l.at).filter(|p| f.holds(*p))?.map(|v| v as i32)));

        Picture {
            w: f.w,
            h: f.h,
            areas,
            ways: self.source.ways.iter().map(|w| (w.kind, read(&w.line))).collect(),
            houses: self.houses.iter().map(|h| flat(&h.0, 10.0)).collect(),
            roads,
            labels: self.source.labels.iter().filter_map(label).collect(),
            relief_m: RELIEF_M,
            relief_cols: self.source.relief.cols,
            relief: self.source.relief.dm.clone(),
            sea_m: SEA_M,
            sea_cols: self.sea_cols,
            sea,
        }
    }
}

/// where downloads are kept while None keeps them in memory only
static FOLDER: Mutex<Option<PathBuf>> = Mutex::new(None);
static READY: Mutex<Vec<Arc<Place>>> = Mutex::new(vec![]);

pub fn keep_in(folder: PathBuf) {
    *FOLDER.lock().unwrap_or_else(|e| e.into_inner()) = Some(folder);
}
fn folder() -> Option<PathBuf> {
    FOLDER.lock().unwrap_or_else(|e| e.into_inner()).clone()
}
/// ids come from the page so they must not lead out of the folder
fn file(id: &str) -> Option<PathBuf> {
    let plain = !id.is_empty() && id.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c)) && !id.contains("..");
    folder().filter(|_| plain).map(|d| d.join(format!("{id}.json.gz")))
}

pub fn open(id: &str) -> Result<Arc<Place>, String> {
    let ready = || READY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = ready().iter().find(|p| p.source.id == id) {
        return Ok(p.clone());
    }
    let source = if let Some(bytes) = shipped(id) {
        Source::unpack(bytes)?
    } else {
        let gone = || "This place is not on this Mac any more. Search for it again.".to_string();
        Source::unpack(&std::fs::read(file(id).ok_or_else(gone)?).map_err(|_| gone())?)?
    };
    keep(Place::new(source)?)
}
fn keep(p: Place) -> Result<Arc<Place>, String> {
    let p = Arc::new(p);
    let mut ready = READY.lock().unwrap_or_else(|e| e.into_inner());
    ready.retain(|q| q.source.id != p.source.id);
    ready.push(p.clone());
    if ready.len() > 4 {
        ready.remove(0);
    }
    Ok(p)
}
pub fn add(hit: &Hit, width_km: f64, today: &str) -> Result<Arc<Place>, String> {
    if !WIDTHS_KM.contains(&width_km) {
        return Err("Choose one of the listed area sizes.".into());
    }
    let source = Source::fetch(hit, width_km, today)?;
    say("Building the street network");
    let bytes = source.pack()?;
    let p = keep(Place::new(source)?)?;
    if let Some(path) = file(&p.source.id) {
        let write = || {
            std::fs::create_dir_all(path.parent().expect("inside a folder"))?;
            // a half-written file must never look like a map
            let part = path.with_extension("part");
            std::fs::write(&part, &bytes)?;
            std::fs::rename(&part, &path)
        };
        write().map_err(|e: std::io::Error| format!("The map could not be saved: {e}"))?;
    }
    Ok(p)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub width_km: f64,
    pub fetched: String,
}
impl Saved {
    pub fn of(s: &Source) -> Self {
        let (name, detail) = (s.hit.name.clone(), s.hit.detail.clone());
        Self { id: s.id.clone(), name, detail, width_km: s.width_km, fetched: s.fetched.clone() }
    }
}
pub fn bundled() -> Vec<Saved> {
    serde_json::from_str(INDEX).expect("the index is written by examples/place.rs")
}
/// the maps that ship with the app and then the downloaded ones by name
pub fn saved() -> Vec<Saved> {
    let one = |s: Source| Saved::of(&s);
    // reading a map takes a moment so each file is read once
    static SEEN: Mutex<Vec<(PathBuf, std::time::SystemTime, Saved)>> = Mutex::new(vec![]);
    let mut out = bundled();
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let files = folder().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten();
    let mut rest: Vec<Saved> = files
        .filter(|f| f.path().extension().is_some_and(|x| x == "gz"))
        .filter_map(|f| {
            let (path, changed) = (f.path(), f.metadata().ok()?.modified().ok()?);
            if let Some(x) = seen.iter().find(|x| x.0 == path && x.1 == changed) {
                // same path and same date so no need to unpack it again
                return Some(x.2.clone());
            }
            let s = Source::unpack(&std::fs::read(&path).ok()?).ok().map(one)?;
            seen.retain(|x| x.0 != path);
            seen.push((path, changed, s.clone()));
            Some(s)
        })
        .collect();
    rest.sort_by(|a, b| a.name.cmp(&b.name).then(a.width_km.total_cmp(&b.width_km)));
    out.extend(rest);
    out
}
pub fn forget(id: &str) -> Result<(), String> {
    let path = file(id).filter(|_| shipped(id).is_none()).ok_or("This place cannot be removed.")?;
    READY.lock().unwrap_or_else(|e| e.into_inner()).retain(|p| p.source.id != id);
    std::fs::remove_file(path).map_err(|e| format!("The map could not be removed: {e}"))
}

/// rename a source and give it a known ignition
/// used to make the bundled places
pub fn as_bundled(mut s: Source, id: &str, name: &str, at: P) -> Source {
    s.id = id.into();
    s.ignition = Some((name.into(), at));
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn southern_coordinates_are_ordinary_utm() {
        // sydney opera house in utm zone 56 south
        // about 334900 m east and 6252300 m north
        let (f, b) = Frame::around(-33.8568, 151.2153, 8000.0).unwrap();
        assert_eq!(f.crs(), "EPSG:32756");
        let q = f.world(LonLat { lon: 151.2153, lat: -33.8568 }).unwrap();
        assert!((q[0] - 334_900.0).abs() < 150.0 && (q[1] - 6_252_300.0).abs() < 150.0, "{q:?}");
        for (lon, lat) in [(b[0], b[1]), (b[2], b[3]), (151.2153, -33.8568)] {
            let r = f.lon_lat(f.to_map(f.world(LonLat { lon, lat }).unwrap()));
            assert!((r[0] - lon).abs() < 1e-8 && (r[1] - lat).abs() < 1e-8);
        }
        let map = |lon, lat| f.to_map(f.world(LonLat { lon, lat }).unwrap());
        assert!(map(151.22, -33.85)[0] > map(151.21, -33.85)[0]);
        assert!(map(151.22, -33.85)[1] < map(151.22, -33.86)[1]);
    }

    /// a village the map knows only by its streets
    /// a 9 x 9 grid of 200 m blocks with one road out to each side and a coast in the east
    fn village(lat: f64, lon: f64) -> Source {
        let (dy, dx) = (200.0 / 111_200.0, 200.0 / (111_320.0 * lat.to_radians().cos()));
        let id = |x: i64, y: i64| 1000 + y * 100 + x;
        let mut el = vec![];
        for y in -20..=20i64 {
            for x in -20..=20i64 {
                if (x.abs() <= 4 && y.abs() <= 4) || x == 0 || y == 0 {
                    el.push(json!({"type":"node","id":id(x + 20, y + 20),"lat":lat + y as f64 * dy,"lon":lon + x as f64 * dx}));
                }
            }
        }
        for k in -4..=4i64 {
            let end = if k == 0 { 20 } else { 4 };
            let class = if k == 0 { "tertiary" } else { "residential" };
            let row: Vec<i64> = (-end..=end).map(|x| id(x + 20, k + 20)).collect();
            let column: Vec<i64> = (-end..=end).map(|y| id(k + 20, y + 20)).collect();
            el.push(json!({"type":"way","id":100 + k,"nodes":row,"tags":{"highway":class,"name":format!("Row {k}")}}));
            el.push(json!({"type":"way","id":200 + k,"nodes":column,"tags":{"highway":class,"name":format!("Column {k}")}}));
        }
        let hit = Hit { name: "Village".into(), detail: String::new(), lat, lon, country: "au".into() };
        let mut s = Source {
            format: FORMAT,
            id: format!("village_{lat}"),
            hit,
            width_km: 5.0,
            fetched: "2025-01-01".into(),
            ignition: None,
            roads: json!({ "elements": el }),
            areas: vec![],
            ways: vec![],
            houses: vec![],
            spots: vec![],
            labels: vec![],
            relief: Relief { cols: 201, rows: 126, dm: vec![0; 201 * 126] },
        };
        // drawn from south to north the water lies on the right and so to the east
        let coast = |y: f64| json!({"lat": lat + y * dy, "lon": lon + 9.0 * dx});
        s.read(&[
            json!({"type":"way","id":1,"geometry":[coast(-20.0), coast(0.0), coast(20.0)],"tags":{"natural":"coastline"}}),
            json!({"type":"way","id":2,"center":{"lat":lat,"lon":lon},"tags":{"amenity":"school","name":"Village School"}}),
        ]);
        s
    }

    #[test]
    fn a_place_with_nothing_but_streets_still_works_on_both_hemispheres() {
        for lat in [38.0, -38.0] {
            let p = Place::new(village(lat, 145.0)).unwrap();
            assert_eq!(p.exits.len(), 4, "{:?}", p.exits);
            let at = |name: &str| p.exits.iter().find(|x| x.name == name).unwrap_or_else(|| panic!("{name}: {:?}", p.exits)).at;
            assert!(at("Column 0 north")[1] < 100.0 && at("Column 0 south")[1] > p.frame.h - 100.0);
            assert!(at("Row 0 east")[0] > p.frame.w - 100.0 && at("Row 0 west")[0] < 100.0);
            assert!(p.homes.len() > 100);
            assert!(p.care.iter().all(|c| !c.mapped) && p.schools[0].mapped && !p.shelter.mapped);
            // water in the east and nothing starts to burn there
            let cell = |x: f64| p.fuel.rate[(p.fuel.rows / 2) * p.fuel.cols + (x / CELL_M) as usize];
            assert!(cell(p.frame.w - 200.0) == 0.0 && cell(300.0) > 0.0);
            assert!(p.ignition[0] < p.frame.w / 2.0 + 1800.0);
            let s = crate::town::Settings::of(&p);
            let id = p.source.id.clone();
            keep(p).unwrap();
            let engine = crate::engine();
            let l = crate::studio::load(&engine, &s).unwrap();
            assert_eq!(s.place, id);
            assert!(l.counts.cars > 100);
            assert!(town_fire(&s) > 0);
        }
    }
    fn town_fire(s: &crate::town::Settings) -> usize {
        crate::town::fire(s).unwrap().last().unwrap().rings.len()
    }

    #[test]
    fn empty_country_is_refused_in_words() {
        let mut s = village(10.0, 20.0);
        s.roads = json!({ "elements": [] });
        assert!(Place::new(s).err().unwrap().contains("not enough streets"));
        assert!(Frame::around(89.0, 0.0, 5000.0).is_err());
    }

    #[test]
    fn saved_places_come_back_and_damage_is_noticed() {
        let s = village(45.0, 7.0);
        let bytes = s.pack().unwrap();
        assert_eq!(serde_json::to_value(Source::unpack(&bytes).unwrap()).unwrap(), serde_json::to_value(&s).unwrap());
        assert!(Source::unpack(&bytes[..bytes.len() / 2]).unwrap_err().contains("damaged"));
        assert!(open("../secret").is_err() && BUNDLED.iter().all(|b| forget(b.0).is_err()));
    }

    #[test]
    fn the_index_describes_the_maps_that_ship_with_the_app() {
        let real: Vec<Saved> = BUNDLED.iter().map(|b| Saved::of(&Source::unpack(b.1).unwrap())).collect();
        assert_eq!(bundled(), real);
        assert!(BUNDLED.iter().zip(&real).all(|(b, s)| b.0 == s.id && s.detail.ends_with("County, California, United States")));
        assert_eq!(real[0].id, HOME);
    }

    #[test]
    fn multipolygon_pieces_join_in_any_direction() {
        let (a, b) = (vec![[0, 0], [1, 0], [1, 1]], vec![[0, 0], [0, 1], [1, 1]]);
        let r = joined(vec![a, b, vec![[5, 5], [6, 6]]]);
        assert_eq!((r.len(), r[0].len()), (1, 5));
    }
}
