//! Regression tests for behaviours that destroyed user data.

use std::fs;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, SystemTime};

use videscopy_domain::policy::{
    AttributeFilter, CollisionPolicy, ComparePolicy, CopyMode, FilterPolicy, SizePredicate, TimestampPredicate,
};
use videscopy_engine::CopyOutcome;

mod common;
use common::*;

fn consolidate_move() -> CopyMode {
    CopyMode { consolidate: true, move_files: true, ..Default::default() }
}

#[cfg(windows)]
fn junction(link: &Path, target: &Path) {
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap()
        .status;
    assert!(status.success(), "mklink /J failed");
}

// ── Purge ────────────────────────────────────────────────────────────────────

#[test]
fn purge_is_skipped_when_a_source_cannot_be_walked() {
    let tmp = tempfile::tempdir().unwrap();
    let dst = tmp.path().join("dst");
    write(dst.join("precious.txt"), "keep");

    let cfg = job(&[&tmp.path().join("no_such_source")], &dst, purge()).build().unwrap();
    let result = engine(cfg).run().unwrap();

    assert!(dst.join("precious.txt").exists());
    assert_eq!(result.files_purged, 0);
}

#[test]
fn purge_is_skipped_when_the_job_is_cancelled() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    write(dst.join("precious.txt"), "keep");

    let engine = engine(job(&[&src], &dst, purge()).build().unwrap());
    engine.cancel();
    engine.run().unwrap();

    assert!(dst.join("precious.txt").exists());
}

#[test]
fn purge_keeps_destination_files_hidden_by_filters() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    write(src.join("photo.jpg"), "jpg");
    write(src.join("node_modules/pkg.js"), "js");
    write(dst.join("photo.jpg"), "jpg");
    write(dst.join("node_modules/pkg.js"), "js");
    write(dst.join("node_modules/local_only.js"), "local");
    write(dst.join("orphan.txt"), "orphan");

    let filter = FilterPolicy {
        include_files: vec!["*.txt".into()],
        exclude_dirs: vec!["node_modules".into()],
        ..Default::default()
    };
    let cfg = job(&[&src], &dst, purge()).filter(filter).build().unwrap();
    engine(cfg).run().unwrap();

    assert!(dst.join("photo.jpg").exists(), "filtered-out file was purged");
    assert!(dst.join("node_modules/pkg.js").exists(), "excluded dir was purged");
    assert!(dst.join("node_modules/local_only.js").exists(), "excluded dir was purged");
    assert!(!dst.join("orphan.txt").exists(), "real orphan must still be purged");
}

/// A file or folder only the destination has, matching an attribute exclude.
#[test]
fn purge_keeps_destination_only_items_that_match_an_attribute_exclude() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    write(dst.join("locked.txt"), "keep");
    write(dst.join("orphan.txt"), "orphan");
    let readonly = |yes: bool| {
        let mut perms = fs::metadata(dst.join("locked.txt")).unwrap().permissions();
        perms.set_readonly(yes);
        fs::set_permissions(dst.join("locked.txt"), perms).unwrap();
    };
    readonly(true);

    let filter = FilterPolicy {
        exclude_file_attrs: AttributeFilter { readonly: true, ..Default::default() },
        ..Default::default()
    };
    let cfg = job(&[&src], &dst, purge()).filter(filter).build().unwrap();
    engine(cfg).run().unwrap();

    assert!(dst.join("locked.txt").exists(), "excluded file was purged");
    assert!(!dst.join("orphan.txt").exists(), "real orphan must still be purged");
    #[cfg(windows)]
    readonly(false);
}

#[cfg(windows)]
#[test]
fn purge_compares_names_without_case() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("report.txt"), "new");
    write(dst.join("Report.txt"), "old");

    engine(job(&[&src], &dst, purge()).build().unwrap()).run().unwrap();

    assert_eq!(read(dst.join("report.txt")), "new");
}

