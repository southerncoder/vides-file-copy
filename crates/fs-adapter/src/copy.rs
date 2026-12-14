//! Copy into a temporary file beside the destination, then rename over it, so
//! a destination is always either the old file or the complete new one.

use std::fs;
use std::io;
#[cfg(not(windows))]
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use tracing::{debug, warn};

use crate::adapter::{CopyOptions, apply_attribute_mutation};
#[cfg(not(windows))]
use crate::adapter::copy_timestamps;
use crate::error::FsError;

/// Prefix of the temporary files; a crash can leave one behind.
pub const TEMP_PREFIX: &str = ".vcpart-";

/// Removes the temporary file unless it was renamed into place.
struct Temp {
    path: PathBuf,
    keep: bool,
}

impl Drop for Temp {
    fn drop(&mut self) {
        if self.keep {
            return;
        }
        // A read-only mutation may already have been applied.
        let _ = set_readonly(&self.path, false);
        if let Err(e) = fs::remove_file(&self.path)
            && e.kind() != io::ErrorKind::NotFound
        {
            warn!(path = %self.path.display(), error = %e, "failed to remove temporary file");
        }
    }
}

/// Windows refuses to replace or delete a read-only file, so clear the flag.
#[cfg(windows)]
#[allow(clippy::permissions_set_readonly_false)]
fn set_readonly(path: &Path, readonly: bool) -> io::Result<()> {
    let mut perms = fs::metadata(path)?.permissions();
    perms.set_readonly(readonly);
    fs::set_permissions(path, perms)
}

/// Elsewhere a rename needs only the folder to be writable, and clearing the
/// flag would make the file writable by everyone, through any other links.
#[cfg(not(windows))]
fn set_readonly(_path: &Path, _readonly: bool) -> io::Result<()> {
    Ok(())
}

fn temp_path(dir: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    dir.join(format!("{TEMP_PREFIX}{}-{n}", std::process::id()))
}

pub fn copy_atomic(src: &Path, dst: &Path, options: &CopyOptions) -> Result<u64, FsError> {
    let dir = match dst.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    fs::create_dir_all(dir).map_err(|e| FsError::io(dir.display(), e))?;

    // Recreate a link as a link. This comes before the same-file check, which
    // follows links.
    #[cfg(unix)]
    if fs::symlink_metadata(src).is_ok_and(|m| m.file_type().is_symlink()) {
        return copy_link(src, dst, dir);
    }

    // Reading a pipe or device can wait forever, and so can opening one to
    // compare it below.
    let special = |p: &Path| fs::metadata(p).is_ok_and(|m| !m.is_file() && !m.is_dir());
    if special(src) {
        let kind = io::Error::new(io::ErrorKind::Unsupported, "not a regular file");
        return Err(FsError::io(src.display(), kind));
    }

    // A junction or hard link can make two paths name one file.
    if !special(dst) && same_file::is_same_file(src, dst).unwrap_or(false) {
        let same = io::Error::new(
            io::ErrorKind::InvalidInput,
            "source and destination are the same file",
        );
        return Err(FsError::io(dst.display(), same));
    }

    // A link is replaced, not written through, so its target's flag is not ours.
    let readonly = fs::symlink_metadata(dst)
        .is_ok_and(|m| !m.file_type().is_symlink() && m.permissions().readonly());
    if readonly && !options.force_overwrite_readonly {
        let denied = io::Error::new(io::ErrorKind::PermissionDenied, "destination is read-only");
        return Err(FsError::io(dst.display(), denied));
    }

    let mut temp = Temp { path: temp_path(dir), keep: false };
    let before = stamp(src);
    // Reading the file can move its last-access time.
    #[cfg(not(windows))]
    let source = fs::metadata(src).map_err(|e| FsError::io(src.display(), e))?;
    #[cfg(windows)]
    let bytes = crate::windows_copy::write_temp(src, dst, &temp.path, options)?;
    #[cfg(not(windows))]
    let bytes = write_temp(src, dst, &temp.path, options)?;
    if stamp(src) != before {
        return Err(FsError::SourceChanged { path: src.display().to_string() });
    }

    // The native Windows copy already carries the source's times.
    #[cfg(not(windows))]
    if options.copy_timestamps {
        copy_timestamps(&source, &temp.path).map_err(|e| FsError::io(dst.display(), e))?;
    }
    #[cfg(not(windows))]
    if let Some(seconds) = options.set_date {
        fs::File::open(&temp.path)
            .and_then(|f| f.set_modified(unix_time(seconds)))
            .map_err(|e| FsError::io(dst.display(), e))?;
    }
    // After the times: a read-only mode would stop them being set.
    #[cfg(unix)]
    copy_unix_metadata(src, &temp.path).map_err(|e| FsError::io(dst.display(), e))?;
    #[cfg(windows)]
    if let Some(fields) = &options.security {
        crate::security::copy_security(src, &temp.path, fields)
            .map_err(|e| FsError::io(dst.display(), e))?;
    }
    apply_attribute_mutation(&temp.path, &options.attribute_mutation)
        .map_err(|e| FsError::io(dst.display(), e))?;

    if readonly {
        set_readonly(dst, false).map_err(|e| FsError::io(dst.display(), e))?;
    }
    if let Err(e) = fs::rename(&temp.path, dst) {
        if readonly {
            let _ = set_readonly(dst, true);
        }
        return Err(FsError::io(dst.display(), e));
    }
    temp.keep = true;

    #[cfg(unix)]
    fs::File::open(dir)
        .and_then(|d| d.sync_all())
        .map_err(|e| FsError::io(dir.display(), e))?;

    debug!(src = %src.display(), dst = %dst.display(), bytes, "file copied");
    Ok(bytes)
}

