use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// A single unit of work: one file to copy from `src` to `dst`.
#[derive(Debug, Clone)]
pub struct WorkItem {
    pub src: PathBuf,
    pub dst: PathBuf,
    /// Source file size (bytes), used for progress accounting.
    pub size: u64,
    /// Source file last-modified (seconds since Unix epoch).
    pub modified_secs: i64,
    /// Windows dwFileAttributes bitmask; 0 on non-Windows.
    pub file_attributes: u32,
    /// Bytes written so far — updated atomically during copy.
    pub bytes_written: Arc<AtomicU64>,
}

impl WorkItem {
    pub fn new(src: PathBuf, dst: PathBuf, size: u64, modified_secs: i64, file_attributes: u32) -> Self {
        Self {
            src,
            dst,
            size,
            modified_secs,
            file_attributes,
            bytes_written: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn bytes_written(&self) -> u64 {
        self.bytes_written.load(Ordering::Relaxed)
    }
}
