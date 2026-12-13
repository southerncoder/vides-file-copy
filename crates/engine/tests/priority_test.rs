//! /PP through the engine. A test binary of its own: priority is shared state.

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crossbeam_channel::Sender;
use videscopy_domain::ProcessPriority;
use videscopy_domain::policy::CopyMode;
use videscopy_engine::engine::CopyEngine;
use videscopy_fs_adapter::priority::current_priority;
use videscopy_fs_adapter::walk::WalkEntry;
use videscopy_fs_adapter::{CopyOptions, FilesystemAdapter, FsError, LocalAdapter};

/// Notes the priority the job's threads walk with.
struct Observer {
    inner: LocalAdapter,
    seen: Arc<Mutex<Option<i32>>>,
}

impl FilesystemAdapter for Observer {
    fn delete_file(&self, path: &Path) -> Result<(), FsError> {
        self.inner.delete_file(path)
    }

    fn create_dir_all(&self, path: &Path) -> Result<(), FsError> {
        self.inner.create_dir_all(path)
    }

    fn walk(
        &self,
        root: &Path,
        tx: Sender<WalkEntry>,
        descend: &dyn Fn(&WalkEntry) -> bool,
    ) -> Result<Vec<PathBuf>, FsError> {
        *self.seen.lock().unwrap() = Some(current_priority());
        self.inner.walk(root, tx, descend)
    }

    fn copy_file(&self, src: &Path, dst: &Path, opts: &CopyOptions) -> Result<u64, FsError> {
        self.inner.copy_file(src, dst, opts)
    }
}

/// Runs one job on a thread of its own, as the GUI does, and returns the
/// priority before, during and after it.
fn priorities(dry_run: bool) -> (i32, i32, i32) {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    common::write(src.join("a.txt"), "a");
    let mut config = common::job(&[src.as_path()], &dst, CopyMode::default())
        .dry_run(dry_run)
        .build()
        .unwrap();
    config.concurrency.process_priority = ProcessPriority::BelowNormal;
    let config = config.into_arc();
    let seen = Arc::default();
    let adapter = Arc::new(Observer {
        inner: LocalAdapter::new(Arc::clone(&config)),
        seen: Arc::clone(&seen),
    });

    let (before, after) = std::thread::spawn(move || {
        let before = current_priority();
        CopyEngine::with_adapter(config, adapter).run().unwrap();
        (before, current_priority())
    })
    .join()
    .unwrap();

    let during = seen.lock().unwrap().unwrap();
    (before, during, after)
}

#[test]
fn a_job_runs_at_its_priority_and_leaves_the_process_as_it_was() {
    let outside = current_priority();

    let (before, during, _) = priorities(true);
    assert_eq!(during, before, "a dry run changes nothing");

    let (before, during, _after) = priorities(false);
    assert_ne!(during, before);
    assert_eq!(current_priority(), outside);
    // Windows restores the class. Unix may not allow raising it again, but
    // there the change belongs to the job's thread, which has ended.
    #[cfg(windows)]
    assert_eq!(_after, before);
}
