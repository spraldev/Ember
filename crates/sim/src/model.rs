//! immutable compiled form of a scenario shared by every seed and every thread

use lco_core::scenario::*;
use lco_core::time::Clock;
use lco_core::units::{MilliPcu, Mm};
use lco_core::{BuildingId, DestinationId, EdgeIx, LcoError, Result, ZoneId};
use lco_fleet::FleetProblem;
use lco_hazard::exposure::{derive_disruptions, hits};
use lco_traffic::detector::Span;
use lco_traffic::kernel::{ContraflowRt, PortalRt, RoutingRt};
use lco_traffic::{NetOptions, Network};
use std::collections::HashMap;
use std::sync::Arc;

/// seats assumed in every household car
/// larger households leave people waiting
pub const SEATS_PER_CAR: usize = 7;

/// a virtual detector made of consecutive edge spans in driving direction
/// spans are in metres from the start of each edge
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DetectorSpec {
    pub id: String,
    pub spans: Vec<(lco_core::EdgeId, f64, f64)>,
}

#[derive(Debug, Clone)]
pub struct DisRt {
    pub edge: usize,
    pub start_ms: i64,
    pub end_ms: i64,
    pub mode: DisruptionMode,
    pub factor_milli: i64,
    pub known_ms: i64,
}

#[derive(Debug, Clone)]
pub struct Site {
    pub edge: EdgeIx,
    pub cell: u32,
    pub zone: u32,
}

#[derive(Debug, Clone)]
pub struct FleetBase {
    pub problem: FleetProblem,
    /// travel times come from the scenario rather than the road network
    pub fixed: bool,
    pub sites: Vec<u32>,
    pub dests: Vec<u32>,
}

#[derive(Debug)]
pub struct Model {
    pub sc: Scenario,
    pub net: Arc<Network>,
    pub clock: Clock,
    pub ticks: u32,
    pub hash: String,
    pub detectors: Vec<DetectorSpec>,
    pub det_spans: Vec<Vec<(EdgeIx, Span)>>,
    pub disruptions: Vec<DisRt>,
    pub portals: Vec<PortalRt>,
    pub portal_dest: Vec<u32>,
    pub sites: Vec<Site>,
    pub zone_portals: Vec<Vec<u32>>,
    pub every_portal: Vec<u32>,
    pub members: Vec<Vec<u32>>,
    pub house_building: Vec<u32>,
    pub person_house: Vec<u32>,
    pub person_request: Vec<Option<u32>>,
    /// counted as at risk: present and not background
    pub at_risk: Vec<bool>,
    pub request_people: Vec<Vec<u32>>,
    pub request_ix: HashMap<String, u32>,
    pub building_ix: HashMap<BuildingId, u32>,
    pub destination_ix: HashMap<DestinationId, u32>,
    pub zone_ix: HashMap<ZoneId, u32>,
    pub fleet: Option<FleetBase>,
    pub edge_fire_ms: Vec<Option<i64>>,
    pub building_fire_ms: Vec<Option<i64>>,
}

pub fn edge_line(e: &Edge, at: &HashMap<&lco_core::NodeId, [f64; 2]>) -> Vec<[f64; 2]> {
    let mut v = vec![at[&e.from]];
    v.extend(e.polyline.iter().copied());
    v.push(at[&e.to]);
    v
}

fn index<'a, K: std::hash::Hash + Eq + Clone + 'a>(it: impl Iterator<Item = &'a K>) -> HashMap<K, u32> {
    it.enumerate().map(|(i, k)| (k.clone(), i as u32)).collect()
}

impl Model {
    pub fn new(mut sc: Scenario, detectors: Vec<DetectorSpec>) -> Result<Self> {
        sc.canonicalise();
        Self::compile(sc, detectors, None)
    }

