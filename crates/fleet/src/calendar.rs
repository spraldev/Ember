//! transactional reservations on half-open intervals so back to back use is legal

use lco_core::{LcoError, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Resource {
    Vehicle(String),
    Crew(String),
    Bay(String, u32),
    /// counted acceptance places by destination and assistance type
    Place(String, u8),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Claim {
    /// exclusive use over [start, end)
    Use { resource: Resource, start: i64, end: i64 },
    /// permanent consumption of counted places
    Take { resource: Resource, count: u32 },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Calendar {
    uses: BTreeMap<Resource, Vec<(i64, i64, u64)>>,
    limits: BTreeMap<Resource, u32>,
    takes: BTreeMap<Resource, Vec<(u32, u64)>>,
}

impl Calendar {
    /// declare a counted resource
    /// undeclared places are unlimited
    pub fn set_limit(&mut self, r: Resource, n: u32) {
        self.limits.insert(r, n);
    }
    pub fn taken(&self, r: &Resource) -> u32 {
        self.takes.get(r).map_or(0, |v| v.iter().map(|x| x.0).sum())
    }
    pub fn is_free(&self, r: &Resource, start: i64, end: i64) -> bool {
        self.uses.get(r).is_none_or(|v| v.iter().all(|&(a, b, _)| end <= a || b <= start))
    }

    pub fn book(&mut self, booking: u64, claims: &[Claim]) -> Result<()> {
        let before = (self.uses.clone(), self.takes.clone());
        for c in claims {
            let r = match c {
                Claim::Use { resource, start, end } => {
                    if start >= end {
                        Err(LcoError::invalid("empty reservation"))
                    } else if !self.is_free(resource, *start, *end) {
                        Err(LcoError::invalid(format!("{resource:?} is already reserved in [{start}, {end})")))
                    } else {
                        self.uses.entry(resource.clone()).or_default().push((*start, *end, booking));
                        Ok(())
                    }
                }
                Claim::Take { resource, count } => {
                    if self.limits.get(resource).is_some_and(|l| self.taken(resource) + count > *l) {
                        Err(LcoError::invalid(format!("{resource:?} has too few places")))
                    } else {
                        self.takes.entry(resource.clone()).or_default().push((*count, booking));
                        Ok(())
                    }
                }
            };
            if let Err(e) = r {
                (self.uses, self.takes) = before;
                return Err(e);
            }
        }
        Ok(())
    }

    /// give back everything a booking holds from now on
    /// time already used stays used
    /// places are returned only if the booking never delivered
    pub fn cancel(&mut self, booking: u64, now: i64) {
        for v in self.uses.values_mut() {
            v.retain_mut(|x| {
                if x.2 != booking {
                    return true;
                }
                x.1 = x.1.min(now);
                x.0 < x.1
            });
        }
        for v in self.takes.values_mut() {
            v.retain(|x| x.1 != booking);
        }
    }
}
