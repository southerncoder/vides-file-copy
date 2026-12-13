//! An option does what it says, or the job says it cannot.

mod common;

use std::fs;

use common::*;
use videscopy_domain::policy::{
    ComparePolicy, CopyMode, LogFields, LoggingPolicy, MetadataPolicy, SizePredicate,
};
#[cfg(windows)]
use videscopy_domain::policy::SecurityCopyFields;
use videscopy_domain::validate::validate;

#[test]
fn set_date_is_applied() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    let cfg = job(&[&src], &dst, CopyMode::default())
        .metadata(MetadataPolicy {
            set_date: Some(1_000_000),
            copy_timestamps: true,
            ..Default::default()
        })
        .build()
        .unwrap();

    assert!(engine(cfg).run().unwrap().is_success());

    let modified = fs::metadata(dst.join("a.txt")).unwrap().modified().unwrap();
    let secs = modified.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    assert_eq!(secs, 1_000_000);
}

#[test]
fn the_log_file_lists_each_file_and_survives_purge() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    write(dst.join("old.txt"), "o");
    let log = dst.join("job.log");
    write(&log, "");
    let cfg = job(&[&src], &dst, purge())
        .logging(LoggingPolicy {
            log_file: Some(log.to_string_lossy().into_owned()),
            ..Default::default()
        })
        .build()
        .unwrap();

    engine(cfg).run().unwrap();

    let text = read(&log);
    for expected in ["a.txt", "old.txt", "\"copied\"", "\"purged\"", "\"summary\""] {
        assert!(text.contains(expected), "no {expected} in {text}");
    }
}

#[test]
fn a_log_file_that_cannot_be_opened_stops_the_job() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    let cfg = job(&[&src], &dst, CopyMode::default())
        .logging(LoggingPolicy {
            log_file: Some(tmp.path().to_string_lossy().into_owned()),
            ..Default::default()
        })
        .build()
        .unwrap();

    assert!(engine(cfg).run().is_err());
    assert!(!dst.join("a.txt").exists());
}

#[test]
fn unsupported_settings_are_refused_or_warned_about() {
    let base = || job(&[std::path::Path::new("a")], std::path::Path::new("b"), CopyMode::default());

    let mut cfg = base().build().unwrap();
    assert_eq!(validate(&cfg), Ok(vec![]));

    cfg.compare.security_same = true;
    assert!(validate(&cfg).unwrap_err().contains("security"));

    let mut cfg = base().build().unwrap();
    cfg.concurrency.search_threads = 8;
    cfg.concurrency.per_file_copy_threads = 4;
    let warnings = validate(&cfg).unwrap().join("\n");
    assert!(warnings.contains("search threads") && warnings.contains("per-file"), "{warnings}");

    let mut cfg = base().build().unwrap();
    cfg.metadata.copy_security = true;
    assert!(validate(&cfg).unwrap_err().contains("security"), "no field chosen");
}

#[cfg(windows)]
#[test]
fn the_access_list_is_copied() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    let grant = std::process::Command::new("icacls")
        .arg(src.join("a.txt"))
        .args(["/grant", "*S-1-1-0:(R)"])
        .output()
        .unwrap();
    assert!(grant.status.success());
    let cfg = job(&[&src], &dst, CopyMode::default())
        .metadata(MetadataPolicy {
            copy_security: true,
            security_fields: SecurityCopyFields { dacl: true, ..Default::default() },
            ..Default::default()
        })
        .build()
        .unwrap();

    assert!(engine(cfg).run().unwrap().is_success());

    let listing = std::process::Command::new("icacls").arg(dst.join("a.txt")).output().unwrap();
    let listing = String::from_utf8_lossy(&listing.stdout).into_owned();
    assert!(listing.contains("Everyone:(R)"), "{listing}");
}

#[cfg(windows)]
#[test]
fn attributes_are_copied_on_request() {
    use std::os::windows::fs::MetadataExt;
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    let hide = std::process::Command::new("attrib").arg("+H").arg(src.join("a.txt")).status();
    assert!(hide.unwrap().success());
    let cfg = job(&[&src], &dst, CopyMode::default())
        .metadata(MetadataPolicy { copy_attributes: true, ..Default::default() })
        .build()
        .unwrap();

    engine(cfg).run().unwrap();

    assert_ne!(fs::metadata(dst.join("a.txt")).unwrap().file_attributes() & 0x2, 0);
}

/// A source another program holds open cannot be deleted; the move is then incomplete.
#[cfg(windows)]
#[test]
fn a_move_that_cannot_delete_its_source_reports_a_failure() {
    use std::os::windows::fs::OpenOptionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    // Share reading only, so deleting is refused.
    let _held = fs::File::options().read(true).share_mode(1).open(src.join("a.txt")).unwrap();
    let cfg = job(&[&src], &dst, CopyMode { move_files: true, ..Default::default() })
        .build()
        .unwrap();

    let result = engine(cfg).run().unwrap();

    assert!(src.join("a.txt").exists());
    assert!(!result.is_success(), "a source was left behind");
}

#[test]
fn silencing_ignored_settings_keeps_refusals() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    let mut cfg = job(&[&src], &dst, CopyMode::default()).build().unwrap();
    cfg.compare.security_same = true;

    assert!(engine(cfg).without_ignored_setting_warnings().run().is_err());
    assert!(!dst.join("a.txt").exists());
}

// ─── Log field selection ─────────────────────────────────────────────────────