    /// the same model with changes appended
    /// existing entities keep their index which is what lets a running state move over
    /// changes that alter the road graph are refused
    pub fn amended(&self, ops: &[PatchOp], at_s: i64) -> Result<Self> {
        let mut sc = self.sc.clone();
        for op in ops {
            let past = |t: i64, what: &str| {
                if t < at_s {
                    return Err(LcoError::invalid(format!("{what} at {t} s lies before the branch at {at_s} s")));
                }
                Ok(())
            };
            match op {
                PatchOp::EdgeLanes { .. } | PatchOp::AddContraflow { .. } | PatchOp::StageVehicle { .. } => {
                    return Err(LcoError::invalid(
                        "lanes, contraflow and staging can only change from second 0; rerun the scenario instead",
                    ));
                }
                PatchOp::RemoveVehicle { id } => {
                    let v = sc.vehicle.iter_mut().find(|v| &v.id == id);
                    let v = v.ok_or_else(|| LcoError::not_found(format!("patch target {id}")))?;
                    v.shift_end_s = v.shift_end_s.min(at_s).max(v.shift_start_s + 1);
                    continue;
                }
                PatchOp::RemoveProvider { id } => {
                    let p = sc.resolve_provider(id.as_str()).map(|p| p.id.clone());
                    let p = p.ok_or_else(|| LcoError::not_found(format!("provider {id}")))?;
                    let own: Vec<bool> = sc.vehicle.iter().map(|v| sc.resolve_provider(&v.provider).is_some_and(|x| x.id == p)).collect();
                    for (v, own) in sc.vehicle.iter_mut().zip(own) {
                        if own {
                            v.shift_end_s = v.shift_end_s.min(at_s).max(v.shift_start_s + 1);
                        }
                    }
                    continue;
                }
                PatchOp::RemoveCrew { id } => {
                    let c = sc.crew.iter_mut().find(|c| &c.id == id);
                    let c = c.ok_or_else(|| LcoError::not_found(format!("patch target {id}")))?;
                    c.shift_end_s = c.shift_end_s.min(at_s).max(c.shift_start_s + 1);
                    continue;
                }
                PatchOp::RemoveDisruption { id } => {
                    let d = sc.disruption.iter_mut().find(|d| &d.id == id);
                    let d = d.ok_or_else(|| LcoError::not_found(format!("patch target {id}")))?;
                    if d.end_s.is_some_and(|e| e <= at_s) {
                        return Err(LcoError::invalid(format!("disruption {id} already ended before the branch")));
                    }
                    if d.start_s >= at_s {
                        // never happens in the branch since an effect of factor 1 is no effect
                        (d.mode, d.factor) = (DisruptionMode::CapacityFactor, 1.0);
                    } else {
                        d.end_s = Some(at_s);
                    }
                    continue;
                }
                PatchOp::AddDisruption { disruption } => {
                    past(disruption.start_s, "disruption")?;
                    past(disruption.known_at_s, "disruption notice")?;
                }
                PatchOp::AddCue { cue } => past(cue.available_s, "cue")?,
                PatchOp::AddRequest { request } => past(request.earliest_s, "request")?,
                PatchOp::AddVehicle { vehicle } => past(vehicle.shift_end_s, "vehicle shift end")?,
                _ => {}
            }
            sc.apply(std::slice::from_ref(op))?;
        }
        Self::compile(sc, self.detectors.clone(), None)
    }

