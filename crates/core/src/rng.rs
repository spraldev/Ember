//! counter-based randomness
//!
//! every draw is addressed by (seed, process, entity, draw index)
//! worker order and scenario names play no part
//! so a new entity or thread cannot perturb the draws of another entity

use rand_chacha::ChaCha8Rng;
use rand_chacha::rand_core::{Rng, SeedableRng};
use sha2::{Digest, Sha256};

pub const RNG_SCHEME: &str = "chacha8-addressed-v1";

/// independent random process
/// the discriminant is part of the address so never reuse one
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Process {
    CueReceipt = 1,
    CueComprehension = 2,
    CueDelay = 3,
    Decision = 4,
    Preparation = 5,
    SecondVehicle = 6,
    Presence = 7,
    Compliance = 8,
    BackgroundTrip = 9,
    Synthesis = 10,
    Spotting = 11,
    ZoneOutage = 12,
    Destination = 13,
    Search = 14,
    Generator = 15,
    RouteCompliance = 16,
}

pub fn entity_key(id: &str) -> u64 {
    let d = Sha256::digest(id.as_bytes());
    u64::from_le_bytes(d[..8].try_into().expect("8 bytes"))
}

/// raw addressed draw
pub fn draw_u64(seed: u64, process: Process, entity: u64, index: u64) -> u64 {
    let mut key = [0u8; 32];
    key[..8].copy_from_slice(&seed.to_le_bytes());
    key[8..12].copy_from_slice(&(process as u32).to_le_bytes());
    key[12..16].copy_from_slice(b"LCO1");
    key[16..24].copy_from_slice(&entity.to_le_bytes());
    key[24..].copy_from_slice(&index.to_le_bytes());
    ChaCha8Rng::from_seed(key).next_u64()
}

/// uniform on [0, 1)
pub fn draw_unit(seed: u64, process: Process, entity: u64, index: u64) -> f64 {
    (draw_u64(seed, process, entity, index) >> 11) as f64 / (1u64 << 53) as f64
}

/// uniform on 0..n without modulo bias
/// the 128-bit multiply keeps any bias below 2^-64 * n
pub fn draw_below(seed: u64, process: Process, entity: u64, index: u64, n: u64) -> u64 {
    assert!(n > 0, "empty range");
    ((u128::from(draw_u64(seed, process, entity, index)) * u128::from(n)) >> 64) as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn draws_are_addressed_and_uniform() {
        let e = entity_key("H1");
        assert_eq!(draw_u64(1, Process::Decision, e, 0), draw_u64(1, Process::Decision, e, 0));
        assert_ne!(draw_u64(1, Process::Decision, e, 0), draw_u64(1, Process::Preparation, e, 0));
        let mean: f64 = (0..4000).map(|i| draw_unit(3, Process::Decision, e, i)).sum::<f64>() / 4000.0;
        assert!((mean - 0.5).abs() < 0.02, "{mean}");
        assert!((0..500).all(|i| draw_below(3, Process::Search, e, i, 7) < 7));
    }
}
