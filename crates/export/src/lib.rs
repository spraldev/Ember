//! file formats shared by the predictor and the evaluator
//!
//! the evaluator depends on this crate and nothing else in the workspace
//! so it cannot reach simulator internals and the simulator cannot reach observed speeds

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const PREDICTION_SCHEMA: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Designation {
    Exact,
    Proxy,
    Unmatched,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Window {
    /// [t, t + 900 s)
    Following,
    /// [t - 900 s, t)
    Preceding,
    /// [t - 450 s, t + 450 s)
    Centred,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub id: String,
    pub local_time: String,
    /// seconds after the run epoch
    pub t_s: i64,
    pub road: String,
    pub cross_street: String,
    pub direction: String,
    pub designation: Designation,
    pub confidence: String,
    pub extent_m: u32,
    pub reason: String,
}

/// simulated edie speeds at one checkpoint with one entry per seed
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PointSamples {
    pub checkpoint: String,
    pub arm: String,
    pub window: Window,
    pub extent_m: u32,
    /// miles per hour or null when no vehicle was inside
    pub mph: Vec<Option<f64>>,
    pub vehicle_seconds: Vec<f64>,
    pub vehicle_metres: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Predictions {
    pub schema_version: u32,
    pub disclaimer: String,
    /// synthetic or a historical mode
    /// synthetic data can never be scored as historical
    pub mode: String,
    pub dataset: String,
    pub lock_sha256: String,
    pub primary_window: Window,
    pub primary_extent_m: u32,
    pub seeds: Vec<u64>,
    pub checkpoints: Vec<Checkpoint>,
    pub samples: Vec<PointSamples>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lock {
    pub schema_version: u32,
    pub created_at: String,
    pub commit: String,
    pub dirty_diff_sha256: String,
    /// hash over every first-party source file in path order
    pub source_tree_sha256: String,
    pub engine_version: String,
    pub inputs: BTreeMap<String, String>,
    pub config: serde_json::Value,
    pub config_sha256: String,
    pub seeds: [u64; 2],
    pub extended_seeds: [u64; 2],
    pub extension_rule: String,
    pub arms: Vec<String>,
    pub checkpoints: Vec<Checkpoint>,
    pub exclusions: Vec<String>,
    pub aggregation: String,
    pub baselines: Vec<String>,
    pub metrics: Vec<String>,
    pub targets: Targets,
    pub parameters: Vec<Parameter>,
    /// primary for the first lock and exploratory for any later revision
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Parameter {
    pub name: String,
    pub value: serde_json::Value,
    pub evidence: String,
}

/// engineering targets chosen for this project with no external authority behind them
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Targets {
    pub mae_mph: f64,
    pub worst_mph: f64,
    pub min_valid_share: f64,
    pub required_points: u32,
}
impl Default for Targets {
    fn default() -> Self {
        Self { mae_mph: 5.0, worst_mph: 10.0, min_valid_share: 0.95, required_points: 5 }
    }
}

pub fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

impl Lock {
    pub fn digest(&self) -> String {
        sha256_hex(&serde_json::to_vec(self).expect("lock serialises"))
    }
}
