use std::ffi::{OsStr, c_void};
use std::io;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt as _;
use std::sync::Once;

use anyhow::{Context, Result};
use warp_errors::report_error;
use windows::Win32::Foundation::{CloseHandle, ERROR_NO_MORE_FILES, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT,
    JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    JOBOBJECT_BASIC_LIMIT_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicAccountingInformation, JobObjectBasicLimitInformation,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    TerminateJobObject,
};
use windows::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, GetCurrentProcess, GetProcessIdOfThread,
    OpenThread, ResumeThread, THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
};
use windows::core::{BOOL, HRESULT, Owned, PCWSTR};

#[derive(Debug, thiserror::Error)]
pub enum JobObjectError {
    #[error("Failed to create job: {0}")]
    CreateFailed(std::io::Error),

    #[error("Failed to assign process to job: {0}")]
    AssignFailed(std::io::Error),

    #[error("Failed to set info for job: {0}")]
    SetInfoFailed(std::io::Error),

    #[error("Failed to get info for job: {0}")]
    GetInfoFailed(std::io::Error),

    #[error(transparent)]
    Other(anyhow::Error),
}

impl From<win32job::JobError> for JobObjectError {
    fn from(error: win32job::JobError) -> Self {
        match error {
            win32job::JobError::CreateFailed(e) => JobObjectError::CreateFailed(e),
            win32job::JobError::AssignFailed(e) => JobObjectError::AssignFailed(e),
            win32job::JobError::SetInfoFailed(e) => JobObjectError::SetInfoFailed(e),
            win32job::JobError::GetInfoFailed(e) => JobObjectError::GetInfoFailed(e),
            _ => JobObjectError::Other(error.into()),
        }
    }
}

/// We use Job Objects to handle killing child processes when the program is
/// closed. This builder struct is used to configure a Job Object and associate it
/// with processes. Processes associated with a job will be killed when the handle
/// to the job is dropped at the end of the program's lifecycle.
///
/// NOTE: We've encountered issues with assigning some processes to jobs that
/// already contain other processes (i.e. `pwsh.exe`), so we only want to
/// assign a single process to a job.
///
/// For more information on Job Objects, see:
/// https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects
#[derive(Debug, Default)]
pub struct JobObject {
    assign_current_process: bool,
    assign_process: Option<isize>,
    kill_children_on_close: bool,
}

impl JobObject {
    pub fn new() -> Self {
        Self::default()
    }

    /// Assigns the current process to the Job Object. This can be used to ensure
    /// that children of the current process are associated with the job.
    pub fn assign_current_process(mut self) -> Self {
        self.assign_current_process = true;
        self
    }

    /// Assigns a process to the Job Object. This process will be killed when the
    /// current process is closed.
    pub fn assign_process(mut self, process: isize) -> Self {
        self.assign_process = Some(process);
        self
    }

    /// Configures the Job Object so children of the assigned processes are
    /// automatically associated with the job, thus killing them along with
    /// their parents on close.
    pub fn kill_children_on_close(mut self) -> Self {
        self.kill_children_on_close = true;
        self
    }

    fn create_internal(self) -> Result<(), win32job::JobError> {
        let job = win32job::Job::create()?;

        let mut info = job.query_extended_limit_info()?;
        // Mark the job as "kill on job close", so all processes associated with
        // the job are killed when the handle to the job is closed.
        info.limit_kill_on_job_close();
        info.limit_breakaway_ok();
        if !self.kill_children_on_close {
            info.limit_silent_breakaway_ok();
        }
        job.set_extended_limit_info(&info)?;

        if self.assign_current_process {
            job.assign_current_process()?;
        }
        if let Some(process) = self.assign_process {
            job.assign_process(process)?;
        }

        Box::leak(Box::new(job));
        Ok(())
    }

    /// Creates a new Job Object and assigns any specified processes to it. The
    /// handle to the job is leaked to ensure that the job lives for the lifetime
    /// of the program.
    pub fn create(self) -> Result<(), JobObjectError> {
        self.create_internal().map_err(Into::into)
    }
}

