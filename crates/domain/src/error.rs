use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Top-level domain error type. Used at crate boundaries.
#[derive(Debug, Error)]
pub enum DomainError {
    #[error("copy error: {0}")]
    Copy(#[from] CopyError),

    #[error("verify error: {0}")]
    Verify(#[from] VerifyError),

    #[error("invalid job configuration: {0}")]
    Config(String),
}

/// Typed copy errors; inspected by retry policy.
#[derive(Debug, Error, Serialize, Deserialize, Clone)]
pub enum CopyError {
    #[error("source not found: {path}")]
    SourceNotFound { path: String },

    #[error("permission denied: {path}")]
    PermissionDenied { path: String },

    #[error("destination full: {path}")]
    DestinationFull { path: String },

    #[error("io error on {path}: {message}")]
    Io { path: String, message: String },

    #[error("partial write: wrote {written} of {expected} bytes for {path}")]
    PartialWrite {
        path: String,
        written: u64,
        expected: u64,
    },
}

impl CopyError {
    /// Returns true for transient errors that should be retried.
    pub fn is_transient(&self) -> bool {
        matches!(self, CopyError::Io { .. } | CopyError::PartialWrite { .. })
    }
}

/// Typed verification errors.
#[derive(Debug, Error, Serialize, Deserialize, Clone)]
pub enum VerifyError {
    #[error("hash mismatch for {path}: expected {expected}, got {actual}")]
    HashMismatch {
        path: String,
        expected: String,
        actual: String,
    },

    #[error("size mismatch for {path}: expected {expected}, got {actual}")]
    SizeMismatch {
        path: String,
        expected: u64,
        actual: u64,
    },
}
