use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crossbeam_channel::Sender;
use tracing::{debug, warn};

use videcopy_domain::config::JobConfig;
use videcopy_domain::policy::AttributeMutation;

use crate::error::FsError;
use crate::walk::WalkEntry;

// Windows file attribute constants (used for set/clear mutations)
#[cfg(windows)]
const ATTR_READONLY: u32 = 0x0001;
#[cfg(windows)]
const ATTR_HIDDEN: u32 = 0x0002;
#[cfg(windows)]
const ATTR_SYSTEM: u32 = 0x0004;
#[cfg(windows)]
const ATTR_ARCHIVE: u32 = 0x0020;
#[cfg(windows)]
const ATTR_COMPRESSED: u32 = 0x0800;
#[cfg(windows)]
const ATTR_NOT_INDEXED: u32 = 0x2000;
#[cfg(windows)]
const ATTR_ENCRYPTED: u32 = 0x4000;
#[cfg(windows)]
const ATTR_TEMPORARY: u32 = 0x0100;
#[cfg(windows)]
const ATTR_OFFLINE: u32 = 0x1000;

/// Options for a single file copy operation.
#[derive(Debug, Clone, Default)]
pub struct CopyOptions {
    /// Copy file attributes after transfer.
    pub copy_attributes: bool,
    /// Copy timestamps after transfer.
    pub copy_timestamps: bool,
    /// Bypass OS page cache (O_DIRECT / FILE_FLAG_NO_BUFFERING).
    pub no_cache: bool,
    /// Force overwrite of read-only destination file.
    pub force_overwrite_readonly: bool,
    /// /+R /-R etc. attribute mutations to apply after copy.
    pub attribute_mutation: AttributeMutation,
    /// I/O block size for chunked copy (bytes). 0 = use platform `copy_file`.
    pub block_size: u64,
    /// Atomic counter updated with bytes written during chunked copy.
    /// When `Some`, a manual read+write loop is used so the counter reflects
    /// in-flight progress rather than only the final total.
    pub progress_counter: Option<Arc<AtomicU64>>,
}

/// Trait representing all filesystem operations needed by the engine.
/// Implemented by [`LocalAdapter`] for local/UNC paths.
pub trait FilesystemAdapter: Send + Sync + 'static {
    /// Copy a single file from `src` to `dst`.
    fn copy_file(&self, src: &Path, dst: &Path, options: &CopyOptions) -> Result<u64, FsError>;

    /// Delete a file.
    fn delete_file(&self, path: &Path) -> Result<(), FsError>;

    /// Create a directory (and all ancestors).
    fn create_dir_all(&self, path: &Path) -> Result<(), FsError>;

    /// Walk `root` recursively and send [`WalkEntry`] items to `tx`.
    /// Caller should call this from a thread pool.
    ///
    /// A directory for which `descend` returns `false` is sent but never read.
    ///
    /// Unreadable entries below `root` are skipped; their paths are
    /// returned. `Err` means `root` itself could not be read.
    fn walk(
        &self,
        root: &Path,
        tx: Sender<WalkEntry>,
        descend: &dyn Fn(&WalkEntry) -> bool,
    ) -> Result<Vec<PathBuf>, FsError>;
}

/// Standard local filesystem adapter (and UNC paths on Windows).
pub struct LocalAdapter {
    config: Arc<JobConfig>,
}

impl LocalAdapter {
    pub fn new(config: Arc<JobConfig>) -> Self {
        Self { config }
    }
}

