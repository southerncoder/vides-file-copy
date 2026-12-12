//! Unix metadata survives a copy.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

use videcopy_domain::config::JobConfigBuilder;
use videcopy_fs_adapter::{CopyOptions, FilesystemAdapter, LocalAdapter};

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
