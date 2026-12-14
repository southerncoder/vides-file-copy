//! Read-only and hidden on Linux and macOS: what is copied, purged, moved and changed.
#![cfg(unix)]

mod common;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use common::*;
use videscopy_domain::config::JobConfig;
use videscopy_domain::policy::{
    AttributeFilter, ComparePolicy, CopyMode, FilterPolicy, MetadataPolicy,
};

fn hidden() -> AttributeFilter {
    AttributeFilter { hidden: true, ..Default::default() }
}

fn readonly() -> AttributeFilter {
    AttributeFilter { readonly: true, ..Default::default() }
}

fn chmod(path: impl AsRef<Path>, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn mode(path: impl AsRef<Path>) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// The files under `root`, as sorted relative paths.
fn files(root: &Path) -> Vec<String> {
    snapshot(root)
        .into_iter()
        .filter(|(_, kind)| *kind != Snap::Dir)
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect()
}

fn folders() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    fs::create_dir_all(&src).unwrap();
    (tmp, src, dst)
}

fn filtered(src: &Path, dst: &Path, mode: CopyMode, filter: FilterPolicy) -> JobConfig {
    job(&[src], dst, mode).filter(filter).build().unwrap()
}

fn succeeds(config: JobConfig) {
    assert!(engine(config).run().unwrap().is_success());
}

/// A plain file, a read-only one, a hidden one and one in a hidden folder.
fn mixed(src: &Path) {
    write(src.join("plain.txt"), "p");
    write(src.join("locked.txt"), "l");
    chmod(src.join("locked.txt"), 0o444);
    write(src.join(".dot.txt"), "d");
    write(src.join(".cache/inner.txt"), "i");
}

#[test]
fn file_filters_pick_by_the_two_bits() {
    let cases: [(FilterPolicy, &[&str]); 4] = [
        (
            FilterPolicy { exclude_file_attrs: hidden(), ..Default::default() },
            &[".cache/inner.txt", "locked.txt", "plain.txt"],
        ),
        (
            FilterPolicy { exclude_file_attrs: readonly(), ..Default::default() },
            &[".cache/inner.txt", ".dot.txt", "plain.txt"],
        ),
        (FilterPolicy { include_file_attrs: hidden(), ..Default::default() }, &[".dot.txt"]),
        (FilterPolicy { include_file_attrs: readonly(), ..Default::default() }, &["locked.txt"]),
    ];
    for (filter, expected) in cases {
        let (_tmp, src, dst) = folders();
        mixed(&src);

        succeeds(filtered(&src, &dst, CopyMode::default(), filter.clone()));

        assert_eq!(files(&dst), expected, "{filter:?}");
    }
}

#[test]
fn folder_filters_pick_by_the_two_bits() {
    let cases: [(FilterPolicy, &[&str]); 4] = [
        (
            FilterPolicy { exclude_dir_attrs: hidden(), ..Default::default() },
            &["locked/l", "plain/p", "top"],
        ),
        (
            FilterPolicy { exclude_dir_attrs: readonly(), ..Default::default() },
            &[".dot/d", "plain/p", "top"],
        ),
        (FilterPolicy { include_dir_attrs: hidden(), ..Default::default() }, &[".dot/d", "top"]),
        (
            FilterPolicy { include_dir_attrs: readonly(), ..Default::default() },
            &["locked/l", "top"],
        ),
    ];
    for (filter, expected) in cases {
        let (_tmp, src, dst) = folders();
        for name in ["top", "plain/p", "locked/l", ".dot/d"] {
            write(src.join(name), "x");
        }
        chmod(src.join("locked"), 0o555);

        succeeds(filtered(&src, &dst, CopyMode::default(), filter.clone()));

        assert_eq!(files(&dst), expected, "{filter:?}");
        chmod(src.join("locked"), 0o755);
    }
}

/// The folder the user named is not filtered, whatever it is called.
#[test]
fn a_hidden_source_root_is_still_copied() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join(".config"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    write(src.join("sub/b.txt"), "b");
    let filter = FilterPolicy {
        exclude_file_attrs: hidden(),
        exclude_dir_attrs: hidden(),
        ..Default::default()
    };

    succeeds(filtered(&src, &dst, CopyMode::default(), filter));

    assert_eq!(files(&dst), ["a.txt", "sub/b.txt"]);
}

/// Excluding hidden items: the source holds them, so purge keeps their copies.
/// Items only the destination has are kept too when an exclude matches them.
#[test]
fn purge_keeps_the_copies_of_excluded_items() {
    let (_tmp, src, dst) = folders();
    write(src.join("a.txt"), "a");
    write(src.join(".env"), "new");
    write(src.join(".git/config"), "new");
    write(src.join("locked.txt"), "new");
    chmod(src.join("locked.txt"), 0o444);
    write(src.join("ro/inner.txt"), "new");
    chmod(src.join("ro"), 0o555);
    for name in [".env", ".git/config", ".git/only-here", "locked.txt", "ro/inner.txt"] {
        write(dst.join(name), "old");
    }
    write(dst.join("orphan.txt"), "o");
    write(dst.join(".dot-orphan"), "o");
    write(dst.join(".mine/note"), "o");
    let mut attributes = hidden();
    attributes.readonly = true;
    let filter = FilterPolicy {
        exclude_file_attrs: attributes.clone(),
        exclude_dir_attrs: attributes,
        ..Default::default()
    };

    succeeds(filtered(&src, &dst, purge(), filter));

    chmod(src.join("ro"), 0o755);
    for name in [".env", ".git/config", ".git/only-here", "locked.txt", "ro/inner.txt"] {
        assert_eq!(read(dst.join(name)), "old", "{name}");
    }
    assert!(!dst.join("orphan.txt").exists());
    assert_eq!(read(dst.join(".dot-orphan")), "o");
    assert_eq!(read(dst.join(".mine/note")), "o");
    assert_eq!(read(dst.join("a.txt")), "a");
}

