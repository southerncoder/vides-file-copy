use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::Arc;

use crossbeam_channel::Sender;
use tracing::warn;

use videscopy_domain::JobControl;
use videscopy_domain::config::JobConfig;
use videscopy_domain::policy::{AttributeMutation, SecurityCopyFields};

use crate::error::FsError;
use crate::walk::WalkEntry;

// Windows file attribute constants (used for set/clear mutations). The first
// two also describe files elsewhere; see [`file_attributes`].
const ATTR_READONLY: u32 = 0x0001;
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

/// The attribute bits of `path`, as Windows numbers them.
#[cfg(windows)]
pub fn file_attributes(_path: &Path, meta: &Metadata) -> u32 {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes()
}

/// The attribute bits of `path`, as Windows numbers them. Unix has two:
/// read-only, meaning no owner write permission, and hidden, meaning a name
/// that starts with a dot. The names VidesCopy keeps for itself are not hidden.
#[cfg(not(windows))]
pub fn file_attributes(path: &Path, meta: &Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;

    let mut attributes = 0;
    if meta.permissions().mode() & 0o200 == 0 {
        attributes |= ATTR_READONLY;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if name.starts_with('.') && !crate::walk::is_reserved_name(&name) {
        attributes |= ATTR_HIDDEN;
    }
    attributes
}

/// Test hook run after each block; lets tests change things mid-copy.
#[derive(Clone)]
pub struct BlockHook(Arc<dyn Fn() + Send + Sync>);

impl BlockHook {
    pub fn new(f: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }

    pub(crate) fn run(&self) {
        (self.0)()
    }
}

impl std::fmt::Debug for BlockHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BlockHook")
    }
}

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
    pub on_block: Option<BlockHook>,
    /// Checked between blocks so cancel and pause apply mid-file.
    pub control: Option<Arc<JobControl>>,
    /// Modification time to give the copy instead, in Unix seconds.
    pub set_date: Option<i64>,
    /// Owner, group and access lists to take from the source (Windows).
    pub security: Option<SecurityCopyFields>,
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
pub struct LocalAdapter;

impl LocalAdapter {
    pub fn new(_config: Arc<JobConfig>) -> Self {
        Self
    }
}

impl FilesystemAdapter for LocalAdapter {
    fn copy_file(&self, src: &Path, dst: &Path, options: &CopyOptions) -> Result<u64, FsError> {
        crate::copy::copy_atomic(src, dst, options)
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
        if crate::walk::is_reserved_name(&entry.file_name().to_string_lossy()) {
            continue;
        }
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

        let walk_entry = WalkEntry {
            path: path.clone(),
            is_dir: meta.is_dir(),
            is_symlink: meta.file_type().is_symlink(),
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified_secs,
            file_attributes: file_attributes(&path, &meta),
        };

        let enter = meta.is_dir() && descend(&walk_entry);

        // Send; if receiver is gone, stop walking.
        if tx.send(walk_entry).is_err() {
            break;
        }

        if enter
            && let Err(e) = walk_recursive(&path, tx, descend, unreadable) {
                warn!(path = %path.display(), error = %e, "unreadable folder; skipping");
                unreadable.push(path);
            }
    }
    Ok(())
}

/// Apply `/+R`, `/-R`, etc. attribute mutations to `dst` after it has been copied.
/// On Unix only read-only exists: set removes every write bit, clear gives the
/// owner write. Validation refuses the other attributes there.
pub(crate) fn apply_attribute_mutation(dst: &Path, mutation: &AttributeMutation) -> io::Result<()> {
    #[cfg(windows)]
    {
        use videscopy_domain::policy::AttributeFilter;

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
            return Ok(());
        }

        // Read current attributes, apply set/clear, write back.
        // std::fs::set_permissions only controls the readonly bit;
        // for the full bitmask we use the Windows API via std::os::windows::fs.
        let meta = fs::metadata(dst)?;
        use std::os::windows::fs::MetadataExt;
        let mut attrs = meta.file_attributes();
        attrs |= set_mask;
        attrs &= !clear_mask;

        crate::windows_copy::set_attributes(dst, attrs)
    }

    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;

        let mode = fs::metadata(dst)?.permissions().mode();
        // Clear wins, as it does on Windows.
        let wanted = if mutation.clear.readonly {
            mode | 0o200
        } else if mutation.set.readonly {
            mode & !0o222
        } else {
            mode
        };
        if wanted != mode {
            fs::set_permissions(dst, fs::Permissions::from_mode(wanted))?;
        }
        Ok(())
    }
}

/// Copy file timestamps from src to dst.
/// On Windows this is fully supported; on POSIX, only mtime is reliably settable.
#[cfg(not(windows))]
pub(crate) fn copy_timestamps(src: &Path, dst: &Path) -> io::Result<()> {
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
