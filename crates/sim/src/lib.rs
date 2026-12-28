//! integrated evacuation simulator and the experiments built on it

pub mod cohort;
pub mod dispatch;
pub mod experiments;
pub mod model;
pub mod outcome;
pub mod sim;

pub use model::{DetectorSpec, Model};
pub use outcome::{PersonOutcome, RequestOutcome, RunSummary, StandingTable};
pub use sim::{Checkpoint, Sim, Trace, replay_events};
