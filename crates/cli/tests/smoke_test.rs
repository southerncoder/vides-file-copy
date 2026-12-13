//! Smoke tests for the richcopy engine.
//! Run with: cargo test -p richcopy

use std::fs;
use std::sync::Arc;

use videscopy_domain::config::JobConfigBuilder;
use videscopy_domain::policy::{ComparePolicy, CopyMode, FilterPolicy, SizePredicate, TimestampPredicate, VerifyPolicy};
use videscopy_engine::engine::CopyEngine;

/// Copy a directory tree and assert all files appear in destination.
#[test]
fn basic_copy_smoke_test() {
    let src_dir = tempfile::tempdir().expect("create src tempdir");
    let dst_dir = tempfile::tempdir().expect("create dst tempdir");

    // Populate source with a nested file structure.
    fs::create_dir(src_dir.path().join("sub")).unwrap();
    fs::write(src_dir.path().join("hello.txt"), b"hello world").unwrap();
    fs::write(src_dir.path().join("sub/nested.txt"), b"nested content").unwrap();
    fs::write(src_dir.path().join("data.bin"), [0u8; 4096]).unwrap();

    let config = JobConfigBuilder::new()
        .source(src_dir.path())
        .destination(dst_dir.path())
        .build()
        .expect("build config");

    let engine = CopyEngine::new(Arc::new(config));
    let result = engine.run().expect("engine run");

    assert_eq!(result.files_failed, 0, "no files should fail");
    assert_eq!(result.files_copied, 3, "3 files should be copied");
    assert_eq!(result.files_purged, 0);

    // Verify each file exists and has the same content.
    let check = |relative: &str, expected: &[u8]| {
        let dst_path = dst_dir.path().join(relative);
        assert!(dst_path.exists(), "missing: {relative}");
        let actual = fs::read(&dst_path).unwrap();
        assert_eq!(actual, expected, "content mismatch: {relative}");
    };

    check("hello.txt", b"hello world");
    check("sub/nested.txt", b"nested content");
    check("data.bin", &[0u8; 4096]);
}

/// Dry-run should not create any files.
#[test]
fn dry_run_copies_nothing() {
    let src_dir = tempfile::tempdir().expect("create src tempdir");
    let dst_dir = tempfile::tempdir().expect("create dst tempdir");

    fs::write(src_dir.path().join("file.txt"), b"content").unwrap();

    let config = JobConfigBuilder::new()
        .source(src_dir.path())
        .destination(dst_dir.path())
        .dry_run(true)
        .build()
        .expect("build config");

    let engine = CopyEngine::new(Arc::new(config));
    let result = engine.run().expect("engine run");

    assert_eq!(result.files_copied, 0, "dry-run must not copy files");
    assert!(!dst_dir.path().join("file.txt").exists(), "file must not exist in dst");
}

/// Blake3 verify pass should pass for correct copies.
#[test]
fn verify_blake3_passes_for_correct_copy() {
    let src_dir = tempfile::tempdir().unwrap();
    let dst_dir = tempfile::tempdir().unwrap();

    fs::write(src_dir.path().join("a.txt"), b"verify me").unwrap();
    fs::write(src_dir.path().join("b.bin"), [42u8; 8192]).unwrap();

    let config = JobConfigBuilder::new()
        .source(src_dir.path())
        .destination(dst_dir.path())
        .copy_mode(CopyMode { verify_after_copy: true, ..Default::default() })
        .verify(VerifyPolicy::Blake3)
        .build()
        .unwrap();

    let result = CopyEngine::new(Arc::new(config)).run().unwrap();

    assert_eq!(result.files_copied, 2);
    let v = result.verify.expect("verify result should be present");
    assert_eq!(v.files_verified, 2);
    assert_eq!(v.files_passed, 2);
    assert_eq!(v.files_failed, 0);
}

/// Purge should delete destination files absent from source.
#[test]
fn purge_removes_orphan_files() {
    let src_dir = tempfile::tempdir().unwrap();
    let dst_dir = tempfile::tempdir().unwrap();

    // Source has one file.
    fs::write(src_dir.path().join("keep.txt"), b"keep").unwrap();
    // Destination pre-populated with an extra file that should be purged.
    fs::write(dst_dir.path().join("orphan.txt"), b"orphan").unwrap();

    let config = JobConfigBuilder::new()
        .source(src_dir.path())
        .destination(dst_dir.path())
        .copy_mode(CopyMode { purge: true, ..Default::default() })
        .build()
        .unwrap();

    let result = CopyEngine::new(Arc::new(config)).run().unwrap();

    assert_eq!(result.files_copied, 1);
    assert_eq!(result.files_purged, 1, "orphan should be purged");
    assert!(!dst_dir.path().join("orphan.txt").exists(), "orphan must be gone");
    assert!(dst_dir.path().join("keep.txt").exists(), "keep.txt must survive");
}