    fn compile(sc: Scenario, detectors: Vec<DetectorSpec>, net: Option<Arc<Network>>) -> Result<Self> {
        sc.validate()?;
        let clock = Clock::new(sc.run.tick_ms, sc.run.horizon_s)?;
        let ticks = u32::try_from(sc.run.horizon_s * 1000 / sc.run.tick_ms).map_err(|_| LcoError::overflow("ticks"))?;
        let net = match net {
            Some(n) => n,
            None => Arc::new(Network::compile(&sc, NetOptions::default())?),
        };
        let edge = |id: &lco_core::EdgeId| net.edge(id);
        let at: HashMap<&lco_core::NodeId, [f64; 2]> = sc.node.iter().map(|n| (&n.id, [n.x_m, n.y_m])).collect();

        let mut all = sc.disruption.clone();
        if !sc.hazard_rule.is_empty() {
            let lines: Vec<_> = sc.edge.iter().map(|e| (e.id.clone(), edge_line(e, &at))).collect();
            all.extend(derive_disruptions(&sc.hazard, &sc.hazard_rule, &lines)?);
        }
        let end = sc.run.horizon_s * 1000 + clock.ms(1);
        let disruptions = all
            .iter()
            .map(|d| {
                Ok(DisRt {
                    edge: edge(&d.edge)?.idx(),
                    start_ms: d.start_s * 1000,
                    end_ms: d.end_s.map_or(end, |e| e * 1000),
                    mode: d.mode,
                    factor_milli: (d.factor * 1000.0).round() as i64,
                    known_ms: d.known_at_s.max(d.start_s) * 1000,
                })
            })
            .collect::<Result<Vec<_>>>()?;

        let destination_ix = index(sc.destination.iter().map(|d| &d.id));
        let building_ix = index(sc.building.iter().map(|b| &b.id));
        let zone_ix = index(sc.zone.iter().map(|z| &z.id));
        let portal_ix = index(sc.portal.iter().map(|p| &p.id));
        let portals = sc
            .portal
            .iter()
            .map(|p| Ok(PortalRt { edge: edge(&p.edge)?, q_mpcu_h: (p.service_pcu_h * 1000.0).round() as i64 }))
            .collect::<Result<Vec<_>>>()?;
        let sites = sc
            .building
            .iter()
            .map(|b| {
                let e = edge(&b.entrance)?;
                Ok(Site { edge: e, cell: net.edges[e.idx()].cell_of_offset(b.offset_m), zone: zone_ix[&b.zone] })
            })
            .collect::<Result<Vec<_>>>()?;

        let house_ix = index(sc.household.iter().map(|h| &h.id));
        let person_ix = index(sc.person.iter().map(|p| &p.id));
        let person_house: Vec<u32> = sc.person.iter().map(|p| house_ix[&p.household]).collect();
        let at_risk: Vec<bool> = sc.person.iter().map(|p| p.present && p.kind != PersonKind::Background).collect();
        let mut members = vec![vec![]; sc.household.len()];
        for (i, h) in person_house.iter().enumerate() {
            if at_risk[i] {
                members[*h as usize].push(i as u32);
            }
        }
        let mut person_request = vec![None; sc.person.len()];
        let mut request_people = vec![];
        for (r, q) in sc.request.iter().enumerate() {
            let ids: Vec<u32> = q.party.iter().map(|p| person_ix[p]).collect();
            for p in &ids {
                person_request[*p as usize] = Some(r as u32);
                if !at_risk[*p as usize] {
                    return Err(LcoError::invalid(format!("request {}: {} is not present", q.id, sc.person[*p as usize].id)));
                }
            }
            if q.on_ready && ids.iter().any(|p| person_house[*p as usize] != person_house[ids[0] as usize]) {
                return Err(LcoError::invalid(format!("request {}: an on_ready party must be one household", q.id)));
            }
            request_people.push(ids);
        }
        // a dependant and their carer are booked together or not at all
        let mut groups: HashMap<(u32, &str), Option<u32>> = HashMap::new();
        for (i, p) in sc.person.iter().enumerate().filter(|(i, _)| at_risk[*i]) {
            if let Some(g) = &p.care_group {
                let r = person_request[i];
                if *groups.entry((person_house[i], g)).or_insert(r) != r {
                    return Err(LcoError::invalid(format!("care group {g:?} is split between requests")));
                }
            }
        }

        let every: Vec<u32> = (0..portals.len() as u32).collect();
        let zone_portals = sc
            .zone
            .iter()
            .map(|z| if z.portals.is_empty() { every.clone() } else { z.portals.iter().map(|p| portal_ix[p]).collect() })
            .collect();

        let fleet = if sc.vehicle.is_empty() || sc.request.is_empty() {
            None
        } else {
            let problem = FleetProblem::from_scenario(&sc, &mut |_, _, _| None)?;
            Some(FleetBase {
                fixed: !sc.dispatch.travel.is_empty(),
                sites: problem.sites.iter().map(|s| building_ix[&BuildingId::from(s.as_str())]).collect(),
                dests: problem.dests.iter().map(|d| destination_ix[&DestinationId::from(d.id.as_str())]).collect(),
                problem,
            })
        };

        let fires: Vec<&Hazard> = sc.hazard.iter().filter(|h| h.kind == HazardKind::FirePerimeter).collect();
        let first = |line: &[[f64; 2]]| fires.iter().filter(|h| hits(h, line, 0.0)).map(|h| h.observed_s * 1000).min();
        let edge_fire_ms =
            if fires.is_empty() { vec![None; sc.edge.len()] } else { sc.edge.iter().map(|e| first(&edge_line(e, &at))).collect() };
        let building_fire_ms = sc.building.iter().map(|b| Some([b.x_m?, b.y_m?]).and_then(|p| first(&[p, p]))).collect();

        let det_spans = detectors
            .iter()
            .map(|d| {
                d.spans
                    .iter()
                    .map(|(e, a, b)| {
                        let e = edge(e)?;
                        let len = net.edges[e.idx()].length;
                        let (from_mm, to_mm) = (Mm::from_m(*a)?.0, Mm::from_m(*b)?.0.min(len.0));
                        if from_mm < 0 || from_mm >= to_mm {
                            return Err(LcoError::invalid(format!("detector {}: empty span", d.id)));
                        }
                        Ok((e, Span { from_mm, to_mm }))
                    })
                    .collect::<Result<Vec<_>>>()
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            hash: sc.content_hash()?,
            portal_dest: sc.portal.iter().map(|p| destination_ix[&p.receiving_id]).collect(),
            house_building: sc.household.iter().map(|h| building_ix[&h.building]).collect(),
            clock,
            ticks,
            net,
            detectors,
            det_spans,
            disruptions,
            portals,
            sites,
            zone_portals,
            every_portal: every,
            members,
            person_house,
            person_request,
            at_risk,
            request_people,
            request_ix: crate::dispatch::request_index(&sc),
            building_ix,
            destination_ix,
            zone_ix,
            fleet,
            edge_fire_ms,
            building_fire_ms,
            sc,
        })
    }

    pub fn routing(&self) -> RoutingRt {
        let r = &self.sc.routing;
        RoutingRt { cooldown_ms: r.cooldown_s * 1000, hysteresis: r.hysteresis, lag_ms: r.information_lag_s * 1000 }
    }

    pub fn contraflow(&self) -> Result<Vec<ContraflowRt>> {
        let f = |c: &Contraflow| {
            Ok(ContraflowRt::new(self.net.edge(&c.close_edge)?, self.net.edge(&c.open_edge)?, c.start_s * 1000, c.setup_s * 1000))
        };
        self.sc.contraflow.iter().map(f).collect()
    }

    pub fn car_pcu() -> MilliPcu {
        MilliPcu(1000)
    }

    pub fn deadline_ms(&self) -> i64 {
        self.sc.run.deadline_s.unwrap_or(self.sc.run.horizon_s) * 1000
    }
}