#[cfg(windows)]
#[test]
fn purge_does_not_follow_junctions() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    let outside = tmp.path().join("outside");
    write(src.join("a.txt"), "a");
    write(outside.join("photo.jpg"), "jpg");
    fs::create_dir_all(&dst).unwrap();
    junction(&dst.join("link"), &outside);

    engine(job(&[&src], &dst, purge()).build().unwrap()).run().unwrap();

    assert!(outside.join("photo.jpg").exists());
}

// ── Overlapping source and destination ───────────────────────────────────────

#[test]
fn copying_a_folder_onto_itself_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write(src.join("a.txt"), "content");

    let outcome = engine(job(&[&src], &src, CopyMode::default()).build().unwrap()).run();

    assert!(outcome.is_err());
    assert_eq!(read(src.join("a.txt")), "content");
}

#[test]
fn nested_source_and_destination_are_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write(src.join("a.txt"), "content");

    let inside = src.join("backup");
    assert!(engine(job(&[&src], &inside, CopyMode::default()).build().unwrap()).run().is_err());
    let parent = tmp.path();
    assert!(engine(job(&[&src], parent, purge()).build().unwrap()).run().is_err());
    assert_eq!(read(src.join("a.txt")), "content");
}

#[cfg(windows)]
#[test]
fn junction_back_into_the_source_does_not_truncate() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("sub/a.txt"), "content");
    fs::create_dir_all(&dst).unwrap();
    junction(&dst.join("sub"), &src.join("sub"));

    let result = engine(job(&[&src], &dst, CopyMode::default()).build().unwrap()).run().unwrap();

    assert_eq!(read(src.join("sub/a.txt")), "content");
    assert_eq!(result.files_failed, 1);
}

// ── Move ─────────────────────────────────────────────────────────────────────

#[test]
fn move_deletes_sources_only_after_they_verify() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "content");

    let mode = CopyMode { move_files: true, verify_after_copy: true, ..Default::default() };
    let result = engine(job(&[&src], &dst, mode).build().unwrap()).run().unwrap();

    let verify = result.verify.unwrap();
    assert_eq!((verify.files_passed, verify.files_failed), (1, 0));
    assert!(!src.join("a.txt").exists());
    assert_eq!(read(dst.join("a.txt")), "content");
}

// ── Collisions ───────────────────────────────────────────────────────────────

/// Two sources that each hold `report.txt`, plus the destination.
fn colliding(tmp: &Path) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let (a, b, dst) = (tmp.join("a"), tmp.join("b"), tmp.join("dst"));
    write(a.join("report.txt"), "from a");
    write(b.join("report.txt"), "from b");
    (a, b, dst)
}

fn run_collision(a: &Path, b: &Path, dst: &Path, policy: CollisionPolicy) {
    let cfg = job(&[a, b], dst, consolidate_move()).collision(policy).build().unwrap();
    engine(cfg).run().unwrap();
}

#[test]
fn collision_skip_leaves_the_second_source_in_place() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b, dst) = colliding(tmp.path());

    run_collision(&a, &b, &dst, CollisionPolicy::Skip);

    assert_eq!(read(dst.join("report.txt")), "from a");
    assert_eq!(read(b.join("report.txt")), "from b");
}

#[test]
fn collision_rename_keeps_both() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b, dst) = colliding(tmp.path());

    run_collision(&a, &b, &dst, CollisionPolicy::Rename);

    assert_eq!(read(dst.join("report.txt")), "from a");
    assert_eq!(read(dst.join("report (1).txt")), "from b");
}

#[test]
fn collision_overwrite_takes_the_later_source_and_keeps_the_earlier() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b, dst) = colliding(tmp.path());

    run_collision(&a, &b, &dst, CollisionPolicy::Overwrite);

    assert_eq!(read(dst.join("report.txt")), "from b");
    assert_eq!(read(a.join("report.txt")), "from a");
}