impl FilesystemAdapter for LocalAdapter {
    fn copy_file(&self, src: &Path, dst: &Path, options: &CopyOptions) -> Result<u64, FsError> {
        // Ensure destination directory exists.
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| FsError::io(parent.display(), e))?;
        }

        // A junction or hard link can make two paths name one file; creating
        // `dst` would then truncate the source.
        if same_file::is_same_file(src, dst).unwrap_or(false) {
            let same = io::Error::new(
                io::ErrorKind::InvalidInput,
                "source and destination are the same file",
            );
            return Err(FsError::io(dst.display(), same));
        }

        // If destination is read-only and we're allowed to overwrite, clear it.
        if options.force_overwrite_readonly && dst.exists() {
            #[cfg(windows)]
            {
                let mut perms = fs::metadata(dst)
                    .map_err(|e| FsError::io(dst.display(), e))?
                    .permissions();
                if perms.readonly() {
                    perms.set_readonly(false);
                    fs::set_permissions(dst, perms)
                        .map_err(|e| FsError::io(dst.display(), e))?;
                }
            }
        }

        let bytes = if options.progress_counter.is_some() {
            // Chunked copy: read/write in fixed blocks so the atomic counter
            // reflects in-flight progress rather than only the final total.
            let block = if options.block_size > 0 {
                options.block_size as usize
            } else {
                256 * 1024 // 256 KiB default
            };
            let counter = options.progress_counter.as_ref().unwrap();
            // Reset counter so retries start from 0.
            counter.store(0, Ordering::Relaxed);
            let mut src_file = fs::File::open(src).map_err(|e| FsError::io(src.display(), e))?;
            let mut dst_file = fs::File::create(dst).map_err(|e| FsError::io(dst.display(), e))?;
            let mut buf = vec![0u8; block];
            let mut total = 0u64;
            loop {
                let n = src_file.read(&mut buf).map_err(|e| FsError::io(src.display(), e))?;
                if n == 0 {
                    break;
                }
                dst_file.write_all(&buf[..n]).map_err(|e| FsError::io(dst.display(), e))?;
                total += n as u64;
                counter.store(total, Ordering::Relaxed);
            }
            total
        } else {
            fs::copy(src, dst).map_err(|e| FsError::io(src.display(), e))?
        };

        if options.copy_timestamps {
            self.copy_timestamps_impl(src, dst);
        }

        // Apply attribute mutations (/+R /-R etc.) after the copy.
        apply_attribute_mutation(dst, &options.attribute_mutation);

        debug!(src = %src.display(), dst = %dst.display(), bytes, "file copied");
        Ok(bytes)
    }

    fn delete_file(&self, path: &Path) -> Result<(), FsError> {
        fs::remove_file(path).map_err(|e| FsError::io(path.display(), e))
    }

    fn create_dir_all(&self, path: &Path) -> Result<(), FsError> {
        fs::create_dir_all(path).map_err(|e| FsError::io(path.display(), e))
    }

    fn walk(
        &self,
        root: &Path,
        tx: Sender<WalkEntry>,
        descend: &dyn Fn(&WalkEntry) -> bool,
    ) -> Result<Vec<PathBuf>, FsError> {
        let mut unreadable = Vec::new();
        walk_recursive(root, &tx, descend, &mut unreadable)?;
        Ok(unreadable)
    }
}

impl LocalAdapter {
    /// Best-effort timestamp copy. Logs a warning if unavailable on this platform.
    fn copy_timestamps_impl(&self, src: &Path, dst: &Path) {
        match copy_timestamps(src, dst) {
            Ok(()) => {}
            Err(e) => warn!(
                src = %src.display(),
                dst = %dst.display(),
                error = %e,
                "timestamp copy not fully supported on this platform"
            ),
        }
    }
}

/// Recursively walk `dir`, sending each entry to `tx`.
fn walk_recursive(
    dir: &Path,
    tx: &Sender<WalkEntry>,
    descend: &dyn Fn(&WalkEntry) -> bool,
    unreadable: &mut Vec<PathBuf>,
) -> Result<(), FsError> {
    let read_dir = fs::read_dir(dir).map_err(|e| FsError::io(dir.display(), e))?;

    for entry_result in read_dir {
        let entry = match entry_result {
            Ok(entry) => entry,
            Err(e) => {
                warn!(path = %dir.display(), error = %e, "unreadable entry; skipping");
                unreadable.push(dir.to_path_buf());
                continue;
            }
        };
        let path = entry.path();
        let meta = match entry.metadata() {
            Ok(meta) => meta,
            Err(e) => {
                warn!(path = %path.display(), error = %e, "unreadable entry; skipping");
                unreadable.push(path);
                continue;
            }
        };

        let modified_secs = meta
            .modified()
            .ok()
            .and_then(|t| {
                t.duration_since(std::time::SystemTime::UNIX_EPOCH).ok()
            })
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        #[cfg(windows)]
        let file_attributes = {
            use std::os::windows::fs::MetadataExt;
            meta.file_attributes()
        };
        #[cfg(not(windows))]
        let file_attributes: u32 = 0;

        let walk_entry = WalkEntry {
            path: path.clone(),
            is_dir: meta.is_dir(),
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified_secs,
            file_attributes,
        };

        let enter = meta.is_dir() && descend(&walk_entry);

        // Send; if receiver is gone, stop walking.
        if tx.send(walk_entry).is_err() {
            break;
        }

        if enter {
            if let Err(e) = walk_recursive(&path, tx, descend, unreadable) {
                warn!(path = %path.display(), error = %e, "unreadable folder; skipping");
                unreadable.push(path);
            }
        }
    }
    Ok(())
}

