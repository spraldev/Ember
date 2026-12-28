//! embeddable engine for comparing hypothetical wildfire evacuation plans
//!
//! everything goes through [Engine] which is a thread-safe handle and cheap to clone
//!
//! runs and long analyses execute on background threads
//! and every method returns promptly unless its docs say otherwise
//!
//! the crate knows nothing about its host
//! so there is no ui framework or async runtime or terminal output in here
//!
//! a run from start to finish
//!
//!     use lco_engine::{Engine, api::*};
//!     let engine = Engine::new(EngineConfig::default());
//!     let sc = engine.load_dataset(&DatasetSource::Mock { name: "no-ride".into() })?;
//!     let run = engine.start_run(&StartRun {
//!         scenario: sc.handle, seed: Some(7), paused: false, frame_interval_s: None,
//!         trace: Default::default(), checkpoint_every_s: None,
//!     })?;
//!     for update in engine.subscribe(&run.run)? {
//!         if let RunEvent::Finished { summary, .. } = update {
//!             assert_eq!((summary.persons.accepted, summary.persons.total), (20, 24));
//!             assert_eq!((summary.civilian_cars_crossed, summary.civilian_cars), (10, 10));
//!         }
//!     }
//!     engine.release_run(&run.run)?;
//!     # Ok::<(), EngineError>(())
//!
//! results are a research simulation of a synthetic population
//! and are unsuitable for live evacuation decisions

pub mod api;
pub mod artifacts;
pub mod bindings;
mod engine;
mod error;
pub mod evidence;
pub mod historical;
mod jobs;
pub mod mock;
pub mod ops;
pub mod replay;
pub mod report;
mod statics;
mod stream;

pub use engine::Engine;
pub use error::{EngineError, EngineResult};
pub use lco_core::scenario;
pub use lco_core::{DISCLAIMER, ErrorCode, Scenario};
pub use lco_fleet as fleet;
pub use lco_sim::experiments::{Control, OptimizeConfig, SeedRange};
pub use lco_sim::{RunSummary, Trace};
pub use stream::ProgressStream;
