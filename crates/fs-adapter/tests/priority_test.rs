//! /PP. A test binary of its own, so lowering priority slows no other test.

use videscopy_domain::ProcessPriority;
use videscopy_fs_adapter::priority::{current_priority, probe_priority, set_process_priority};

#[cfg(windows)]
fn assert_below_normal() {
    use windows::Win32::System::Threading::{
        BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, GetPriorityClass,
    };
    // SAFETY: the pseudo-handle of the current process is always valid.
    let class = unsafe { GetPriorityClass(GetCurrentProcess()) };
    assert_eq!(class, BELOW_NORMAL_PRIORITY_CLASS.0);
}

#[cfg(unix)]
fn assert_below_normal() {
    // SAFETY: getpriority takes no pointers.
    assert_eq!(unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) }, 10);
}

#[test]
fn below_normal_is_applied_and_normal_leaves_it_alone() {
    let before = current_priority();
    assert_eq!(probe_priority(&ProcessPriority::BelowNormal), Ok(()));
    assert_eq!(current_priority(), before, "a probe leaves nothing behind");
    set_process_priority(&ProcessPriority::BelowNormal).unwrap();
    assert_below_normal();
    set_process_priority(&ProcessPriority::Normal).unwrap();
    assert_below_normal();
}