pub fn init() {
    if let Err(e) = JobObject::new()
        .kill_children_on_close()
        .assign_current_process()
        .create()
        .context("Failed to create job object for the program")
    {
        report_error!(e);
    }
}

/// Creation flags for a child that should not be killed along with this process: no console
/// window, and `CREATE_BREAKAWAY_FROM_JOB` so the child leaves this process's Job Object.
///
/// Breakaway is only requested when the current job permits it. `CreateProcess` fails with
/// `ERROR_ACCESS_DENIED` when the flag is set inside a job without a breakaway limit, such as the
/// one Task Scheduler places hosted Windows cloud agents in. Children then stay in that job, which
/// is the only option the job allows.
pub(crate) fn default_creation_flags() -> u32 {
    if current_job_permits_breakaway() {
        CREATE_NO_WINDOW.0 | CREATE_BREAKAWAY_FROM_JOB.0
    } else {
        static LOG_ONCE: Once = Once::new();
        LOG_ONCE.call_once(|| {
            log::info!(
                "Current Job Object does not permit breakaway; spawning children without \
                 CREATE_BREAKAWAY_FROM_JOB"
            );
        });
        CREATE_NO_WINDOW.0
    }
}

/// Queried on every spawn rather than cached because the program assigns itself to a new job in
/// [`init`], which can change the answer. Errors fall back to requesting breakaway.
fn current_job_permits_breakaway() -> bool {
    let mut in_job = BOOL::default();
    // SAFETY: `GetCurrentProcess` returns a pseudo-handle that needs no closing, and `in_job` is a
    // valid, writable `BOOL`.
    if unsafe { IsProcessInJob(GetCurrentProcess(), None, &mut in_job) }.is_err() {
        return true;
    }
    if !in_job.as_bool() {
        return true;
    }

    let mut limits = JOBOBJECT_BASIC_LIMIT_INFORMATION::default();
    // SAFETY: a `None` job handle queries the calling process's immediate job, and `limits` is a
    // correctly sized, writable buffer for the requested class.
    let queried = unsafe {
        QueryInformationJobObject(
            None,
            JobObjectBasicLimitInformation,
            &mut limits as *mut JOBOBJECT_BASIC_LIMIT_INFORMATION as *mut c_void,
            size_of::<JOBOBJECT_BASIC_LIMIT_INFORMATION>() as u32,
            None,
        )
    };
    match queried {
        Ok(()) => limits_permit_breakaway(limits.LimitFlags),
        Err(_) => true,
    }
}

fn limits_permit_breakaway(limit_flags: JOB_OBJECT_LIMIT) -> bool {
    let breakaway_limits = JOB_OBJECT_LIMIT_BREAKAWAY_OK.0 | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK.0;
    limit_flags.0 & breakaway_limits != 0
}

/// Exit code the processes in a terminated job report; nonzero so an ended child is never mistaken
/// for a successful one.
const TERMINATED_EXIT_CODE: u32 = 1;

/// A Job Object that holds one spawned process and everything it starts. The job is created with
/// kill-on-close and no breakaway, so the whole tree ends when the job is terminated or when the
/// last handle to it closes, including when this process exits without running destructors.
///
/// Unlike [`JobObject`], the handle is owned and closed on drop, which is what a job scoped to one
/// short-lived child wants. It calls the `windows` crate directly because `win32job::Job` has no
/// way to terminate a job.
#[derive(Debug)]
pub(crate) struct ProcessJob {
    // Kept as an integer so the job can travel with a `Send` future; `HANDLE` wraps a raw pointer.
    handle: isize,
}

