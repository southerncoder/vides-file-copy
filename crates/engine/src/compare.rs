//! ComparePolicy evaluation — decides whether a source file should overwrite
//! an existing destination file.
//!
//! Empirically verified against RichCopy64.exe oracle (golden fixture tests):
//!  - Default behaviour (no flags): ALWAYS copy, regardless of timestamps or sizes.
//!  - EXP-06: /FSS and /FSD flags are OR-combined with other conditions.
//!  - EXP-07: Condition flags (/TSS, /FSS, …) use OR semantics — any single
//!    matching condition is sufficient to trigger a copy.
//!  - /TSU explicitly enables "copy if src is newer" (not the default).
//!
//! The logic implemented here:
//!  1. If dst does not exist → always copy.
//!  2. If `not_exists` is set → skip (dst already exists).
//!  3. If `exists` is set and dst is absent → skip.
//!  4. If no compare conditions are configured → always copy (oracle default).
//!  5. Evaluate configured conditions with OR semantics.
//!  6. Return true if any condition is satisfied.

use std::fs::Metadata;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use tracing::warn;

use videscopy_domain::policy::{ComparePolicy, SizePredicate, TimestampPredicate};
use videscopy_fs_adapter::file_attributes;
use videscopy_fs_adapter::walk::{WalkEntry, unix_secs};

