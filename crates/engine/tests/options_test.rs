//! An option does what it says, or the job says it cannot.

mod common;

use std::fs;

use common::*;
use videscopy_domain::policy::{
    CopyMode, LoggingPolicy, MetadataPolicy,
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
    cfg.concurrency.serialize_disk_access = true;
    let warnings = validate(&cfg).unwrap().join("\n");
    assert!(warnings.contains("search threads") && warnings.contains("serialize"), "{warnings}");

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
