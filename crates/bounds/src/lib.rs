//! certified feasibility bounds for fixed vehicle cohorts
//!
//! the time-expanded graph is a relaxation
//! spillback and competing traffic are dropped and so are turns and staffing
//! travel is never slower than reality and service never smaller
//! so a certified shortfall is a proof but a relaxed pass is not

pub mod flow;
pub mod relax;

pub use flow::{FlowError, FlowNet};
pub use relax::{
    Budget, Certificate, CutElement, CutKind, FlowPath, Limiting, Status, certify, coarsen, latest_release, person_shortfall, verify,
};
