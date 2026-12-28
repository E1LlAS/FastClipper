//! Windows closes a process's non-inherited handles even after a hard crash.
//! The private job contains only media helpers launched by this instance.
//! Its lifetime is the host process, not that of an individual decoder.
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::Child,
    sync::OnceLock,
};
use windows::Win32::{Foundation::HANDLE, System::JobObjects::*};

fn create() -> windows::core::Result<OwnedHandle> {
    // SAFETY: the unnamed job is non-inheritable. Its only owner is the RAII
    // handle below and the limit structure lives until the call returns.
    unsafe {
        let handle = CreateJobObjectW(None, windows::core::PCWSTR::null())?;
        let job = OwnedHandle::from_raw_handle(handle.0 as _);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast(),
            std::mem::size_of_val(&limits) as u32,
        )?;
        Ok(job)
    }
}

pub(super) fn attach(child: &Child) {
    static JOB: OnceLock<Option<OwnedHandle>> = OnceLock::new();
    let Some(job) = JOB.get_or_init(|| create().ok()) else {
        return;
    };
    // SAFETY: both handles are live and refer to our job and the process just
    // spawned by the caller. A restricted host job may prevent nesting.
    if unsafe {
        AssignProcessToJobObject(
            HANDLE(job.as_raw_handle() as _),
            HANDLE(child.as_raw_handle() as _),
        )
    }
    .is_err()
    {
        static WARNED: std::sync::Once = std::sync::Once::new();
        WARNED.call_once(|| {
            crate::diagnostics::record(format_args!(
                "Windows не приняла программу обработки видео в группу процессов. Используется обычная остановка."
            ))
        });
    }
}
