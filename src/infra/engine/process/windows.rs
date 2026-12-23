use std::collections::HashMap;
use std::ffi::c_void;
use std::os::windows::io::AsRawHandle;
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
    fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> *mut c_void;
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

pub(super) type OwnedJobRef = Arc<OwnedJobHandle>;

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

fn create_and_assign_job(pid: u32, process_handle: *mut c_void) {
    let pgid = pid as i32;
    if pgid <= 0 || process_handle.is_null() {
        return;
    }
    let job_raw = unsafe { CreateJobObjectW(std::ptr::null_mut(), std::ptr::null()) };
    if job_raw.is_null() {
        return;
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
        return;
    }
    let assigned = unsafe { AssignProcessToJobObject(job.0, process_handle) };
    if assigned == 0 {
        return;
    }
    if let Ok(mut map) = active_jobs().lock() {
        map.insert(pgid, Arc::new(job));
    }
}

pub(super) fn attach_std_child(child: &std::process::Child) {
    create_and_assign_job(child.id(), child.as_raw_handle());
}

pub(super) fn attach_tokio_child(child: &tokio::process::Child) {
    if let (Some(pid), Some(handle)) = (child.id(), child.raw_handle()) {
        create_and_assign_job(pid, handle);
    }
}

pub(super) fn signal_group(pgid: i32, _sig: ProcessSignal) {
    if pgid <= 0 {
        return;
    }
    let job = active_jobs()
        .lock()
        .ok()
        .and_then(|map| map.get(&pgid).cloned());
    if let Some(job) = job {
        unsafe {
            TerminateJobObject(job.0, 1);
        }
        return;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, pgid as u32);
        if !handle.is_null() {
            TerminateProcess(handle, 1);
            CloseHandle(handle);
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
