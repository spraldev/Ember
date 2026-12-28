//! source data in and a scenario out
//! nothing here runs a simulation or knows an observed speed

pub mod area;
pub mod checkpoint;
pub mod demand;
pub mod manifest;
pub mod network;
pub mod osm;
pub mod pages;
pub mod palisades;
pub mod snap;
pub mod units;

pub use palisades::{CompileReport, audit, compile};