#[cfg(unix)]
fn copy_link(src: &Path, dst: &Path, dir: &Path) -> Result<u64, FsError> {
    let target = fs::read_link(src).map_err(|e| FsError::io(src.display(), e))?;
    let mut temp = Temp { path: temp_path(dir), keep: false };
    std::os::unix::fs::symlink(target, &temp.path)
        .and_then(|()| fs::rename(&temp.path, dst))
        .map_err(|e| FsError::io(dst.display(), e))?;
    temp.keep = true;
    Ok(0)
}

/// Permission bits, then extended attributes where the filesystem takes them.
#[cfg(unix)]
fn copy_unix_metadata(src: &Path, temp: &Path) -> io::Result<()> {
    if let Ok(names) = xattr::list(src) {
        for name in names {
            if let Ok(Some(value)) = xattr::get(src, &name)
                && let Err(e) = xattr::set(temp, &name, &value)
            {
                warn!(path = %src.display(), attribute = ?name, error = %e, "attribute not copied");
            }
        }
    }
    let result = fs::set_permissions(temp, fs::metadata(src)?.permissions());
    allow_no_permissions(src, result)
}

/// FAT, exFAT and some network mounts keep no permissions: warn, do not fail.
#[cfg(unix)]
pub(crate) fn allow_no_permissions(path: &Path, result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(e)
            if e.raw_os_error().is_some_and(|code| {
                [libc::EPERM, libc::ENOTSUP, libc::EOPNOTSUPP].contains(&code)
            }) =>
        {
            warn!(path = %path.display(), error = %e, "permissions not changed");
            Ok(())
        }
        result => result,
    }
}

pub(crate) fn unix_time(seconds: i64) -> std::time::SystemTime {
    let offset = std::time::Duration::from_secs(seconds.unsigned_abs());
    match seconds >= 0 {
        true => std::time::UNIX_EPOCH + offset,
        false => std::time::UNIX_EPOCH - offset,
    }
}

/// Size and modification time, enough to notice a file being rewritten.
pub fn stamp(path: &Path) -> Option<(u64, std::time::SystemTime)> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

#[cfg(not(windows))]
/// Stream `src` into `temp` and flush it to disk. Errors name `dst`, not the
/// temporary file.
fn write_temp(src: &Path, dst: &Path, temp: &Path, options: &CopyOptions) -> Result<u64, FsError> {
    let block = match options.block_size {
        0 => 256 * 1024,
        n => n as usize,
    };
    let counter = options.progress_counter.as_deref();
    if let Some(counter) = counter {
        counter.store(0, Ordering::Relaxed); // retries start from zero
    }

    let mut input = fs::File::open(src).map_err(|e| FsError::io(src.display(), e))?;
    let mut output = fs::File::create_new(temp).map_err(|e| FsError::io(dst.display(), e))?;
    let mut buf = vec![0u8; block];
    let mut total = 0u64;
    loop {
        if options.control.as_deref().is_some_and(|c| !c.checkpoint()) {
            return Err(FsError::Cancelled);
        }
        let n = input.read(&mut buf).map_err(|e| FsError::io(src.display(), e))?;
        if n == 0 {
            break;
        }
        output.write_all(&buf[..n]).map_err(|e| FsError::io(dst.display(), e))?;
        total += n as u64;
        if let Some(counter) = counter {
            counter.store(total, Ordering::Relaxed);
        }
        if let Some(hook) = &options.on_block {
            hook.run();
        }
    }
    output.sync_all().map_err(|e| FsError::io(dst.display(), e))?;
    Ok(total)
}
