//! identity-preserving mesoscopic traffic on a cell transmission network
//!
//! see MODEL.md for the equations and for every deviation from the textbook ctm

pub mod ctm;
pub mod detector;
pub mod fractional;
pub mod kernel;
pub mod net;
pub mod routing;
pub mod td;

pub use kernel::{Arrival, Dest, Traffic, VehIx, VehicleSpec};
pub use net::{NetOptions, Network};
