//! An option does what it says, or the job says it cannot.

mod common;

use std::fs;
use std::sync::{Arc, OnceLock};

use common::*;
use videscopy_domain::policy::{
    CollisionPolicy, ComparePolicy, ConcurrencyPolicy, CopyMode, ErrorPolicy, LogFields,
    LoggingPolicy, MetadataPolicy, SizePredicate,
};
#[cfg(windows)]
use videscopy_domain::policy::SecurityCopyFields;
use videscopy_domain::config::{JobConfig, JobConfigBuilder};
use videscopy_domain::validate::validate;
use videscopy_domain::JobControl;
use videscopy_engine::EngineResult;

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

const ERROR_LOG: fn() -> LogFields = || LogFields { error_file: true, ..Default::default() };

fn with_log(
    builder: JobConfigBuilder,
    log: &std::path::Path,
    fields: LogFields,
) -> JobConfig {
    builder
        .logging(LoggingPolicy {
            log_file: Some(log.to_string_lossy().into_owned()),
            fields,
            ..Default::default()
        })
        .build()
        .unwrap()
}

/// The sources of the `failed` records.
fn failed(records: &[serde_json::Value]) -> Vec<String> {
    records
        .iter()
        .filter(|r| r["event"] == "failed")
        .map(|r| r["source"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_fatal_error_is_in_the_error_log() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    let log = tmp.path().join("job.log");
    let builder = job(&[&src], &dst, CopyMode::default())
        .error(ErrorPolicy { fatal_error_codes: vec![5], ..Default::default() });

    let cfg = with_log(builder, &log, ERROR_LOG());
    let result = faulty(cfg, Fault::FailWithCode("a.txt", 5)).run().unwrap();

    assert!(result.cancelled);
    assert_eq!(result.files_failed, 1);
    let failed = failed(&records(&log));
    assert!(failed.len() == 1 && failed[0].ends_with("a.txt"), "{failed:?}");
}

/// Runs a one-file job whose copy cancels it, and returns the result and log.
fn cancelled_mid_copy(
    fault: fn(Arc<OnceLock<Arc<JobControl>>>) -> Fault,
) -> (EngineResult, Vec<serde_json::Value>) {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    let log = tmp.path().join("job.log");
    let cfg = with_log(job(&[&src], &dst, CopyMode::default()), &log, ERROR_LOG());
    let control = Arc::new(OnceLock::new());
    let engine = faulty(cfg, fault(Arc::clone(&control)));
    control.set(engine.control()).ok().unwrap();

    let result = engine.run().unwrap();

    (result, records(&log))
}

#[test]
fn a_failure_racing_a_cancel_is_in_the_error_log() {
    let (result, records) = cancelled_mid_copy(|c| Fault::CancelThenFail("a.txt", c));
    assert_eq!(result.files_failed, 1);
    assert_eq!(failed(&records).len(), 1);
}

#[test]
fn a_copy_interrupted_by_cancel_is_not_a_failure() {
    let (result, records) = cancelled_mid_copy(|c| Fault::Interrupt("a.txt", c));
    assert_eq!(result.files_failed, 0);
    assert!(failed(&records).is_empty());
}

#[test]
fn an_unreadable_source_is_in_the_error_log_only() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("missing"), tmp.path().join("dst"));
    let run = |fields| {
        let log = tmp.path().join("job.log");
        let cfg = with_log(job(&[&src], &dst, CopyMode::default()), &log, fields);
        assert_eq!(engine(cfg).run().unwrap().files_failed, 1);
        let records = records(&log);
        fs::remove_file(&log).unwrap();
        records
    };

    let records = run(ERROR_LOG());
    assert_eq!(events(&records), ["failed"]);
    assert!(failed(&records)[0].ends_with("missing"));

    assert_eq!(events(&run(LogFields::default())), ["summary"]);
}

#[test]
fn a_collision_abort_is_in_the_error_log() {
    let tmp = tempfile::tempdir().unwrap();
    let (one, two) = (tmp.path().join("one"), tmp.path().join("two"));
    write(one.join("same.txt"), "1");
    write(two.join("same.txt"), "2");
    let log = tmp.path().join("job.log");
    let mode = CopyMode { consolidate: true, ..Default::default() };
    let builder = job(&[&one, &two], &tmp.path().join("dst"), mode)
        .collision(CollisionPolicy::Abort);

    engine(with_log(builder, &log, ERROR_LOG())).run().unwrap();

    let failed = failed(&records(&log));
    assert!(failed.len() == 1 && failed[0].ends_with("same.txt"), "{failed:?}");
}

