//! Purge is recoverable and refuses to remove most of a destination.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::*;
use videscopy_domain::policy::CopyMode;

fn run(src: &Path, dst: &Path) -> videscopy_engine::EngineResult {
    engine(job(&[src], dst, purge()).build().unwrap()).run().unwrap()
}

/// The single run folder under the quarantine.
fn quarantine(dst: &Path) -> PathBuf {
    fs::read_dir(dst.join(".videscopy-trash")).unwrap().next().unwrap().unwrap().path()
}

#[test]
fn purged_files_go_to_quarantine() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    write(dst.join("sub/x.txt"), "orphan");

    let result = run(&src, &dst);

    assert_eq!(result.files_purged, 1);
    assert!(!dst.join("sub/x.txt").exists());
    assert_eq!(read(quarantine(&dst).join("sub/x.txt")), "orphan");
}

#[test]
fn quarantine_is_never_purged() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    write(dst.join("x.txt"), "orphan");

    run(&src, &dst);
    let second = run(&src, &dst);

    assert_eq!(second.files_purged, 0);
    assert_eq!(read(quarantine(&dst).join("x.txt")), "orphan");
}

#[test]
fn purge_refuses_past_the_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    for i in 0..5 {
        write(src.join(format!("keep{i}.txt")), "k");
    }
    for i in 0..20 {
        write(dst.join(format!("orphan{i}.txt")), "o");
    }

    let result = run(&src, &dst);

    assert_eq!(result.purge_refused, Some(20));
    assert!(!result.is_success());
    for i in 0..20 {
        assert!(dst.join(format!("orphan{i}.txt")).exists());
    }
}

#[test]
fn purge_refuses_an_empty_source() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    fs::create_dir_all(&src).unwrap();
    for i in 0..3 {
        write(dst.join(format!("f{i}.txt")), "f");
    }

    let result = run(&src, &dst);

    assert_eq!(result.purge_refused, Some(3));
    assert!(dst.join("f0.txt").exists());
}

#[test]
fn source_reserved_names_are_not_copied() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    write(src.join(".videscopy-trash/y.txt"), "y");

    engine(job(&[&src], &dst, CopyMode::default()).build().unwrap()).run().unwrap();

    assert!(dst.join("a.txt").exists());
    assert!(!dst.join(".videscopy-trash").exists());
}

#[test]
fn an_empty_source_is_refused_even_with_no_percentage_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    fs::create_dir_all(&src).unwrap();
    write(dst.join("keep.txt"), "k");
    let cfg = job(&[&src], &dst, purge())
        .purge(videscopy_domain::policy::PurgePolicy { permanent: true, max_percent: 100 })
        .build()
        .unwrap();

    let result = engine(cfg).run().unwrap();

    assert_eq!(result.purge_refused, Some(1));
    assert!(dst.join("keep.txt").exists());
}
