//! An advisory lock that keeps two jobs out of one destination.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use videscopy_fs_adapter::walk::LOCK_FILE;

pub(crate) struct DestinationLock {
    file: File,
    path: PathBuf,
}

impl DestinationLock {
    pub(crate) fn acquire(destination: &Path) -> Result<Self> {
        fs::create_dir_all(destination)
            .with_context(|| format!("cannot create {}", destination.display()))?;
        let path = destination.join(LOCK_FILE);
        // Opening a link would create or lock a file somewhere else.
        if path.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
            bail!("{} is a link; remove it and try again", path.display());
        }
        loop {
            let file = OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&path)
                .with_context(|| format!("cannot lock {}", destination.display()))?;
            match file.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock) => {
                    bail!("another job is writing to {}", destination.display())
                }
                Err(TryLockError::Error(e)) => {
                    return Err(e).context("cannot lock the destination");
                }
            }
            // The previous holder may have removed the file we just opened.
            let ours = file.try_clone().and_then(same_file::Handle::from_file)?;
            if same_file::Handle::from_path(&path).is_ok_and(|now| now == ours) {
                return Ok(Self { file, path });
            }
        }
    }
}

impl Drop for DestinationLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = self.file.unlock();
    }
}
