//! the event log and the single source of truth for outcomes

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// where a person is
/// exactly one holds at any tick
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PersonState {
    /// at the origin and not trying to leave yet
    AtOrigin,
    /// ready but without a seat
    Waiting,
    Boarding,
    Traveling,
    Transferring,
    Unloading,
    Accepted,
    /// explicitly not resolved with the reason saying why
    Unresolved,
}
impl PersonState {
    pub const ALL: [Self; 8] = [
        Self::AtOrigin,
        Self::Waiting,
        Self::Boarding,
        Self::Traveling,
        Self::Transferring,
        Self::Unloading,
        Self::Accepted,
        Self::Unresolved,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Start,
    CueReceived,
    CueMissed,
    CueNotUnderstood,
    DecidedToLeave,
    DecidedToStay,
    Ready,
    NoVehicle,
    NoDriver,
    RequestAssigned,
    Boarded,
    Departed,
    EnteredEdge,
    CrossedBoundary,
    ArrivedAtSite,
    Unloaded,
    DestinationFull,
    DestinationClosed,
    NoRoute,
    NeverInformed,
    ChoseToRemain,
    NoRideAvailable,
    HorizonReached,
    Closure,
    Reopened,
    Reroute,
    Gridlock,
    PlanInfeasible,
    Cancelled,
    RoadBlocked,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum RideSearch {
    /// no search has reached it yet
    /// says nothing about whether a ride is possible
    #[default]
    NotSearched,
    /// every vehicle that could take it was out on another trip
    AllBusy,
    /// part of the current plan for a vehicle that has not been sent yet
    Planned,
    /// considered but the search found no trip for it
    /// a heuristic result and not a proof
    NotFound,
    /// no vehicle of an allowed provider has seats for the whole party and a driver
    Incompatible,
    /// no open route to the pickup or on to any eligible destination
    Unreachable,
    /// no compatible vehicle could still deliver in time even going there at once
    TooLate,
}

/// where one person stood at a given second
/// a person is in exactly one place so a table over everyone adds up to the people at risk
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    Accepted,
    /// out of the area or at the door but not received yet
    Arriving,
    OwnCar,
    RideUnderWay,
    RideAssigned,
    /// in the dispatcher's plan with no vehicle sent yet
    RidePlanned,
    RideAllBusy,
    /// the dispatcher looked and found no trip which does not prove that none exists
    RideNotFound,
    /// the dispatcher never got to it so the computation is incomplete
    RideNotSearched,
    /// could have been served when it was asked for but vehicles came free too late
    RideRanOutOfTime,
    RideTooLate,
    /// no vehicle can carry the party or none may serve it
    RideIncompatible,
    /// no open route for a compatible vehicle
    RideUnreachable,
    NoRequest,
    NotInformed,
    NotUnderstood,
    Declined,
    /// informed or due to leave but not ready yet or still on foot to the pickup
    Preparing,
    /// has a car and no open road out
    NoRoute,
    /// turned away with no other eligible place to go
    DestinationRefused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SubjectKind {
    Person,
    Household,
    Vehicle,
    Edge,
    Run,
}

/// a person state for people and an edge id for vehicles and free text otherwise
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Event {
    pub tick: u32,
    pub seq: u64,
    pub kind: SubjectKind,
    pub subject: String,
    pub from: String,
    pub to: String,
    pub reason: Reason,
}