/// Decide whether `src_entry` should be copied to `dst_path`.
///
/// Returns `true`  → proceed with copy.
/// Returns `false` → skip this file (dst is up to date).
///
/// `warned` belongs to the job: it limits the unreadable-time warning to one.
///
/// Last-access times are those found before this job reads the file, so this
/// must be called before the file is opened.
pub fn should_copy(
    src: &WalkEntry,
    dst_path: &Path,
    compare: &ComparePolicy,
    warned: &AtomicBool,
) -> bool {
    // ── Existence constraints ─────────────────────────────────────────────────
    let dst_meta = std::fs::metadata(dst_path).ok();

    // /NE: copy only if dst does NOT exist yet.
    if compare.not_exists {
        return dst_meta.is_none();
    }

    // /II: copy only if dst DOES exist.
    if compare.exists && dst_meta.is_none() {
        return false;
    }

    // Dst absent → always copy (baseline).
    let dst_meta = match dst_meta {
        Some(m) => m,
        None => return true,
    };

    // ── Build the OR-combined set of copy conditions ──────────────────────────
    //
    // Oracle-verified default: when no explicit conditions are configured,
    // always copy (matching RichCopy64.exe behaviour with no flags).
    if is_compare_default(compare) {
        return true;
    }

    // When explicit conditions are configured, start from false and OR in each.
    let mut should = false;

    // ── Timestamp conditions ──────────────────────────────────────────────────
    if let Some(ts_pred) = &compare.timestamp {
        should |= match timestamps_match(src, &dst_meta, ts_pred, compare) {
            Ok(matched) => matched,
            // Skipping on a time nobody read could leave a stale file behind.
            Err(e) => {
                if !warned.swap(true, Ordering::Relaxed) {
                    warn!(path = %src.path.display(), error = %e,
                          "cannot read a file time; such files are copied");
                }
                true
            }
        };
    }

    // ── Size conditions ───────────────────────────────────────────────────────
    let dst_size = dst_meta.len();
    match &compare.size {
        SizePredicate::AlwaysCopy => {
            // Default — only the default timestamp condition governs.
        }
        // CHM: "Compare size. Copy if it is same."
        SizePredicate::SkipIfSame => should |= src.size == dst_size,
        // CHM: "Compare size. Copy if it is different."
        SizePredicate::SkipIfDifferent => should |= src.size != dst_size,
        // /FAS: copy if source is strictly larger than destination.
        SizePredicate::SourceLarger => should |= src.size > dst_size,
    }

    // ── Attribute difference condition ────────────────────────────────────────
    // /FAD: copy when file attributes differ (we use the uint bitmask we stored).
    if compare.attribute_different {
        // We only have src's attributes in WalkEntry; reading dst's is a small
        // extra syscall. Do it lazily only when the flag is set.
        let dst_attrs = dst_file_attributes(dst_path);
        should |= src.file_attributes != dst_attrs;
    }

    should
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// True when ComparePolicy carries no explicit compare conditions beyond the
/// default (so we can fast-path without reading dst metadata).
///
/// Note: `exists` is intentionally excluded — it is an existence *gate* (skip
/// new files), not a content-compare condition.  When it is the only flag set,
/// files that pass the gate should be copied with the default "always" logic.
fn is_compare_default(c: &ComparePolicy) -> bool {
    c.timestamp.is_none()
        && matches!(c.size, SizePredicate::AlwaysCopy)
        && !c.attribute_different
        && !c.not_exists
}

/// Whether the selected times satisfy `predicate`: "same" needs all of them,
/// "different" and "newer" need any.
fn timestamps_match(
    src: &WalkEntry,
    dst: &Metadata,
    predicate: &TimestampPredicate,
    compare: &ComparePolicy,
) -> io::Result<bool> {
    let fields = &compare.timestamp_fields;
    // (source, destination) for each selected field.
    let mut times = Vec::with_capacity(3);

    // The walk records only the last write, so the others are read here.
    if fields.creation || fields.last_access {
        let src = std::fs::symlink_metadata(&src.path)?;
        if fields.creation {
            times.push((recorded(src.created())?, recorded(dst.created())?));
        }
        if fields.last_access {
            times.push((recorded(src.accessed())?, recorded(dst.accessed())?));
        }
    }
    let written = (src.modified_secs, unix_secs(dst.modified()?));
    // Also the fallback for a policy that selects nothing.
    let write_selected = fields.last_write || times.is_empty();
    if write_selected {
        times.push(written);
    }

    let tolerance = i64::from(compare.timestamp_tolerance_secs);
    let same = |&(src, dst): &(i64, i64)| src.saturating_sub(dst).saturating_abs() <= tolerance;
    let newer = |t: &(i64, i64)| !same(t) && t.0 > t.1;
    // Creation and access times can match while the content has changed, so
    // "different" and "newer" look at the last write even when it is not
    // selected, and a destination written later is never taken for older.
    Ok(match predicate {
        // CHM: "Copy if it is same."
        TimestampPredicate::SkipIfSame => times.iter().all(same),
        // CHM: "Copy if it is different."
        TimestampPredicate::SkipIfDifferent => !(times.iter().all(same) && same(&written)),
        // CHM: "Copy if it is earlier than source." (i.e., src is newer)
        TimestampPredicate::SourceNewer if write_selected => times.iter().any(newer),
        TimestampPredicate::SourceNewer => {
            let written_later = !same(&written) && written.1 > written.0;
            !written_later && (times.iter().any(newer) || newer(&written))
        }
    })
}

/// 1601-01-01, what Windows reports for a time it does not have.
const NO_WINDOWS_TIME: i64 = -11_644_473_600;

/// A creation or last-access time. A file system that keeps none reports the
/// Unix epoch or 1601, which must not compare equal.
fn recorded(time: io::Result<SystemTime>) -> io::Result<i64> {
    match unix_secs(time?) {
        secs if secs == 0 || secs <= NO_WINDOWS_TIME => Err(io::Error::new(io::ErrorKind::Unsupported, "no time recorded")),
        secs => Ok(secs),
    }
}

fn dst_file_attributes(path: &Path) -> u32 {
    // Off Windows a link is recreated as a link, so compare it as the walk
    // read the source: without following it.
    let meta = if cfg!(windows) {
        std::fs::metadata(path)
    } else {
        std::fs::symlink_metadata(path)
    };
    meta.map(|m| file_attributes(path, &m)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use videscopy_domain::policy::{ComparePolicy, SizePredicate, TimestampPredicate};
    use videscopy_fs_adapter::walk::WalkEntry;
    use std::path::PathBuf;
    use tempfile::NamedTempFile;

    fn should_copy(src: &WalkEntry, dst: &Path, compare: &ComparePolicy) -> bool {
        super::should_copy(src, dst, compare, &AtomicBool::new(false))
    }

    fn make_entry(size: u64, modified_secs: i64) -> WalkEntry {
        WalkEntry {
            path: PathBuf::from("src/test.txt"),
            is_dir: false,
            is_symlink: false,
            size,
            modified_secs,
            file_attributes: 0,
        }
    }

    #[test]
    fn copy_when_dst_absent() {
        let entry = make_entry(100, 1000);
        let absent = PathBuf::from("nonexistent_path_xyz_abc.txt");
        assert!(should_copy(&entry, &absent, &ComparePolicy::default()));
    }

    #[test]
    fn skip_when_dst_newer_with_explicit_tsu() {
        let tmp = NamedTempFile::new().unwrap();
        // dst was just created (now); src is "1 second after epoch" (very old).
        // With no flags: always copy (oracle default).
        // With explicit /TSU (SourceNewer): skip because src is older than dst.
        let entry = make_entry(100, 1);
        let policy_default = ComparePolicy::default();
        let policy_tsu = ComparePolicy {
            timestamp: Some(TimestampPredicate::SourceNewer),
            ..Default::default()
        };
        assert!(should_copy(&entry, tmp.path(), &policy_default),
            "default (no flags) should always copy");
        assert!(!should_copy(&entry, tmp.path(), &policy_tsu),
            "/TSU should skip when src is older than dst");
    }

    #[test]
    fn not_exists_flag_skips_when_dst_present() {
        let tmp = NamedTempFile::new().unwrap();
        let entry = make_entry(100, i64::MAX); // src very new — would normally copy
        let policy = ComparePolicy { not_exists: true, ..Default::default() };
        assert!(!should_copy(&entry, tmp.path(), &policy));
    }

    #[test]
    fn not_exists_flag_copies_when_dst_absent() {
        let entry = make_entry(100, 1);
        let absent = PathBuf::from("not_a_real_path_xyz.txt");
        let policy = ComparePolicy { not_exists: true, ..Default::default() };
        assert!(should_copy(&entry, &absent, &policy));
    }

    #[test]
    fn fss_triggers_copy_when_size_same_but_src_old() {
        // src is old (modified_secs=1) but dst exists with same size.
        // Default (no flags): always copy.
        // With /FSS (SkipIfSame = CHM "Copy if same"): copies because size matches.
        // With /TSU alone: skips because src is older.
        let tmp = NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), b"hello").unwrap();
        let entry = make_entry(5, 1); // size=5 same as "hello", modified_secs very old
        let policy_default = ComparePolicy::default();
        let policy_tsu = ComparePolicy {
            timestamp: Some(TimestampPredicate::SourceNewer),
            ..Default::default()
        };
        let policy_fss = ComparePolicy {
            size: SizePredicate::SkipIfSame,
            ..Default::default()
        };
        assert!(should_copy(&entry, tmp.path(), &policy_default), "default always copies");
        assert!(!should_copy(&entry, tmp.path(), &policy_tsu), "/TSU skips old src");
        assert!(should_copy(&entry, tmp.path(), &policy_fss), "/FSS copies when size same");
    }

    #[test]
    fn source_larger_copies_when_src_bigger() {
        // dst has 3 bytes; src has 100 bytes → source is larger → should copy.
        let tmp = NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), b"abc").unwrap(); // dst = 3 bytes
        let entry = make_entry(100, 1); // src = 100 bytes, old timestamp
        let policy = ComparePolicy {
            size: SizePredicate::SourceLarger,
            ..Default::default()
        };
        assert!(should_copy(&entry, tmp.path(), &policy));
    }

    #[test]
    fn source_larger_skips_when_dst_bigger() {
        // dst has 512 bytes; src has 1 byte → dst is larger → should NOT copy.
        let tmp = NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), vec![b'Z'; 512]).unwrap(); // dst = 512 bytes
        let entry = make_entry(1, i64::MAX); // src = 1 byte, even with very new timestamp
        let policy = ComparePolicy {
            size: SizePredicate::SourceLarger,
            ..Default::default()
        };
        assert!(!should_copy(&entry, tmp.path(), &policy));
    }

    #[test]
    fn source_larger_skips_when_same_size() {
        // src and dst same size → not strictly larger → should NOT copy (old src).
        let tmp = NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), b"hello").unwrap(); // dst = 5 bytes
        let entry = make_entry(5, 1); // src = 5 bytes, very old
        let policy = ComparePolicy {
            size: SizePredicate::SourceLarger,
            ..Default::default()
        };
        assert!(!should_copy(&entry, tmp.path(), &policy));
    }

    // ── Phase 8 (#8.10) — Table-driven compare policy tests ──────────────────

    /// Shared helper: write `content` bytes to a temp file and return it.
    fn make_dst_file(content: &[u8]) -> tempfile::NamedTempFile {
        let f = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(f.path(), content).unwrap();
        f
    }

    struct TableRow {
        label:         &'static str,
        policy:        ComparePolicy,
        src_size:      u64,
        src_mtime:     i64,
        dst_missing:   bool,
        dst_content:   &'static [u8],   // ignored when dst_missing=true
        expect_copy:   bool,
    }

    #[test]
    fn compare_policy_table_driven() {
        // T+10 = some future epoch second; T = 1 (very old)
        let t: i64 = 1_000_000;

        let rows: &[TableRow] = &[
            // ExistenceMode=default (always copy when missing)
            TableRow {
                label: "dst absent → always copy",
                policy: ComparePolicy::default(),
                src_size: 1024, src_mtime: t,
                dst_missing: true, dst_content: b"",
                expect_copy: true,
            },
            // ExistenceMode=not_exists: skip when dst present
            TableRow {
                label: "/NE: dst present → skip",
                policy: ComparePolicy { not_exists: true, ..Default::default() },
                src_size: 1024, src_mtime: t + 10,
                dst_missing: false, dst_content: &[0u8; 1024],
                expect_copy: false,
            },
            // ExistenceMode=not_exists: copy when dst absent
            TableRow {
                label: "/NE: dst absent → copy",
                policy: ComparePolicy { not_exists: true, ..Default::default() },
                src_size: 1024, src_mtime: t,
                dst_missing: true, dst_content: b"",
                expect_copy: true,
            },
            // Always copy (default, no explicit flags) — dst present same size
            TableRow {
                label: "default (always): dst present → copy",
                policy: ComparePolicy::default(),
                src_size: 1024, src_mtime: t,
                dst_missing: false, dst_content: &[0u8; 1024],
                expect_copy: true,
            },
            // /FSD (SkipIfDifferent) + /TSU (SourceNewer): sizes same, src newer → copy
            TableRow {
                label: "/FSD+/TSU: sizes same, src newer → copy",
                policy: ComparePolicy {
                    size: SizePredicate::SkipIfDifferent,
                    timestamp: Some(TimestampPredicate::SourceNewer),
                    ..Default::default()
                },
                src_size: 1024, src_mtime: i64::MAX,  // src is "in the future"
                dst_missing: false, dst_content: &[0u8; 1024],
                expect_copy: true,
            },
            // /FSD (SkipIfDifferent) + /TSU (SourceNewer): sizes same, src old → skip
            TableRow {
                label: "/FSD+/TSU: sizes same, src old → skip",
                policy: ComparePolicy {
                    size: SizePredicate::SkipIfDifferent,
                    timestamp: Some(TimestampPredicate::SourceNewer),
                    ..Default::default()
                },
                src_size: 1024, src_mtime: 1,   // very old source
                dst_missing: false, dst_content: &[0u8; 1024],
                expect_copy: false,
            },
            // /FAS (SourceLarger): src > dst → copy
            TableRow {
                label: "/FAS: src larger than dst → copy",
                policy: ComparePolicy {
                    size: SizePredicate::SourceLarger,
                    ..Default::default()
                },
                src_size: 2048, src_mtime: 1,
                dst_missing: false, dst_content: &[0u8; 512],
                expect_copy: true,
            },
            // /FAS (SourceLarger): src same size → skip
            TableRow {
                label: "/FAS: src same size as dst → skip",
                policy: ComparePolicy {
                    size: SizePredicate::SourceLarger,
                    ..Default::default()
                },
                src_size: 5, src_mtime: 1,
                dst_missing: false, dst_content: b"hello",  // 5 bytes
                expect_copy: false,
            },
        ];

        for row in rows {
            if row.dst_missing {
                let absent = std::path::PathBuf::from("nonexistent_path_ph8_table.txt");
                let entry = make_entry(row.src_size, row.src_mtime);
                let result = should_copy(&entry, &absent, &row.policy);
                assert_eq!(result, row.expect_copy, "FAIL: {}", row.label);
            } else {
                let dst = make_dst_file(row.dst_content);
                let entry = make_entry(row.src_size, row.src_mtime);
                let result = should_copy(&entry, dst.path(), &row.policy);
                assert_eq!(result, row.expect_copy, "FAIL: {}", row.label);
            }
        }
    }
}