// ── Filter policy tests ────────────────────────────────────────────────────

/// /FEF: files matching the exclude pattern must not be copied (EXP-01).
#[test]
fn exclude_files_filter_skips_matching() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();

    fs::write(src.path().join("report.txt"), b"text").unwrap();
    fs::write(src.path().join("debug.log"), b"logs").unwrap();
    fs::write(src.path().join("error.log"), b"err").unwrap();

    let config = JobConfigBuilder::new()
        .source(src.path())
        .destination(dst.path())
        .filter(FilterPolicy {
            exclude_files: vec!["*.log".into()],
            ..Default::default()
        })
        .build()
        .unwrap();

    let result = CopyEngine::new(Arc::new(config)).run().unwrap();

    assert_eq!(result.files_copied, 1, "only report.txt should be copied");
    assert!(dst.path().join("report.txt").exists());
    assert!(!dst.path().join("debug.log").exists(), "debug.log must be excluded");
    assert!(!dst.path().join("error.log").exists(), "error.log must be excluded");
}

/// /FIF: only files matching the include pattern should be copied (EXP-01).
#[test]
fn include_files_filter_copies_only_matching() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();

    fs::write(src.path().join("notes.txt"), b"text").unwrap();
    fs::write(src.path().join("image.png"), b"img").unwrap();
    fs::write(src.path().join("archive.zip"), b"zip").unwrap();

    let config = JobConfigBuilder::new()
        .source(src.path())
        .destination(dst.path())
        .filter(FilterPolicy {
            include_files: vec!["*.txt".into()],
            ..Default::default()
        })
        .build()
        .unwrap();

    let result = CopyEngine::new(Arc::new(config)).run().unwrap();

    assert_eq!(result.files_copied, 1, "only notes.txt should be copied");
    assert!(dst.path().join("notes.txt").exists());
    assert!(!dst.path().join("image.png").exists());
    assert!(!dst.path().join("archive.zip").exists());
}

/// Exclude overrides include when both patterns match the same file (EXP-01).
#[test]
fn exclude_overrides_include_for_same_file() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();

    fs::write(src.path().join("keep.txt"), b"keep").unwrap();
    fs::write(src.path().join("skip.txt"), b"skip").unwrap();

    let config = JobConfigBuilder::new()
        .source(src.path())
        .destination(dst.path())
        .filter(FilterPolicy {
            include_files: vec!["*.txt".into()],
            exclude_files: vec!["skip.*".into()],
            ..Default::default()
        })
        .build()
        .unwrap();

    CopyEngine::new(Arc::new(config)).run().unwrap();

    assert!(dst.path().join("keep.txt").exists(), "keep.txt must be copied");
    assert!(!dst.path().join("skip.txt").exists(), "skip.txt excluded by exclude_files");
}

/// /FED: directories matching the exclude pattern and their contents are skipped.
#[test]
fn exclude_dirs_filter_skips_directory_and_contents() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();

    let temp_dir = src.path().join("temp_work");
    fs::create_dir(&temp_dir).unwrap();
    fs::write(temp_dir.join("cache.dat"), b"cache").unwrap();
    fs::write(src.path().join("important.txt"), b"important").unwrap();

    let config = JobConfigBuilder::new()
        .source(src.path())
        .destination(dst.path())
        .filter(FilterPolicy {
            exclude_dirs: vec!["temp*".into()],
            ..Default::default()
        })
        .build()
        .unwrap();

    let result = CopyEngine::new(Arc::new(config)).run().unwrap();

    assert_eq!(result.files_copied, 1, "only important.txt");
    assert!(dst.path().join("important.txt").exists());
    assert!(!dst.path().join("temp_work").join("cache.dat").exists(),
        "excluded dir contents must not be copied");
}

/// Purge must NOT delete destination files matching the exclude pattern (EXP-04).
#[test]
fn purge_respects_exclude_filter() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();

    // Source has only a .txt file.
    fs::write(src.path().join("keep.txt"), b"keep").unwrap();
    // Destination has an extra .log file — which should survive purge because it's excluded.
    fs::write(dst.path().join("protected.log"), b"log").unwrap();
    // And an orphan .txt that SHOULD be purged.
    fs::write(dst.path().join("orphan.txt"), b"orphan").unwrap();

    let config = JobConfigBuilder::new()
        .source(src.path())
        .destination(dst.path())
        .copy_mode(CopyMode { purge: true, ..Default::default() })
        .filter(FilterPolicy {
            exclude_files: vec!["*.log".into()],
            ..Default::default()
        })
        .build()
        .unwrap();

    let result = CopyEngine::new(Arc::new(config)).run().unwrap();

    assert_eq!(result.files_purged, 1, "only orphan.txt should be purged");
    assert!(dst.path().join("protected.log").exists(), "excluded .log must survive purge");
    assert!(!dst.path().join("orphan.txt").exists(), "orphan.txt must be purged");
}

