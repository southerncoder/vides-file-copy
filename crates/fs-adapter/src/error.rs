use std::fmt;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum FsError {
    #[error("cancelled")]
    Cancelled,

    #[error("source changed while being copied: {path}")]
    SourceChanged { path: String },

    #[error("source not found: {0}")]
    SourceNotFound(String),

    #[error("permission denied: {0}")]
    PermissionDenied(String),

    #[error("io error on {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("unsupported operation on this platform: {0}")]
    Unsupported(String),

    #[error("metadata error on {path}: {message}")]
    Metadata { path: String, message: String },
}

impl FsError {
    pub fn io(path: impl fmt::Display, source: std::io::Error) -> Self {
        FsError::Io {
            path: path.to_string(),
            source,
        }
    }

    pub fn unsupported(msg: impl Into<String>) -> Self {
        FsError::Unsupported(msg.into())
    }

    pub fn is_transient(&self) -> bool {
        match self {
            FsError::Io { source, .. } => matches!(
                source.kind(),
                std::io::ErrorKind::TimedOut
                    | std::io::ErrorKind::WouldBlock
                    | std::io::ErrorKind::Interrupted
            ),
            FsError::SourceChanged { .. } => true,
            _ => false,
        }
    }

    /// Return the raw OS error code, if this is an I/O error backed by one.
    pub fn os_error_code(&self) -> Option<i32> {
        match self {
            FsError::Io { source, .. } => source.raw_os_error(),
            _ => None,
        }
    }
}
