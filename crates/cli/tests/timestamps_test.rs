//! `/CT` gives the copy every time the platform lets us set.

use assert_cmd::prelude::*;
use filetime::FileTime;
use std::fs;
use std::path::Path;
use std::process::Command;

const ACCESSED: i64 = 1_000_000_000;
const MODIFIED: i64 = 1_100_000_000;

fn run(src: &Path, dst: &Path, options: &[&str]) {
    Command::cargo_bin("videscopy")
        .unwrap()
        .args([src, dst])
        .args(options)
        .assert()
        .success();
}

fn set_times(path: &Path, accessed: i64, modified: i64) {
    let time = |secs| FileTime::from_unix_time(secs, 0);
    filetime::set_file_times(path, time(accessed), time(modified)).unwrap();
}

#[cfg(windows)]
fn set_created(path: &Path, secs: u64) {
    use std::os::windows::fs::FileTimesExt;
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_created(time))
        .unwrap();
}

fn accessed(path: &Path) -> i64 {
    FileTime::from_last_access_time(&fs::metadata(path).unwrap()).unix_seconds()
}

fn modified(path: &Path) -> i64 {
    FileTime::from_last_modification_time(&fs::metadata(path).unwrap()).unix_seconds()
}

/// Both for a new destination and for one being replaced.
#[test]
fn ct_keeps_the_source_times() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();
    let from = src.path().join("a.txt");
    let to = dst.path().join("a.txt");
    fs::write(&from, b"a").unwrap();

    for existing in [false, true] {
        if existing {
            fs::write(&to, b"old").unwrap();
        }
        #[cfg(windows)]
        set_created(&from, 900_000_000);
        set_times(&from, ACCESSED, MODIFIED);

        run(src.path(), dst.path(), &["/CT"]);

        assert_eq!(accessed(&to), ACCESSED, "existing={existing}");
        assert_eq!(modified(&to), MODIFIED, "existing={existing}");
        #[cfg(windows)]
        assert_eq!(
            fs::metadata(&to).unwrap().created().unwrap(),
            fs::metadata(&from).unwrap().created().unwrap(),
            "existing={existing}"
        );
    }
}

/// An updated file must not be left stale by `/CCD` or `/CLA` alone.
#[test]
fn comparing_creation_or_access_still_sees_a_changed_file() {
    for field in ["/CCD", "/CLA"] {
        for predicate in ["/TSD", "/TSU"] {
            let src = tempfile::tempdir().unwrap();
            let dst = tempfile::tempdir().unwrap();
            let from = src.path().join("a.txt");
            let to = dst.path().join("a.txt");
            fs::write(&from, b"old").unwrap();
            set_times(&from, ACCESSED, MODIFIED);
            run(src.path(), dst.path(), &["/CT"]);

            fs::write(&from, b"new").unwrap();
            set_times(&from, ACCESSED, MODIFIED + 100);
            run(src.path(), dst.path(), &["/CT", field, predicate]);

            assert_eq!(fs::read(&to).unwrap(), b"new", "{field} {predicate}");
        }
    }
}
