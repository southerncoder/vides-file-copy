//! Path comparisons that must agree with how the filesystem resolves names.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use videcopy_domain::config::JobConfig;

/// Comparison key for a path: case-folded where the default filesystem ignores
/// case (Windows, macOS). On a case-sensitive Mac volume this only makes purge
/// and collision handling more cautious.
pub(crate) fn path_key(path: &Path) -> PathBuf {
    if !cfg!(any(windows, target_os = "macos")) {
        return path.to_path_buf();
    }
    let name = path.to_string_lossy();
    // macOS also treats composed and decomposed accents as one name.
    #[cfg(target_os = "macos")]
    let name: String = unicode_normalization::UnicodeNormalization::nfc(&*name).collect();
    PathBuf::from(name.to_lowercase())
}

/// Resolve links in the longest existing prefix of `path`; the rest (not yet
/// created) is appended unchanged.
fn resolve(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    for ancestor in absolute.ancestors() {
        if let Ok(real) = std::fs::canonicalize(ancestor) {
            return match absolute.strip_prefix(ancestor) {
                Ok(rest) if !rest.as_os_str().is_empty() => real.join(rest),
                _ => real,
            };
        }
    }
    absolute
}

/// Reject a destination equal to, inside, or containing any source.
pub(crate) fn ensure_no_overlap(config: &JobConfig) -> Result<()> {
    let destination = path_key(&resolve(&config.destination));
    for source in &config.sources {
        let resolved = path_key(&resolve(source));
        if destination.starts_with(&resolved) || resolved.starts_with(&destination) {
            bail!(
                "source {} and destination {} overlap; choose separate folders",
                source.display(),
                config.destination.display()
            );
        }
    }
    Ok(())
}

/// Whether a folder between `root` and `path` is a link, so that writing `path`
/// would land somewhere else. `root` itself may be a link.
pub(crate) fn behind_link(root: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(root) else { return false };
    let mut current = root.to_path_buf();
    let mut parts = relative.components().peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            break;
        }
        current.push(part);
        // Junctions count as links here too.
        if current.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
            return true;
        }
    }
    false
}

fn same_content(a: &Path, b: &Path) -> bool {
    let compare = || -> io::Result<bool> {
        // Opening a named pipe would wait for a writer forever.
        if !(a.metadata()?.is_file() && b.metadata()?.is_file()) {
            return Ok(false);
        }
        let (a, b) = (File::open(a)?, File::open(b)?);
        if a.metadata()?.len() != b.metadata()?.len() {
            return Ok(false);
        }
        let mut b = BufReader::new(b).bytes();
        for byte in BufReader::new(a).bytes() {
            if b.next().transpose()? != Some(byte?) {
                return Ok(false);
            }
        }
        Ok(true)
    };
    compare().unwrap_or(false)
}

/// First `name (n).ext` next to `dst` that no other item in this job claims and
/// that would not replace different data already on disk. A file identical to
/// `src` is reused, so reruns do not pile up copies.
pub(crate) fn renamed_destination(
    src: &Path,
    dst: &Path,
    claimed: &HashMap<PathBuf, usize>,
) -> PathBuf {
    let stem = dst.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let extension = dst.extension().map(|e| e.to_string_lossy().into_owned());
    let mut n = 1u32;
    loop {
        let name = match &extension {
            Some(ext) => format!("{stem} ({n}).{ext}"),
            None => format!("{stem} ({n})"),
        };
        let candidate = dst.with_file_name(name);
        let free = candidate.symlink_metadata().is_err() || same_content(src, &candidate);
        if free && !claimed.contains_key(&path_key(&candidate)) {
            return candidate;
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    #[cfg(any(windows, target_os = "macos"))]
    use super::path_key;
    #[cfg(any(windows, target_os = "macos"))]
    use std::path::Path;

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn names_differing_only_in_case_share_a_key() {
        assert_eq!(path_key(Path::new("A/File.TXT")), path_key(Path::new("a/file.txt")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn composed_and_decomposed_names_share_a_key() {
        assert_eq!(path_key(Path::new("\u{e9}")), path_key(Path::new("e\u{301}")));
    }
}
