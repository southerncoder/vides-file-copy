//! A job changes its destination (and, when moving, its sources) and nothing else.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use common::*;
use videscopy_domain::CancelCleanup;
use videscopy_domain::policy::{CancellationPolicy, CopyMode, PurgePolicy};

struct Layout {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    src: PathBuf,
    dst: PathBuf,
    decoy: PathBuf,
}

/// `src` and `dst` with a bystander folder beside them.
fn layout() -> Layout {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let (src, dst, decoy) = (root.join("src"), root.join("dst"), root.join("decoy"));
    write(src.join("a.txt"), "a");
    write(src.join("sub/b.txt"), "b");
    write(decoy.join("a.txt"), "bystander");
    write(decoy.join("orphan.txt"), "bystander");
    fs::create_dir_all(&dst).unwrap();
    Layout { _tmp: tmp, root, src, dst, decoy }
}

fn moving() -> CopyMode {
    CopyMode { move_files: true, ..Default::default() }
}

fn beside(layout: &Layout) -> BTreeMap<PathBuf, Snap> {
    snapshot(&layout.decoy)
}

#[test]
fn purge_leaves_neighbours_alone() {
    for permanent in [false, true] {
        let l = layout();
        write(l.dst.join("orphan.txt"), "orphan");
        let before = beside(&l);
        let cfg = job(&[&l.src], &l.dst, purge())
            .purge(PurgePolicy { permanent, max_percent: 100 })
            .build()
            .unwrap();

        let result = engine(cfg).run().unwrap();

        assert_eq!(result.files_purged, 1);
        assert!(!l.dst.join("orphan.txt").exists());
        assert_eq!(beside(&l), before);
    }
}

#[test]
fn move_leaves_neighbours_alone() {
    let l = layout();
    let before = beside(&l);

    let result = engine(job(&[&l.src], &l.dst, moving()).build().unwrap()).run().unwrap();

    assert!(result.is_success());
    assert!(!l.src.join("a.txt").exists() && !l.src.join("sub/b.txt").exists());
    assert_eq!(read(l.dst.join("a.txt")), "a");
    assert_eq!(read(l.dst.join("sub/b.txt")), "b");
    assert_eq!(beside(&l), before);
}

#[test]
fn cancel_with_delete_removes_only_this_jobs_copies() {
    let l = layout();
    write(l.dst.join("unrelated.txt"), "mine");
    let before = beside(&l);
    let sources = snapshot(&l.src);
    let cfg = job(&[&l.src], &l.dst, CopyMode::default())
        .cancellation(CancellationPolicy { cleanup: CancelCleanup::Delete })
        .build()
        .unwrap();
    let control = Arc::new(OnceLock::new());
    let engine = faulty(cfg, Fault::CancelAfter("a.txt", Arc::clone(&control)));
    control.set(engine.control()).ok().unwrap();

    let result = engine.run().unwrap();

    assert!(result.cancelled);
    assert!(!l.dst.join("a.txt").exists());
    assert_eq!(read(l.dst.join("unrelated.txt")), "mine");
    assert_eq!(snapshot(&l.src), sources);
    assert_eq!(beside(&l), before);
}

#[test]
fn nested_source_and_destination_are_refused() {
    let l = layout();
    write(l.src.join("inner/keep.txt"), "k");
    let cases: [(&Path, PathBuf); 2] =
        [(&l.src, l.src.join("inner")), (&l.src, l.root.clone())];
    let before = snapshot(&l.root);

    for (source, destination) in &cases {
        for mode in [purge(), moving()] {
            let cfg = job(&[source], destination, mode).build().unwrap();

            assert!(engine(cfg).run().is_err(), "{destination:?}");
            assert_eq!(snapshot(&l.root), before);
        }
    }
}

// Not macOS: APFS refuses names that are not UTF-8.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn non_utf8_names_survive_copy_and_purge() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let l = layout();
    let name = OsStr::from_bytes(b"f\xff");
    write(l.src.join(name), "x");

    engine(job(&[&l.src], &l.dst, CopyMode::default()).build().unwrap()).run().unwrap();
    let purged = engine(job(&[&l.src], &l.dst, purge()).build().unwrap()).run().unwrap();

    assert_eq!(purged.files_purged, 0);
    assert_eq!(read(l.dst.join(name)), "x");
}

#[cfg(unix)]
#[test]
fn move_from_an_unwritable_folder_reports_failure() {
    use std::os::unix::fs::PermissionsExt;

    let l = layout();
    let sub = l.src.join("sub");
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o555)).unwrap();

    let result = engine(job(&[&l.src], &l.dst, moving()).build().unwrap()).run().unwrap();

    fs::set_permissions(&sub, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!result.is_success());
    assert_eq!(read(sub.join("b.txt")), "b");
    assert_eq!(read(l.dst.join("sub/b.txt")), "b");
}

#[test]
fn cancel_with_delete_keeps_a_file_that_replaced_an_older_one() {
    let l = layout();
    write(l.dst.join("a.txt"), "older");
    let cfg = job(&[&l.src], &l.dst, CopyMode::default())
        .cancellation(CancellationPolicy { cleanup: CancelCleanup::Delete })
        .build()
        .unwrap();
    let control = Arc::new(OnceLock::new());
    let engine = faulty(cfg, Fault::CancelAfter("a.txt", Arc::clone(&control)));
    control.set(engine.control()).ok().unwrap();

    engine.run().unwrap();

    // Removing it would leave the destination with neither version.
    assert_eq!(read(l.dst.join("a.txt")), "a");
}

#[test]
fn cancel_with_delete_does_not_verify_what_it_removed() {
    let l = layout();
    let mode = CopyMode { verify_after_copy: true, ..Default::default() };
    let cfg = job(&[&l.src], &l.dst, mode)
        .cancellation(CancellationPolicy { cleanup: CancelCleanup::Delete })
        .build()
        .unwrap();
    let control = Arc::new(OnceLock::new());
    let engine = faulty(cfg, Fault::CancelAfter("a.txt", Arc::clone(&control)));
    control.set(engine.control()).ok().unwrap();

    let result = engine.run().unwrap();

    assert!(!l.dst.join("a.txt").exists());
    assert_eq!(result.verify.map_or(0, |v| v.files_failed), 0);
}
