//! geometry and fire observations that never change during a run

use crate::api::*;
use crate::error::{EngineError, EngineResult};
use lco_core::ErrorCode;
use lco_core::geo::Utm;
use lco_core::hash::sha256_hex;
use lco_core::scenario::HazardKind;
use lco_sim::Model;
use lco_sim::model::edge_line;
use std::collections::HashMap;

pub fn geometry_id(m: &Model) -> GeometryId {
    let sc = &m.sc;
    let bytes = serde_json::to_vec(&(&sc.run.crs, &sc.node, &sc.edge, &sc.building, &sc.zone, &sc.portal));
    sha256_hex(&bytes.expect("scenario serialises"))[..16].to_string()
}

fn projector(crs: &str, c: Coordinates) -> EngineResult<impl Fn([f64; 2]) -> [f64; 2]> {
    let utm = match c {
        Coordinates::Metres => None,
        Coordinates::LonLat => Some(
            Utm::from_crs(crs)
                .ok_or_else(|| EngineError::new(ErrorCode::InvalidInput, format!("CRS {crs:?} has no longitude and latitude")))?,
        ),
    };
    Ok(move |p: [f64; 2]| match utm {
        None => p,
        Some(z) => {
            let q = z.inverse(p);
            [q.lon, q.lat]
        }
    })
}

pub fn geometry(m: &Model, c: Coordinates) -> EngineResult<Geometry> {
    let sc = &m.sc;
    let to = projector(&sc.run.crs, c)?;
    let at: HashMap<_, _> = sc.node.iter().map(|n| (&n.id, [n.x_m, n.y_m])).collect();
    let mut bounds: Option<[f64; 4]> = None;
    let mut grow = |p: [f64; 2]| {
        let b = bounds.get_or_insert([p[0], p[1], p[0], p[1]]);
        *b = [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])];
        p
    };

    let roads = sc
        .edge
        .iter()
        .enumerate()
        .map(|(i, e)| RoadGeometry {
            id: e.id.0.clone(),
            name: e.name.clone(),
            line: edge_line(e, &at).into_iter().map(|p| grow(to(p))).collect(),
            length_m: e.length_m,
            lanes: e.lanes,
            free_speed_mps: e.v_mps,
            storage_pcu: m.net.edges[i].slots().map(|s| m.net.slots[s].storage.pcu()).sum(),
        })
        .collect();
    let buildings = sc
        .building
        .iter()
        .enumerate()
        .map(|(i, b)| BuildingGeometry {
            id: b.id.0.clone(),
            zone: b.zone.0.clone(),
            road: m.sites[i].edge.0,
            offset_m: b.offset_m,
            position: b.x_m.zip(b.y_m).map(|(x, y)| to([x, y])),
        })
        .collect();
    let ring = |r: &Vec<[f64; 2]>| r.iter().map(|p| to(*p)).collect::<Vec<_>>();
    Ok(Geometry {
        geometry_id: geometry_id(m),
        coordinates: c,
        crs: sc.run.crs.clone(),
        roads,
        buildings,
        zones: sc
            .zone
            .iter()
            .map(|z| ZoneGeometry { id: z.id.0.clone(), name: z.name.clone(), rings: z.geometry.iter().map(ring).collect() })
            .collect(),
        portals: sc
            .portal
            .iter()
            .zip(&m.portals)
            .map(|(p, rt)| PortalGeometry { id: p.id.0.clone(), road: rt.edge.0, destination: p.receiving_id.0.clone() })
            .collect(),
        bounds,
    })
}

pub fn fire(m: &Model, c: Coordinates) -> EngineResult<FireProgression> {
    let to = projector(&m.sc.run.crs, c)?;
    let mut observations: Vec<FireObservation> =
        m.sc.hazard
            .iter()
            .map(|h| FireObservation {
                id: h.id.0.clone(),
                kind: h.kind,
                confidence: h.confidence,
                observed_s: h.observed_s,
                available_s: h.available_s,
                polygons: h.geometry.iter().map(|p| p.iter().map(|r| r.iter().map(|x| to(*x)).collect()).collect()).collect(),
            })
            .collect();
    observations.sort_by(|a, b| (a.observed_s, &a.id).cmp(&(b.observed_s, &b.id)));
    let roads = m
        .edge_fire_ms
        .iter()
        .enumerate()
        .filter_map(|(i, t)| Some(RoadExposure { road: i as u32, first_observed_s: (*t)? / 1000 }))
        .collect();
    Ok(FireProgression { observations, roads, closes_roads: m.sc.hazard_rule.iter().any(|r| r.kind == HazardKind::FirePerimeter) })
}
