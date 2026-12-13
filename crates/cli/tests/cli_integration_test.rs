//! End-to-end integration tests that invoke the `richcopy` binary directly.
//!
//! These tests cover every CLI feature from the user's perspective: copy flags,
//! filter flags, compare flags, profile sub-commands, and error cases.
//!
//! Run with:
//!   cargo test -p richcopy --test cli_integration_test

use assert_cmd::prelude::*;
use predicates::prelude::*;
use std::fs;
use std::process::Command;
use tempfile::TempDir;

// ── helpers ──────────────────────────────────────────────────────────────────

fn richcopy() -> Command {
    Command::cargo_bin("videscopy").expect("richcopy binary not found — run `cargo build -p richcopy` first")
}

/// Create a temporary directory and return the guard so it lives for the test.
fn tempdir() -> TempDir {
    tempfile::tempdir().expect("create tempdir")
}

/// Build a profile-isolated `richcopy` command: sets `VIDESCOPY_PROFILE_DIR` to
/// `profile_dir` so tests don't pollute the real user config.
fn richcopy_with_profiles(profile_dir: &TempDir) -> Command {
    let mut cmd = richcopy();
    cmd.env("VIDESCOPY_PROFILE_DIR", profile_dir.path());
    cmd
}

// ── copy: basic behaviour ─────────────────────────────────────────────────────

/// Basic copy: all source files appear in destination.
#[test]
fn copy_basic_copies_all_files() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("hello.txt"), b"hello world").unwrap();
    fs::write(src.path().join("data.bin"),  [0xABu8; 256]).unwrap();
    fs::create_dir(src.path().join("sub")).unwrap();
    fs::write(src.path().join("sub/nested.txt"), b"nested").unwrap();

    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicate::str::contains("copied"));

    assert!(dst.path().join("hello.txt").exists(),   "hello.txt must be copied");
    assert!(dst.path().join("data.bin").exists(),    "data.bin must be copied");
    assert!(dst.path().join("sub/nested.txt").exists(), "nested.txt must be copied");
}

/// Dry-run: planning is reported but no files are created.
#[test]
fn copy_dry_run_touches_nothing() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("file.txt"), b"content").unwrap();

    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--dry-run"])
        .assert()
        .success();

    assert!(!dst.path().join("file.txt").exists(), "dry-run must not create files");
}

/// Purge: destination files absent from source are deleted.
#[test]
fn copy_purge_removes_orphan_files() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("keep.txt"),   b"keep").unwrap();
    fs::write(dst.path().join("orphan.txt"), b"orphan").unwrap();

    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--purge"])
        .assert()
        .success()
        .stderr(predicate::str::contains("purged"));

    assert!(dst.path().join("keep.txt").exists(),    "keep.txt must survive");
    assert!(!dst.path().join("orphan.txt").exists(), "orphan must be purged");
}

/// Verify: Blake3 hash-check passes for a correct copy.
#[test]
fn copy_verify_passes_for_correct_copy() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("a.txt"), b"verify me").unwrap();
    fs::write(src.path().join("b.bin"), [42u8; 4096]).unwrap();

    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--verify"])
        .assert()
        .success()
        .stderr(predicate::str::contains("Verify"));
}

/// Move: source files are deleted after successful copy.
#[test]
fn copy_move_deletes_source_files() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("moveme.txt"), b"move this").unwrap();

    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--move"])
        .assert()
        .success();

    assert!(dst.path().join("moveme.txt").exists(),  "file must appear in dst");
    assert!(!src.path().join("moveme.txt").exists(), "source must be deleted after move");
}

/// Dirs-only: directory structure is created; no file bytes are copied.
#[test]
fn copy_dirs_only_creates_dirs_not_files() {
    let src = tempdir();
    let dst = tempdir();
    fs::create_dir(src.path().join("alpha")).unwrap();
    fs::create_dir(src.path().join("beta")).unwrap();
    fs::write(src.path().join("alpha/file.txt"), b"data").unwrap();

    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--dirs-only"])
        .assert()
        .success();

    assert!(dst.path().join("alpha").is_dir(),           "alpha dir must be created");
    assert!(dst.path().join("beta").is_dir(),            "beta dir must be created");
    assert!(!dst.path().join("alpha/file.txt").exists(), "no files in dirs-only mode");
}

// ── copy: filter flags ────────────────────────────────────────────────────────

