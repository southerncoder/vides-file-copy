//! Copying a file's owner, group and access lists.

use std::io;
use std::path::Path;
use std::ptr;

use videscopy_domain::policy::SecurityCopyFields;
use windows::Win32::Foundation::{HLOCAL, LocalFree, WIN32_ERROR};
use windows::Win32::Security::Authorization::{
    GetNamedSecurityInfoW, SE_FILE_OBJECT, SetNamedSecurityInfoW,
};
use windows::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, GetSecurityDescriptorControl,
    OBJECT_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, PSID, SACL_SECURITY_INFORMATION, SE_DACL_PROTECTED,
    UNPROTECTED_DACL_SECURITY_INFORMATION,
};
use windows::core::PCWSTR;

use crate::windows_copy::wide;

fn check(status: WIN32_ERROR) -> io::Result<()> {
    match status.0 {
        0 => Ok(()),
        code => Err(io::Error::from_raw_os_error(code as i32)),
    }
}

pub(crate) fn copy_security(src: &Path, dst: &Path, fields: &SecurityCopyFields) -> io::Result<()> {
    let mut wanted = OBJECT_SECURITY_INFORMATION(0);
    for (chosen, part) in [
        (fields.owner, OWNER_SECURITY_INFORMATION),
        (fields.group, GROUP_SECURITY_INFORMATION),
        (fields.dacl, DACL_SECURITY_INFORMATION),
        (fields.sacl, SACL_SECURITY_INFORMATION),
    ] {
        if chosen {
            wanted |= part;
        }
    }
    let (from, to) = (wide(src)?, wide(dst)?);
    let mut owner = PSID::default();
    let mut group = PSID::default();
    let mut dacl: *mut ACL = ptr::null_mut();
    let mut sacl: *mut ACL = ptr::null_mut();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();

    // SAFETY: the name is null-terminated and every out pointer is valid. On
    // success the returned pointers live inside `descriptor`, freed below.
    check(unsafe {
        GetNamedSecurityInfoW(
            PCWSTR(from.as_ptr()),
            SE_FILE_OBJECT,
            wanted,
            Some(&mut owner),
            Some(&mut group),
            Some(&mut dacl),
            Some(&mut sacl),
            &mut descriptor,
        )
    })?;

    let applied = (|| {
        let mut set = wanted;
        if fields.dacl {
            // Keep "inherits from its folder" the way the source has it.
            let (mut control, mut revision) = (0u16, 0u32);
            // SAFETY: `descriptor` came from the call above.
            unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) }
                .map_err(io::Error::other)?;
            set |= if control & SE_DACL_PROTECTED.0 != 0 {
                PROTECTED_DACL_SECURITY_INFORMATION
            } else {
                UNPROTECTED_DACL_SECURITY_INFORMATION
            };
        }
        // SAFETY: the pointers are valid until `descriptor` is freed.
        check(unsafe {
            SetNamedSecurityInfoW(
                PCWSTR(to.as_ptr()),
                SE_FILE_OBJECT,
                set,
                Some(owner),
                Some(group),
                Some(dacl),
                Some(sacl),
            )
        })
    })();

    // SAFETY: allocated by `GetNamedSecurityInfoW`, not used after this.
    unsafe { LocalFree(Some(HLOCAL(descriptor.0))) };
    applied
}
