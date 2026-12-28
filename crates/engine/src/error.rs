//! the one error type every public operation returns

use lco_core::{ErrorCode, LcoError};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS, thiserror::Error)]
#[error("{code:?}: {message}")]
pub struct EngineError {
    pub code: ErrorCode,
    pub message: String,
    /// the handle this error is about
    pub subject: Option<String>,
}
impl EngineError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), subject: None }
    }
    pub fn about(mut self, subject: impl Into<String>) -> Self {
        self.subject = Some(subject.into());
        self
    }
    pub(crate) fn state(message: impl Into<String>, subject: &str) -> Self {
        Self::new(ErrorCode::InvalidState, message).about(subject)
    }
}
impl From<LcoError> for EngineError {
    fn from(e: LcoError) -> Self {
        Self::new(e.code, e.message)
    }
}
impl From<std::io::Error> for EngineError {
    fn from(e: std::io::Error) -> Self {
        LcoError::from(e).into()
    }
}
impl From<lco_evaluator::ScoreError> for EngineError {
    fn from(e: lco_evaluator::ScoreError) -> Self {
        use lco_evaluator::ScoreError::*;
        let code = match e {
            Lock(_) => ErrorCode::StaleLock,
            Input(_) => ErrorCode::InvalidInput,
            Corrupt(_) => ErrorCode::CorruptData,
        };
        Self::new(code, e.to_string())
    }
}
pub type EngineResult<T> = std::result::Result<T, EngineError>;
