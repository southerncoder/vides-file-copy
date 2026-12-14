use std::path::PathBuf;
use std::time::SystemTime;

/// Whole seconds since the Unix epoch, negative before it.
pub fn unix_secs(time: SystemTime) -> i64 {
    match time.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(after) => after.as_secs() as i64,
        Err(before) => -(before.duration().as_secs() as i64),
    }
}

/// A single entry produced by the directory walker (file or directory).
#[derive(Debug, Clone)]
pub struct WalkEntry {
    /// Absolute path of this entry.
    pub path: PathBuf,
    /// True if this is a directory.
    pub is_dir: bool,
    /// A symbolic link or junction. Never descended into.
    pub is_symlink: bool,
    /// File size in bytes; 0 for directories.
    pub size: u64,
    /// Last-write time as Unix timestamp (seconds).
    pub modified_secs: i64,
    /// Windows `dwFileAttributes` bitmask; see [`crate::file_attributes`].
    pub file_attributes: u32,
}

/// Folder that purged files are moved into.
pub const QUARANTINE_DIR: &str = ".videscopy-trash";
/// Held while a job writes into a destination.
pub const LOCK_FILE: &str = ".videscopy.lock";

/// Names VidesCopy keeps for itself; they are never copied from a source.
pub fn is_reserved_name(name: &str) -> bool {
    name == QUARANTINE_DIR || name == LOCK_FILE || name.starts_with(crate::copy::TEMP_PREFIX)
}
