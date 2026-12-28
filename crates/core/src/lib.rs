//! units and ids and the scenario schema plus seeded draws and the event log
//!
//! everything downstream leans on this crate
//! it depends on nothing else in the workspace

pub mod error;
pub mod event;
pub mod geo;
pub mod hash;
pub mod ids;
pub mod io;
pub mod rng;
pub mod scenario;
pub mod stats;
pub mod time;
pub mod units;
pub mod validate;

pub use error::{ErrorCode, LcoError, Result};
pub use ids::*;
pub use scenario::Scenario;

pub const DISCLAIMER: &str = "Research simulation • Synthetic population • Unsuitable for live evacuation decisions.";

pub const SCENARIO_SCHEMA_VERSION: u32 = 1;
pub const OUTPUT_SCHEMA_VERSION: u32 = 1;