#[test]
fn collision_abort_stops_the_job_without_hanging() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b, dst) = colliding(tmp.path());
    for i in 0..50 {
        write(b.join(format!("z{i}.txt")), "z");
    }
    let mut cfg = job(&[&a, &b], &dst, consolidate_move())
        .collision(CollisionPolicy::Abort)
        .build()
        .unwrap();
    cfg.concurrency.search_cache_depth = 1;

    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || tx.send(engine(cfg).run().map(|r| r.files_failed)));
    let failed = rx.recv_timeout(Duration::from_secs(20)).expect("job hung").unwrap();

    assert!(failed > 0, "abort must be reported as a failure");
    assert_eq!(read(b.join("report.txt")), "from b");
}

// ── Walk errors ──────────────────────────────────────────────────────────────

#[cfg(windows)]
fn icacls(dir: &Path, args: &[&str]) {
    let output = std::process::Command::new("icacls").arg(dir).args(args).output().unwrap();
    assert!(output.status.success(), "icacls failed");
}

#[cfg(windows)]
#[test]
fn an_unreadable_folder_is_reported_and_the_rest_is_still_copied() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    let locked = src.join("a_locked");
    write(locked.join("secret.txt"), "secret");
    write(src.join("z.txt"), "z");
    write(dst.join("precious.txt"), "keep");
    // Deny "list folder" to Everyone.
    icacls(&locked, &["/deny", "*S-1-1-0:(RD)"]);

    let outcome = engine(job(&[&src], &dst, purge()).build().unwrap()).run();
    icacls(&locked, &["/remove:d", "*S-1-1-0"]);
    let result = outcome.unwrap();

    assert!(dst.join("z.txt").exists(), "files after the bad folder were dropped");
    assert_eq!(result.files_failed, 1);
    assert!(dst.join("precious.txt").exists(), "purge must be skipped");
}

#[test]
fn a_missing_source_counts_as_a_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = job(&[&tmp.path().join("nope")], &tmp.path().join("dst"), CopyMode::default());

    let result = engine(cfg.build().unwrap()).run().unwrap();

    assert_eq!(result.files_failed, 1);
}

// ── Excluded folders are never read ──────────────────────────────────────────

#[cfg(windows)]
#[test]
fn an_excluded_unreadable_folder_neither_fails_the_job_nor_blocks_purge() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    let locked = src.join("locked");
    write(locked.join("secret.txt"), "secret");
    write(src.join("a.txt"), "a");
    write(dst.join("orphan.txt"), "orphan");
    icacls(&locked, &["/deny", "*S-1-1-0:(RD)"]);

    let filter = FilterPolicy { exclude_dirs: vec!["locked".into()], ..Default::default() };
    let outcome = engine(job(&[&src], &dst, purge()).filter(filter).build().unwrap()).run();
    icacls(&locked, &["/remove:d", "*S-1-1-0"]);
    let result = outcome.unwrap();

    assert_eq!(result.files_failed, 0);
    assert!(!dst.join("orphan.txt").exists(), "purge must still run");
}

#[test]
fn purge_leaves_the_counterpart_of_any_filtered_out_folder_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("keep/a.txt"), "a");
    write(src.join("other/b.txt"), "b");
    write(dst.join("other/local_only.txt"), "local");

    let filter = FilterPolicy { include_dirs: vec!["keep".into()], ..Default::default() };
    engine(job(&[&src], &dst, purge()).filter(filter).build().unwrap()).run().unwrap();

    assert!(dst.join("other/local_only.txt").exists());
}

// ── Rename and overwrite collisions ──────────────────────────────────────────

#[test]
fn collision_rename_never_replaces_an_existing_file_and_reruns_are_stable() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b, dst) = colliding(tmp.path());
    write(dst.join("report (1).txt"), "the user's own file");

    for _ in 0..2 {
        let cfg = job(&[&a, &b], &dst, CopyMode { consolidate: true, ..Default::default() })
            .collision(CollisionPolicy::Rename);
        engine(cfg.build().unwrap()).run().unwrap();
    }

    assert_eq!(read(dst.join("report (1).txt")), "the user's own file");
    assert_eq!(read(dst.join("report (2).txt")), "from b");
    assert!(!dst.join("report (3).txt").exists());
}

fn set_age(path: &Path, seconds_ago: u64) {
    let when = SystemTime::now() - Duration::from_secs(seconds_ago);
    fs::File::options().write(true).open(path).unwrap().set_modified(when).unwrap();
}

