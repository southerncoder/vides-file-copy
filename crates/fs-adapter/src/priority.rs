//! /PP: the scheduling priority a job runs at.
//!
//! Windows has one priority class per process. On Linux `setpriority` changes
//! only the calling thread, and threads it then starts inherit the value, so
//! call this from the thread that starts the job. On macOS it changes the whole
//! process, and without privileges a lowered value cannot be raised again, so
//! it lasts for every later job the process runs.

use std::io;

use tracing::debug;
use videscopy_domain::ProcessPriority;

/// Asks for `priority`; `Normal` leaves things as they are.
///
/// Raising priority needs privileges on Unix, and realtime needs them on
/// Windows, which otherwise gives high.
pub fn set_process_priority(priority: &ProcessPriority) -> io::Result<()> {
    request(priority).map_err(|refusal| match refusal {
        Refusal::Os(e) => io::Error::new(e.kind(), format!("priority not changed: {e}")),
        #[cfg(windows)]
        Refusal::Downgraded => io::Error::new(io::ErrorKind::PermissionDenied, DOWNGRADED),
    })
}

/// Whether `priority` can be set, and if not, why. Nothing is left changed,
/// except on macOS if the value cannot be raised again.
pub fn probe_priority(priority: &ProcessPriority) -> Result<(), &'static str> {
    // A thread of its own: on Linux the value dies with it.
    let outcome = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let _restore = PriorityRestore::new();
                request(priority)
            })
            .join()
    });
    match outcome {
        Ok(Ok(())) => Ok(()),
        #[cfg(windows)]
        Ok(Err(Refusal::Downgraded)) => Err(DOWNGRADED),
        Ok(Err(Refusal::Os(e))) if e.kind() == io::ErrorKind::PermissionDenied => {
            Err("not permitted; priority not changed")
        }
        _ => Err("priority not changed"),
    }
}

#[cfg(windows)]
const DOWNGRADED: &str = "needs administrator rights; running at high";

enum Refusal {
    Os(io::Error),
    /// Windows reported success and set a lower class.
    #[cfg(windows)]
    Downgraded,
}

fn request(priority: &ProcessPriority) -> Result<(), Refusal> {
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
        apply(class.0 as i32).map_err(Refusal::Os)?;
        // Without the privilege Windows reports success and gives High.
        if *priority == ProcessPriority::Realtime && current_priority() != class.0 as i32 {
            return Err(Refusal::Downgraded);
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
        .map_err(Refusal::Os)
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
