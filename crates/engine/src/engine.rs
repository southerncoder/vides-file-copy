use std::panic::{self, AssertUnwindSafe};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use crossbeam_channel::{bounded, Receiver};
use tracing::{error, info, warn};

use videscopy_domain::{ConcurrencyPolicy, JobControl, ProcessPriority};
use videscopy_domain::config::JobConfig;
use videscopy_domain::validate::validate;
use videscopy_domain::policy::{CollisionPolicy, VerifyPolicy};
use videscopy_fs_adapter::adapter::{CopyOptions, FilesystemAdapter, LocalAdapter};
use videscopy_fs_adapter::FsError;
use videscopy_fs_adapter::copy::stamp;
use videscopy_fs_adapter::priority::{PriorityRestore, set_process_priority};
use videscopy_fs_adapter::walk::WalkEntry;
use videscopy_verify_log::verify::{verify_files, VerifyItem, VerifyResult};

use crate::compare::should_copy;
use crate::filter::{should_include_dir, should_include_file};
use crate::paths::{LinkCheck, ensure_no_overlap, path_key, renamed_destination};
use crate::joblog::{JobLog, Totals};
use crate::lock::DestinationLock;
use crate::progress::{CopyOutcome, JobProgress};
use crate::purge::{PurgeOutcome, purge_orphans};
use crate::work::WorkItem;

/// Summary produced at the end of a job run.
#[derive(Debug)]
pub struct EngineResult {
    pub files_copied: u64,
    pub files_skipped: u64,
    pub files_failed: u64,
    pub bytes_copied: u64,
    pub verify: Option<VerifyResult>,
    pub files_purged: u64,
    /// Files purge declined to remove; see `PurgePolicy::max_percent`.
    pub purge_refused: Option<u64>,
    pub cancelled: bool,
}

impl EngineResult {
    /// Every file copied and, if a verify pass ran, every copy checked out.
    pub fn is_success(&self) -> bool {
        self.files_failed == 0
            && !self.cancelled
            && self.purge_refused.is_none()
            && self.verify.as_ref().is_none_or(|v| v.files_failed == 0)
    }
}

/// The main copy engine.  Owns configuration; call `run()` to execute.
pub struct CopyEngine {
    config: Arc<JobConfig>,
    adapter: Arc<dyn FilesystemAdapter>,
    progress: Arc<JobProgress>,
    control: Arc<JobControl>,
    warn_ignored_settings: bool,
}

impl CopyEngine {
    pub fn new(config: Arc<JobConfig>) -> Self {
        let adapter = Arc::new(LocalAdapter::new(Arc::clone(&config)));
        Self::with_adapter(config, adapter)
    }

    /// Run the job against a different filesystem (tests inject failures here).
    pub fn with_adapter(config: Arc<JobConfig>, adapter: Arc<dyn FilesystemAdapter>) -> Self {
        let progress = JobProgress::new();
        Self {
            config,
            adapter,
            progress,
            control: Arc::default(),
            warn_ignored_settings: true,
        }
    }

    /// Do not log the settings `run` ignores, or a refused priority, for a
    /// caller that has already reported them. Settings it refuses still stop the job.
    pub fn without_ignored_setting_warnings(mut self) -> Self {
        self.warn_ignored_settings = false;
        self
    }

    /// Return a clone of the shared progress counters for external observers.
    pub fn progress(&self) -> Arc<JobProgress> {
        Arc::clone(&self.progress)
    }

    /// Shared handle for cancelling and pausing from another thread.
    pub fn control(&self) -> Arc<JobControl> {
        Arc::clone(&self.control)
    }

    /// Cancel the running job cooperatively.
    pub fn cancel(&self) {
        self.control.cancel();
    }

    /// Pause the running job.
    pub fn pause(&self) {
        self.control.pause();
        self.progress.is_paused.store(true, Ordering::Relaxed);
    }

    /// Resume a paused job.
    pub fn resume(&self) {
        self.control.resume();
        self.progress.is_paused.store(false, Ordering::Relaxed);
    }