/// /FEF — exclude files matching a glob; others are copied.
#[test]
fn copy_exclude_files_skips_matching() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("report.txt"), b"text").unwrap();
    fs::write(src.path().join("debug.log"),  b"log1").unwrap();
    fs::write(src.path().join("trace.log"),  b"log2").unwrap();

    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--exclude-files", "*.log"])
        .assert()
        .success();

    assert!(dst.path().join("report.txt").exists(),  "report.txt must be copied");
    assert!(!dst.path().join("debug.log").exists(),  "debug.log must be excluded");
    assert!(!dst.path().join("trace.log").exists(),  "trace.log must be excluded");
}

/// /FIF — include only files matching a glob.
#[test]
fn copy_include_files_copies_only_matching() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("notes.txt"),   b"text").unwrap();
    fs::write(src.path().join("image.png"),   b"png").unwrap();
    fs::write(src.path().join("archive.zip"), b"zip").unwrap();

    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--include-files", "*.txt"])
        .assert()
        .success();

    assert!(dst.path().join("notes.txt").exists(),    "notes.txt must be copied");
    assert!(!dst.path().join("image.png").exists(),   "image.png must be excluded");
    assert!(!dst.path().join("archive.zip").exists(), "archive.zip must be excluded");
}

/// /FID — include only directories matching a glob.
#[test]
fn copy_include_dirs_copies_only_matching_dirs() {
    let src = tempdir();
    let dst = tempdir();
    fs::create_dir(src.path().join("docs")).unwrap();
    fs::create_dir(src.path().join("tmp")).unwrap();
    fs::write(src.path().join("docs/readme.txt"), b"doc").unwrap();
    fs::write(src.path().join("tmp/cache.dat"),   b"cache").unwrap();

    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--include-dirs", "docs"])
        .assert()
        .success();

    assert!(dst.path().join("docs/readme.txt").exists(),  "docs content must be copied");
    assert!(!dst.path().join("tmp/cache.dat").exists(),   "tmp must be excluded");
}

/// /FED — exclude directories matching a glob and their contents.
#[test]
fn copy_exclude_dirs_skips_directory_and_contents() {
    let src = tempdir();
    let dst = tempdir();
    fs::create_dir(src.path().join("node_modules")).unwrap();
    fs::write(src.path().join("node_modules/package.json"), b"pkg").unwrap();
    fs::write(src.path().join("main.rs"), b"code").unwrap();

    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--exclude-dirs", "node_modules"])
        .assert()
        .success();

    assert!(dst.path().join("main.rs").exists(), "main.rs must be copied");
    assert!(!dst.path().join("node_modules/package.json").exists(),
            "excluded dir content must be skipped");
}

// ── copy: compare flags ───────────────────────────────────────────────────────

/// /NE — skip copy when destination file already exists.
#[test]
fn copy_not_exists_skips_when_dst_present() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("file.txt"), b"source version").unwrap();
    fs::write(dst.path().join("file.txt"), b"existing dst").unwrap();

    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--not-exists"])
        .assert()
        .success();

    let content = fs::read(dst.path().join("file.txt")).unwrap();
    assert_eq!(content, b"existing dst", "/NE must not overwrite existing file");
}

/// /II — copy only if destination file already exists (no new files).
#[test]
fn copy_exists_only_skips_new_files() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("existing.txt"), b"updated").unwrap();
    fs::write(src.path().join("new.txt"),      b"new file").unwrap();
    fs::write(dst.path().join("existing.txt"), b"old").unwrap();

    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--exists-only"])
        .assert()
        .success();

    let content = fs::read(dst.path().join("existing.txt")).unwrap();
    assert_eq!(content, b"updated", "existing file must be updated");
    assert!(!dst.path().join("new.txt").exists(), "new.txt must not be created");
}

// ── copy: performance flags (accepted, no crash) ──────────────────────────────

/// --threads N accepted without error.
#[test]
fn copy_threads_flag_accepted() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("a.txt"), b"a").unwrap();

    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--threads", "2"])
        .assert()
        .success();
}

/// --no-cache accepted without error.
#[cfg(windows)]
#[test]
fn copy_no_cache_flag_accepted() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("b.txt"), b"b").unwrap();

    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--no-cache"])
        .assert()
        .success();
}

/// --retries and --retry-interval accepted.
#[test]
fn copy_retry_flags_accepted() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("c.txt"), b"c").unwrap();

    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--retries", "2", "--retry-interval", "0"])
        .assert()
        .success();
}