/// Runs a purging job over one copied, one skipped, one failing and one orphan
/// file in two folders, and returns the log it wrote.
fn logged(fields: LogFields) -> Vec<serde_json::Value> {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("copied.txt"), "12345");
    write(src.join("sub/same.txt"), "123");
    write(dst.join("sub/same.txt"), "123");
    write(dst.join("orphan.txt"), "1234567");
    let log = tmp.path().join("job.log");
    let cfg = job(&[&src], &dst, purge())
        .compare(ComparePolicy { size: SizePredicate::SkipIfDifferent, ..Default::default() })
        .logging(LoggingPolicy {
            log_file: Some(log.to_string_lossy().into_owned()),
            fields,
            ..Default::default()
        })
        .build()
        .unwrap();

    engine(cfg).run().unwrap();

    records(&log)
}

/// As `logged`, for a job with one file that cannot be copied.
fn logged_failure(fields: LogFields) -> Vec<serde_json::Value> {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("bad.txt"), "b");
    let log = tmp.path().join("job.log");
    let cfg = job(&[&src], &dst, CopyMode::default())
        .logging(LoggingPolicy {
            log_file: Some(log.to_string_lossy().into_owned()),
            fields,
            ..Default::default()
        })
        .build()
        .unwrap();

    let result = faulty(cfg, Fault::FailCopy("bad.txt")).run().unwrap();
    assert_eq!(result.files_failed, 1);

    records(&log)
}

fn records(log: &std::path::Path) -> Vec<serde_json::Value> {
    read(log).lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

fn events(records: &[serde_json::Value]) -> Vec<&str> {
    let mut events: Vec<&str> = records.iter().map(|r| r["event"].as_str().unwrap()).collect();
    events.sort_unstable();
    events
}

#[test]
fn without_a_selection_everything_is_logged() {
    let records = logged(LogFields::default());
    assert_eq!(events(&records), ["copied", "purged", "skipped", "summary"]);
    let copied = records.iter().find(|r| r["event"] == "copied").unwrap();
    assert!(copied["source"].is_string() && copied["destination"].is_string(), "{copied}");
    let summary = records.last().unwrap();
    assert_eq!(summary["detail"], "copied=1 skipped=1 failed=0 purged=1 bytes=5");
}

#[test]
fn only_the_selected_records_and_paths_are_logged() {
    let records = logged(LogFields { copied_files: true, source_path: true, ..Default::default() });
    assert_eq!(events(&records), ["copied"]);
    assert!(records[0]["source"].as_str().unwrap().ends_with("copied.txt"));
    assert!(records[0].get("destination").is_none(), "{}", records[0]);
}

#[test]
fn the_destination_path_can_be_logged_alone() {
    let records = logged(LogFields { copied_files: true, dest_path: true, ..Default::default() });
    assert!(records[0]["destination"].as_str().unwrap().ends_with("copied.txt"));
    assert!(records[0].get("source").is_none(), "{}", records[0]);
}

#[test]
fn with_neither_path_selected_the_source_is_logged() {
    let records = logged(LogFields { copied_files: true, ..Default::default() });
    assert!(records[0]["source"].as_str().unwrap().ends_with("copied.txt"));
    assert!(records[0].get("destination").is_none(), "{}", records[0]);
}

#[test]
fn purged_files_are_logged_only_when_listed() {
    let fields = LogFields { purged_file_list: true, dest_path: true, ..Default::default() };
    let records = logged(fields);
    assert_eq!(events(&records), ["purged"]);
    // The purged file's only path is kept whichever paths were selected.
    assert!(records[0]["source"].as_str().unwrap().ends_with("orphan.txt"));
}

#[test]
fn failures_are_logged_only_with_an_error_log() {
    let records = logged_failure(LogFields { error_file: true, ..Default::default() });
    assert_eq!(events(&records), ["failed"]);

    let records = logged_failure(LogFields { copied_count: true, ..Default::default() });
    assert_eq!(events(&records), ["summary"]);
}

#[test]
fn the_summary_holds_only_the_selected_counts() {
    let one = |fields| {
        let records = logged(fields);
        assert_eq!(events(&records), ["summary"]);
        records[0]["detail"].as_str().unwrap_or_default().to_owned()
    };
    let none = LogFields::default;
    assert_eq!(one(LogFields { purged_count: true, ..none() }), "purged=1");
    assert_eq!(one(LogFields { purged_size: true, ..none() }), "purged_bytes=7");
    assert_eq!(one(LogFields { copied_count: true, ..none() }), "copied=1");
    assert_eq!(one(LogFields { copied_size: true, ..none() }), "bytes=5");
    assert_eq!(one(LogFields { source_file_count: true, ..none() }), "source_files=2");
    assert_eq!(one(LogFields { source_size: true, ..none() }), "source_bytes=8");
    assert_eq!(one(LogFields { source_dir_count: true, ..none() }), "source_dirs=1");
    assert!(one(LogFields { avg_performance: true, ..none() }).starts_with("bytes_per_sec="));
    assert_eq!(
        one(LogFields { source_file_count: true, copied_count: true, ..none() }),
        "source_files=2 copied=1"
    );

    let records = logged(LogFields { elapsed_time: true, ..none() });
    assert!(records[0]["elapsed_ms"].is_u64(), "{}", records[0]);
    assert!(records[0].get("detail").is_none(), "{}", records[0]);
}
