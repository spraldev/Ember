//! households and people placed from tract tables and residential units

use crate::ipf::{controlled_round, fit, round_to_total};
use lco_core::rng::{Process, draw_below, draw_unit, entity_key};
use lco_core::scenario::*;
use lco_core::{LcoError, PersonId, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// drops census annotation values since they mean not available and never a count
pub fn acs_value(raw: f64) -> Option<f64> {
    (raw.is_finite() && raw >= 0.0).then_some(raw)
}

/// published estimate with its margin of error kept apart
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Estimate {
    pub value: Option<f64>,
    pub moe: Option<f64>,
}
impl Estimate {
    pub fn from_acs(estimate: f64, moe: f64) -> Self {
        Self { value: acs_value(estimate), moe: acs_value(moe) }
    }
}

/// one census tract
/// rows are household sizes 1 to 3 then 4+ and columns are 0 to 3 then 4+ vehicles
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tract {
    pub geoid: String,
    pub joint: Vec<Vec<Estimate>>,
    /// noninstitutional people with ambulatory difficulty and then all of them
    pub difficulty: f64,
    pub noninstitutional: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Home {
    pub building: lco_core::BuildingId,
    pub tract: String,
    /// residential units only
    /// footprints without residential evidence do not belong here
    pub units: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DayPart {
    Night,
    WeekdayMidday,
    Evening,
}

/// every value is an assumption and travels with assumption_id
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SynthParams {
    pub assumption_id: String,
    pub day_part: DayPart,
    /// share of people at home at night then weekday midday then evening
    pub home_share: [f64; 3],
    pub large_sizes: [f64; 4],
    /// share of people with ambulatory difficulty who need a ride they cannot get at home
    pub p_ride_given_difficulty: f64,
    /// share needing a wheelchair position which census difficulty does not establish
    pub p_wheelchair_given_difficulty: f64,
    pub p_second_vehicle: f64,
    /// share of the housing stock occupied with the units beyond it left empty
    pub occupancy: f64,
}
impl Default for SynthParams {
    fn default() -> Self {
        Self {
            assumption_id: "ASSUME-synthesis-defaults".into(),
            day_part: DayPart::WeekdayMidday,
            home_share: [0.95, 0.45, 0.7],
            large_sizes: [0.62, 0.25, 0.09, 0.04],
            p_ride_given_difficulty: 0.15,
            p_wheelchair_given_difficulty: 0.0,
            p_second_vehicle: 0.46,
            occupancy: 1.0,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TractAudit {
    pub geoid: String,
    pub households: u64,
    pub placed: u64,
    pub unplaced: u64,
    pub units: u64,
    pub ipf_residual: f64,
    pub ipf_converged: bool,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Synthesis {
    pub households: Vec<Household>,
    pub persons: Vec<Person>,
    /// households for which no unit existed as (tract, household, people)
    pub unplaced: Vec<(String, String, u32)>,
    pub audit: Vec<TractAudit>,
}

pub fn size_in_bin(bin: usize, large: &[f64; 4], u: f64) -> u32 {
    if bin < 3 {
        return bin as u32 + 1;
    }
    let total: f64 = large.iter().sum();
    let mut acc = 0.0;
    for (i, p) in large.iter().enumerate() {
        acc += p / total;
        if u < acc {
            return 4 + i as u32;
        }
    }
    7
}

fn tract_table(t: &Tract) -> Result<(Vec<Vec<u64>>, f64, bool)> {
    // sampling zeros in small tracts are not structural
    // a small prior keeps them possible
    let seed: Vec<Vec<f64>> = t.joint.iter().map(|r| r.iter().map(|c| c.value.unwrap_or(0.0) + 0.01).collect()).collect();
    let val = |c: &Estimate| c.value.unwrap_or(0.0);
    let rows: Vec<f64> = t.joint.iter().map(|r| r.iter().map(val).sum()).collect();
    let nc = t.joint.first().map_or(0, Vec::len);
    let cols: Vec<f64> = (0..nc).map(|j| t.joint.iter().map(|r| val(&r[j])).sum()).collect();
    let total = rows.iter().sum::<f64>().round() as u64;
    if total == 0 {
        return Ok((vec![vec![0; nc]; rows.len()], 0.0, true));
    }
    let (ri, ci) = (round_to_total(&rows, total), round_to_total(&cols, total));
    let f = fit(&seed, &ri.iter().map(|x| *x as f64).collect::<Vec<_>>(), &ci.iter().map(|x| *x as f64).collect::<Vec<_>>(), 1e-7, 500)?;
    Ok((controlled_round(&f.table, &ri, &ci)?, f.residual, f.converged))
}

pub fn synthesise(tracts: &[Tract], homes: &[Home], p: &SynthParams, seed: u64) -> Result<Synthesis> {
    for x in p.home_share.iter().chain([&p.p_ride_given_difficulty, &p.p_wheelchair_given_difficulty, &p.p_second_vehicle, &p.occupancy]) {
        if !(0.0..=1.0).contains(x) {
            return Err(LcoError::invalid(format!("synthesis: share {x} outside [0, 1]")));
        }
    }
    let mut out = Synthesis::default();
    let mut by_tract: BTreeMap<&str, Vec<&Home>> = BTreeMap::new();
    for h in homes {
        by_tract.entry(&h.tract).or_default().push(h);
    }
    let home_share = p.home_share[p.day_part as usize];
    for t in tracts {
        let (table, ipf_residual, ipf_converged) = tract_table(t)?;
        // one slot per unit in building order
        // then a seeded shuffle picks the occupied ones
        let units: Vec<&Home> = by_tract.get(t.geoid.as_str()).into_iter().flatten().flat_map(|h| (0..h.units).map(move |_| *h)).collect();
        let usable = (units.len() as f64 * p.occupancy).round() as usize;
        let mut slots: Vec<usize> = (0..units.len()).collect();
        let key = entity_key(&t.geoid);
        for i in (1..slots.len()).rev() {
            slots.swap(i, draw_below(seed, Process::Synthesis, key, i as u64, i as u64 + 1) as usize);
        }
        slots.truncate(usable);
        let difficulty = if t.noninstitutional > 0.0 { t.difficulty / t.noninstitutional } else { 0.0 };
        let mut kinds = vec![];
        for (r, row) in table.iter().enumerate() {
            for (v, n) in row.iter().enumerate() {
                kinds.extend((0..*n).map(|_| (r, v)));
            }
        }
        for i in (1..kinds.len()).rev() {
            kinds.swap(i, draw_below(seed, Process::Synthesis, key ^ 1, i as u64, i as u64 + 1) as usize);
        }

        let mut audit = TractAudit {
            geoid: t.geoid.clone(),
            households: kinds.len() as u64,
            units: units.len() as u64,
            ipf_residual,
            ipf_converged,
            ..Default::default()
        };
        for (n, (r, v)) in kinds.into_iter().enumerate() {
            let id = format!("H{}-{n:05}", t.geoid);
            let k = entity_key(&id);
            let u = |i| draw_unit(seed, Process::Synthesis, k, i);
            let size = size_in_bin(r, &p.large_sizes, u(0));
            let Some(&slot) = slots.get(n) else {
                out.unplaced.push((t.geoid.clone(), id, size));
                audit.unplaced += 1;
                continue;
            };
            audit.placed += 1;
            // documented assumption on licensed drivers
            // one in single households and two otherwise
            let mut drivers = 0;
            for m in 0..size {
                let pid = format!("{id}-P{m}");
                let pk = entity_key(&pid);
                let w = |i| draw_unit(seed, Process::Presence, pk, i);
                let present = w(0) < home_share;
                let assistance = if w(1) < difficulty {
                    if w(2) < p.p_wheelchair_given_difficulty {
                        Assistance::Wheelchair
                    } else if w(3) < p.p_ride_given_difficulty {
                        Assistance::Ride
                    } else {
                        Assistance::None
                    }
                } else {
                    Assistance::None
                };
                if m < 2 && present && assistance == Assistance::None {
                    drivers += 1;
                }
                out.persons.push(Person {
                    id: PersonId(pid),
                    household: id.as_str().into(),
                    initial_site: None,
                    assistance,
                    care_group: None,
                    kind: PersonKind::Resident,
                    present,
                });
            }

            let owned = v as u32;
            // a car is at home only if somebody who drives stayed with it or it is a spare
            let away = size.min(2) - drivers.min(2);
            let vehicles = owned.saturating_sub(away);
            out.households.push(Household {
                id: id.as_str().into(),
                building: units[slot].building.clone(),
                vehicles,
                drivers,
                policy: if vehicles > 0 && drivers > 0 { HouseholdPolicy::SelfDrive } else { HouseholdPolicy::AwaitRide },
                ready_s: None,
                vehicles_used: if vehicles >= 2 && drivers >= 2 && u(1) < p.p_second_vehicle { 2 } else { 1 },
            });
        }
        out.audit.push(audit);
    }
    Ok(out)
}

/// people at one place at a given hour from a half-open weekly schedule
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Occupancy {
    pub site: String,
    /// (first hour, last hour exclusive, people)
    /// outside every window the site is empty
    pub windows: Vec<(u32, u32, u32)>,
}
impl Occupancy {
    pub fn at(&self, hour: u32) -> u32 {
        self.windows.iter().filter(|w| (w.0..w.1).contains(&hour)).map(|w| w.2).sum()
    }
}

/// disjoint denominators where every listed person falls into exactly one
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Census {
    pub residents_present: u32,
    pub residents_absent: u32,
    pub visitors: u32,
    pub institutional: u32,
    pub background: u32,
}

pub fn census(people: &[Person]) -> Result<Census> {
    let mut seen = std::collections::BTreeSet::new();
    let mut c = Census::default();
    for p in people {
        if !seen.insert(&p.id) {
            return Err(LcoError::invalid(format!("person {} is counted twice", p.id)));
        }
        match (p.kind, p.present) {
            (PersonKind::Resident, true) => c.residents_present += 1,
            (PersonKind::Resident, false) => c.residents_absent += 1,
            (PersonKind::Visitor, _) => c.visitors += 1,
            (PersonKind::Institutional, _) => c.institutional += 1,
            (PersonKind::Background, _) => c.background += 1,
        }
    }
    Ok(c)
}

pub fn tract_of(
    p: [f64; 2],
    tracts: &[(String, Vec<Vec<[f64; 2]>>)],
    inside: impl Fn(&Vec<Vec<[f64; 2]>>, [f64; 2]) -> bool,
) -> Option<&str> {
    tracts.iter().filter(|t| inside(&t.1, p)).map(|t| t.0.as_str()).min()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tract(cells: [[f64; 5]; 4]) -> Tract {
        Tract {
            geoid: "06037000100".into(),
            joint: cells.iter().map(|r| r.iter().map(|v| Estimate::from_acs(*v, 10.0)).collect()).collect(),
            difficulty: 10.0,
            noninstitutional: 100.0,
        }
    }
    const CELLS: [[f64; 5]; 4] =
        [[2.0, 5.0, 1.0, 0.0, 0.0], [1.0, 4.0, 9.0, 2.0, 1.0], [0.0, 2.0, 4.0, 2.0, 0.0], [0.0, 1.0, 6.0, 3.0, 2.0]];
    fn homes(units: &[u32]) -> Vec<Home> {
        units
            .iter()
            .enumerate()
            .map(|(i, u)| Home { building: format!("B{i}").as_str().into(), tract: "06037000100".into(), units: *u })
            .collect()
    }

    #[test]
    fn t03_09_acs_negative_sentinel_is_never_a_count() {
        for s in [-666_666_666.0, -999_999_999.0, -222_222_222.0] {
            assert_eq!(acs_value(s), None);
        }
        let mut c = CELLS;
        c[0][4] = -666_666_666.0;
        let s = synthesise(&[tract(c)], &homes(&[100]), &SynthParams::default(), 1).unwrap();
        assert_eq!(s.households.len(), 45);
    }
    #[test]
    fn t03_10_margin_of_error_is_not_added_to_estimates() {
        let e = Estimate::from_acs(50.0, 12.0);
        assert_eq!((e.value, e.moe), (Some(50.0), Some(12.0)));
        let mut t = tract(CELLS);
        t.joint.iter_mut().flatten().for_each(|c| c.moe = Some(100.0));
        let n = |t: &Tract| synthesise(std::slice::from_ref(t), &homes(&[100]), &SynthParams::default(), 1).unwrap().households.len();
        assert_eq!((n(&t), n(&tract(CELLS))), (45, 45));
    }
    #[test]
    fn t03_11_open_ended_bin_minimum_enforced() {
        let l = SynthParams::default().large_sizes;
        assert!((0..1000).all(|i| size_in_bin(3, &l, f64::from(i) / 1000.0) >= 4));
        assert_eq!((size_in_bin(0, &l, 0.9), size_in_bin(2, &l, 0.9)), (1, 3));
    }
    #[test]
    fn t03_13_multiunit_building_accepts_several_homes() {
        let s = synthesise(&[tract(CELLS)], &homes(&[1, 44]), &SynthParams::default(), 1).unwrap();
        let n = |b: &str| s.households.iter().filter(|h| h.building.as_str() == b).count();
        assert_eq!((n("B0"), n("B1")), (1, 44));
    }
    #[test]
    fn t03_14_unplaced_demand_remains_visible() {
        let s = synthesise(&[tract(CELLS)], &homes(&[30]), &SynthParams::default(), 1).unwrap();
        assert_eq!((s.households.len(), s.unplaced.len()), (30, 15));
        assert_eq!((s.audit[0].households, s.audit[0].unplaced), (45, 15));
    }
    #[test]
    fn t03_24_tract_without_households_fits() {
        let s = synthesise(&[tract([[0.0; 5]; 4])], &homes(&[5]), &SynthParams::default(), 1).unwrap();
        assert!(s.households.is_empty() && s.audit[0].ipf_converged);
    }
    fn person(id: &str, kind: PersonKind, present: bool) -> Person {
        Person { id: id.into(), household: "H".into(), initial_site: None, assistance: Assistance::None, care_group: None, kind, present }
    }
    #[test]
    fn t03_15_institutional_resident_counted_once() {
        let c = census(&[person("a", PersonKind::Institutional, true), person("b", PersonKind::Resident, true)]).unwrap();
        assert_eq!((c.institutional, c.residents_present), (1, 1));
        let twice = [person("a", PersonKind::Institutional, true), person("a", PersonKind::Resident, true)];
        assert!(census(&twice).is_err());
    }
    #[test]
    fn t03_16_absent_worker_removed_from_home() {
        let c = census(&[person("a", PersonKind::Resident, false), person("b", PersonKind::Resident, true)]).unwrap();
        assert_eq!((c.residents_present, c.residents_absent), (1, 1));
        let n = |d| {
            let p = SynthParams { day_part: d, ..Default::default() };
            synthesise(&[tract(CELLS)], &homes(&[45]), &p, 1).unwrap().persons.iter().filter(|p| p.present).count()
        };
        assert!(n(DayPart::WeekdayMidday) < n(DayPart::Evening) && n(DayPart::Evening) < n(DayPart::Night));
    }
    #[test]
    fn t03_17_visitor_counted_once() {
        let c = census(&[person("v", PersonKind::Visitor, true)]).unwrap();
        assert_eq!(c, Census { visitors: 1, ..Default::default() });
    }
    #[test]
    fn t03_18_night_school_occupancy_follows_schedule() {
        let s = Occupancy { site: "night school".into(), windows: vec![(18, 22, 120)] };
        assert_eq!((s.at(2), s.at(12), s.at(18), s.at(21), s.at(22)), (0, 0, 120, 120, 0));
    }
    #[test]
    fn t03_22_ambulatory_difficulty_does_not_assign_a_wheelchair() {
        let mut t = tract(CELLS);
        t.difficulty = 100.0;
        let s = synthesise(&[t], &homes(&[45]), &SynthParams::default(), 1).unwrap();
        assert!(s.persons.iter().all(|p| p.assistance != Assistance::Wheelchair));
        assert!(s.persons.iter().any(|p| p.assistance == Assistance::Ride));
        assert!(s.persons.iter().any(|p| p.assistance == Assistance::None));
    }
    #[test]
    fn t03_23_tract_boundary_ties_are_deterministic() {
        let sq = |x: f64| vec![vec![[x, 0.0], [x + 1.0, 0.0], [x + 1.0, 1.0], [x, 1.0]]];
        let inside = |p: &Vec<Vec<[f64; 2]>>, q: [f64; 2]| q[0] >= p[0][0][0] && q[0] <= p[0][1][0];
        let mut t = vec![("06037000200".to_string(), sq(1.0)), ("06037000100".to_string(), sq(0.0))];
        assert_eq!(tract_of([1.0, 0.5], &t, inside), Some("06037000100"));
        t.reverse();
        assert_eq!(tract_of([1.0, 0.5], &t, inside), Some("06037000100"));
    }
}