#[cfg(test)]
mod tolerance_tests {
    use super::*;
    use videscopy_domain::policy::{ComparePolicy, TimestampPredicate};

    fn should_copy(src: &WalkEntry, dst: &Path, compare: &ComparePolicy) -> bool {
        super::should_copy(src, dst, compare, &AtomicBool::new(false))
    }

    #[test]
    fn times_within_tolerance_are_the_same() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let now = unix_secs(file.as_file().metadata().unwrap().modified().unwrap());
        let entry = |modified_secs| WalkEntry {
            path: "src".into(),
            is_dir: false,
            is_symlink: false,
            size: 0,
            modified_secs,
            file_attributes: 0,
        };
        let if_different = ComparePolicy {
            timestamp: Some(TimestampPredicate::SkipIfDifferent),
            ..Default::default()
        };

        assert!(!should_copy(&entry(now + 1), file.path(), &if_different));
        assert!(should_copy(&entry(now + 3), file.path(), &if_different));
    }
}

#[cfg(test)]
mod time_field_tests {
    use super::*;
    use std::path::PathBuf;
    use videscopy_domain::policy::{ComparePolicy, TimestampFields, TimestampPredicate};

    fn should_copy(src: &WalkEntry, dst: &Path, compare: &ComparePolicy) -> bool {
        super::should_copy(src, dst, compare, &AtomicBool::new(false))
    }