    /// Execute the job synchronously.  Returns when all work is done.
    pub fn run(&self) -> Result<EngineResult> {
        let config = &self.config;

        let ignored = validate(config).map_err(anyhow::Error::msg)?;
        if self.warn_ignored_settings {
            for warning in ignored {
                warn!("{warning}");
            }
        }

        // A job that will be refused must not run the user's commands first.
        ensure_no_overlap(config)?;

        // Pre-copy hook.
        if let Some(hook) = &config.scheduling.pre_copy_command
            && !config.dry_run
        {
            run_hook(&hook.executable, &hook.args, config)?;
        }

        // Delayed start.
        if let Some(start_after) = config.scheduling.start_after {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64;
            if start_after > now {
                let wait = Duration::from_secs((start_after - now) as u64);
                info!(seconds = wait.as_secs(), "delayed start: waiting");
                self.control.sleep(wait);
            }
        }

        // Wait for source availability.
        if config.scheduling.wait_for_source {
            wait_for_sources(&config.sources, &self.control)?;
        }

        // Copying a tree into itself truncates files and lets purge eat sources.
        // Checked again: a hook or a source that appeared late can change paths.
        ensure_no_overlap(config)?;

        // Held until the job ends. A dry run writes nothing, not even this.
        let _lock = match config.dry_run {
            true => None,
            false => Some(DestinationLock::acquire(&config.destination)?),
        };

        let log = JobLog::open(config)?.map(Arc::new);

        // /PP — set here so the job's threads inherit it and the pre-copy hook
        // does not. Unix may refuse to raise it again without privileges, and
        // the post-copy hook then inherits a lowered niceness.
        let priority = &config.concurrency.process_priority;
        let restore = (!config.dry_run && *priority != ProcessPriority::Normal)
            .then(PriorityRestore::new);
        if restore.is_some()
            && let Err(e) = set_process_priority(priority)
        {
            // A caller that reported the settings has already said this.
            if self.warn_ignored_settings {
                warn!("{e}");
            }
        }

        // /PRP — preprocess: walk sources first to compute accurate totals.
        if config.copy_mode.preprocess {
            self.run_preprocess();
        }

        // Stage 1: walk + Stage 2: copy (pipelined via bounded channel).
        let result = self.run_pipeline(log)?;
        drop(restore);

        // Post-copy hook.
        if let Some(hook) = &config.scheduling.post_copy_command
            && !config.dry_run
        {
            match std::process::Command::new(&hook.executable).args(&hook.args).status() {
                Ok(status) if status.success() => {}
                Ok(status) => error!(executable = %hook.executable, %status, "post-copy hook failed"),
                Err(e) => error!(executable = %hook.executable, error = %e, "post-copy hook failed"),
            }
        }

        Ok(result)
    }

    /// Walk sources without copying — populate `files_planned` / `bytes_planned`
    /// in the progress counters so the UI can show a meaningful total.
    fn run_preprocess(&self) {
        use std::sync::atomic::Ordering::Relaxed;

        let config = &self.config;
        let progress = &self.progress;
        let filter = &config.filter;

        for source in &config.sources {
            let (tx, rx) = bounded::<WalkEntry>(512);
            let adapter = Arc::clone(&self.adapter);
            let source_clone = source.clone();

            let config_for_walk = Arc::clone(config);
            let walk_handle = thread::spawn(move || {
                let descend = |dir: &WalkEntry| should_include_dir(dir, &config_for_walk.filter);
                let _ = adapter.walk(&source_clone, tx, &descend);
            });

            for entry in &rx {
                if !self.control.checkpoint() {
                    break;
                }
                if entry.is_dir {
                    continue;
                }
                if should_include_file(&entry, filter) {
                    progress.files_planned.fetch_add(1, Relaxed);
                    progress.bytes_planned.fetch_add(entry.size, Relaxed);
                }
            }

            if walk_handle.join().is_err() {
                warn!("preprocess: walk thread panicked; totals may be incomplete");
            }
        }

        info!(
            files_planned = progress.files_planned.load(Relaxed),
            bytes_planned = progress.bytes_planned.load(Relaxed),
            "preprocess complete"
        );
    }

