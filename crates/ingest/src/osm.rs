//! openstreetmap extract in overpass json

use lco_core::geo::LonLat;
use lco_core::{LcoError, Result};
use serde::Deserialize;
use std::collections::BTreeMap;

pub type Tags = BTreeMap<String, String>;

#[derive(Debug, Clone, PartialEq)]
pub struct OsmNode {
    pub at: LonLat,
    pub tags: Tags,
}
#[derive(Debug, Clone, PartialEq)]
pub struct OsmWay {
    pub nodes: Vec<i64>,
    pub tags: Tags,
}
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Member {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "ref")]
    pub id: i64,
    #[serde(default)]
    pub role: String,
}
#[derive(Debug, Clone, PartialEq)]
pub struct OsmRelation {
    pub members: Vec<Member>,
    pub tags: Tags,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Osm {
    pub nodes: BTreeMap<i64, OsmNode>,
    pub ways: BTreeMap<i64, OsmWay>,
    pub relations: BTreeMap<i64, OsmRelation>,
    pub repeated: usize,
}

#[derive(Deserialize)]
struct Doc {
    elements: Vec<Element>,
    /// run-time errors land here while the http status is still 200
    remark: Option<String>,
}
#[derive(Deserialize)]
struct Element {
    #[serde(rename = "type")]
    kind: String,
    id: i64,
    lat: Option<f64>,
    lon: Option<f64>,
    #[serde(default)]
    nodes: Vec<i64>,
    #[serde(default)]
    members: Vec<Member>,
    #[serde(default)]
    tags: Tags,
}

impl Osm {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let doc: Doc = serde_json::from_slice(bytes).map_err(|e| LcoError::corrupt(format!("OSM extract: {e}")))?;
        if let Some(r) = doc.remark {
            return Err(LcoError::corrupt(format!("OSM extract is incomplete: {r}")));
        }
        let mut o = Self::default();
        for e in doc.elements {
            let id = e.id;
            let again = |same: bool| {
                if same { Ok(1) } else { Err(LcoError::corrupt(format!("OSM element {id} appears twice with different content"))) }
            };
            o.repeated += match e.kind.as_str() {
                "node" => {
                    let (Some(lon), Some(lat)) = (e.lon, e.lat) else {
                        return Err(LcoError::corrupt(format!("OSM node {id} has no position")));
                    };
                    let n = OsmNode { at: LonLat { lon, lat }, tags: e.tags };
                    let old = o.nodes.insert(id, n);
                    old.map_or(Ok(0), |x| again(x == o.nodes[&id]))?
                }
                "way" => {
                    let old = o.ways.insert(id, OsmWay { nodes: e.nodes, tags: e.tags });
                    old.map_or(Ok(0), |x| again(x == o.ways[&id]))?
                }
                "relation" => {
                    let old = o.relations.insert(id, OsmRelation { members: e.members, tags: e.tags });
                    old.map_or(Ok(0), |x| again(x == o.relations[&id]))?
                }
                _ => 0,
            };
        }

        for (id, w) in &o.ways {
            if let Some(n) = w.nodes.iter().find(|n| !o.nodes.contains_key(n)) {
                return Err(LcoError::corrupt(format!("OSM way {id} refers to node {n}, which is not in the extract")));
            }
        }
        Ok(o)
    }
}