fn overwrite_with(a: &Path, b: &Path, dst: &Path, compare: ComparePolicy) {
    let cfg = job(&[a, b], dst, CopyMode { consolidate: true, ..Default::default() })
        .collision(CollisionPolicy::Overwrite)
        .compare(compare);
    engine(cfg.build().unwrap()).run().unwrap();
}

#[test]
fn collision_overwrite_ignores_a_later_file_the_compare_rules_reject() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b, dst) = colliding(tmp.path());
    write(dst.join("report.txt"), "old destination");
    set_age(&b.join("report.txt"), 3000);
    set_age(&dst.join("report.txt"), 2000);
    set_age(&a.join("report.txt"), 1000);

    let newer = ComparePolicy {
        timestamp: Some(TimestampPredicate::SourceNewer),
        ..Default::default()
    };
    overwrite_with(&a, &b, &dst, newer);

    assert_eq!(read(dst.join("report.txt")), "from a");
}

#[test]
fn collision_overwrite_still_lets_the_later_source_win_on_a_rerun() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b, dst) = colliding(tmp.path());
    write(b.join("report.txt"), "from b, longer");
    let different = ComparePolicy { size: SizePredicate::SkipIfDifferent, ..Default::default() };

    overwrite_with(&a, &b, &dst, different.clone());
    overwrite_with(&a, &b, &dst, different);

    assert_eq!(read(dst.join("report.txt")), "from b, longer");
}

// ── Hard links, verify outcome, dry run and history rows ─────────────────────

#[test]
fn a_hard_linked_destination_does_not_truncate_the_source() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "content");
    fs::create_dir_all(&dst).unwrap();
    fs::hard_link(src.join("a.txt"), dst.join("a.txt")).unwrap();

    engine(job(&[&src], &dst, CopyMode::default()).build().unwrap()).run().unwrap();

    assert_eq!(read(src.join("a.txt")), "content");
}

#[test]
fn a_dry_run_creates_nothing_and_records_skips_not_failures() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("sub/a.txt"), "a");

    let engine = engine(job(&[&src], &dst, purge()).dry_run(true).build().unwrap());
    engine.run().unwrap();

    assert!(!dst.exists(), "dry run created folders");
    let rows = engine.progress().completed_since(0, 100);
    assert!(rows.iter().all(|r| r.outcome == CopyOutcome::Skipped));
}

#[test]
fn a_collision_skip_gets_a_history_row() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b, dst) = colliding(tmp.path());

    let engine = engine(job(&[&a, &b], &dst, consolidate_move()).build().unwrap());
    engine.run().unwrap();

    let rows = engine.progress().completed_since(0, 100);
    assert!(rows.iter().any(|r| r.outcome == CopyOutcome::Skipped));
}

#[test]
fn a_walk_failure_gets_a_history_row() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = job(&[&tmp.path().join("nope")], &tmp.path().join("dst"), CopyMode::default());

    let engine = engine(cfg.build().unwrap());
    engine.run().unwrap();

    let rows = engine.progress().completed_since(0, 100);
    assert!(rows.iter().any(|r| r.outcome == CopyOutcome::Failed && r.name.ends_with("nope")));
}

#[cfg(windows)]
#[test]
fn links_are_skipped_reported_and_left_in_a_moved_source() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    let outside = tmp.path().join("outside");
    write(outside.join("big.txt"), "not part of the source");
    write(src.join("a.txt"), "a");
    junction(&src.join("link"), &outside);

    let mode = CopyMode { move_files: true, ..Default::default() };
    let engine = engine(job(&[&src], &dst, mode).build().unwrap());
    let result = engine.run().unwrap();

    assert_eq!((result.files_failed, result.files_skipped), (0, 1));
    assert!(!dst.join("link").exists());
    assert!(src.join("link").exists() && outside.join("big.txt").exists());
    let rows = engine.progress().completed_since(0, 100);
    assert!(rows.iter().any(|r| r.outcome == CopyOutcome::Skipped && r.name == "link"));
}