    const T: i64 = 1_000_000_000;

    fn file(dir: &Path, name: &str, accessed: i64, modified: i64) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, b"x").unwrap();
        let time = |secs| filetime::FileTime::from_unix_time(secs, 0);
        filetime::set_file_times(&path, time(accessed), time(modified)).unwrap();
        path
    }

    fn entry(path: PathBuf, modified_secs: i64) -> WalkEntry {
        WalkEntry {
            path,
            is_dir: false,
            is_symlink: false,
            size: 1,
            modified_secs,
            file_attributes: 0,
        }
    }

    fn policy(predicate: TimestampPredicate, fields: &[&str]) -> ComparePolicy {
        ComparePolicy {
            timestamp: Some(predicate),
            timestamp_fields: TimestampFields {
                creation: fields.contains(&"creation"),
                last_access: fields.contains(&"access"),
                last_write: fields.contains(&"write"),
            },
            ..Default::default()
        }
    }

    /// A source and destination with these (last access, last write) times.
    fn copies(src: (i64, i64), dst: (i64, i64), compare: &ComparePolicy) -> bool {
        let dir = tempfile::tempdir().unwrap();
        let from = entry(file(dir.path(), "src", src.0, src.1), src.1);
        should_copy(&from, &file(dir.path(), "dst", dst.0, dst.1), compare)
    }

    #[test]
    fn last_access_counts_only_when_selected() {
        use TimestampPredicate::SkipIfDifferent as Differs;
        let (src, dst) = ((T + 100, T), (T, T));
        assert!(!copies(src, dst, &policy(Differs, &["write"])));
        assert!(copies(src, dst, &policy(Differs, &["access"])));
        assert!(copies(src, dst, &policy(Differs, &["access", "write"])));
    }

    #[test]
    fn same_needs_every_selected_time() {
        let same = policy(TimestampPredicate::SkipIfSame, &["access", "write"]);
        assert!(copies((T, T), (T, T), &same));
        assert!(!copies((T + 100, T), (T, T), &same));
        assert!(!copies((T, T + 100), (T, T), &same));
    }

    #[test]
    fn newer_needs_any_selected_time() {
        let newer = policy(TimestampPredicate::SourceNewer, &["access", "write"]);
        assert!(copies((T + 100, T), (T, T + 100), &newer));
        assert!(copies((T, T + 100), (T + 100, T), &newer));
        assert!(!copies((T, T), (T + 100, T + 100), &newer));
    }

    #[test]
    fn without_last_write_selected_a_changed_file_is_still_copied() {
        use TimestampPredicate::SkipIfDifferent as Differs;
        for fields in [&["access"], &["creation"]] {
            // Written later than the copy, selected time apart from that equal.
            assert!(copies((T, T + 100), (T, T), &policy(Differs, fields)), "{fields:?}");
        }
        let newer = policy(TimestampPredicate::SourceNewer, &["access"]);
        assert!(copies((T, T + 100), (T, T), &newer));
    }

    #[test]
    fn without_last_write_selected_a_newer_destination_is_kept() {
        let newer = policy(TimestampPredicate::SourceNewer, &["access"]);
        assert!(!copies((T + 100, T), (T, T + 100), &newer));
    }

    #[test]
    fn times_before_1970_are_told_apart() {
        let differs = policy(TimestampPredicate::SkipIfDifferent, &["write"]);
        assert!(copies((T, -200), (T, -500), &differs));
        assert!(!copies((T, -200), (T, -200), &differs));
    }

    #[test]
    fn the_tolerance_applies_to_last_access() {
        let dst = (T, T);
        let same = policy(TimestampPredicate::SkipIfSame, &["access"]);
        let differs = policy(TimestampPredicate::SkipIfDifferent, &["access"]);
        let newer = policy(TimestampPredicate::SourceNewer, &["access"]);
        assert!(copies((T + 2, T), dst, &same));
        assert!(!copies((T + 2, T), dst, &differs));
        assert!(!copies((T + 2, T), dst, &newer));
        assert!(copies((T + 3, T), dst, &differs));
    }

    #[test]
    fn a_time_that_cannot_be_read_means_copy() {
        use TimestampPredicate::{SkipIfDifferent, SkipIfSame, SourceNewer};
        let dir = tempfile::tempdir().unwrap();
        let dst = file(dir.path(), "dst", T, T);
        let gone = entry(dir.path().join("gone"), T);
        for predicate in [SkipIfSame, SkipIfDifferent, SourceNewer] {
            for field in ["creation", "access"] {
                let compare = policy(predicate.clone(), &[field]);
                assert!(should_copy(&gone, &dst, &compare), "{predicate:?} {field}");
            }
        }
    }

    /// A file system that records no such time reports one long past.
    #[test]
    fn an_unrecorded_last_access_time_means_copy() {
        let dir = tempfile::tempdir().unwrap();
        let from = entry(file(dir.path(), "src", 0, T), T);
        let dst = file(dir.path(), "dst", 0, T);
        for predicate in [TimestampPredicate::SkipIfDifferent, TimestampPredicate::SourceNewer] {
            let warned = AtomicBool::new(false);
            let compare = policy(predicate.clone(), &["access", "write"]);
            assert!(super::should_copy(&from, &dst, &compare, &warned), "{predicate:?}");
            assert!(warned.load(Ordering::Relaxed), "{predicate:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn creation_counts_when_selected_with_the_tolerance() {
        use std::os::windows::fs::FileTimesExt;
        use std::time::{Duration, UNIX_EPOCH};

        let dir = tempfile::tempdir().unwrap();
        let born = |name, secs: i64| {
            let path = file(dir.path(), name, T, T);
            let time = UNIX_EPOCH + Duration::from_secs(secs as u64);
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_created(time))
                .unwrap();
            path
        };
        let dst = born("dst", T);
        let older = entry(born("near", T + 2), T);
        let newer = entry(born("far", T + 100), T);
        let differs = policy(TimestampPredicate::SkipIfDifferent, &["creation"]);

        assert!(!should_copy(&older, &dst, &differs));
        assert!(should_copy(&newer, &dst, &differs));
        assert!(!should_copy(&newer, &dst, &policy(TimestampPredicate::SkipIfDifferent, &["write"])));
    }
}
