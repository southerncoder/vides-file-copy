//! Failures injected through the filesystem adapter.

mod common;

use common::*;
use videscopy_domain::policy::CopyMode;

fn moving() -> CopyMode {
    CopyMode { move_files: true, ..Default::default() }
}

#[test]
fn a_failed_copy_is_counted_and_keeps_the_source_on_move() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");

    let cfg = job(&[&src], &dst, moving()).build().unwrap();
    let result = faulty(cfg, Fault::FailCopy("a.txt")).run().unwrap();

    assert_eq!(result.files_failed, 1);
    assert!(src.join("a.txt").exists());
}

#[test]
fn move_always_verifies() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "content");

    let cfg = job(&[&src], &dst, moving()).build().unwrap();
    let result = faulty(cfg, Fault::Corrupt("a.txt")).run().unwrap();

    assert!(src.join("a.txt").exists());
    assert!(!result.is_success());
}

#[test]
fn a_panicking_worker_fails_the_job_and_blocks_purge() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    write(dst.join("orphan.txt"), "o");

    let cfg = job(&[&src], &dst, purge()).build().unwrap();
    let result = faulty(cfg, Fault::PanicCopy("a.txt")).run().unwrap();

    assert!(result.files_failed >= 1);
    assert!(dst.join("orphan.txt").exists());
    assert!(!result.is_success());
}
