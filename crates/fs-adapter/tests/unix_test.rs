//! Unix metadata survives a copy.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

use videscopy_domain::config::JobConfigBuilder;
use videscopy_fs_adapter::{CopyOptions, FilesystemAdapter, LocalAdapter};

fn copy(src: &std::path::Path, dst: &std::path::Path) {
    let cfg = JobConfigBuilder::new().source("a").destination("b").build().unwrap();
    LocalAdapter::new(cfg.into_arc()).copy_file(src, dst, &CopyOptions::default()).unwrap();
}

#[test]
fn executable_bit_is_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("run.sh"), tmp.path().join("out.sh"));
    fs::write(&src, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&src, fs::Permissions::from_mode(0o755)).unwrap();

    copy(&src, &dst);

    assert_eq!(fs::metadata(&dst).unwrap().permissions().mode() & 0o777, 0o755);
}

#[test]
fn symlinks_are_recreated_not_followed() {
    let tmp = tempfile::tempdir().unwrap();
    let (link, dst) = (tmp.path().join("link"), tmp.path().join("copied"));
    symlink("no/such/target", &link).unwrap();

    copy(&link, &dst);
    copy(&link, &dst);

    assert_eq!(fs::read_link(&dst).unwrap(), std::path::Path::new("no/such/target"));
}

#[test]
fn a_read_only_source_keeps_its_time() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    fs::write(&src, "a").unwrap();
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    fs::File::options().write(true).open(&src).unwrap().set_modified(old).unwrap();
    fs::set_permissions(&src, fs::Permissions::from_mode(0o444)).unwrap();
    let cfg = JobConfigBuilder::new().source("a").destination("b").build().unwrap();
    let options = CopyOptions { copy_timestamps: true, ..Default::default() };

    LocalAdapter::new(cfg.into_arc()).copy_file(&src, &dst, &options).unwrap();

    assert_eq!(fs::metadata(&dst).unwrap().modified().unwrap(), old);
}

#[test]
fn overwriting_a_read_only_file_leaves_its_other_links_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst, other) =
        (tmp.path().join("src"), tmp.path().join("dst"), tmp.path().join("other"));
    fs::write(&src, "new").unwrap();
    fs::write(&dst, "old").unwrap();
    fs::set_permissions(&dst, fs::Permissions::from_mode(0o444)).unwrap();
    fs::hard_link(&dst, &other).unwrap();
    let cfg = JobConfigBuilder::new().source("a").destination("b").build().unwrap();
    let options = CopyOptions { force_overwrite_readonly: true, ..Default::default() };

    LocalAdapter::new(cfg.into_arc()).copy_file(&src, &dst, &options).unwrap();

    assert_eq!(fs::metadata(&other).unwrap().permissions().mode() & 0o777, 0o444);
}
