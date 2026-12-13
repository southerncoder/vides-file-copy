//! A destination that fills up loses nothing.
//!
//! Needs `VIDESCOPY_SMALL_FS` to name a folder on a filesystem of a few MiB;
//! `docker/test.ps1` mounts one. It is never pointed at a real disk.

mod common;

use std::fs;
use std::path::PathBuf;

use common::*;
use videscopy_domain::policy::CopyMode;

const MIB: usize = 1024 * 1024;

#[test]
#[ignore = "needs VIDESCOPY_SMALL_FS"]
fn a_full_disk_keeps_the_old_file() {
    let small = PathBuf::from(std::env::var_os("VIDESCOPY_SMALL_FS").expect("VIDESCOPY_SMALL_FS"));
    for move_files in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir_in(&small).unwrap();
        let src = tmp.path().join("src");
        fs::create_dir_all(&src).unwrap();
        let new = vec![b'n'; 16 * MIB];
        fs::write(src.join("big"), &new).unwrap();
        let old = vec![b'o'; MIB];
        fs::write(dst.path().join("big"), &old).unwrap();
        let mode = CopyMode { move_files, ..Default::default() };

        let result = engine(job(&[&src], dst.path(), mode).build().unwrap()).run().unwrap();

        assert_eq!(result.files_failed, 1, "move: {move_files}");
        assert!(fs::read(dst.path().join("big")).unwrap() == old, "old file changed");
        assert!(fs::read(src.join("big")).unwrap() == new, "source changed");
        let names: Vec<_> = snapshot(dst.path()).into_keys().collect();
        assert_eq!(names, [PathBuf::from("big")], "something was left behind");
    }
}
