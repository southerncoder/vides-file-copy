//! /PP: the scheduling priority a job runs at.
//!
//! Windows has one priority class per process. On Linux `setpriority` changes
//! only the calling thread, and threads it then starts inherit the value, so
//! call this from the thread that starts the job.

use std::io;

use tracing::debug;
use videscopy_domain::ProcessPriority;

/// Asks for `priority`; `Normal` leaves things as they are.
///
/// Raising priority needs privileges on Unix.
pub fn set_process_priority(priority: &ProcessPriority) -> io::Result<()> {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading as threading;

        let class = match priority {
            ProcessPriority::Idle => threading::IDLE_PRIORITY_CLASS,
            ProcessPriority::BelowNormal => threading::BELOW_NORMAL_PRIORITY_CLASS,
            ProcessPriority::Normal => return Ok(()),
            ProcessPriority::AboveNormal => threading::ABOVE_NORMAL_PRIORITY_CLASS,
            ProcessPriority::High => threading::HIGH_PRIORITY_CLASS,
            ProcessPriority::Realtime => threading::REALTIME_PRIORITY_CLASS,
        };
        apply(class.0 as i32)?;
        // Without the privilege Windows reports success and gives High.
        if *priority == ProcessPriority::Realtime && current_priority() != class.0 as i32 {
            tracing::warn!("realtime priority needs administrator rights; running at high");
        }
        Ok(())
    }
    #[cfg(unix)]
    {
        apply(match priority {
            ProcessPriority::Idle => 19,
            ProcessPriority::BelowNormal => 10,
            ProcessPriority::Normal => return Ok(()),
            ProcessPriority::AboveNormal => -5,
            ProcessPriority::High => -10,
            ProcessPriority::Realtime => -20,
        })
    }
}

/// The priority class on Windows, the nice value elsewhere.
pub fn current_priority() -> i32 {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{GetCurrentProcess, GetPriorityClass};
        // SAFETY: the pseudo-handle of the current process is always valid.
        unsafe { GetPriorityClass(GetCurrentProcess()) as i32 }
    }
    #[cfg(unix)]
    {
        // SAFETY: getpriority takes no pointers. It cannot fail for the
        // caller itself, so -1 is a nice value here.
        unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) }
    }
}

/// Sets a value in the terms of `current_priority`.
fn apply(value: i32) -> io::Result<()> {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{
            GetCurrentProcess, PROCESS_CREATION_FLAGS, SetPriorityClass,
        };
        // SAFETY: the pseudo-handle of the current process is always valid.
        unsafe { SetPriorityClass(GetCurrentProcess(), PROCESS_CREATION_FLAGS(value as u32)) }
            .map_err(io::Error::other)
    }
    #[cfg(unix)]
    {
        // SAFETY: setpriority takes no pointers.
        match unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, value) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

/// Puts the priority back when dropped, for a process that outlives its job.
///
/// Unix may refuse to raise it again without privileges. On Linux that does not
/// outlast the job's thread.
pub struct PriorityRestore(i32);

impl PriorityRestore {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self(current_priority())
    }
}

impl Drop for PriorityRestore {
    fn drop(&mut self) {
        if current_priority() != self.0
            && let Err(e) = apply(self.0)
        {
            debug!("priority not restored: {e}");
        }
    }
}
