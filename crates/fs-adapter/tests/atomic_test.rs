//! A destination is either the old file or the complete new one.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use videscopy_domain::config::JobConfigBuilder;
use videscopy_fs_adapter::{CopyOptions, FilesystemAdapter, LocalAdapter};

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

/// Append to `path` once from inside a copy; reports whether the OS allowed it.
fn append_mid_copy(path: &Path) -> (CopyOptions, Arc<std::sync::Mutex<Option<bool>>>) {
    use std::io::Write;
    let allowed = Arc::new(std::sync::Mutex::new(None));
    let (seen, path) = (Arc::clone(&allowed), path.to_path_buf());
    let hook = videscopy_fs_adapter::BlockHook::new(move || {
        seen.lock().unwrap().get_or_insert_with(|| {
            fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .and_then(|mut f| f.write_all(b"def"))
                .is_ok()
        });
    });
    (CopyOptions { on_block: Some(hook), ..chunked() }, allowed)
}

#[test]
fn a_source_cannot_change_unnoticed_during_a_copy() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src.txt"), tmp.path().join("dst.txt"));
    fs::write(&src, "abc").unwrap();

    let (options, allowed) = append_mid_copy(&src);
    let result = adapter().copy_file(&src, &dst, &options);

    // Windows keeps writers out while copying; elsewhere the change is detected.
    if cfg!(windows) {
        assert_eq!(*allowed.lock().unwrap(), Some(false));
        assert_eq!(fs::read_to_string(&dst).unwrap(), "abc");
    } else {
        assert!(matches!(result, Err(videscopy_fs_adapter::FsError::SourceChanged { .. })));
        assert!(!dst.exists());
    }
}

#[test]
fn a_file_another_program_has_open_for_writing_still_copies() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src.log"), tmp.path().join("dst.log"));
    fs::write(&src, "line\n").unwrap();
    let _writer = fs::OpenOptions::new().append(true).open(&src).unwrap();

    adapter().copy_file(&src, &dst, &chunked()).unwrap();

    assert_eq!(fs::read_to_string(&dst).unwrap(), "line\n");
}

#[test]
fn cancel_interrupts_a_large_file() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src.bin"), tmp.path().join("dst.bin"));
    fs::write(&src, vec![7u8; 4 << 20]).unwrap();

    let control = Arc::new(videscopy_domain::JobControl::default());
    let canceller = Arc::clone(&control);
    let options = CopyOptions {
        on_block: Some(videscopy_fs_adapter::BlockHook::new(move || canceller.cancel())),
        control: Some(control),
        ..chunked()
    };
    let result = adapter().copy_file(&src, &dst, &options);

    assert!(matches!(result, Err(videscopy_fs_adapter::FsError::Cancelled)), "{result:?}");
    assert!(!dst.exists());
}

#[cfg(windows)]
#[test]
fn alternate_data_streams_are_copied() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src.txt"), tmp.path().join("dst.txt"));
    fs::write(&src, "main").unwrap();
    fs::write(format!("{}:meta", src.display()), "side").unwrap();

    adapter().copy_file(&src, &dst, &chunked()).unwrap();

    assert_eq!(fs::read_to_string(format!("{}:meta", dst.display())).unwrap(), "side");
}

#[test]
fn source_times_and_attributes_are_not_carried_over_unasked() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src.txt"), tmp.path().join("dst.txt"));
    fs::write(&src, "x").unwrap();
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    fs::File::options().write(true).open(&src).unwrap().set_modified(old).unwrap();
    let mut perms = fs::metadata(&src).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&src, perms).unwrap();

    adapter().copy_file(&src, &dst, &chunked()).unwrap();

    let meta = fs::metadata(&dst).unwrap();
    assert!(meta.modified().unwrap() > old + std::time::Duration::from_secs(60));
    #[cfg(windows)]
    assert!(!meta.permissions().readonly());
}

#[cfg(windows)]
#[test]
fn a_new_copy_is_marked_for_backup() {
    use std::os::windows::fs::MetadataExt;
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src.txt"), tmp.path().join("dst.txt"));
    fs::write(&src, "a").unwrap();

    adapter().copy_file(&src, &dst, &chunked()).unwrap();

    assert_ne!(fs::metadata(&dst).unwrap().file_attributes() & 0x20, 0, "no archive bit");
}

#[cfg(windows)]
#[test]
fn attribute_changes_apply_to_long_paths() {
    use std::os::windows::fs::MetadataExt;
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src.txt");
    let dst = tmp.path().join("d".repeat(150)).join("e".repeat(150)).join("dst.txt");
    fs::write(&src, "a").unwrap();
    let mut options = chunked();
    options.attribute_mutation.set.hidden = true;

    adapter().copy_file(&src, &dst, &options).unwrap();

    assert_ne!(fs::metadata(&dst).unwrap().file_attributes() & 0x2, 0, "not hidden");
}
