//! measurement windows: the last metres of a directed approach to a named junction

use crate::network::Built;
use lco_core::{LcoError, Result};
use lco_export::Designation;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

pub const MIN_PROXY_M: f64 = 150.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Piece {
    pub edge: String,
    pub from_m: f64,
    pub to_m: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Approach {
    pub designation: Designation,
    pub length_m: f64,
    pub reason: String,
    pub pieces: Vec<Piece>,
}
impl Approach {
    fn none(reason: impl Into<String>) -> Self {
        Self { designation: Designation::Unmatched, length_m: 0.0, reason: reason.into(), pieces: vec![] }
    }
}

pub fn plain_name(s: &str) -> String {
    let long = [
        ("blvd", "boulevard"),
        ("bl", "boulevard"),
        ("av", "avenue"),
        ("rd", "road"),
        ("ave", "avenue"),
        ("dr", "drive"),
        ("st", "street"),
        ("hwy", "highway"),
    ];
    let words: Vec<String> = s
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| long.iter().find(|l| l.0 == w).map_or(w, |l| l.1).to_string())
        .collect();
    let from = usize::from(words.len() > 2 && matches!(words[0].as_str(), "west" | "east" | "north" | "south" | "w" | "e" | "n" | "s"));
    words[from..].join(" ")
}

/// compass direction of travel as posted on the road
/// given in degrees from east
fn heading(direction: &str) -> Option<f64> {
    Some(match direction {
        "EB" => 0.0,
        "NB" => 90.0,
        "WB" => 180.0,
        "SB" => 270.0,
        _ => return None,
    })
}

pub struct Locator<'a> {
    net: &'a Built,
    at: HashMap<&'a str, [f64; 2]>,
    ix: HashMap<&'a str, usize>,
    into: BTreeMap<&'a str, Vec<usize>>,
    out: BTreeMap<&'a str, Vec<usize>>,
}

impl<'a> Locator<'a> {
    pub fn new(net: &'a Built) -> Self {
        let mut into: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        let mut out: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (i, e) in net.edges.iter().enumerate() {
            into.entry(e.to.as_str()).or_default().push(i);
            out.entry(e.from.as_str()).or_default().push(i);
        }
        Self {
            net,
            at: net.nodes.iter().map(|n| (n.id.as_str(), [n.x_m, n.y_m])).collect(),
            ix: net.edges.iter().enumerate().map(|(i, e)| (e.id.as_str(), i)).collect(),
            into,
            out,
        }
    }
    fn is_ramp(&self, e: usize) -> bool {
        self.net.class[self.net.edges[e].id.as_str()].ends_with("_link")
    }
    fn chord(&self, e: usize) -> f64 {
        let x = &self.net.edges[e];
        let (a, b) = (self.at[x.from.as_str()], self.at[x.to.as_str()]);
        (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees().rem_euclid(360.0)
    }
    pub fn junctions(&self, road: &str, cross: &str) -> Vec<&'a str> {
        let (r, c) = (plain_name(road), plain_name(cross));
        let has = |n: &str, want: &str| {
            let near = self.into.get(n).into_iter().chain(self.out.get(n)).flatten();
            near.into_iter().any(|e| plain_name(&self.net.edges[*e].name) == want)
        };
        self.at.keys().copied().filter(|n| has(n, &r) && has(n, &c)).collect()
    }

    /// the approach to cross on road in the posted direction
    /// walked upstream for want_m
    pub fn approach(&self, road: &str, cross: &str, direction: &str, want_m: f64) -> Approach {
        let r = plain_name(road);
        let Some(h) = heading(direction) else { return Approach::none(format!("unknown direction {direction:?}")) };
        let nodes = self.junctions(road, cross);
        if nodes.is_empty() {
            return Approach::none(format!("{road} and {cross} do not meet in the network"));
        }
        let mut ends: Vec<usize> = nodes
            .iter()
            .flat_map(|n| self.into.get(n).into_iter().flatten().copied())
            .filter(|e| {
                let x = &self.net.edges[*e];
                let turn = (self.chord(*e) - h + 540.0).rem_euclid(360.0) - 180.0;
                plain_name(&x.name) == r && !self.is_ramp(*e) && !nodes.contains(&x.from.as_str()) && turn.abs() < 90.0
            })
            .collect();
        ends.sort_unstable();
        ends.dedup();
        match ends.as_slice() {
            [] => Approach::none(format!("no {direction} approach of {road} at {cross}")),
            [one] => self.walk(*one, want_m),
            many => Approach::none(format!("{} possible {direction} approaches of {road} at {cross}", many.len())),
        }
    }

