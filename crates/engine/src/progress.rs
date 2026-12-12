use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// One file currently being copied by a worker (live).
#[derive(Clone)]
pub struct ActiveItem {
    pub src: PathBuf,
    pub dst: PathBuf,
    /// Expected total bytes (from `WorkItem.size`).
    pub total_bytes: u64,
    /// Live byte counter — the same `Arc` the worker's `CopyOptions` holds.
    pub bytes_written: Arc<AtomicU64>,
    /// Which worker thread owns this item.
    pub worker_id: usize,
}

/// The final outcome of a completed file.
#[derive(Clone, PartialEq, Eq)]
pub enum CopyOutcome {
    Copied,
    Skipped,
    Failed,
}

/// A brief record of a file that finished (success, skip, or failure).
#[derive(Clone)]
pub struct CompletedItem {
    /// Basename for display (not the full path to keep allocations small).
    pub name: String,
    pub total_bytes: u64,
    pub outcome: CopyOutcome,
    /// Monotonically increasing sequence number — lets the frontend fetch only
    /// items it hasn't seen yet.
    pub seq: u64,
    /// Full source path — populated only for failed items so the frontend
    /// can offer a per-row retry button without storing paths for every row.
    pub src_path: Option<String>,
    /// Full destination path — populated only for failed items.
    pub dst_path: Option<String>,
}

/// Shared progress counters for a running job.
#[derive(Debug)]
pub struct JobProgress {
    pub files_found: AtomicU64,
    pub files_copied: AtomicU64,
    pub files_skipped: AtomicU64,
    pub files_failed: AtomicU64,
    pub bytes_copied: AtomicU64,
    /// Total files discovered during the preprocess (planning) stage.
    /// Zero when preprocess was not used.
    pub files_planned: AtomicU64,
    /// Total bytes discovered during the preprocess (planning) stage.
    /// Zero when preprocess was not used.
    pub bytes_planned: AtomicU64,
    /// Set to `true` while the job is paused.
    pub is_paused: AtomicBool,
    /// Files currently being copied (one entry per active worker).
    /// Protected by a Mutex; held only for microseconds.
    pub active_queue: Mutex<Vec<ActiveItem>>,
    /// Ring buffer of the last `MAX_HISTORY` completed items.
    pub completed_history: Mutex<VecDeque<CompletedItem>>,
    /// Monotonically increasing sequence counter for `CompletedItem.seq`.
    pub completed_seq: AtomicU64,
}

// `Debug` cannot be derived because `ActiveItem` / `CompletedItem` skip it.
impl std::fmt::Debug for ActiveItem { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "ActiveItem({:?})", self.src) } }
impl std::fmt::Debug for CompletedItem { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "CompletedItem({:?})", self.name) } }

const MAX_HISTORY: usize = 500;

impl Default for JobProgress {
    fn default() -> Self {
        Self {
            files_found:       AtomicU64::new(0),
            files_copied:      AtomicU64::new(0),
            files_skipped:     AtomicU64::new(0),
            files_failed:      AtomicU64::new(0),
            bytes_copied:      AtomicU64::new(0),
            files_planned:     AtomicU64::new(0),
            bytes_planned:     AtomicU64::new(0),
            is_paused:         AtomicBool::new(false),
            active_queue:      Mutex::new(Vec::new()),
            completed_history: Mutex::new(VecDeque::new()),
            // Start at 1 so that seq=0 is a sentinel meaning "no items seen yet".
            // completed_since(0, …) therefore returns all items in the ring.
            completed_seq:     AtomicU64::new(1),
        }
    }
}

impl JobProgress {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn files_found(&self) -> u64 {
        self.files_found.load(Ordering::Relaxed)
    }

    pub fn files_copied(&self) -> u64 {
        self.files_copied.load(Ordering::Relaxed)
    }

    pub fn bytes_copied(&self) -> u64 {
        self.bytes_copied.load(Ordering::Relaxed)
    }

    pub fn files_planned(&self) -> u64 {
        self.files_planned.load(Ordering::Relaxed)
    }

    pub fn bytes_planned(&self) -> u64 {
        self.bytes_planned.load(Ordering::Relaxed)
    }

    pub fn paused(&self) -> bool {
        self.is_paused.load(Ordering::Relaxed)
    }

    /// Snapshot of currently active files (cloned, so the lock is not held
    /// during serialisation).
    pub fn active_items(&self) -> Vec<ActiveItem> {
        self.active_queue.lock().unwrap().clone()
    }

    /// Push a file as "now active" for a given worker.
    pub fn push_active(&self, item: ActiveItem) {
        self.active_queue.lock().unwrap().push(item);
    }

    /// Remove the active entry for `worker_id` + `src` pair.
    pub fn pop_active(&self, worker_id: usize, src: &PathBuf) {
        self.active_queue
            .lock()
            .unwrap()
            .retain(|a| !(a.worker_id == worker_id && &a.src == src));
    }

    /// Record a completed file in the history ring.
    ///
    /// `src_path` and `dst_path` should be `Some(…)` only for `Failed` items so
    /// the frontend retry button knows which file to re-copy.
    pub fn push_completed(
        &self,
        name: String,
        total_bytes: u64,
        outcome: CopyOutcome,
        src_path: Option<String>,
        dst_path: Option<String>,
    ) {
        let seq = self.completed_seq.fetch_add(1, Ordering::Relaxed);
        let entry = CompletedItem { name, total_bytes, outcome, seq, src_path, dst_path };
        let mut ring = self.completed_history.lock().unwrap();
        if ring.len() >= MAX_HISTORY {
            ring.pop_front();
        }
        ring.push_back(entry);
    }

    /// Return completed items with `seq > since_seq`, up to `limit`.
    pub fn completed_since(&self, since_seq: u64, limit: usize) -> Vec<CompletedItem> {
        self.completed_history
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.seq > since_seq)
            .take(limit)
            .cloned()
            .collect()
    }
}

/// Per-worker progress snapshot (for live queue display).
#[derive(Debug, Clone)]
pub struct WorkerProgress {
    pub worker_id: usize,
    pub current_file: Option<String>,
    pub bytes_written: u64,
    pub total_bytes: u64,
}
