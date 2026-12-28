//! one custodian per child and a comparison of reunification policies

use lco_core::{LcoError, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Custodian {
    School,
    Parent(String),
    Bus(String),
    ReunionSite(String),
}

/// the only place a child's custodian is recorded
/// transfers name the current custodian
/// so two parties acting on stale information cannot both take the same child
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CustodyLedger {
    now: BTreeMap<String, Custodian>,
    pub log: Vec<(i64, String, Custodian)>,
}
impl CustodyLedger {
    pub fn enrol(&mut self, child: &str) -> Result<()> {
        if self.now.insert(child.into(), Custodian::School).is_some() {
            return Err(LcoError::invalid(format!("{child} is already enrolled")));
        }
        Ok(())
    }
    pub fn custodian(&self, child: &str) -> Option<&Custodian> {
        self.now.get(child)
    }
    pub fn transfer(&mut self, t_s: i64, child: &str, from: &Custodian, to: Custodian) -> Result<()> {
        match self.now.get_mut(child) {
            Some(c) if c == from => {
                *c = to.clone();
                self.log.push((t_s, child.into(), to));
                Ok(())
            }
            Some(c) => Err(LcoError::invalid(format!("{child} is with {c:?}, not {from:?}"))),
            None => Err(LcoError::not_found(format!("child {child}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Policy {
    ParentPickup,
    Bus,
    OffsiteReunion,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pupil {
    pub id: String,
    pub parent: Option<String>,
    pub parent_ready_s: i64,
    pub parent_to_school_s: i64,
    pub parent_to_site_s: i64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SchoolPlan {
    pub school_to_site_s: i64,
    pub buses: u32,
    pub seats: u32,
    pub load_s: i64,
    /// pupils handed to parents per minute at the gate
    pub release_per_min: u32,
    pub bus_ready_s: i64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReunionOutcome {
    pub policy: Policy,
    /// second at which each child left the school in pupil order
    /// None means still there
    pub left_school_s: Vec<Option<i64>>,
    pub reunited_s: Vec<Option<i64>>,
    pub inbound_parent_cars: u32,
    pub ledger: CustodyLedger,
}

/// uncongested comparison of the three policies with the same pupils
/// road effects need the traffic model
/// this isolates custody and the gate and bus capacity
pub fn reunify(policy: Policy, pupils: &[Pupil], plan: &SchoolPlan) -> Result<ReunionOutcome> {
    if plan.release_per_min == 0 || (policy != Policy::ParentPickup && plan.seats == 0) {
        return Err(LcoError::invalid("school plan needs a release rate and bus seats"));
    }
    let mut ledger = CustodyLedger::default();
    for p in pupils {
        ledger.enrol(&p.id)?;
    }
    let n = pupils.len();
    let (mut left, mut met) = (vec![None; n], vec![None; n]);
    let mut inbound = 0;
    let gate_ms = 60_000 / i64::from(plan.release_per_min);

    match policy {
        Policy::ParentPickup => {
            let mut order: Vec<usize> = (0..n).filter(|i| pupils[*i].parent.is_some()).collect();
            order.sort_by_key(|i| (pupils[*i].parent_ready_s + pupils[*i].parent_to_school_s, &pupils[*i].id));
            let mut gate = 0;
            for i in order {
                let p = &pupils[i];
                gate = gate.max((p.parent_ready_s + p.parent_to_school_s) * 1000) + gate_ms;
                let t = (gate + 999) / 1000;
                ledger.transfer(t, &p.id, &Custodian::School, Custodian::Parent(p.parent.clone().expect("filtered")))?;
                (left[i], met[i]) = (Some(t), Some(t));
                inbound += 1;
            }
        }
        Policy::Bus | Policy::OffsiteReunion => {
            if plan.buses == 0 {
                return Ok(ReunionOutcome { policy, left_school_s: left, reunited_s: met, inbound_parent_cars: 0, ledger });
            }
            let mut free = vec![plan.bus_ready_s; plan.buses as usize];
            for (k, group) in (0..n).collect::<Vec<_>>().chunks(plan.seats as usize).enumerate() {
                let b = (0..free.len()).min_by_key(|b| (free[*b], *b)).expect("buses");
                let leave = free[b] + plan.load_s;
                let arrive = leave + plan.school_to_site_s;
                free[b] = arrive + plan.load_s + plan.school_to_site_s;
                let bus = Custodian::Bus(format!("bus{b}-run{k}"));
                for &i in group {
                    let p = &pupils[i];
                    ledger.transfer(leave, &p.id, &Custodian::School, bus.clone())?;
                    ledger.transfer(arrive, &p.id, &bus, Custodian::ReunionSite("site".into()))?;
                    left[i] = Some(leave);
                    if policy == Policy::OffsiteReunion
                        && let Some(parent) = &p.parent
                    {
                        let t = arrive.max(p.parent_ready_s + p.parent_to_site_s);
                        ledger.transfer(t, &p.id, &Custodian::ReunionSite("site".into()), Custodian::Parent(parent.clone()))?;
                        met[i] = Some(t);
                    }
                }
            }
        }
    }
    Ok(ReunionOutcome { policy, left_school_s: left, reunited_s: met, inbound_parent_cars: inbound, ledger })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn t04_21_parent_and_school_cannot_both_take_a_child() {
        let mut l = CustodyLedger::default();
        l.enrol("c").unwrap();
        l.transfer(10, "c", &Custodian::School, Custodian::Bus("b".into())).unwrap();
        assert!(l.transfer(11, "c", &Custodian::School, Custodian::Parent("p".into())).is_err());
        assert_eq!(l.custodian("c"), Some(&Custodian::Bus("b".into())));
        assert!(l.enrol("c").is_err());
    }
    #[test]
    fn policies_trade_inbound_cars_against_delay() {
        let pupils: Vec<Pupil> = (0..60)
            .map(|i| Pupil {
                id: format!("c{i:02}"),
                parent: (i % 10 != 0).then(|| format!("p{i}")),
                parent_ready_s: 600 + 30 * i,
                parent_to_school_s: 900,
                parent_to_site_s: 600,
            })
            .collect();
        let plan = SchoolPlan { school_to_site_s: 1200, buses: 2, seats: 40, load_s: 300, release_per_min: 4, bus_ready_s: 900 };
        let r = |p| reunify(p, &pupils, &plan).unwrap();
        let (a, b, c) = (r(Policy::ParentPickup), r(Policy::Bus), r(Policy::OffsiteReunion));
        assert_eq!((a.inbound_parent_cars, b.inbound_parent_cars), (54, 0));
        // children without a reachable parent stay at school under parent pickup only
        assert_eq!(a.left_school_s.iter().filter(|x| x.is_none()).count(), 6);
        assert!(b.left_school_s.iter().all(|x| *x == Some(1200)));
        assert_eq!(c.reunited_s.iter().flatten().count(), 54);
    }
}
