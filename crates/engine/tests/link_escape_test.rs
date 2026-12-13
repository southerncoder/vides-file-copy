//! Links never lead a job outside its folders, and special files never hang it.
#![cfg(unix)]

mod common;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::time::Duration;

use common::*;
use videscopy_domain::config::JobConfig;
use videscopy_domain::policy::{CopyMode, PurgePolicy};
use videscopy_engine::EngineResult;

struct Layout {
    _tmp: tempfile::TempDir,
    src: PathBuf,
    dst: PathBuf,
    decoy: PathBuf,
}

fn layout() -> Layout {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst, decoy) =
        (tmp.path().join("src"), tmp.path().join("dst"), tmp.path().join("decoy"));
    write(src.join("keep.txt"), "keep");
    write(decoy.join("a.txt"), "bystander");
    fs::create_dir_all(&dst).unwrap();
    Layout { _tmp: tmp, src, dst, decoy }
}

fn run(cfg: JobConfig) -> EngineResult {
    engine(cfg).run().unwrap()
}

fn plain(l: &Layout, mode: CopyMode) -> JobConfig {
    job(&[&l.src], &l.dst, mode).build().unwrap()
}

#[test]
fn purge_does_not_follow_a_link_out_of_the_destination() {
    for permanent in [false, true] {
        let l = layout();
        symlink(&l.decoy, l.dst.join("out")).unwrap();
        let before = snapshot(&l.decoy);
        let cfg = job(&[&l.src], &l.dst, purge())
            .purge(PurgePolicy { permanent, max_percent: 100 })
            .build()
            .unwrap();

        run(cfg);

        assert_eq!(snapshot(&l.decoy), before);
        // Purge leaves links where they are rather than guess what they are for.
        assert_eq!(fs::read_link(l.dst.join("out")).unwrap(), l.decoy);
    }
}

#[test]
fn a_source_link_is_copied_as_a_link() {
    for mode in [
        CopyMode::default(),
        CopyMode { move_files: true, ..Default::default() },
        purge(),
    ] {
        let l = layout();
        symlink(&l.decoy, l.src.join("out")).unwrap();
        let before = snapshot(&l.decoy);

        run(plain(&l, mode));

        assert_eq!(fs::read_link(l.dst.join("out")).unwrap(), l.decoy);
        assert_eq!(snapshot(&l.decoy), before);
    }
}

#[test]
fn copy_does_not_write_through_a_destination_folder_link() {
    for deep in ["sub/a.txt", "sub/deeper/a.txt"] {
        let l = layout();
        write(l.src.join(deep), "new");
        symlink(&l.decoy, l.dst.join("sub")).unwrap();
        let before = snapshot(&l.decoy);

        let result = run(plain(&l, CopyMode::default()));

        assert_eq!(snapshot(&l.decoy), before, "{deep}");
        // The file, and each folder that could not be made behind the link.
        let folders = deep.matches('/').count() as u64 - 1;
        assert_eq!(result.files_failed, 1 + folders, "{deep}");
        assert_eq!(read(l.dst.join("keep.txt")), "keep");
    }
}

#[test]
fn a_destination_that_is_itself_a_link_still_works() {
    let l = layout();
    let link = l.dst.with_file_name("dst-link");
    symlink(&l.dst, &link).unwrap();

    let result = run(job(&[&l.src], &link, CopyMode::default()).build().unwrap());

    assert!(result.is_success());
    assert_eq!(read(l.dst.join("keep.txt")), "keep");
}

#[test]
fn purge_does_not_quarantine_through_a_linked_trash_folder() {
    let l = layout();
    write(l.dst.join("orphan.txt"), "orphan");
    symlink(&l.decoy, l.dst.join(".videscopy-trash")).unwrap();
    let before = snapshot(&l.decoy);

    let result = run(plain(&l, purge()));

    assert_eq!(snapshot(&l.decoy), before);
    assert_eq!(read(l.dst.join("orphan.txt")), "orphan");
    assert!(!result.is_success());
}

#[test]
fn a_named_pipe_in_the_destination_is_replaced_without_reading_it() {
    let l = layout();
    let pipe = l.dst.join("keep.txt");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status().unwrap();
    assert!(made.success());
    let cfg = plain(&l, CopyMode::default());

    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(run(cfg)).unwrap());
    let result = rx.recv_timeout(Duration::from_secs(30)).expect("the job hung on the pipe");

    assert!(result.is_success());
    assert_eq!(read(pipe), "keep");
}

#[test]
fn a_named_pipe_is_reported_not_read() {
    let l = layout();
    let made = std::process::Command::new("mkfifo").arg(l.src.join("pipe")).status().unwrap();
    assert!(made.success());
    let cfg = plain(&l, CopyMode::default());

    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(run(cfg)).unwrap());
    let result = rx.recv_timeout(Duration::from_secs(30)).expect("the job hung on the pipe");

    assert_eq!(result.files_failed, 1);
    assert_eq!(read(l.dst.join("keep.txt")), "keep");
}

#[test]
fn the_lock_file_is_not_created_through_a_link() {
    let l = layout();
    let lock = l.dst.join(videscopy_fs_adapter::walk::LOCK_FILE);
    symlink(l.decoy.join("made"), &lock).unwrap();
    let before = snapshot(&l.decoy);

    let result = engine(plain(&l, CopyMode::default())).run();

    assert!(result.is_err());
    assert_eq!(snapshot(&l.decoy), before);
}

#[test]
fn a_linked_folder_does_not_switch_purge_off() {
    let l = layout();
    write(l.src.join("sub/a.txt"), "new");
    symlink(&l.decoy, l.dst.join("sub")).unwrap();
    write(l.dst.join("orphan.txt"), "orphan");
    let before = snapshot(&l.decoy);

    let result = run(plain(&l, purge()));

    assert_eq!(result.files_purged, 1);
    assert!(!l.dst.join("orphan.txt").exists());
    assert_eq!(snapshot(&l.decoy), before);
    assert!(!result.is_success());
}

#[test]
fn an_empty_folder_behind_a_link_is_a_failure() {
    let l = layout();
    fs::create_dir_all(l.src.join("sub/a/b")).unwrap();
    symlink(&l.decoy, l.dst.join("sub")).unwrap();
    let before = snapshot(&l.decoy);

    let result = run(plain(&l, CopyMode::default()));

    assert!(!result.is_success());
    assert_eq!(snapshot(&l.decoy), before);
}

#[test]
fn a_dry_run_reports_a_named_pipe() {
    let l = layout();
    let made = std::process::Command::new("mkfifo").arg(l.src.join("pipe")).status().unwrap();
    assert!(made.success());
    let cfg = job(&[&l.src], &l.dst, CopyMode::default()).dry_run(true).build().unwrap();

    assert_eq!(run(cfg).files_failed, 1);
}
