//! typed identifiers
//! external ids are strings and the simulator interns them to dense indices

use serde::{Deserialize, Serialize};
use std::fmt;
use ts_rs::TS;

macro_rules! string_id {
    ($($(#[$m:meta])* $name:ident),* $(,)?) => {$(
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS, Default)]
        #[serde(transparent)]
        pub struct $name(pub String);
        impl $name {
            pub fn new(s: impl Into<String>) -> Self { Self(s.into()) }
            pub fn as_str(&self) -> &str { &self.0 }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.0) }
        }
        impl From<&str> for $name { fn from(s: &str) -> Self { Self(s.to_owned()) } }
    )*};
}

string_id!(
    NodeId,
    EdgeId,
    PortalId,
    ZoneId,
    BuildingId,
    HouseholdId,
    PersonId,
    CueId,
    HazardId,
    DisruptionId,
    ProviderId,
    VehicleId,
    CrewId,
    RequestId,
    DestinationId,
    InterventionId,
    SignalId,
);

macro_rules! index_id {
    ($($name:ident),* $(,)?) => {$(
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub u32);
        impl $name {
            pub fn idx(self) -> usize { self.0 as usize }
            pub fn from_usize(i: usize) -> Self {
                Self(u32::try_from(i).expect("more than u32::MAX entities"))
            }
        }
    )*};
}

index_id!(NodeIx, EdgeIx, CellIx, PortalIx, PersonIx, HouseholdIx, CarIx, SiteIx, DestIx, ZoneIx);
