//! Cancel and pause for a running job, shared with every loop that must react.

use std::sync::{Condvar, Mutex};
use std::time::Duration;

#[derive(Debug, Default)]
struct State {
    cancelled: bool,
    paused: bool,
}

#[derive(Debug, Default)]
pub struct JobControl {
    state: Mutex<State>,
    changed: Condvar,
}

impl JobControl {
    fn set(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state.lock().unwrap());
        self.changed.notify_all();
    }

    pub fn cancel(&self) {
        self.set(|s| s.cancelled = true);
    }

    pub fn pause(&self) {
        self.set(|s| s.paused = true);
    }

    pub fn resume(&self) {
        self.set(|s| s.paused = false);
    }

    pub fn is_cancelled(&self) -> bool {
        self.state.lock().unwrap().cancelled
    }

    pub fn is_paused(&self) -> bool {
        self.state.lock().unwrap().paused
    }

    /// Blocks while paused. Returns `false` once cancelled.
    pub fn checkpoint(&self) -> bool {
        let state = self.state.lock().unwrap();
        let state = self.changed.wait_while(state, |s| s.paused && !s.cancelled).unwrap();
        !state.cancelled
    }

    /// Interruptible sleep. Returns `false` once cancelled.
    pub fn sleep(&self, duration: Duration) -> bool {
        let state = self.state.lock().unwrap();
        let (state, _) = self
            .changed
            .wait_timeout_while(state, duration, |s| !s.cancelled)
            .unwrap();
        !state.cancelled
    }
}