/// --block-size accepted.
#[test]
fn copy_block_size_flag_accepted() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("d.txt"), b"d").unwrap();

    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--block-size", "65536"])
        .assert()
        .success();
}

// ── copy: multiple sources ────────────────────────────────────────────────────

/// Multiple source directories are all merged into destination.
#[test]
fn copy_multiple_sources_merged_into_dst() {
    let src1 = tempdir();
    let src2 = tempdir();
    let dst  = tempdir();
    fs::write(src1.path().join("from_src1.txt"), b"s1").unwrap();
    fs::write(src2.path().join("from_src2.txt"), b"s2").unwrap();

    richcopy()
        .args(["copy",
               src1.path().to_str().unwrap(),
               src2.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--consolidate"])
        .assert()
        .success();

    assert!(dst.path().join("from_src1.txt").exists(), "from_src1 must be in dst");
    assert!(dst.path().join("from_src2.txt").exists(), "from_src2 must be in dst");
}

// ── copy: error cases ─────────────────────────────────────────────────────────

/// Missing --destination argument causes clap error (exit 2).
#[test]
fn copy_missing_destination_fails() {
    let src = tempdir();

    richcopy()
        .args(["copy", src.path().to_str().unwrap()])
        .assert()
        .failure()
        .code(2);
}

/// Missing source argument causes clap error (exit 2).
#[test]
fn copy_missing_source_fails() {
    let dst = tempdir();

    richcopy()
        .args(["copy", "--destination", dst.path().to_str().unwrap()])
        .assert()
        .failure()
        .code(2);
}

/// Conflicting --copy-if-size-same and --copy-if-size-diff causes clap error.
#[test]
fn copy_conflicting_size_flags_fails() {
    let src = tempdir();
    let dst = tempdir();

    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--copy-if-size-same", "--copy-if-size-diff"])
        .assert()
        .failure();
}

/// Conflicting --not-exists and --exists-only causes clap error.
#[test]
fn copy_conflicting_exists_flags_fails() {
    let src = tempdir();
    let dst = tempdir();

    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--not-exists", "--exists-only"])
        .assert()
        .failure();
}

// ── profile sub-commands ─────────────────────────────────────────────────────

/// `profile save` persists a profile; `profile list` shows it.
#[test]
fn profile_save_then_list() {
    let prof_dir = tempdir();
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("x.txt"), b"x").unwrap();

    // Save a profile.
    richcopy_with_profiles(&prof_dir)
        .args(["profile", "save", "my-profile",
               src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("my-profile"));

    // List should now include it.
    richcopy_with_profiles(&prof_dir)
        .args(["profile", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("my-profile"));
}

/// `profile show` outputs valid JSON for a saved profile.
#[test]
fn profile_show_outputs_json() {
    let prof_dir = tempdir();
    let src = tempdir();
    let dst = tempdir();

    richcopy_with_profiles(&prof_dir)
        .args(["profile", "save", "show-test",
               src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap()])
        .assert()
        .success();

    richcopy_with_profiles(&prof_dir)
        .args(["profile", "show", "show-test"])
        .assert()
        .success()
        .stdout(predicate::str::is_match(r#""destination""#).unwrap())
        .stdout(predicate::str::is_match(r#""sources""#).unwrap());
}

/// `profile run` executes a copy described by the saved profile.
#[test]
fn profile_run_executes_copy() {
    let prof_dir = tempdir();
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("run-me.txt"), b"profile run").unwrap();

    // Save profile.
    richcopy_with_profiles(&prof_dir)
        .args(["profile", "save", "run-profile",
               src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap()])
        .assert()
        .success();

    // Run it.
    richcopy_with_profiles(&prof_dir)
        .args(["profile", "run", "run-profile"])
        .assert()
        .success()
        .stderr(predicate::str::contains("copied"));

    assert!(dst.path().join("run-me.txt").exists(), "profile run must copy the file");
}

/// `profile delete` removes the profile; subsequent `list` no longer shows it.
#[test]
fn profile_delete_removes_profile() {
    let prof_dir = tempdir();
    let src = tempdir();
    let dst = tempdir();

    richcopy_with_profiles(&prof_dir)
        .args(["profile", "save", "del-me",
               src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap()])
        .assert()
        .success();

    richcopy_with_profiles(&prof_dir)
        .args(["profile", "delete", "del-me"])
        .assert()
        .success();

    richcopy_with_profiles(&prof_dir)
        .args(["profile", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("del-me").not());
}

/// `profile list` on an empty directory prints the "no profiles" message.
#[test]
fn profile_list_empty_prints_message() {
    let prof_dir = tempdir();

    richcopy_with_profiles(&prof_dir)
        .args(["profile", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("No saved profiles"));
}

/// Running a nonexistent profile exits with an error.
#[test]
fn profile_run_nonexistent_fails() {
    let prof_dir = tempdir();

    richcopy_with_profiles(&prof_dir)
        .args(["profile", "run", "does-not-exist"])
        .assert()
        .failure();
}

/// `profile show` for a nonexistent profile exits with an error.
#[test]
fn profile_show_nonexistent_fails() {
    let prof_dir = tempdir();

    richcopy_with_profiles(&prof_dir)
        .args(["profile", "show", "ghost"])
        .assert()
        .failure();
}

// ── priority flag: named strings (#6.49a) ────────────────────────────────────

/// --priority normal (named) accepted without error.
#[test]
fn copy_priority_named_normal() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("p.txt"), b"p").unwrap();
    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--priority", "normal"])
        .assert()
        .success();
}

/// --priority high accepted without error.
#[test]
fn copy_priority_named_high() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("p.txt"), b"p").unwrap();
    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--priority", "high"])
        .assert()
        .success();
}

/// --priority bogus yields a clap error (exit 2).
#[test]
fn copy_priority_invalid_fails() {
    let src = tempdir();
    let dst = tempdir();
    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--priority", "turbo"])
        .assert()
        .failure()
        .code(2);
}

// ── timestamp validation (#6.63) ──────────────────────────────────────────────

/// --copy-if-ts-diff without explicit --check-* defaults to last-write and succeeds.
#[test]
fn copy_ts_mode_without_explicit_fields_defaults_to_last_write() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("t.txt"), b"t").unwrap();
    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--copy-if-ts-diff"])
        .assert()
        .success();
}

/// --copy-if-ts-diff with --check-last-write is accepted.
#[test]
fn copy_ts_mode_with_field_succeeds() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("t.txt"), b"t").unwrap();
    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--copy-if-ts-diff", "--check-last-write"])
        .assert()
        .success();
}