    fn run_pipeline(&self, log: Option<Arc<JobLog>>) -> Result<EngineResult> {
        let config = Arc::clone(&self.config);
        let adapter = Arc::clone(&self.adapter);
        let progress = Arc::clone(&self.progress);
        let control = Arc::clone(&self.control);

        let channel_depth = config.concurrency.search_cache_depth;
        let (work_tx, work_rx) = bounded::<WorkItem>(channel_depth);
        let (walk_tx, walk_rx) = bounded::<WalkEntry>(channel_depth);

        // Track expected destination paths for the purge pass.
        // A dry run still walks the purge pass, in report-only mode.
        let need_purge = config.copy_mode.purge;
        let expected_dsts: Arc<Mutex<HashSet<PathBuf>>> =
            Arc::new(Mutex::new(HashSet::new()));

        // ── Stage 1: Walk ────────────────────────────────────────────────────
        let sources = config.sources.clone();
        let progress_for_walk = Arc::clone(&progress);
        let config_for_walk = Arc::clone(&config);
        let adapter_for_walk = Arc::clone(&adapter);
        let log_for_walk = log.clone();

        let walk_handle = thread::spawn({
            let walk_tx = walk_tx.clone();
            let control_for_walk = Arc::clone(&control);
            let adapter = Arc::clone(&adapter_for_walk);
            // Returns `false` if any source could not be fully enumerated.
            move || {
                let mut complete = true;
                let descend = |dir: &WalkEntry| {
                    control_for_walk.checkpoint() && should_include_dir(dir, &config_for_walk.filter)
                };
                for source in &sources {
                    let unreadable = adapter.walk(source, walk_tx.clone(), &descend).unwrap_or_else(|e| {
                        error!(source = %source.display(), error = %e, "walk error");
                        vec![source.clone()]
                    });
                    for path in unreadable {
                        progress_for_walk.files_failed.fetch_add(1, Ordering::Relaxed);
                        progress_for_walk.push_completed(
                            path.display().to_string(), 0, CopyOutcome::Failed, None, None);
                        if let Some(log) = &log_for_walk {
                            log.other_failure(&path, None);
                        }
                        complete = false;
                    }
                }
                drop(walk_tx);
                complete
            }
        });

        drop(walk_tx);

        // ── Stage 1.5: Route to work channel ─────────────────────────────────
        let work_tx_clone = work_tx.clone();
        let config_for_router = Arc::clone(&config);
        let progress_for_router = Arc::clone(&progress);
        let expected_for_router = Arc::clone(&expected_dsts);
        let control_for_router = Arc::clone(&control);

        let log_for_router = log.clone();
        // One warning per job for file times that cannot be read.
        let time_warned = Arc::new(AtomicBool::new(false));
        let warned_for_router = Arc::clone(&time_warned);
        let router_handle = thread::spawn(move || {
            let filter = &config_for_router.filter;
            // Counterparts of filtered-out folders, which purge must not enter.
            let mut protected: HashSet<PathBuf> = HashSet::new();

            // Two sources can map different files onto one destination.
            let collision = config_for_router.collision.clone();
            let may_collide = config_for_router.sources.len() > 1;
            let mut claimed: HashMap<PathBuf, usize> = HashMap::new();
            // Under `Overwrite` only the last claimant is copied, so items are
            // held until the walk ends. Superseded sources are left untouched.
            let defer = may_collide && collision == CollisionPolicy::Overwrite;
            let mut deferred: Vec<Option<WorkItem>> = Vec::new();
            let mut links = LinkCheck::new(&config_for_router.destination);
            // Failures behind a destination link. Purge never enters a link, so
            // unlike other failures these do not make it unsafe.
            let mut behind_links = 0u64;
            // What the sources hold, for the log summary.
            let mut seen = Totals::default();

            for entry in &walk_rx {
                if !control_for_router.checkpoint() {
                    break;
                }

                let mut dst = map_to_destination(&entry.path, &config_for_router);

                // Purge protects everything the source holds, filtered or not.
                if need_purge {
                    expected_for_router.lock().unwrap().insert(path_key(&dst));
                }

                if entry.is_dir {
                    if !should_include_dir(&entry, filter) {
                        protected.insert(path_key(&dst));
                        continue;
                    }
                    seen.source_dirs += 1;
                    if links.behind(&dst) {
                        behind_links += 1;
                        progress_for_router.files_failed.fetch_add(1, Ordering::Relaxed);
                        record(&progress_for_router, &entry.path, 0, CopyOutcome::Failed);
                        if let Some(log) = &log_for_router {
                            log.file("failed", &entry.path, Some(&dst), 0);
                        }
                        continue;
                    }
                    if !config_for_router.dry_run
                        && let Err(e) = std::fs::create_dir_all(&dst)
                    {
                        warn!(path = %dst.display(), error = %e, "failed to create directory");
                    }
                    continue;
                }

                // Apply file filter.
                if !should_include_file(&entry, filter) {
                    progress_for_router
                        .files_skipped
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    continue;
                }

                progress_for_router
                    .files_found
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                seen.source_files += 1;
                seen.source_bytes += entry.size;

                if config_for_router.copy_mode.dirs_only {
                    continue;
                }

                // Recreating a link needs a privilege on Windows, and following
                // it would copy files from outside the source.
                if entry.is_symlink && cfg!(windows) {
                    warn!(path = %entry.path.display(), "link skipped");
                    progress_for_router.files_skipped.fetch_add(1, Ordering::Relaxed);
                    record(&progress_for_router, &entry.path, 0, CopyOutcome::Skipped);
                    if let Some(log) = &log_for_router {
                        log.file("skipped", &entry.path, None, 0);
                    }
                    continue;
                }

                if links.behind(&dst) {
                    error!(src = %entry.path.display(), dst = %dst.display(),
                           "a destination folder is a link; not writing through it");
                    behind_links += 1;
                    progress_for_router.files_failed.fetch_add(1, Ordering::Relaxed);
                    record(&progress_for_router, &entry.path, entry.size, CopyOutcome::Failed);
                    if let Some(log) = &log_for_router {
                        log.file("failed", &entry.path, Some(&dst), entry.size);
                    }
                    continue;
                }

                if config_for_router.dry_run && is_special(&entry) {
                    error!(src = %entry.path.display(), "not a regular file; it will not be copied");
                    progress_for_router.files_failed.fetch_add(1, Ordering::Relaxed);
                    record(&progress_for_router, &entry.path, entry.size, CopyOutcome::Failed);
                    continue;
                }

                // Overwrite behaves like copying the sources in turn: a later file
                // must pass the compare rules against the one it would replace.
                if defer {
                    let against = claimed
                        .get(&path_key(&dst))
                        .and_then(|&i| deferred[i].as_ref())
                        .map_or(dst.as_path(), |item| item.src.as_path());
                    if !should_copy(&entry, against, &config_for_router.compare, &warned_for_router) {
                        progress_for_router.files_skipped.fetch_add(1, Ordering::Relaxed);
                        record(&progress_for_router, &entry.path, entry.size, CopyOutcome::Skipped);
                        continue;
                    }
                }

                let mut superseded = None;
                if may_collide {
                    if let Some(&previous) = claimed.get(&path_key(&dst)) {
                        match collision {
                            CollisionPolicy::Skip => {
                                warn!(src = %entry.path.display(), dst = %dst.display(),
                                      "collision: skipping");
                                progress_for_router.files_skipped.fetch_add(1, Ordering::Relaxed);
                                record(&progress_for_router, &entry.path, entry.size, CopyOutcome::Skipped);
                                continue;
                            }
                            CollisionPolicy::Abort => {
                                error!(src = %entry.path.display(), dst = %dst.display(),
                                       "collision: aborting job");
                                progress_for_router.files_failed.fetch_add(1, Ordering::Relaxed);
                                record(&progress_for_router, &entry.path, entry.size, CopyOutcome::Failed);
                                if let Some(log) = &log_for_router {
                                    log.other_failure(&entry.path, Some(&dst));
                                }
                                control_for_router.cancel();
                                break;
                            }
                            CollisionPolicy::Rename => {
                                dst = renamed_destination(&entry.path, &dst, &claimed);
                                if need_purge {
                                    expected_for_router.lock().unwrap().insert(path_key(&dst));
                                }
                            }
                            CollisionPolicy::Overwrite => superseded = Some(previous),
                        }
                    }
                    claimed.insert(path_key(&dst), deferred.len());
                }

                let item = WorkItem::new(entry.path.clone(), dst, entry.size, entry.modified_secs, entry.file_attributes);
                if defer {
                    if let Some(previous) = superseded {
                        if let Some(old) = deferred[previous].take() {
                            record(&progress_for_router, &old.src, old.size, CopyOutcome::Skipped);
                        }
                        progress_for_router.files_skipped.fetch_add(1, Ordering::Relaxed);
                    }
                    deferred.push(Some(item));
                } else if work_tx_clone.send(item).is_err() {
                    break;
                }
            }

            for item in deferred.into_iter().flatten() {
                if control_for_router.is_cancelled()
                    || work_tx_clone.send(item).is_err()
                {
                    break;
                }
            }
            drop(work_tx_clone);
            (protected, behind_links, seen)
        });

        drop(work_tx);

        // ── Stage 2: Copy workers ─────────────────────────────────────────────
        let copy_threads = copy_workers(&config.concurrency);
        let copy_options = copy_options(&config);
        // A move deletes the source, so it always verifies first.
        let need_verify = !matches!(config.verify, VerifyPolicy::None)
            || config.copy_mode.verify_after_copy
            || config.copy_mode.move_files;

        let compare_policy = config.compare.clone();
        let move_files = config.copy_mode.move_files;
        let delete_on_cancel = !config.dry_run
            && matches!(config.cancellation.cleanup, videscopy_domain::CancelCleanup::Delete);

        let mut worker_handles = Vec::with_capacity(copy_threads);
        for worker_id in 0..copy_threads {
            let rx: Receiver<WorkItem> = work_rx.clone();
            let adapter = Arc::clone(&adapter);
            let progress = Arc::clone(&progress);
            let opts = copy_options.clone();
            let dry_run = config.dry_run;
            let retry_count = config.error.retry_count;
            let retry_interval = config.error.retry_interval_secs;
            let compare = compare_policy.clone();
            let warned = Arc::clone(&time_warned);
            let control = Arc::clone(&control);
            let fatal_codes = config.error.fatal_error_codes.clone();

            let log = log.clone();
            worker_handles.push(thread::spawn(move || -> Vec<CopiedPair> {
                let mut copied_pairs: Vec<CopiedPair> = Vec::new();
                for item in &rx {
                    if !control.checkpoint() {
                        break;
                    }

                    // ComparePolicy: check whether this file should actually be copied.
                    let src_entry = videscopy_fs_adapter::walk::WalkEntry {
                        path: item.src.clone(),
                        is_dir: false,
                        is_symlink: false,
                        size: item.size,
                        modified_secs: item.modified_secs,
                        file_attributes: item.file_attributes,
                    };
                    if !should_copy(&src_entry, &item.dst, &compare, &warned) {
                        progress
                            .files_skipped
                            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let name = item.src.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        progress.push_completed(name, item.size, crate::progress::CopyOutcome::Skipped, None, None);
                        if let Some(log) = &log {
                            log.file("skipped", &item.src, Some(&item.dst), item.size);
                        }
                        continue;
                    }

                    // Wire per-file progress counter into the copy options.
                    let mut item_opts = opts.clone();
                    item_opts.progress_counter = Some(Arc::clone(&item.bytes_written));
                    item_opts.control = Some(Arc::clone(&control));

                    // Register this file as "active" in the queue.
                    progress.push_active(crate::progress::ActiveItem {
                        src: item.src.clone(),
                        dst: item.dst.clone(),
                        total_bytes: item.size,
                        bytes_written: Arc::clone(&item.bytes_written),
                        worker_id,
                    });

                    // Only cancel cleanup reads this, so only it pays for the lookup.
                    let created = delete_on_cancel && is_absent(&item.dst);

                    let attempt = copy_with_retry(
                        worker_id,
                        &item,
                        &*adapter,
                        &item_opts,
                        &progress,
                        dry_run,
                        retry_count,
                        retry_interval,
                        &control,
                        &fatal_codes,
                    );

                    // Remove from active queue and record in history.
                    progress.pop_active(worker_id, &item.src);
                    // A file interrupted by cancel neither failed nor finished.
                    if attempt == Attempt::Interrupted {
                        break;
                    }
                    let ok = attempt == Attempt::Copied;
                    let name = item.src.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let (outcome, src_path, dst_path) = if dry_run {
                        (CopyOutcome::Skipped, None, None)
                    } else if ok {
                        (CopyOutcome::Copied, None, None)
                    } else {
                        (
                            crate::progress::CopyOutcome::Failed,
                            Some(item.src.to_string_lossy().into_owned()),
                            Some(item.dst.to_string_lossy().into_owned()),
                        )
                    };
                    progress.push_completed(name, item.size, outcome, src_path, dst_path);
                    if let Some(log) = &log {
                        let event = match (dry_run, ok) {
                            (true, _) => "skipped",
                            (false, true) => "copied",
                            (false, false) => "failed",
                        };
                        log.file(event, &item.src, Some(&item.dst), item.size);
                    }

                    if ok && (need_verify || created) {
                        copied_pairs.push(CopiedPair {
                            created,
                            stamp: stamp(&item.src),
                            src: item.src.clone(),
                            dst: item.dst.clone(),
                        });
                    }

                }
                copied_pairs
            }));
        }

        // Only workers may hold receivers: if they all exit early, the router's
        // `send` must fail instead of blocking forever.
        drop(work_rx);

        // A thread that died may have dropped files without counting them.
        let walk_complete = walk_handle.join().unwrap_or_else(|_| {
            progress.files_failed.fetch_add(1, Ordering::Relaxed);
            false
        });
        let routed = router_handle.join();
        if routed.is_err() {
            progress.files_failed.fetch_add(1, Ordering::Relaxed);
        }

        let mut verify_pairs: Vec<CopiedPair> = Vec::new();
        for h in worker_handles {
            match h.join() {
                Ok(pairs) => verify_pairs.extend(pairs),
                Err(_) => {
                    error!("a copy worker panicked");
                    progress.files_failed.fetch_add(1, Ordering::Relaxed);
                }
            }
        }

        if let Some(log) = &log {
            log.copying_finished();
        }

        // ── Cancellation cleanup (ENH-07) ─────────────────────────────────────
        if self.control.is_cancelled() && delete_on_cancel {
                // Only what this job added: removing a file that replaced an older
                // one would leave neither, and one whose source is gone is the
                // only copy left.
                verify_pairs.retain(|CopiedPair { src, dst, created, .. }| {
                    if !(*created && src.exists()) {
                        return true;
                    }
                    if let Err(e) = std::fs::remove_file(dst) {
                        warn!(path = %dst.display(), error = %e, "cancel cleanup: failed to delete");
                        return true;
                    }
                    info!(path = %dst.display(), "cancel cleanup: deleted copied file");
                    false
                });
            }

        // ── Purge pass ────────────────────────────────────────────────────────
        let mut purged = PurgeOutcome::default();
        if need_purge {
            // A partial expected set would mark good files as orphans.
            match &routed {
                Ok((protected, behind_links, _))
                    if walk_complete
                        && progress.files_failed.load(Ordering::Relaxed) == *behind_links
                        && !self.control.is_cancelled() =>
                {
                    let expected = expected_dsts.lock().unwrap();
                    purged = purge_orphans(
                        &expected,
                        protected,
                        &config,
                        log.as_deref().map(|l| l.path.as_path()),
                    );
                    if let Some(log) = &log {
                        for path in &purged.paths {
                            log.file("purged", path, None, 0);
                        }
                    }
                    if let Some(log) = &log {
                        for path in &purged.failed {
                            log.other_failure(path, None);
                        }
                    }
                    progress.files_failed.fetch_add(purged.failed.len() as u64, Ordering::Relaxed);
                }
                _ => warn!("purge skipped: the job did not finish cleanly"),
            }
        }

        // ── Post-copy verify pass ─────────────────────────────────────────────
        let moved_candidates: Vec<(PathBuf, Option<(u64, std::time::SystemTime)>)> =
            verify_pairs.iter().map(|p| (p.src.clone(), p.stamp)).collect();
        let verify_result = if need_verify && !verify_pairs.is_empty() {
            let policy = if matches!(config.verify, VerifyPolicy::None) {
                // /V or /M with no explicit hash policy → Blake3 (our default).
                VerifyPolicy::Blake3
            } else {
                config.verify.clone()
            };

            let items: Vec<VerifyItem> = verify_pairs
                .into_iter()
                .map(|p| VerifyItem { source: p.src, destination: p.dst })
                .collect();

            match verify_files(&items, &policy) {
                Ok(r) => {
                    info!(
                        verified = r.files_verified,
                        passed = r.files_passed,
                        failed = r.files_failed,
                        "verify complete"
                    );
                    for m in &r.mismatches {
                        warn!(
                            src = %m.source.display(),
                            dst = %m.destination.display(),
                            detail = %m.detail,
                            "verify mismatch"
                        );
                        if let Some(log) = &log {
                            log.other_failure(&m.source, Some(&m.destination));
                        }
                    }
                    Some(r)
                }
                Err(e) => {
                    error!(error = %e, "verify pass failed");
                    if let Some(log) = &log {
                        for item in &items {
                            log.other_failure(&item.source, Some(&item.destination));
                        }
                    }
                    progress.files_failed.fetch_add(items.len() as u64, Ordering::Relaxed);
                    None
                }
            }
        } else {
            None
        };

        // /M with verification: delete only sources whose copy checked out.
        if move_files
            && let Some(verify) = &verify_result {
                let bad: HashSet<&PathBuf> = verify.mismatches.iter().map(|m| &m.source).collect();
                for (src, copied) in moved_candidates.iter().filter(|(src, _)| !bad.contains(src)) {
                    if stamp(src) != *copied {
                        warn!(path = %src.display(), "move: source changed after copy; keeping it");
                        if let Some(log) = &log {
                            log.other_failure(src, None);
                        }
                        progress.files_failed.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    if let Err(e) = std::fs::remove_file(src) {
                        warn!(path = %src.display(), error = %e, "move: failed to delete source file");
                        if let Some(log) = &log {
                            log.other_failure(src, None);
                        }
                        // The move is incomplete, so the job did not succeed.
                        progress.files_failed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    }
                }
            }

        let result = EngineResult {
            files_copied: progress.files_copied.load(std::sync::atomic::Ordering::SeqCst),
            files_skipped: progress.files_skipped.load(std::sync::atomic::Ordering::SeqCst),
            files_failed: progress.files_failed.load(std::sync::atomic::Ordering::SeqCst),
            bytes_copied: progress.bytes_copied.load(std::sync::atomic::Ordering::SeqCst),
            verify: verify_result,
            files_purged: purged.purged,
            purge_refused: purged.refused,
            cancelled: self.control.is_cancelled(),
        };

        if let Some(log) = &log {
            let seen = routed.map(|(_, _, seen)| seen).unwrap_or_default();
            log.summary(&Totals {
                copied: result.files_copied,
                skipped: result.files_skipped,
                failed: result.files_failed,
                purged: result.files_purged,
                bytes: result.bytes_copied,
                purged_bytes: purged.bytes,
                ..seen
            });
        }

        info!(
            files_copied = result.files_copied,
            files_purged = result.files_purged,
            bytes_copied = result.bytes_copied,
            files_failed = result.files_failed,
            "job complete"
        );

        Ok(result)
    }
}

/// A pipe, socket or device: something a copy must not open.
fn is_special(entry: &WalkEntry) -> bool {
    !entry.is_dir
        && !entry.is_symlink
        && std::fs::metadata(&entry.path).is_ok_and(|m| !m.is_file() && !m.is_dir())
}

/// Whether nothing is at `path`.
fn is_absent(path: &Path) -> bool {
    path.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// A file that was copied and still needs verifying or deleting.
struct CopiedPair {
    src: PathBuf,
    dst: PathBuf,
    /// Nothing was at `dst` before this job copied to it.
    created: bool,
    stamp: Option<(u64, std::time::SystemTime)>,
}

/// Add a history row for a file that never reaches a copy worker.
fn record(progress: &JobProgress, path: &Path, size: u64, outcome: CopyOutcome) {
    let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
    progress.push_completed(name, size, outcome, None, None);
}

/// Map a source path to the corresponding destination path.
fn map_to_destination(src: &Path, config: &JobConfig) -> PathBuf {
    if config.copy_mode.consolidate || config.sources.len() == 1 {
        // Strip whichever source prefix matches this entry, then place at dst root.
        for source in &config.sources {
            if let Ok(relative) = src.strip_prefix(source) {
                return config.destination.join(relative);
            }
        }
        // Fallback: file directly at dst root.
        config.destination.join(src.file_name().unwrap_or_default())
    } else {
        // Multiple sources without /C: mirror each under a per-source subdir.
        for source in &config.sources {
            if let Ok(relative) = src.strip_prefix(source) {
                let source_name = source
                    .file_name()
                    .unwrap_or_else(|| std::ffi::OsStr::new("unknown"));
                return config.destination.join(source_name).join(relative);
            }
        }
        // Fallback: put at destination root.
        config.destination.join(src.file_name().unwrap_or_default())
    }
}

/// How many files are copied at once. /SZ allows only one.
fn copy_workers(concurrency: &ConcurrencyPolicy) -> usize {
    if concurrency.serialize_disk_access {
        1
    } else {
        concurrency.directory_copy_threads.max(1) as usize
    }
}

/// The per-file options a job copies with.
pub fn copy_options(config: &JobConfig) -> CopyOptions {
    CopyOptions {
        copy_attributes: config.metadata.copy_attributes,
        copy_timestamps: config.metadata.copy_timestamps,
        no_cache: config.concurrency.no_system_cache,
        force_overwrite_readonly: config.compare.force_overwrite_readonly,
        attribute_mutation: config.metadata.attribute_mutation.clone(),
        block_size: config.concurrency.file_copy_block_size,
        progress_counter: None, // set per-item in the worker loop
        on_block: None,
        control: None, // set per-item in the worker loop
        set_date: config.metadata.set_date,
        security: config
            .metadata
            .copy_security
            .then(|| config.metadata.security_fields.clone()),
    }
}

/// How copying one file ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attempt {
    Copied,
    /// The copy failed and has been counted, even if the job is now cancelled.
    Failed,
    /// Cancel stopped the copy: it neither failed nor finished.
    Interrupted,
    DryRun,
}

/// Copy a single work item with retry logic.
///
/// If a non-transient I/O error carries an OS code listed in
/// `fatal_error_codes`, the `cancelled` flag is set so all workers stop.
#[allow(clippy::too_many_arguments)]
fn copy_with_retry(
    worker_id: usize,
    item: &WorkItem,
    adapter: &dyn FilesystemAdapter,
    opts: &CopyOptions,
    progress: &JobProgress,
    dry_run: bool,
    retry_count: u32,
    retry_interval_secs: u32,
    control: &JobControl,
    fatal_error_codes: &[i32],
) -> Attempt {
    use std::sync::atomic::Ordering;

    if dry_run {
        info!(worker_id, src = %item.src.display(), dst = %item.dst.display(), "dry-run: would copy");
        progress.files_skipped.fetch_add(1, Ordering::Relaxed);
        return Attempt::DryRun;
    }

    let mut attempts = 0u32;
    loop {
        // A panic in one copy fails that file; the worker keeps going.
        let copied = panic::catch_unwind(AssertUnwindSafe(|| {
            adapter.copy_file(&item.src, &item.dst, opts)
        }))
        .unwrap_or_else(|_| {
            let panicked = std::io::Error::other("the copy panicked");
            Err(FsError::io(item.src.display(), panicked))
        });
        match copied {
            Ok(bytes) => {
                // If a progress_counter was set, the adapter already stored
                // the total in item.bytes_written via the counter.  Only add
                // to the job-level bytes_copied (not to item.bytes_written).
                if opts.progress_counter.is_none() {
                    item.bytes_written.fetch_add(bytes, Ordering::Relaxed);
                }
                progress.files_copied.fetch_add(1, Ordering::Relaxed);
                progress.bytes_copied.fetch_add(bytes, Ordering::Relaxed);
                return Attempt::Copied;
            }
            Err(FsError::Cancelled) => return Attempt::Interrupted,
            Err(e) if e.is_transient() && attempts < retry_count => {
                attempts += 1;
                warn!(
                    worker_id,
                    attempt = attempts,
                    src = %item.src.display(),
                    error = %e,
                    "transient error; retrying"
                );
                if !control.sleep(Duration::from_secs(retry_interval_secs as u64)) {
                    error!(worker_id, src = %item.src.display(), error = %e,
                           "copy failed; cancelled before the retry");
                    progress.files_failed.fetch_add(1, Ordering::Relaxed);
                    return Attempt::Failed;
                }
            }
            Err(e) => {
                error!(
                    worker_id,
                    src = %item.src.display(),
                    error = %e,
                    "copy failed"
                );
                // Check if this OS error code should abort the whole job.
                if let Some(code) = e.os_error_code()
                    && fatal_error_codes.contains(&code) {
                        warn!(
                            worker_id,
                            code,
                            "fatal error code encountered — cancelling job"
                        );
                        control.cancel();
                    }
                progress.files_failed.fetch_add(1, Ordering::Relaxed);
                return Attempt::Failed;
            }
        }
    }
}

/// Block until all source paths are accessible on the filesystem.
fn wait_for_sources(sources: &[PathBuf], control: &JobControl) -> Result<()> {
    for source in sources {
        let mut attempts = 0usize;
        while !source.exists() {
            if attempts == 0 {
                info!(path = %source.display(), "waiting for source to become available");
            }
            if !control.sleep(Duration::from_secs(5)) {
                return Ok(());
            }
            attempts += 1;
            if attempts > 360 {
                // 30 minutes
                anyhow::bail!("source still unavailable after 30 minutes: {}", source.display());
            }
        }
    }
    Ok(())
}

/// Run a pre-copy hook. Non-zero exit code aborts the job.
fn run_hook(executable: &str, args: &[String], _config: &JobConfig) -> Result<()> {
    let status = std::process::Command::new(executable)
        .args(args)
        .status()
        .with_context(|| format!("failed to spawn pre-copy hook: {executable}"))?;

    if !status.success() {
        anyhow::bail!(
            "pre-copy hook exited with code {:?}; aborting job",
            status.code()
        );
    }
    Ok(())
}

/// Substitute `%SRC`, `%DST`, `%DATE`, `%TIME`, and `%SIZE` tokens in a
/// hook command's executable and argument strings.
///
/// Each argument is processed independently — substitution is never applied to
/// a shell command string — so that paths containing metacharacters (e.g.
/// `C:\src & del C:\Windows`) cannot perform shell injection.
///
/// `%SIZE` is always `0` for pre-copy hooks (no bytes have been transferred
/// yet). Post-copy hooks may pass the actual byte count.
pub fn substitute_hook_tokens(
    executable: &str,
    args: &[String],
    src: &str,
    dst: &str,
    size_bytes: u64,
) -> (String, Vec<String>) {
    let size_str = size_bytes.to_string();
    let subst = |s: &str| -> String {
        s.replace("%SRC",  src)
         .replace("%DST",  dst)
         .replace("%SIZE", &size_str)
    };
    let exe_out  = subst(executable);
    let args_out = args.iter().map(|a| subst(a)).collect();
    (exe_out, args_out)
}

#[cfg(test)]
mod tests {
    use super::{copy_workers, is_absent, substitute_hook_tokens};
    use videscopy_domain::ConcurrencyPolicy;