#[test]
fn a_verify_mismatch_is_in_the_error_log() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    let log = tmp.path().join("job.log");
    let mode = CopyMode { verify_after_copy: true, ..Default::default() };
    let cfg = with_log(job(&[&src], &dst, mode), &log, ERROR_LOG());

    faulty(cfg, Fault::Corrupt("a.txt")).run().unwrap();

    let failed = failed(&records(&log));
    assert!(failed.len() == 1 && failed[0].ends_with("a.txt"), "{failed:?}");
}

#[test]
fn a_moved_source_that_changed_is_in_the_error_log() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    write(src.join("b.txt"), "b");
    let log = tmp.path().join("job.log");
    let mode = CopyMode { move_files: true, ..Default::default() };
    let builder = job(&[&src], &dst, mode).concurrency(ConcurrencyPolicy {
        serialize_disk_access: true,
        ..Default::default()
    });

    let cfg = with_log(builder, &log, ERROR_LOG());
    let result = faulty(cfg, Fault::TouchPrevious(Default::default())).run().unwrap();

    assert_eq!(result.files_failed, 1);
    assert_eq!(failed(&records(&log)).len(), 1);
}

#[cfg(windows)]
#[test]
fn a_moved_source_that_cannot_be_deleted_is_in_the_error_log() {
    use std::os::windows::fs::OpenOptionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    // Share reading only, so deleting is refused.
    let _held = fs::File::options().read(true).share_mode(1).open(src.join("a.txt")).unwrap();
    let log = tmp.path().join("job.log");
    let mode = CopyMode { move_files: true, ..Default::default() };

    engine(with_log(job(&[&src], &dst, mode), &log, ERROR_LOG())).run().unwrap();

    let failed = failed(&records(&log));
    assert!(failed.len() == 1 && failed[0].ends_with("a.txt"), "{failed:?}");
}

#[cfg(unix)]
#[test]
fn a_moved_source_that_cannot_be_deleted_is_in_the_error_log() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    let mode_of = |mode| fs::set_permissions(&src, fs::Permissions::from_mode(mode)).unwrap();
    mode_of(0o555);
    // Root deletes anyway.
    if fs::File::create(src.join("probe")).is_ok() {
        return;
    }
    let log = tmp.path().join("job.log");
    let mode = CopyMode { move_files: true, ..Default::default() };

    engine(with_log(job(&[&src], &dst, mode), &log, ERROR_LOG())).run().unwrap();
    mode_of(0o755);

    let failed = failed(&records(&log));
    assert!(failed.len() == 1 && failed[0].ends_with("a.txt"), "{failed:?}");
}

#[test]
fn a_failed_purge_is_in_the_error_log() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    write(dst.join("orphan.txt"), "o");
    // A file where the quarantine folder belongs, so nothing can be moved there.
    write(dst.join(".videscopy-trash"), "");
    let log = tmp.path().join("job.log");

    let result = engine(with_log(job(&[&src], &dst, purge()), &log, ERROR_LOG())).run().unwrap();

    assert_eq!(result.files_failed, 1);
    let failed = failed(&records(&log));
    assert!(failed.len() == 1 && failed[0].ends_with("orphan.txt"), "{failed:?}");
}

#[test]
fn selecting_only_paths_keeps_every_record() {
    for (source_path, dest_path) in [(true, false), (false, true)] {
        let records = logged(LogFields { source_path, dest_path, ..Default::default() });
        assert_eq!(events(&records), ["copied", "purged", "skipped", "summary"]);
        let copied = records.iter().find(|r| r["event"] == "copied").unwrap();
        assert_eq!(copied.get("source").is_some(), source_path, "{copied}");
        assert_eq!(copied.get("destination").is_some(), dest_path, "{copied}");
        let purged = records.iter().find(|r| r["event"] == "purged").unwrap();
        assert!(purged["source"].as_str().unwrap().ends_with("orphan.txt"));
    }
}

#[test]
fn a_folder_behind_a_link_is_counted_like_its_files() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    let outside = tmp.path().join("outside");
    write(src.join("sub/inner/a.txt"), "a");
    fs::create_dir_all(&dst).unwrap();
    fs::create_dir_all(&outside).unwrap();
    link_dir(&dst.join("sub"), &outside);
    let log = tmp.path().join("job.log");
    let fields =
        LogFields { source_dir_count: true, source_file_count: true, ..Default::default() };

    engine(with_log(job(&[&src], &dst, CopyMode::default()), &log, fields)).run().unwrap();

    assert_eq!(records(&log)[0]["detail"], "source_files=1 source_dirs=2");
}

#[cfg(unix)]
fn link_dir(link: &std::path::Path, target: &std::path::Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
fn link_dir(link: &std::path::Path, target: &std::path::Path) {
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap()
        .status;
    assert!(status.success(), "mklink /J failed");
}