/// --no-log is accepted and suppresses log mode.
#[test]
fn copy_no_log_accepted() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("f.txt"), b"x").unwrap();
    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--no-log"])
        .assert()
        .success();
}

/// --cancel-cleanup delete is accepted.
#[test]
fn copy_cancel_cleanup_delete_accepted() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("f.txt"), b"x").unwrap();
    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--cancel-cleanup", "delete"])
        .assert()
        .success();
}

/// --cancel-cleanup with an unknown value exits with code 2.
#[test]
fn copy_cancel_cleanup_invalid_fails() {
    let src = tempdir();
    let dst = tempdir();
    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--cancel-cleanup", "rollback"])
        .assert()
        .code(2);
}

/// Log field selection flags are accepted.
#[test]
fn copy_log_field_flags_accepted() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("f.txt"), b"x").unwrap();
    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--log-source-path", "--log-dest-path", "--log-elapsed"])
        .assert()
        .success();
}

/// Saved profile preserves --purge flag and run executes it.
#[test]
fn profile_save_with_flags_and_run() {
    let prof_dir = tempdir();
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("keep.txt"),   b"keep").unwrap();
    fs::write(dst.path().join("orphan.txt"), b"orphan").unwrap();

    richcopy_with_profiles(&prof_dir)
        .args(["profile", "save", "purge-profile",
               src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--purge"])
        .assert()
        .success();

    richcopy_with_profiles(&prof_dir)
        .args(["profile", "run", "purge-profile"])
        .assert()
        .success();

    assert!(dst.path().join("keep.txt").exists(),    "keep.txt must be copied");
    assert!(!dst.path().join("orphan.txt").exists(), "orphan must be purged by profile");
}

/// #8.22 — Profile JSON round-trip: flags are preserved through save → load → re-run.
///
/// Saves a profile with: --cancel-cleanup delete, --no-log, --log-source-path,
/// --log-elapsed, --threads 2, --retries 1.
/// Then verifies the loaded profile JSON contains these field values, and that
/// `profile run` successfully executes the job.
#[test]
fn profile_round_trips_new_flags() {

    let prof_dir = tempdir();
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("data.txt"), b"round trip test").unwrap();

    // Save a profile with the new flags.
    richcopy_with_profiles(&prof_dir)
        .args(["profile", "save", "roundtrip",
               src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--cancel-cleanup", "delete",
               "--no-log",
               "--log-source-path",
               "--log-elapsed",
               "--threads", "2",
               "--retries", "1"])
        .assert()
        .success();

    // Verify the saved JSON contains the expected serialized values.
    let profile_json = fs::read_to_string(
        prof_dir.path().join("roundtrip.json")
    ).expect("profile JSON must exist after save");

    // Cancellation cleanup policy (pretty-printed JSON has space after colon).
    assert!(profile_json.contains("\"Delete\""),
        "round-trip: cancellation cleanup should be Delete; got:\n{profile_json}");
    // LogMode::None.
    assert!(profile_json.contains("\"None\""),
        "round-trip: log mode should be None; got:\n{profile_json}");
    // Log field: source_path = true (serde pretty-prints with a space).
    assert!(profile_json.contains("\"source_path\": true"),
        "round-trip: log field source_path must be true; got:\n{profile_json}");
    // Log field: elapsed_time = true.
    assert!(profile_json.contains("\"elapsed_time\": true"),
        "round-trip: log field elapsed_time must be true; got:\n{profile_json}");
    // Retry count = 1.
    assert!(profile_json.contains("\"retry_count\": 1"),
        "round-trip: retry_count must be 1; got:\n{profile_json}");

    // Run the saved profile and confirm the copy executes.
    richcopy_with_profiles(&prof_dir)
        .args(["profile", "run", "roundtrip"])
        .assert()
        .success();

    assert!(dst.path().join("data.txt").exists(),
        "round-trip: data.txt must have been copied by profile run");
}