    fn walk(&self, last: usize, want_m: f64) -> Approach {
        let name = plain_name(&self.net.edges[last].name);
        let mut pieces = vec![];
        let (mut left, mut e) = (want_m, last);
        let mut stop = "target length reached";
        loop {
            let x = &self.net.edges[e];
            let take = left.min(x.length_m);
            pieces.push(Piece { edge: x.id.0.clone(), from_m: x.length_m - take, to_m: x.length_m });
            left -= take;
            if left <= 1e-6 {
                break;
            }
            let before: Vec<usize> = self
                .into
                .get(x.from.as_str())
                .into_iter()
                .flatten()
                .copied()
                .filter(|p| {
                    let y = &self.net.edges[*p];
                    y.from != x.to && !self.is_ramp(*p) && plain_name(&y.name) == name
                })
                .collect();
            match before.as_slice() {
                [p] if !pieces.iter().any(|q| q.edge == self.net.edges[*p].id.0) => e = *p,
                [] | [_] => {
                    stop = "clipped: the road starts here";
                    break;
                }
                _ => {
                    stop = "clipped: more than one carriageway leads here";
                    break;
                }
            }
        }

        pieces.reverse();
        proxy(want_m - left, stop, pieces)
    }

    /// pieces for a stated chain of osm nodes from skip_m after its start
    /// fails unless every hop is a legal movement in that direction
    pub fn along(&self, nodes: &[i64], skip_m: f64) -> Result<Approach> {
        let mut hop: HashMap<(i64, i64), (usize, f64, f64)> = HashMap::new();
        for (id, parents) in &self.net.parents {
            for p in parents {
                for k in 1..p.nodes.len() {
                    hop.insert((p.nodes[k - 1], p.nodes[k]), (self.ix[id.as_str()], p.at_m[k - 1], p.at_m[k]));
                }
            }
        }

        let mut pieces: Vec<Piece> = vec![];
        let (mut driven, mut last) = (0.0, None::<usize>);
        for w in nodes.windows(2) {
            let &(e, from, to) =
                hop.get(&(w[0], w[1])).ok_or_else(|| LcoError::invalid(format!("no legal drive from OSM node {} to {}", w[0], w[1])))?;
            if last.is_some_and(|l| l != e && self.net.edges[l].to != self.net.edges[e].from) {
                return Err(LcoError::invalid(format!("route breaks at OSM node {}", w[0])));
            }
            last = Some(e);
            let len = to - from;
            let start = from + (skip_m - driven).clamp(0.0, len);
            driven += len;
            if to - start < 1e-9 {
                continue;
            }
            let id = &self.net.edges[e].id.0;
            match pieces.last_mut().filter(|p| p.edge == *id) {
                Some(p) => p.to_m = to,
                None => pieces.push(Piece { edge: id.clone(), from_m: start, to_m: to }),
            }
        }
        let length = pieces.iter().map(|p| p.to_m - p.from_m).sum();
        Ok(proxy(length, "stated node chain", pieces))
    }
}

/// a window without licensed geometry can never be more than a proxy
pub fn proxy(length_m: f64, how: &str, pieces: Vec<Piece>) -> Approach {
    // half a metre of slack because osm and utm lengths differ by up to 0.04%
    if length_m < MIN_PROXY_M - 0.5 {
        return Approach::none(format!("only {length_m:.0} m available, {MIN_PROXY_M:.0} m needed ({how})"));
    }
    Approach { designation: Designation::Proxy, length_m, reason: how.into(), pieces }
}
