//! Removing destination files the source no longer has: recoverably, and never
//! most of the destination without being told to.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use tracing::{error, info, warn};
use videscopy_domain::config::JobConfig;
use videscopy_domain::policy::AttributeFilter;
use videscopy_fs_adapter::file_attributes;
use videscopy_fs_adapter::walk::{QUARANTINE_DIR, is_reserved_name};

use crate::filter::{attrs_match_any, glob_match};
use crate::paths::path_key;

/// Below this many candidates the percentage limit does not apply.
const SMALL_PURGE: u64 = 10;

#[derive(Debug, Default)]
pub(crate) struct PurgeOutcome {
    pub purged: u64,
    /// Size of the purged files.
    pub bytes: u64,
    /// Files that could not be removed.
    pub failed: Vec<PathBuf>,
    /// Number of files left alone because removing them looked like a mistake.
    pub refused: Option<u64>,
    pub paths: Vec<PathBuf>,
}

/// Files under the destination that no source accounts for, and how many it
/// keeps.
fn candidates(
    config: &JobConfig,
    expected: &HashSet<PathBuf>,
    protected: &HashSet<PathBuf>,
) -> (Vec<PathBuf>, u64) {
    let filter = &config.filter;
    let mut found = Vec::new();
    let mut kept = 0u64;
    // A manual stack avoids recursion limits on deep trees.
    let mut stack = vec![config.destination.clone()];

    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            // `file_type` does not follow links; junctions and symlinks are
            // left alone so nothing outside the destination is ever touched.
            let Ok(file_type) = entry.file_type() else { continue };
            if file_type.is_symlink() {
                continue;
            }
            // An item an attribute exclude matches is not ours to remove.
            let excluded = |attrs: &AttributeFilter| {
                entry
                    .metadata()
                    .is_ok_and(|meta| attrs_match_any(attrs, file_attributes(&path, &meta)))
            };
            if file_type.is_dir() {
                if name != QUARANTINE_DIR
                    && !protected.contains(&path_key(&path))
                    && !filter.exclude_dirs.iter().any(|pat| glob_match(pat, &name))
                    && !excluded(&filter.exclude_dir_attrs)
                {
                    stack.push(path);
                }
            } else if expected.contains(&path_key(&path)) {
                kept += 1;
            } else if !(is_reserved_name(&name) && !name.starts_with(".vcpart-"))
                && !filter.exclude_files.iter().any(|pat| glob_match(pat, &name))
                && !excluded(&filter.exclude_file_attrs)
            {
                found.push(path);
            }
        }
    }
    (found, kept)
}

fn run_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{seconds}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

fn quarantine(path: &Path, destination: &Path, run: &Path) -> std::io::Result<()> {
    let relative = path.strip_prefix(destination).map_err(std::io::Error::other)?;
    let target = run.join(relative);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(path, target)
}

pub(crate) fn purge_orphans(
    expected: &HashSet<PathBuf>,
    protected: &HashSet<PathBuf>,
    config: &JobConfig,
    log_file: Option<&Path>,
) -> PurgeOutcome {
    let policy = &config.purge;
    let (mut found, kept) = candidates(config, expected, protected);
    // The job's own log may live in the destination.
    if let Some(log) = log_file {
        found.retain(|path| !same_file::is_same_file(path, log).unwrap_or(false));
    }
    let mut outcome = PurgeOutcome::default();
    let count = found.len() as u64;

    let empty_source = expected.is_empty() && count > 0;
    let too_many = count > SMALL_PURGE
        && count * 100 > u64::from(policy.max_percent) * (count + kept);
    // A limit of 100% never counts as "too many", but an empty source is
    // refused whatever the limit: it usually means a drive is not mounted.
    if empty_source || too_many {
        error!(
            candidates = count,
            kept,
            limit_percent = policy.max_percent,
            "purge refused: it would remove too much of the destination"
        );
        outcome.refused = Some(count);
    }

    if config.dry_run {
        for path in &found {
            info!(path = %path.display(), "dry-run: would purge");
        }
        return outcome;
    }
    if outcome.refused.is_some() {
        return outcome;
    }

    let trash = config.destination.join(QUARANTINE_DIR);
    // A linked quarantine would carry purged files out of the destination.
    if !policy.permanent
        && trash.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink())
    {
        error!(path = %trash.display(), "the quarantine folder is a link; nothing purged");
        outcome.failed = found;
        return outcome;
    }
    let run = trash.join(run_id());
    for path in found {
        let size = path.symlink_metadata().map_or(0, |m| m.len());
        let removed = if policy.permanent {
            std::fs::remove_file(&path)
        } else {
            quarantine(&path, &config.destination, &run)
        };
        match removed {
            Ok(()) => {
                info!(path = %path.display(), "purged");
                outcome.purged += 1;
                outcome.bytes += size;
                outcome.paths.push(path);
            }
            Err(e) => {
                warn!(path = %path.display(), error = %e, "purge failed");
                outcome.failed.push(path);
            }
        }
    }
    outcome
}