/// Include filters copy little; purge must not take that as the source's content.
#[test]
fn purge_keeps_the_copies_of_items_not_included() {
    let (_tmp, src, dst) = folders();
    write(src.join("plain.txt"), "new");
    write(src.join("sub/plain.txt"), "new");
    write(dst.join("plain.txt"), "old");
    write(dst.join("sub/plain.txt"), "old");
    let filter = FilterPolicy {
        include_file_attrs: readonly(),
        include_dir_attrs: hidden(),
        ..Default::default()
    };

    succeeds(filtered(&src, &dst, purge(), filter));

    assert_eq!(read(dst.join("plain.txt")), "old");
    assert_eq!(read(dst.join("sub/plain.txt")), "old");
}

#[test]
fn a_move_leaves_excluded_items_in_the_source() {
    let (_tmp, src, dst) = folders();
    mixed(&src);
    let filter = FilterPolicy {
        exclude_file_attrs: AttributeFilter { hidden: true, readonly: true, ..Default::default() },
        exclude_dir_attrs: hidden(),
        ..Default::default()
    };
    // Even a destination that already holds them does not make them movable.
    write(dst.join(".dot.txt"), "d");
    write(dst.join(".cache/inner.txt"), "i");
    let mode = CopyMode { move_files: true, ..Default::default() };

    succeeds(filtered(&src, &dst, mode, filter));

    assert_eq!(files(&src), [".cache/inner.txt", ".dot.txt", "locked.txt"]);
    assert_eq!(read(dst.join("plain.txt")), "p");
}

fn changing(set: AttributeFilter, clear: AttributeFilter) -> MetadataPolicy {
    MetadataPolicy {
        attribute_mutation: videscopy_domain::policy::AttributeMutation { set, clear },
        copy_timestamps: true,
        ..Default::default()
    }
}

#[test]
fn set_read_only_removes_write_bits_and_a_rerun_needs_force() {
    let (_tmp, src, dst) = folders();
    write(src.join("a.txt"), "a");
    chmod(src.join("a.txt"), 0o664);
    let config = |force: bool| {
        job(&[&src], &dst, CopyMode::default())
            .metadata(changing(readonly(), AttributeFilter::default()))
            .compare(ComparePolicy { force_overwrite_readonly: force, ..Default::default() })
            .build()
            .unwrap()
    };

    succeeds(config(false));

    assert_eq!(mode(dst.join("a.txt")), 0o444);
    assert_eq!(mode(src.join("a.txt")), 0o664);
    let modified = |path: PathBuf| fs::metadata(path).unwrap().modified().unwrap();
    assert_eq!(modified(dst.join("a.txt")), modified(src.join("a.txt")));
    // As on Windows, the read-only copy is not replaced without /O.
    assert_eq!(engine(config(false)).run().unwrap().files_failed, 1);
    let mut verified = config(true);
    verified.copy_mode.verify_after_copy = true;
    succeeds(verified);
    assert_eq!(mode(dst.join("a.txt")), 0o444);
}

#[test]
fn clear_read_only_adds_owner_write() {
    let (_tmp, src, dst) = folders();
    write(src.join("a.txt"), "a");
    chmod(src.join("a.txt"), 0o444);
    let config = job(&[&src], &dst, CopyMode::default())
        .metadata(changing(AttributeFilter::default(), readonly()))
        .build()
        .unwrap();

    succeeds(config);

    assert_eq!(mode(dst.join("a.txt")), 0o644);
    assert_eq!(mode(src.join("a.txt")), 0o444);
}

/// A recreated link has no permissions of its own; its target must not change.
#[test]
fn set_read_only_leaves_a_link_target_alone() {
    let (tmp, src, dst) = folders();
    let target = tmp.path().join("target");
    write(&target, "t");
    chmod(&target, 0o644);
    symlink(&target, src.join("link")).unwrap();
    let config = job(&[&src], &dst, CopyMode::default())
        .metadata(changing(readonly(), AttributeFilter::default()))
        .build()
        .unwrap();

    succeeds(config);

    assert_eq!(mode(&target), 0o644);
}

#[test]
fn attribute_difference_compares_only_the_two_bits() {
    let (tmp, src, dst) = folders();
    let target = tmp.path().join("target");
    write(&target, "t");
    chmod(&target, 0o444);
    write(src.join("same.txt"), "s");
    write(src.join("locked.txt"), "l");
    write(src.join(".dot.txt"), "d");
    symlink(&target, src.join("link")).unwrap();
    let config = || {
        job(&[&src], &dst, CopyMode::default())
            .compare(ComparePolicy {
                attribute_different: true,
                force_overwrite_readonly: true,
                ..Default::default()
            })
            .build()
            .unwrap()
    };
    succeeds(config());
    // Other permission bits are not attributes.
    chmod(src.join("same.txt"), 0o755);
    chmod(src.join("locked.txt"), 0o444);

    let result = engine(config()).run().unwrap();

    assert!(result.is_success());
    assert_eq!((result.files_copied, result.files_skipped), (1, 3));
    assert_eq!(mode(dst.join("locked.txt")), 0o444);
}
