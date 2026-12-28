//! homes in residential footprints whose number of units was never recorded
//!
//! an empty count is not a zero
//! the tract tables fix how many households there are and the footprints only say where they can live
//! so a missing count never changes the total of a tract
//! but leaving the footprint out crowds its neighbours or leaves households without a place
//!
//! the default draws each missing count from a footprint that has one and is otherwise alike
//! alike means the same tract and use code group and size class ("hot deck")
//! zeros are drawn too since many footprints on residential lots are garages
//!
//! this assumes that a count is missing for reasons unrelated to its value
//! the roll does not confirm that: its largest group of missing counts are lots it calls vacant
//! so [UnitAudit] states the result for none and for at least one home in each

use lco_core::rng::{Process, draw_below, entity_key};
use lco_people::synth::Home;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

pub const MIN_DONORS: usize = 10;
/// footprint size classes in square metres
/// the first bound is the one below which A-BLD-UNITS gives no unit
pub const SIZE_BOUNDS_M2: [f64; 4] = [40.0, 100.0, 200.0, 400.0];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnknownUnits {
    #[default]
    SimilarBuildings,
    /// nobody lives there but the footprints are still counted in the report
    LeaveOut,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Footprint {
    pub id: String,
    pub tract: String,
    /// None = not recorded while Some(0) = recorded as having no home
    pub units: Option<u32>,
    pub area_m2: Option<f64>,
    pub use_code: String,
}
impl Footprint {
    fn kind(&self) -> (&str, Option<usize>) {
        (self.use_code.get(..2).unwrap_or(""), self.area_m2.map(|a| SIZE_BOUNDS_M2.iter().filter(|b| a >= **b).count()))
    }
    fn home(&self, units: u32) -> Option<Home> {
        (units > 0).then(|| Home { building: self.id.as_str().into(), tract: self.tract.clone(), units })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitRange {
    pub households: u64,
    pub recorded_units: u64,
    pub missing_footprints: u64,
    pub imputed_units: u64,
    pub placed_if_none: u64,
    pub placed: u64,
    pub placed_if_all: u64,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UnitAudit {
    pub method: UnknownUnits,
    /// residential footprints with a count
    /// next come those of them recorded as zero and then the units of all of them
    pub recorded_footprints: u64,
    pub recorded_zero: u64,
    pub recorded_units: u64,
    pub missing_footprints: u64,
    /// footprints without a count by lot use code
    /// codes ending in V are lots the roll calls vacant
    pub missing_by_use: BTreeMap<String, u64>,
    pub imputed_units: u64,
    pub imputed_zero: u64,
    /// no similar building anywhere or left out by choice
    /// homes stay unknown and nobody is placed
    pub unallocated_footprints: u64,
    /// households placed in imputed homes: all of them and then those in the simulated zones
    pub households_in_imputed: u64,
    pub households_in_imputed_simulated: u64,
    /// only tracts with missing counts
    pub tracts: BTreeMap<String, UnitRange>,
}

/// homes by record in the order given
pub fn recorded(all: &[Footprint]) -> Vec<Home> {
    all.iter().filter_map(|f| f.home(f.units?)).collect()
}

/// homes for the footprints without a record
/// the draw depends on nothing but the table and the seed
pub fn imputed(all: &[Footprint], how: UnknownUnits, seed: u64) -> (Vec<Home>, UnitAudit) {
    let mut a = UnitAudit { method: how, ..Default::default() };
    let mut near: HashMap<_, Vec<u32>> = HashMap::new();
    let mut any: HashMap<_, Vec<u32>> = HashMap::new();
    for (f, u) in all.iter().filter_map(|f| Some((f, f.units?))) {
        a.recorded_footprints += 1;
        a.recorded_zero += u64::from(u == 0);
        a.recorded_units += u64::from(u);
        near.entry((f.tract.as_str(), f.kind())).or_default().push(u);
        any.entry(f.kind()).or_default().push(u);
    }

    let mut homes = vec![];
    for f in all.iter().filter(|f| f.units.is_none()) {
        a.missing_footprints += 1;
        *a.missing_by_use.entry(f.use_code.clone()).or_default() += 1;
        let t = a.tracts.entry(f.tract.clone()).or_default();
        t.missing_footprints += 1;
        let donors = near.get(&(f.tract.as_str(), f.kind())).filter(|d| d.len() >= MIN_DONORS).or_else(|| any.get(&f.kind()));
        let Some(d) = donors.filter(|_| how == UnknownUnits::SimilarBuildings) else {
            a.unallocated_footprints += 1;
            t.placed_if_all += 1;
            continue;
        };
        let u = d[draw_below(seed, Process::Synthesis, entity_key(&format!("{}/units", f.id)), 0, d.len() as u64) as usize];
        a.imputed_units += u64::from(u);
        a.imputed_zero += u64::from(u == 0);
        t.imputed_units += u64::from(u);
        t.placed_if_all += u64::from(u.max(1));
        homes.extend(f.home(u));
    }
    (homes, a)
}

impl UnitAudit {
    /// fill in what the synthesis made of it
    /// tracts are (tract, households, all units)
    pub fn settle(&mut self, tracts: impl IntoIterator<Item = (String, u64, u64)>, occupancy: f64) {
        let room = |units: u64| (units as f64 * occupancy).round() as u64;
        for (id, households, units) in tracts {
            let Some(t) = self.tracts.get_mut(&id) else { continue };
            t.households = households;
            t.recorded_units = units - t.imputed_units;
            t.placed_if_none = households.min(room(t.recorded_units));
            t.placed = households.min(room(units));
            // held the units of these footprints until now
            t.placed_if_all = households.min(room(t.recorded_units + t.placed_if_all));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lco_people::synth::{Estimate, SynthParams, Tract, synthesise};

    fn f(id: &str, units: Option<u32>, area: f64, code: &str) -> Footprint {
        Footprint { id: id.into(), tract: "T".into(), units, area_m2: Some(area), use_code: code.into() }
    }
    fn many(n: usize, units: u32, area: f64, code: &str) -> Vec<Footprint> {
        (0..n).map(|i| f(&format!("{code}-{area}-{i}"), Some(units), area, code)).collect()
    }
    fn tract(n: f64) -> Tract {
        let mut joint = vec![vec![Estimate { value: Some(0.0), moe: None }; 5]; 4];
        joint[0][0].value = Some(n);
        Tract { geoid: "T".into(), joint, difficulty: 0.0, noninstitutional: n }
    }
    fn place(all: &[Footprint], how: UnknownUnits, n: f64) -> (BTreeMap<String, u32>, usize, UnitAudit) {
        let (extra, mut a) = imputed(all, how, 7);
        let homes: Vec<Home> = recorded(all).into_iter().chain(extra).collect();
        let s = synthesise(&[tract(n)], &homes, &SynthParams::default(), 7).unwrap();
        a.settle(s.audit.iter().map(|t| (t.geoid.clone(), t.households, t.units)), 1.0);
        let mut at = BTreeMap::new();
        s.households.iter().for_each(|h| *at.entry(h.building.0.to_string()).or_default() += 1);
        (at, s.unplaced.len(), a)
    }

    #[test]
    fn a_missing_count_is_neither_zero_nor_dropped() {
        let mut all = many(12, 1, 150.0, "0100");
        all.push(f("unknown", None, 160.0, "010V"));
        let (at, unplaced, a) = place(&all, UnknownUnits::SimilarBuildings, 13.0);
        assert_eq!((at["unknown"], at.len(), unplaced), (1, 13, 0));
        assert_eq!((a.missing_footprints, a.imputed_units, a.unallocated_footprints), (1, 1, 0));
        assert_eq!(a.missing_by_use, [("010V".to_string(), 1)].into());
        let t = a.tracts["T"];
        assert_eq!((t.households, t.placed_if_none, t.placed, t.placed_if_all), (13, 12, 13, 13));

        let (at, unplaced, a) = place(&all, UnknownUnits::LeaveOut, 13.0);
        assert!(!at.contains_key("unknown") && unplaced == 1);
        assert_eq!((a.missing_footprints, a.unallocated_footprints, a.tracts["T"].placed, a.tracts["T"].placed_if_all), (1, 1, 12, 13));
    }
    #[test]
    fn a_large_unknown_building_gets_as_many_homes_as_its_like() {
        let mut all = many(12, 24, 900.0, "0500");
        all.extend(many(30, 1, 150.0, "0100"));
        all.push(f("block", None, 950.0, "0500"));
        let n = 12.0 * 24.0 + 30.0 + 24.0;
        let (at, unplaced, a) = place(&all, UnknownUnits::SimilarBuildings, n);
        assert_eq!((at["block"], unplaced, a.imputed_units), (24, 0, 24));
    }
    #[test]
    fn recorded_zeros_stay_empty_and_are_drawn_for_their_like() {
        // garages are recorded without a home
        // an unknown footprint of that size is one too
        let mut all = many(12, 0, 25.0, "0100");
        all.extend(many(12, 1, 150.0, "0100"));
        all.push(f("shed", None, 30.0, "0100"));
        let (at, unplaced, a) = place(&all, UnknownUnits::SimilarBuildings, 20.0);
        assert!(at.keys().all(|k| k.starts_with("0100-150")), "{at:?}");
        assert_eq!((unplaced, a.recorded_zero, a.imputed_zero, a.imputed_units), (8, 12, 1, 0));
        assert_eq!((a.tracts["T"].placed_if_none, a.tracts["T"].placed_if_all), (12, 13));
    }
    #[test]
    fn without_anything_alike_the_footprint_stays_in_the_pool() {
        let mut all = many(12, 1, 150.0, "0100");
        all.push(f("hotel", None, 5000.0, "0800"));
        let (homes, a) = imputed(&all, UnknownUnits::SimilarBuildings, 7);
        assert!(homes.is_empty());
        assert_eq!((a.unallocated_footprints, a.imputed_zero), (1, 0), "unknown is not reported as zero");
        // no footprints at all and then a tract without households
        assert_eq!(imputed(&[], UnknownUnits::SimilarBuildings, 7).1, UnitAudit::default());
        all.push(f("unknown", None, 160.0, "0100"));
        let (at, unplaced, a) = place(&all, UnknownUnits::SimilarBuildings, 0.0);
        assert_eq!((at.len(), unplaced, a.tracts["T"].placed_if_all), (0, 0, 0));
    }
    #[test]
    fn imputation_never_changes_the_tract_total() {
        let mut all = many(40, 1, 150.0, "0100");
        all.extend(many(15, 0, 60.0, "0100"));
        all.extend(many(15, 1, 60.0, "0100"));
        all.extend((0..30).map(|i| f(&format!("u{i}"), None, if i % 2 == 0 { 60.0 } else { 150.0 }, "0100")));
        for n in [10.0, 55.0, 70.0, 200.0] {
            for how in [UnknownUnits::SimilarBuildings, UnknownUnits::LeaveOut] {
                let (at, unplaced, a) = place(&all, how, n);
                let placed = u64::from(at.values().sum::<u32>());
                assert_eq!(placed + unplaced as u64, n as u64);
                let t = a.tracts["T"];
                assert_eq!(t.placed, placed);
                assert!(t.placed_if_none <= t.placed && t.placed <= t.placed_if_all);
            }
        }
        // the draw belongs to the building
        let (one, _) = imputed(&all, UnknownUnits::SimilarBuildings, 7);
        assert!(!one.is_empty() && one.len() < 30, "both outcomes occur: {}", one.len());
        // rows about another tract do not move it
        all.extend(many(40, 9, 60.0, "0100").into_iter().map(|x| Footprint { tract: "U".into(), ..x }));
        assert_eq!(imputed(&all, UnknownUnits::SimilarBuildings, 7).0, one);
    }
}
