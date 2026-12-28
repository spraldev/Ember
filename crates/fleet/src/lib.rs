//! shared fleet logistics: calendars plus exact search on small instances
//! larger ones get heuristics and conflicts get extracted on top
//! a heuristic failure is never reported as infeasibility

pub mod calendar;
pub mod conflict;
pub mod exact;
pub mod heuristic;
pub mod model;
pub mod verify;

pub use conflict::{ConflictReport, Effort, Replay, Roads, analyse, analyse_with};
pub use exact::{Answer, Budget, ExactResult, Proof, settle, solve_exact};
pub use heuristic::{earliest_deadline, improve, regret_insertion};
pub use model::*;
pub use verify::verify_schedule;