// ── Compare policy tests ───────────────────────────────────────────────────

/// /NE: skip copy when destination file already exists.
#[test]
fn not_exists_skips_when_dst_already_present() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();

    fs::write(src.path().join("file.txt"), b"source content").unwrap();
    // Pre-populate dst — the engine must NOT overwrite it.
    fs::write(dst.path().join("file.txt"), b"original dst").unwrap();

    let config = JobConfigBuilder::new()
        .source(src.path())
        .destination(dst.path())
        .compare(ComparePolicy { not_exists: true, ..Default::default() })
        .build()
        .unwrap();

    CopyEngine::new(Arc::new(config)).run().unwrap();

    let content = fs::read(dst.path().join("file.txt")).unwrap();
    assert_eq!(content, b"original dst", "/NE must not overwrite existing dst");
}

/// /NE: copy when destination file is absent.
#[test]
fn not_exists_copies_when_dst_absent() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();

    fs::write(src.path().join("new.txt"), b"new content").unwrap();

    let config = JobConfigBuilder::new()
        .source(src.path())
        .destination(dst.path())
        .compare(ComparePolicy { not_exists: true, ..Default::default() })
        .build()
        .unwrap();

    let result = CopyEngine::new(Arc::new(config)).run().unwrap();

    assert_eq!(result.files_copied, 1);
    assert_eq!(fs::read(dst.path().join("new.txt")).unwrap(), b"new content");
}

/// /FSS (SkipIfSame in code = "copy if same" per CHM): triggers copy when sizes match,
/// even if the source file is older than destination (EXP-07 OR semantics).
#[test]
fn copy_if_size_same_copies_when_size_matches_regardless_of_timestamp() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();

    // Write identical content to both src and dst.
    fs::write(src.path().join("data.bin"), b"same-size").unwrap();
    fs::write(dst.path().join("data.bin"), b"dst-older").unwrap();

    // Set src mtime to epoch (very old) — default policy would skip.
    // Then verify /FSS (size-same) forces a copy.
    let config = JobConfigBuilder::new()
        .source(src.path())
        .destination(dst.path())
        .compare(ComparePolicy {
            size: SizePredicate::SkipIfSame, // CHM: "copy if same size"
            ..Default::default()
        })
        .build()
        .unwrap();

    let result = CopyEngine::new(Arc::new(config)).run().unwrap();

    // Both files have the same length → size condition fires → copy happens.
    assert_eq!(result.files_copied, 1, "FSS must trigger copy when sizes match");
    assert_eq!(fs::read(dst.path().join("data.bin")).unwrap(), b"same-size");
}

/// /TSU: skip copy when dst exists and source is older (explicit SourceNewer predicate).
/// Default (no flags) always copies; this test verifies /TSU restricts that.
#[test]
fn tsu_skips_when_src_older_than_dst() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();

    // Write to dst first so it's "newer" (just-created).
    fs::write(dst.path().join("stale.txt"), b"dst version").unwrap();

    // Write to src with a very old mtime.
    let src_path = src.path().join("stale.txt");
    fs::write(&src_path, b"src version").unwrap();
    // Explicitly set src mtime to epoch.
    let epoch = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1);
    filetime::set_file_mtime(&src_path, filetime::FileTime::from_system_time(epoch)).unwrap();

    let config = JobConfigBuilder::new()
        .source(src.path())
        .destination(dst.path())
        .compare(ComparePolicy {
            timestamp: Some(TimestampPredicate::SourceNewer),
            ..Default::default()
        })
        .build()
        .unwrap();

    CopyEngine::new(Arc::new(config)).run().unwrap();

    let content = fs::read(dst.path().join("stale.txt")).unwrap();
    assert_eq!(content, b"dst version", "/TSU must skip when src is older than dst");
}

/// Default (no flags): always copy, even when dst exists and src is older.
#[test]
fn default_always_copies_regardless_of_timestamp() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();

    // Pre-seed dst.
    fs::write(dst.path().join("file.txt"), b"old dst content").unwrap();

    // Write src with a very old mtime.
    let src_path = src.path().join("file.txt");
    fs::write(&src_path, b"new src content").unwrap();
    let epoch = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1);
    filetime::set_file_mtime(&src_path, filetime::FileTime::from_system_time(epoch)).unwrap();

    let config = JobConfigBuilder::new()
        .source(src.path())
        .destination(dst.path())
        .build()
        .unwrap();

    CopyEngine::new(Arc::new(config)).run().unwrap();

    let content = fs::read(dst.path().join("file.txt")).unwrap();
    assert_eq!(content, b"new src content", "default must always copy even when src is older");
}


