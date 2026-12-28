//! stable error codes and the shared error type

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// stable machine-readable error class
/// the cli maps each to an exit code
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidInput,
    /// schema_version is not supported by this build
    UnsupportedSchema,
    /// a referenced entity does not exist
    NotFound,
    AlreadyExists,
    /// a lock manifest no longer matches its inputs
    StaleLock,
    /// bytes failed a checksum or could not be decoded
    CorruptData,
    Overflow,
    BudgetExceeded,
    Cancelled,
    /// not legal in the current lifecycle state
    InvalidState,
    StaleHandle,
    MissingData,
    /// an internal invariant failed so this is a bug
    InvariantViolation,
    Io,
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("{code:?}: {message}")]
pub struct LcoError {
    pub code: ErrorCode,
    pub message: String,
}

pub type Result<T, E = LcoError> = std::result::Result<T, E>;

impl LcoError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
    pub fn invalid(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidInput, m)
    }
    pub fn not_found(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotFound, m)
    }
    pub fn corrupt(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::CorruptData, m)
    }
    pub fn overflow(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::Overflow, m)
    }
    pub fn budget(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::BudgetExceeded, m)
    }
    pub fn invariant(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvariantViolation, m)
    }
    pub fn cancelled() -> Self {
        Self::new(ErrorCode::Cancelled, "cancelled by caller")
    }
}

impl From<std::io::Error> for LcoError {
    fn from(e: std::io::Error) -> Self {
        let code = match e.kind() {
            std::io::ErrorKind::NotFound => ErrorCode::NotFound,
            std::io::ErrorKind::AlreadyExists => ErrorCode::AlreadyExists,
            _ => ErrorCode::Io,
        };
        Self::new(code, e.to_string())
    }
}
