//! Filling the temporary file with `CopyFileExW`, which keeps alternate data
//! streams. Its timestamps and attributes are then reset to those of a new file
//! unless the options ask for the source's.

use std::ffi::c_void;
use std::fs;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{FileTimesExt, MetadataExt};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::SystemTime;

use windows::Win32::Foundation::{ERROR_REQUEST_ABORTED, HANDLE};
use windows::Win32::Storage::FileSystem::{
    COPY_FILE_FAIL_IF_EXISTS, COPY_FILE_NO_BUFFERING, COPYPROGRESSROUTINE_PROGRESS, CopyFileExW,
    FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES, LPPROGRESS_ROUTINE_CALLBACK_REASON,
    PROGRESS_CANCEL, PROGRESS_CONTINUE, SetFileAttributesW,
};
use windows::core::PCWSTR;

use crate::adapter::CopyOptions;
use crate::error::FsError;

/// Null-terminated UTF-16, in the `\\?\` form that allows long paths.
pub(crate) fn wide(path: &Path) -> io::Result<Vec<u16>> {
    let full = std::path::absolute(path)?;
    let text = full.as_os_str().to_string_lossy();
    let prefix = if text.starts_with(r"\\?\") {
        ""
    } else if text.starts_with(r"\\") {
        r"\\?\UNC"
    } else {
        r"\\?\"
    };
    let skip = usize::from(prefix.ends_with("UNC"));
    let units = full.as_os_str().encode_wide().skip(skip);
    Ok(prefix.encode_utf16().chain(units).chain(Some(0)).collect())
}

pub(crate) fn set_attributes(path: &Path, attributes: u32) -> io::Result<()> {
    let name = wide(path)?;
    // SAFETY: `name` is null-terminated and outlives the call.
    unsafe { SetFileAttributesW(PCWSTR(name.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(attributes)) }
        .map_err(io::Error::other)
}

unsafe extern "system" fn progress(
    _total_size: i64,
    total_copied: i64,
    _stream_size: i64,
    _stream_copied: i64,
    _stream: u32,
    _reason: LPPROGRESS_ROUTINE_CALLBACK_REASON,
    _source: HANDLE,
    _destination: HANDLE,
    data: *const c_void,
) -> COPYPROGRESSROUTINE_PROGRESS {
    // SAFETY: `data` is the `&CopyOptions` passed to `CopyFileExW`, which is
    // borrowed for the whole call.
    let options = unsafe { &*data.cast::<CopyOptions>() };
    // Unwinding must not cross into the OS; a panic cancels the copy.
    let keep_going = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if let Some(counter) = &options.progress_counter {
            counter.store(total_copied as u64, Ordering::Relaxed);
        }
        if total_copied > 0
            && let Some(hook) = &options.on_block
        {
            hook.run();
        }
        // Blocks while paused.
        options.control.as_deref().is_none_or(|c| c.checkpoint())
    }));
    match keep_going {
        Ok(true) => PROGRESS_CONTINUE,
        _ => PROGRESS_CANCEL,
    }
}

pub(crate) fn write_temp(
    src: &Path,
    dst: &Path,
    temp: &Path,
    options: &CopyOptions,
) -> Result<u64, FsError> {
    let from = wide(src).map_err(|e| FsError::io(src.display(), e))?;
    let to = wide(temp).map_err(|e| FsError::io(dst.display(), e))?;
    // Read first: the copy can move the source's last-access time.
    let source = fs::metadata(src).map_err(|e| FsError::io(src.display(), e))?;
    let mut flags = COPY_FILE_FAIL_IF_EXISTS;
    if options.no_cache {
        flags |= COPY_FILE_NO_BUFFERING;
    }

    // SAFETY: both names are null-terminated, and `options` outlives the call.
    let copied = unsafe {
        CopyFileExW(
            PCWSTR(from.as_ptr()),
            PCWSTR(to.as_ptr()),
            Some(progress),
            Some((options as *const CopyOptions).cast()),
            None,
            flags,
        )
    };
    if let Err(e) = copied {
        // Recover the Win32 code from the HRESULT, for retries and fatal codes.
        let code = e.code().0 & 0xFFFF;
        // Only that code is the cancel; a copy can also fail while it happens.
        if code == ERROR_REQUEST_ABORTED.0 as i32
            && options.control.as_deref().is_some_and(|c| c.is_cancelled())
        {
            return Err(FsError::Cancelled);
        }
        return Err(FsError::io(src.display(), io::Error::from_raw_os_error(code)));
    }

    let failed = |e| FsError::io(dst.display(), e);
    let attributes = fs::metadata(temp).map_err(failed)?.file_attributes();
    // Read-only and friends would stop the file from being opened below.
    set_attributes(temp, FILE_ATTRIBUTE_NORMAL.0).map_err(failed)?;
    let file = fs::File::options().write(true).open(temp).map_err(failed)?;
    let modified = match options.set_date {
        Some(seconds) => Some(crate::copy::unix_time(seconds)),
        None => (!options.copy_timestamps).then(SystemTime::now),
    };
    let mut times = fs::FileTimes::new();
    if let Some(modified) = modified {
        times = times.set_modified(modified);
    }
    // The copy keeps only the last write time by itself.
    if options.copy_timestamps {
        times = times
            .set_accessed(source.accessed().map_err(failed)?)
            .set_created(source.created().map_err(failed)?);
    }
    file.set_times(times).map_err(failed)?;
    file.sync_all().map_err(failed)?;
    let bytes = file.metadata().map_err(failed)?.len();
    drop(file);
    if options.copy_attributes {
        set_attributes(temp, attributes).map_err(failed)?;
    }
    Ok(bytes)
}