/// Apply `/+R`, `/-R`, etc. attribute mutations to `dst` after it has been copied.
/// No-op on non-Windows; on Windows uses SetFileAttributesW via std permissions.
fn apply_attribute_mutation(dst: &Path, mutation: &AttributeMutation) {
    #[cfg(windows)]
    {
        use videcopy_domain::policy::AttributeFilter;

        fn filter_to_mask(f: &AttributeFilter) -> u32 {
            let mut m = 0u32;
            if f.readonly    { m |= ATTR_READONLY; }
            if f.hidden      { m |= ATTR_HIDDEN; }
            if f.system      { m |= ATTR_SYSTEM; }
            if f.archive     { m |= ATTR_ARCHIVE; }
            if f.compressed  { m |= ATTR_COMPRESSED; }
            if f.not_indexed { m |= ATTR_NOT_INDEXED; }
            if f.encrypted   { m |= ATTR_ENCRYPTED; }
            if f.temporary   { m |= ATTR_TEMPORARY; }
            if f.offline     { m |= ATTR_OFFLINE; }
            m
        }

        let set_mask   = filter_to_mask(&mutation.set);
        let clear_mask = filter_to_mask(&mutation.clear);
        if set_mask == 0 && clear_mask == 0 {
            return;
        }

        // Read current attributes, apply set/clear, write back.
        // std::fs::set_permissions only controls the readonly bit;
        // for the full bitmask we use the Windows API via std::os::windows::fs.
        let Ok(meta) = fs::metadata(dst) else { return };
        use std::os::windows::fs::MetadataExt;
        let mut attrs = meta.file_attributes();
        attrs |= set_mask;
        attrs &= !clear_mask;

        // SetFileAttributes via the windows-sys crate is the cleanest path,
        // but to avoid adding a heavy dependency we use a raw extern declaration.
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = dst.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: wide is a valid null-terminated UTF-16 path; attrs is a valid u32.
        unsafe {
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn SetFileAttributesW(lpFileName: *const u16, dwFileAttributes: u32) -> i32;
            }
            SetFileAttributesW(wide.as_ptr(), attrs);
        }
    }

    #[cfg(not(windows))]
    {
        let _ = (dst, mutation);
    }
}

/// Copy file timestamps from src to dst.
/// On Windows this is fully supported; on POSIX, only mtime is reliably settable.
fn copy_timestamps(src: &Path, dst: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        // Use std FileTimes — set modified time only for now.
        // Full CREATION time copy requires winapi; flagged as partial in F-META-01.
        let src_meta = fs::metadata(src)?;
        let modified = src_meta.modified()?;
        // std::fs::FileTimes is stabilized in Rust 1.75+
        let times = fs::FileTimes::new().set_modified(modified);
        let dst_file = fs::OpenOptions::new().write(true).open(dst)?;
        dst_file.set_times(times)?;
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // Set atime + mtime via utime.
        let src_meta = fs::metadata(src)?;
        let atime = src_meta.atime();
        let mtime = src_meta.mtime();
        // libc::utimes is available but requires unsafe; use std::fs::FileTimes.
        let modified = src_meta.modified()?;
        let accessed = src_meta.accessed()?;
        let times = fs::FileTimes::new()
            .set_modified(modified)
            .set_accessed(accessed);
        let dst_file = fs::OpenOptions::new().write(true).open(dst)?;
        dst_file.set_times(times)?;
        let _ = (atime, mtime); // suppress unused warning
    }

    #[cfg(not(any(windows, unix)))]
    {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "timestamp copy not supported on this platform",
        ));
    }

    Ok(())
}
