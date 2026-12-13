//! videscopy-engine: three-stage copy pipeline.
//!
//! Stage 1 (Search): walks source trees and emits WorkItems to a bounded channel.
//! Stage 2 (Copy):   worker pool drains the channel and copies each file.
//! Stage 3 (Verify): optional post-copy verification pass.
//!
//! Cancellation: set `engine.control().cancel()`; workers exit after the
//! current file completes.
//!
//! Pause/resume: set `pause()` and `resume()` on the same handle.
//! Workers finish their current file then wait until resumed or cancelled.

pub mod compare;
pub mod engine;
pub mod filter;
mod joblog;
mod lock;
mod paths;
pub mod progress;
mod purge;
pub mod work;

pub use engine::{CopyEngine, EngineResult, copy_options, substitute_hook_tokens};
pub use paths::behind_link;
pub use progress::{ActiveItem, CompletedItem, CopyOutcome, JobProgress, WorkerProgress};
pub use work::WorkItem;

