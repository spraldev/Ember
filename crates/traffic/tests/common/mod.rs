//! small test roads and a rig that checks every tick
#![allow(dead_code)]
use lco_core::scenario::*;
use lco_core::units::MilliPcu;
use lco_core::{EdgeId, EdgeIx};
use lco_traffic::kernel::*;
use lco_traffic::{Dest, NetOptions, Network, Traffic, VehicleSpec};
use std::sync::Arc;

pub struct E {
    pub id: &'static str,
    pub from: &'static str,
    pub to: &'static str,
    pub len: f64,
    pub lanes: u32,
    pub v: f64,
    pub q: f64,
    /// car-only edges may store a single vehicle while others are floored at one bus
    pub cars: bool,
}
/// v = 12.5 m/s with w = 5 and k = 0.14 supports exactly 1800 veh/h/lane
pub fn e(id: &'static str, from: &'static str, to: &'static str, len: f64) -> E {
    E { id, from, to, len, lanes: 1, v: 12.5, q: 1800.0, cars: false }
}
impl E {
    pub fn lanes(mut self, n: u32) -> Self {
        self.lanes = n;
        self
    }
    pub fn cars(mut self) -> Self {
        self.cars = true;
        self
    }
    pub fn q(mut self, q: f64) -> Self {
        self.q = q;
        self
    }
}

pub fn scenario(edges: &[E]) -> Scenario {
    let mut names: Vec<&str> = edges.iter().flat_map(|e| [e.from, e.to]).collect();
    names.sort();
    names.dedup();
    let mut sc = Scenario::from_toml(
        "schema_version = 1\n[run]\nid='t'\nepoch='2025-01-07T09:00:00-08:00'\ntick_ms=1000\nhorizon_s=3600\nseed=1\ncrs='local'\nmode='synthetic'\n",
    )
    .unwrap();
    sc.node = names.iter().map(|n| Node { id: (*n).into(), x_m: 0.0, y_m: 0.0 }).collect();
    sc.edge = edges
        .iter()
        .map(|e| Edge {
            id: e.id.into(),
            from: e.from.into(),
            to: e.to.into(),
            polyline: vec![],
            length_m: e.len,
            lanes: e.lanes,
            v_mps: e.v,
            w_mps: 5.0,
            jam_pcu_per_m_lane: 0.14,
            q_pcu_h_lane: e.q,
            classes: if e.cars { vec![VehicleClass::Car] } else { VehicleClass::ALL.to_vec() },
            name: String::new(),
            source_id: None,
            assumption_id: None,
        })
        .collect();
    sc.canonicalise();
    sc
}

pub fn movement(from: &str, to: &str) -> Movement {
    Movement {
        from_edge: from.into(),
        to_edge: to.into(),
        phase: None,
        weight: 1.0,
        restriction: Restriction::None,
        dedicated_lanes: None,
        saturation_pcu_h: None,
    }
}

pub struct Rig {
    pub t: Traffic,
    pub out: StepOut,
    pub arrived: Vec<(u32, u64)>,
    pub entered: Vec<(u32, u64, EdgeIx)>,
}
impl Rig {
    /// portals pair an edge with vehicles per hour
    pub fn new(sc: &Scenario, cell_s: f64, portals: &[(&str, f64)]) -> Self {
        sc.validate().unwrap();
        let net = Arc::new(Network::compile(sc, NetOptions { cell_s }).unwrap());
        let ps =
            portals.iter().map(|(e, q)| PortalRt { edge: net.edge(&EdgeId::from(*e)).unwrap(), q_mpcu_h: (q * 1000.0) as i64 }).collect();
        let cf = sc
            .contraflow
            .iter()
            .map(|c| {
                ContraflowRt::new(net.edge(&c.close_edge).unwrap(), net.edge(&c.open_edge).unwrap(), c.start_s * 1000, c.setup_s * 1000)
            })
            .collect();
        let r = RoutingRt { cooldown_ms: 60_000, hysteresis: 0.1, lag_ms: 0 };
        Self { t: Traffic::new(net, ps, r, vec![], cf, 40_000), out: StepOut::default(), arrived: vec![], entered: vec![] }
    }
    pub fn ix(&self, e: &str) -> EdgeIx {
        self.t.net.edge(&EdgeId::from(e)).unwrap()
    }
    pub fn car(&mut self, uid: u64, edge: &str, dest: Dest) -> lco_traffic::VehIx {
        self.vehicle(uid, edge, dest, VehicleClass::Car, 1.0, true)
    }
    pub fn vehicle(&mut self, uid: u64, edge: &str, dest: Dest, class: VehicleClass, pcu: f64, compliant: bool) -> lco_traffic::VehIx {
        let e = self.ix(edge);
        self.t.add_vehicle(VehicleSpec { uid, class, pcu: MilliPcu::from_pcu(pcu).unwrap(), dest, compliant }, e, 0)
    }
    pub fn step(&mut self) {
        self.t.step(&mut self.out);
        let tick = self.t.st.tick;
        self.arrived.extend(self.out.arrivals.iter().map(|a| (tick, a.uid)));
        let v: Vec<_> = self.out.entered.iter().map(|&(v, e)| (tick, self.t.st.vehicles[v.0 as usize].spec.uid, e)).collect();
        self.entered.extend(v);
        self.t.check_invariants().unwrap();
    }
    pub fn run(&mut self, n: u32) {
        for _ in 0..n {
            self.step();
        }
    }
    pub fn until_empty(&mut self, limit: u32) -> u32 {
        for i in 0..limit {
            if self.t.st.in_network + self.t.st.in_origin == 0 {
                return i;
            }
            self.step();
        }
        panic!("not empty after {limit} ticks");
    }
    pub fn control(&mut self, e: &str) -> &mut EdgeControl {
        let i = self.ix(e).idx();
        &mut self.t.st.control[i]
    }
    pub fn count(&self, e: &str) -> u32 {
        self.t.st.edge_count[self.ix(e).idx()]
    }
    pub fn path_of(&self, uid: u64) -> Vec<String> {
        self.entered.iter().filter(|x| x.1 == uid).map(|x| self.t.net.edges[x.2.idx()].id.0.clone()).collect()
    }
}