// ── #6.64 — Compatibility mode tests ─────────────────────────────────────────

/// Legacy invocation (no subcommand) copies files and emits a deprecation notice.
#[test]
fn compat_basic_copy_no_subcommand() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("legacy.txt"), b"legacy").unwrap();

    // Invoke WITHOUT "copy" subcommand — flat legacy style.
    richcopy()
        .args([src.path().to_str().unwrap(),
               dst.path().to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicates::str::contains("DEPRECATION"));

    assert!(dst.path().join("legacy.txt").exists(),
        "compat: legacy.txt must have been copied");
}

/// Legacy /P flag is translated to --purge and functions correctly.
#[test]
fn compat_purge_flag_translated() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("keep.txt"),   b"keep").unwrap();
    fs::write(dst.path().join("orphan.txt"), b"orphan").unwrap();

    richcopy()
        .args([src.path().to_str().unwrap(),
               dst.path().to_str().unwrap(),
               "/P"])
        .assert()
        .success();

    assert!(dst.path().join("keep.txt").exists(),    "compat: keep.txt must exist");
    assert!(!dst.path().join("orphan.txt").exists(), "compat: orphan must be purged");
}

/// Legacy /CT /TD /NC flags are all translated correctly.
#[cfg(windows)]
#[test]
fn compat_multiple_flags_translated() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("f.bin"), [0u8; 64]).unwrap();

    richcopy()
        .args([src.path().to_str().unwrap(),
               dst.path().to_str().unwrap(),
               "/CT", "/TD", "2", "/NC"])
        .assert()
        .success()
        .stderr(predicates::str::contains("DEPRECATION"));
}

/// Elsewhere there is no uncached copy, so asking for one is refused.
#[cfg(not(windows))]
#[test]
fn no_cache_is_refused_off_windows() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("b.txt"), b"b").unwrap();

    richcopy()
        .args(["copy", src.path().to_str().unwrap(),
               "--destination", dst.path().to_str().unwrap(),
               "--no-cache"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("only supported on Windows"));
    assert!(!dst.path().join("b.txt").exists());
}

/// Legacy invocation with an unknown slash-flag: it is skipped and the copy succeeds.
/// Unknown flags are NOT passed through to clap (which would cause them to be treated
/// as extra source paths); instead they are silently ignored after translation.
#[test]
fn compat_unknown_flag_is_skipped() {
    let src = tempdir();
    let dst = tempdir();
    fs::write(src.path().join("skip.txt"), b"data").unwrap();
    richcopy()
        .args([src.path().to_str().unwrap(),
               dst.path().to_str().unwrap(),
               "/UNKNOWNFLAG123"])
        .assert()
        .success();
    // The file should still have been copied despite the unknown flag.
    assert!(dst.path().join("skip.txt").exists(),
        "compat: skip.txt must be copied even when an unknown legacy flag is present");
}
