//! A destination is either the old file or the complete new one.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use videcopy_domain::config::JobConfigBuilder;
use videcopy_fs_adapter::{CopyOptions, FilesystemAdapter, LocalAdapter};

fn adapter() -> LocalAdapter {
    let cfg = JobConfigBuilder::new().source("a").destination("b").build().unwrap();
    LocalAdapter::new(cfg.into_arc())
}

fn chunked() -> CopyOptions {
    CopyOptions { progress_counter: Some(Arc::new(AtomicU64::new(0))), ..Default::default() }
}

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn failed_copy_keeps_the_old_destination() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, out) = (tmp.path().join("src.txt"), tmp.path().join("out"));
    let dst = out.join("dst.txt");
    fs::create_dir_all(&out).unwrap();
    fs::write(&dst, "old").unwrap();

    // Windows: a locked file opens but cannot be read. Elsewhere: a directory.
    #[cfg(windows)]
    let _lock = {
        fs::write(&src, "new content").unwrap();
        let file = fs::File::open(&src).unwrap();
        file.lock().unwrap();
        file
    };
    #[cfg(not(windows))]
    fs::create_dir(&src).unwrap();

    assert!(adapter().copy_file(&src, &dst, &chunked()).is_err());

    assert_eq!(fs::read_to_string(&dst).unwrap(), "old");
    assert_eq!(entries(&out), ["dst.txt"]);
}

#[test]
fn successful_copy_leaves_no_temp_file() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, out) = (tmp.path().join("src.txt"), tmp.path().join("out"));
    fs::write(&src, "new").unwrap();

    adapter().copy_file(&src, &out.join("dst.txt"), &chunked()).unwrap();

    assert_eq!(fs::read_to_string(out.join("dst.txt")).unwrap(), "new");
    assert_eq!(entries(&out), ["dst.txt"]);
}

#[cfg(windows)]
#[test]
fn locked_destination_fails_and_survives() {
    use std::os::windows::fs::OpenOptionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src.txt"), tmp.path().join("dst.txt"));
    fs::write(&src, "new").unwrap();
    fs::write(&dst, "old").unwrap();
    let held = fs::OpenOptions::new().read(true).share_mode(0).open(&dst).unwrap();

    assert!(adapter().copy_file(&src, &dst, &chunked()).is_err());

    drop(held);
    assert_eq!(fs::read_to_string(&dst).unwrap(), "old");
    assert_eq!(entries(tmp.path()), ["dst.txt", "src.txt"]);
}

#[test]
fn readonly_destination_needs_force() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src.txt"), tmp.path().join("dst.txt"));
    fs::write(&src, "new").unwrap();
    fs::write(&dst, "old").unwrap();
    let mut perms = fs::metadata(&dst).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&dst, perms).unwrap();

    assert!(adapter().copy_file(&src, &dst, &chunked()).is_err());
    assert_eq!(fs::read_to_string(&dst).unwrap(), "old");

    let force = CopyOptions { force_overwrite_readonly: true, ..chunked() };
    adapter().copy_file(&src, &dst, &force).unwrap();
    assert_eq!(fs::read_to_string(&dst).unwrap(), "new");
}

#[test]
fn long_paths_copy() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src.txt");
    fs::write(&src, "new").unwrap();
    let mut dst = tmp.path().to_path_buf();
    for _ in 0..8 {
        dst.push("a".repeat(40));
    }
    dst.push("dst.txt");

    adapter().copy_file(&src, &dst, &chunked()).unwrap();

    assert_eq!(fs::read_to_string(&dst).unwrap(), "new");
}

#[test]
fn a_source_that_changes_during_copy_is_an_error() {
    use std::io::Write;
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src.txt"), tmp.path().join("dst.txt"));
    fs::write(&src, "abc").unwrap();

    let appender = src.clone();
    let options = CopyOptions {
        on_block: Some(videcopy_fs_adapter::BlockHook::new(move || {
            let mut f = fs::OpenOptions::new().append(true).open(&appender).unwrap();
            // Only once, or the copy would never reach end of file.
            if f.metadata().unwrap().len() < 6 {
                f.write_all(b"def").unwrap();
            }
        })),
        ..chunked()
    };
    let result = adapter().copy_file(&src, &dst, &options);

    assert!(matches!(result, Err(videcopy_fs_adapter::FsError::SourceChanged { .. })), "{result:?}");
    assert!(!dst.exists());
}

#[test]
fn cancel_interrupts_a_large_file() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src.bin"), tmp.path().join("dst.bin"));
    fs::write(&src, vec![7u8; 4 << 20]).unwrap();

    let control = Arc::new(videcopy_domain::JobControl::default());
    let canceller = Arc::clone(&control);
    let options = CopyOptions {
        on_block: Some(videcopy_fs_adapter::BlockHook::new(move || canceller.cancel())),
        control: Some(control),
        ..chunked()
    };
    let result = adapter().copy_file(&src, &dst, &options);

    assert!(matches!(result, Err(videcopy_fs_adapter::FsError::Cancelled)), "{result:?}");
    assert!(!dst.exists());
}