    #[test]
    fn serialized_disk_access_copies_one_file_at_a_time() {
        let mut policy = ConcurrencyPolicy { directory_copy_threads: 8, ..Default::default() };
        assert_eq!(copy_workers(&policy), 8);
        policy.serialize_disk_access = true;
        assert_eq!(copy_workers(&policy), 1);
    }

    #[test]
    fn only_not_found_means_nothing_is_there() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("file");
        std::fs::write(&file, "x").unwrap();
        assert!(is_absent(&tmp.path().join("missing")));
        assert!(!is_absent(&file));
        // A path the system cannot look up: the answer is unknown, not "no".
        #[cfg(unix)]
        assert!(!is_absent(&file.join("child")));
        #[cfg(windows)]
        assert!(!is_absent(&tmp.path().join("a?b")));
    }

    /// Fails with a transient error and cancels, as if during the retry wait.
    struct FailsThenCancels(std::sync::Arc<super::JobControl>);

    impl super::FilesystemAdapter for FailsThenCancels {
        fn copy_file(
            &self,
            src: &std::path::Path,
            _: &std::path::Path,
            _: &super::CopyOptions,
        ) -> Result<u64, super::FsError> {
            self.0.cancel();
            let busy = std::io::Error::from(std::io::ErrorKind::Interrupted);
            Err(super::FsError::io(src.display(), busy))
        }
        fn delete_file(&self, _: &std::path::Path) -> Result<(), super::FsError> {
            unreachable!()
        }
        fn create_dir_all(&self, _: &std::path::Path) -> Result<(), super::FsError> {
            unreachable!()
        }
        fn walk(
            &self,
            _: &std::path::Path,
            _: crossbeam_channel::Sender<videscopy_fs_adapter::WalkEntry>,
            _: &dyn Fn(&videscopy_fs_adapter::WalkEntry) -> bool,
        ) -> Result<Vec<std::path::PathBuf>, super::FsError> {
            unreachable!()
        }
    }

