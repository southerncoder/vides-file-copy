use std::path::PathBuf;

/// A single entry produced by the directory walker (file or directory).
#[derive(Debug, Clone)]
pub struct WalkEntry {
    /// Absolute path of this entry.
    pub path: PathBuf,
    /// True if this is a directory.
    pub is_dir: bool,
    /// File size in bytes; 0 for directories.
    pub size: u64,
    /// Last-write time as Unix timestamp (seconds).
    pub modified_secs: i64,
    /// Windows `dwFileAttributes` bitmask; 0 on non-Windows.
    pub file_attributes: u32,
}