impl ProcessJob {
    pub(crate) fn create_for(child: &impl AsRawHandle) -> io::Result<Self> {
        // SAFETY: the child owns the borrowed process handle throughout assignment.
        // On any failure the new job is closed by Drop.
        unsafe {
            let job = Self {
                handle: CreateJobObjectW(None, PCWSTR::null())?.0 as isize,
            };
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job.handle(),
                JobObjectExtendedLimitInformation,
                &limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION as *const c_void,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )?;
            AssignProcessToJobObject(job.handle(), HANDLE(child.as_raw_handle()))?;
            Ok(job)
        }
    }

    pub(crate) fn terminate(&self) -> io::Result<()> {
        // SAFETY: the handle is a live job handle owned by `self`.
        unsafe { TerminateJobObject(self.handle(), TERMINATED_EXIT_CODE) }.map_err(Into::into)
    }

    pub(crate) fn active_processes(&self) -> io::Result<u32> {
        let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: `accounting` is a correctly sized, writable buffer for the requested class.
        unsafe {
            QueryInformationJobObject(
                Some(self.handle()),
                JobObjectBasicAccountingInformation,
                &mut accounting as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION as *mut c_void,
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                None,
            )?;
        }
        Ok(accounting.ActiveProcesses)
    }

    fn handle(&self) -> HANDLE {
        HANDLE(self.handle as *mut c_void)
    }
}

impl Drop for ProcessJob {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by `self` and closed exactly once.
        let _ = unsafe { CloseHandle(self.handle()) };
    }
}

/// async-process exposes the process handle but closes the original thread handle.
/// A freshly suspended child should have exactly one thread. Never resume a thread
/// whose ownership is ambiguous or has changed since the snapshot.
pub(crate) fn resume_suspended_child(child: &async_process::Child) -> io::Result<()> {
    // SAFETY: the snapshot and thread are owned handles, and the child's live
    // process handle prevents its PID from being reused during the identity check.
    unsafe {
        let snapshot = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)?);
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let pid = child.id();
        let mut thread_id = None;
        Thread32First(*snapshot, &mut entry)?;
        loop {
            if entry.th32OwnerProcessID == pid && thread_id.replace(entry.th32ThreadID).is_some() {
                return Err(io::Error::other("Suspended child has multiple threads"));
            }
            entry.dwSize = size_of::<THREADENTRY32>() as u32;
            match Thread32Next(*snapshot, &mut entry) {
                Ok(()) => {}
                Err(error) if error.code() == HRESULT::from_win32(ERROR_NO_MORE_FILES.0) => break,
                Err(error) => return Err(error.into()),
            }
        }
        let id = thread_id.ok_or_else(|| io::Error::other("Suspended child thread missing"))?;
        let thread = Owned::new(OpenThread(
            THREAD_QUERY_LIMITED_INFORMATION | THREAD_SUSPEND_RESUME,
            false,
            id,
        )?);
        if GetProcessIdOfThread(*thread) != pid {
            return Err(io::Error::other("Suspended child thread ownership changed"));
        }
        match ResumeThread(*thread) {
            1 => Ok(()),
            u32::MAX => Err(io::Error::last_os_error()),
            _ => Err(io::Error::other("Unexpected child thread suspend count")),
        }
    }
}

pub trait CommandExt {
    /// Append literal text to the command line without any quoting or escaping.
    ///
    /// This is useful for passing arguments to `cmd.exe /c`, which doesn't follow
    /// `CommandLineToArgvW` escaping rules.
    fn raw_arg<S: AsRef<OsStr>>(&mut self, text_to_append_as_is: S) -> &mut Self;
}

use async_process::windows::CommandExt as _;

impl CommandExt for crate::blocking::Command {
    fn raw_arg<S: AsRef<OsStr>>(&mut self, text_to_append_as_is: S) -> &mut Self {
        self.inner.raw_arg(text_to_append_as_is);
        self
    }
}

impl CommandExt for crate::r#async::Command {
    fn raw_arg<S: AsRef<OsStr>>(&mut self, text_to_append_as_is: S) -> &mut Self {
        self.inner.raw_arg(text_to_append_as_is);
        self
    }
}

#[cfg(test)]
#[path = "windows_tests.rs"]
mod tests;