    #[test]
    fn a_copy_that_failed_before_the_cancel_counts_as_failed() {
        let control = std::sync::Arc::new(super::JobControl::default());
        let progress = super::JobProgress::default();
        let item = super::WorkItem::new("src".into(), "dst".into(), 1, 0, 0);

        let attempt = super::copy_with_retry(
            0,
            &item,
            &FailsThenCancels(control.clone()),
            &super::CopyOptions::default(),
            &progress,
            false,
            3,
            60,
            &control,
            &[],
        );

        assert_eq!(attempt, super::Attempt::Failed);
        assert_eq!(progress.files_failed.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    // ── Phase 8 (#8.13) — Pre-command token substitution ──────────────────────

    #[test]
    fn hook_tokens_substituted_per_argument() {
        // Template: executable="prep.cmd", args=["%SRC", "%DST", "%SIZE"]
        // Pre-copy invocation: size_bytes=0 (%SIZE is always 0 before copy starts).
        let (exe, args) = substitute_hook_tokens(
            "prep.cmd",
            &["%SRC".to_string(), "%DST".to_string(), "%SIZE".to_string()],
            r"C:\src",
            r"D:\dst",
            0,
        );
        assert_eq!(exe, "prep.cmd");
        assert_eq!(args, vec![r"C:\src", r"D:\dst", "0"]);
    }

    #[test]
    fn hook_tokens_size_reflects_post_copy_bytes() {
        let (_, args) = substitute_hook_tokens(
            "notify.exe",
            &["%SIZE".to_string()],
            r"C:\src",
            r"D:\dst",
            1_048_576,
        );
        assert_eq!(args, vec!["1048576"]);
    }

    #[test]
    fn hook_tokens_path_with_metacharacters_not_injected() {
        // A path like "C:\src & del C:\Windows" must be passed verbatim as one
        // argument, not interpreted by a shell.
        let evil_src = r"C:\src & del C:\Windows";
        let (_, args) = substitute_hook_tokens(
            "run.exe",
            &["%SRC".to_string()],
            evil_src,
            r"D:\dst",
            0,
        );
        // The substituted value is the raw path — no shell expansion.
        assert_eq!(args, vec![evil_src]);
    }
}
