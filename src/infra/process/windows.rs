use std::collections::HashMap;
use std::ffi::c_void;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::sync::{Arc, Mutex as StdMutex, OnceLock};

use super::ProcessSignal;

const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: u32 = 9;
const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
const PROCESS_TERMINATE: u32 = 0x0001;

#[repr(C)]
struct JobObjectBasicLimitInformation {
    per_process_user_time_limit: i64,
    per_job_user_time_limit: i64,
    limit_flags: u32,
    minimum_working_set_size: usize,
    maximum_working_set_size: usize,
    active_process_limit: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
}

#[repr(C)]
struct IoCounters {
    read_operation_count: u64,
    write_operation_count: u64,
    other_operation_count: u64,
    read_transfer_count: u64,
    write_transfer_count: u64,
    other_transfer_count: u64,
}

#[repr(C)]
struct JobObjectExtendedLimitInformation {
    basic_limit_information: JobObjectBasicLimitInformation,
    io_info: IoCounters,
    process_memory_limit: usize,
    job_memory_limit: usize,
    peak_process_memory_used: usize,
    peak_job_memory_used: usize,
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateJobObjectW(attributes: *mut c_void, name: *const u16) -> *mut c_void;
    fn SetInformationJobObject(job: *mut c_void, class: u32, info: *const c_void, len: u32) -> i32;
    fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
    fn TerminateJobObject(job: *mut c_void, exit_code: u32) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
    fn GetCurrentProcess() -> *mut c_void;
    fn DuplicateHandle(
        source_process: *mut c_void,
        source_handle: *mut c_void,
        target_process: *mut c_void,
        target_handle: *mut *mut c_void,
        desired_access: u32,
        inherit_handle: i32,
        options: u32,
    ) -> i32;
    fn TerminateProcess(process: *mut c_void, exit_code: u32) -> i32;
}

pub(super) struct OwnedJobHandle(*mut c_void);

unsafe impl Send for OwnedJobHandle {}
unsafe impl Sync for OwnedJobHandle {}

impl Drop for OwnedJobHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

pub(super) enum ActiveWinTarget {
    Job(OwnedJobHandle),
    Process(OwnedHandle),
}

pub(super) type OwnedJobRef = Arc<ActiveWinTarget>;

static ACTIVE_WIN_JOBS: OnceLock<StdMutex<HashMap<i32, OwnedJobRef>>> = OnceLock::new();

fn active_jobs() -> &'static StdMutex<HashMap<i32, OwnedJobRef>> {
    ACTIVE_WIN_JOBS.get_or_init(|| StdMutex::new(HashMap::new()))
}

pub(super) fn configure_std_command(cmd: &mut std::process::Command) {
    cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
}

pub(super) fn configure_tokio_command(cmd: &mut tokio::process::Command) {
    cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
}

fn try_create_and_assign_job(process_handle: *mut c_void) -> Option<OwnedJobHandle> {
    let job_raw = unsafe { CreateJobObjectW(std::ptr::null_mut(), std::ptr::null()) };
    if job_raw.is_null() {
        return None;
    }
    let job = OwnedJobHandle(job_raw);
    let info = JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation {
            per_process_user_time_limit: 0,
            per_job_user_time_limit: 0,
            limit_flags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            minimum_working_set_size: 0,
            maximum_working_set_size: 0,
            active_process_limit: 0,
            affinity: 0,
            priority_class: 0,
            scheduling_class: 0,
        },
        io_info: IoCounters {
            read_operation_count: 0,
            write_operation_count: 0,
            other_operation_count: 0,
            read_transfer_count: 0,
            write_transfer_count: 0,
            other_transfer_count: 0,
        },
        process_memory_limit: 0,
        job_memory_limit: 0,
        peak_process_memory_used: 0,
        peak_job_memory_used: 0,
    };
    let configured = unsafe {
        SetInformationJobObject(
            job.0,
            JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
            std::ptr::addr_of!(info).cast::<c_void>(),
            std::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
        )
    };
    if configured == 0 {
        return None;
    }
    let assigned = unsafe { AssignProcessToJobObject(job.0, process_handle) };
    if assigned == 0 {
        return None;
    }
    Some(job)
}

fn duplicate_terminate_handle(process_handle: *mut c_void) -> Option<OwnedHandle> {
    let mut dup: *mut c_void = std::ptr::null_mut();
    unsafe {
        let current = GetCurrentProcess();
        let ok = DuplicateHandle(
            current,
            process_handle,
            current,
            &mut dup,
            PROCESS_TERMINATE,
            0,
            0,
        );
        if ok == 0 || dup.is_null() {
            None
        } else {
            Some(OwnedHandle::from_raw_handle(dup))
        }
    }
}

fn attach_process_target(pid: u32, process_handle: *mut c_void) {
    let pgid = pid as i32;
    if pgid <= 0 || process_handle.is_null() {
        return;
    }
    let target = if let Some(job) = try_create_and_assign_job(process_handle) {
        ActiveWinTarget::Job(job)
    } else if let Some(handle) = duplicate_terminate_handle(process_handle) {
        ActiveWinTarget::Process(handle)
    } else {
        return;
    };
    if let Ok(mut map) = active_jobs().lock() {
        map.insert(pgid, Arc::new(target));
    }
}

pub(super) fn attach_std_child(child: &std::process::Child) {
    attach_process_target(child.id(), child.as_raw_handle());
}

pub(super) fn attach_tokio_child(child: &tokio::process::Child) {
    if let (Some(pid), Some(handle)) = (child.id(), child.raw_handle()) {
        attach_process_target(pid, handle);
    }
}

pub(super) fn has_tracked_target(pgid: i32) -> bool {
    if pgid <= 0 {
        return false;
    }
    active_jobs()
        .lock()
        .is_ok_and(|map| map.contains_key(&pgid))
}

pub(super) fn signal_group(pgid: i32, _sig: ProcessSignal) {
    if pgid <= 0 {
        return;
    }
    let target = active_jobs()
        .lock()
        .ok()
        .and_then(|map| map.get(&pgid).cloned());
    if let Some(target) = target {
        unsafe {
            match target.as_ref() {
                ActiveWinTarget::Job(job) => {
                    TerminateJobObject(job.0, 1);
                }
                ActiveWinTarget::Process(handle) => {
                    TerminateProcess(handle.as_raw_handle(), 1);
                }
            }
        }
    }
}

pub(super) fn take_job_for_release(pgid: i32) -> Option<OwnedJobRef> {
    if pgid <= 0 {
        return None;
    }
    active_jobs()
        .lock()
        .ok()
        .and_then(|mut map| map.remove(&pgid))
}
