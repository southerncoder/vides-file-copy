//! One job writes into a destination at a time.

mod common;

use common::*;
use videscopy_domain::policy::CopyMode;

#[test]
fn a_second_job_on_the_same_destination_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    write(dst.join(".videscopy.lock"), "");
    let held = std::fs::File::open(dst.join(".videscopy.lock")).unwrap();
    held.lock().unwrap();

    let cfg = job(&[&src], &dst, CopyMode::default()).build().unwrap();
    let error = engine(cfg).run().unwrap_err().to_string();

    assert!(error.contains("another job"), "{error}");
    assert!(!dst.join("a.txt").exists());
}

#[test]
fn the_lock_file_is_removed_afterwards() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");

    engine(job(&[&src], &dst, CopyMode::default()).build().unwrap()).run().unwrap();

    assert!(!dst.join(".videscopy.lock").exists());
}
