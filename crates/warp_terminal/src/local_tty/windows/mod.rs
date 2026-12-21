mod child;
mod conpty_api;
mod environment;
mod pipes;
mod proc_thread_attribute_list;

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{FromRawHandle as _, IntoRawHandle as _};
use std::path::PathBuf;

use anyhow::Context as _;
use child::ChildExitWatcher;
pub use conpty_api::ConptyApi;
use conpty_api::ConptyApiError;
use environment::get_shell_environment_variables;
pub use environment::get_user_and_system_env_variable;
use thiserror::Error;
use warp_errors::{report_error, report_if_error};
use warpui_core::{AppContext, SingletonEntity};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Console::{COORD, HPCON};
use windows::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
    EXTENDED_STARTUPINFO_PRESENT, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW, TerminateProcess, WaitForSingleObject,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

use super::event_loop::{PTY_TOKEN, SIGNALS_TOKEN};
use super::shell::{DirectShellStarter, ShellStarter, WslShellStarter};
use super::spawner::PtyHandle;
use super::{EventedPty, EventedReadWrite, PtyOptions, SizeInfo, mio_channel};
use crate::local_tty::spawner::{PtySpawnInfo, PtySpawner};
use crate::local_tty::windows::proc_thread_attribute_list::ProcThreadAttributeList;
use crate::writeable_pty;

trait ToCoord {
    fn to_coord(&self) -> COORD;
}

impl ToCoord for SizeInfo {
    fn to_coord(&self) -> COORD {
        COORD {
            X: self.columns as i16,
            Y: self.rows as i16,
        }
    }
}

/// A wrapper around [`HANDLE`] that is marked as being safe to share between
/// threads.
#[derive(Clone, Copy)]
struct ShareableHandle(pub HANDLE);

// Mark `ShareableHandle` as being safe to share between threads,
// even though `HANDLE` holds a `*mut c_void`, which isn't inherently
// safe to share.
unsafe impl Send for ShareableHandle {}
unsafe impl Sync for ShareableHandle {}

struct PseudoConsole {
    handle: HPCON,
    api: ConptyApi,
}

impl Drop for PseudoConsole {
    fn drop(&mut self) {
        unsafe { self.api.close(self.handle) };
    }
}

pub(super) struct PtySpawnResult {
    child_exit_watcher: ChildExitWatcher,
    pipe: mio::windows::NamedPipe,
    console: PseudoConsole,
}

pub struct PseudoConsoleChild {
    process_info: PROCESS_INFORMATION,
}

// Mark `ChildExitWatcher` as being safe to share between threads,
// even though `PROCESS_INFORMATION` holds `HANDLE`s, which each hold
// a `*mut c_void`, which isn't inherently safe to share.
unsafe impl Send for PseudoConsoleChild {}
unsafe impl Sync for PseudoConsoleChild {}

impl PseudoConsoleChild {
    /// How long to wait for the root shell process to exit after asking for its termination.
    const TERMINATE_WAIT_MS: u32 = 1_000;

    pub fn id(&self) -> u32 {
        self.process_info.dwProcessId
    }

    pub fn is_terminated(&self) -> bool {
        let wait_event = unsafe { WaitForSingleObject(self.process_info.hProcess, 0) };
        wait_event == WAIT_OBJECT_0
    }

    /// Forcefully terminates the root shell process.
    ///
    /// Descendant processes are intentionally not terminated here: closing the pseudoconsole (see
    /// [`EventedPty::kill`] for [`Pty`]) ends the console session, and the console host terminates
    /// every client process still attached to it. This mirrors Windows Terminal's
    /// `ConptyConnection::Close()`.
    pub fn kill(&mut self) -> anyhow::Result<()> {
        if self.is_terminated() {
            return Ok(());
        }

        if let Err(error) = unsafe { TerminateProcess(self.process_info.hProcess, 1) } {
            if self.is_terminated() {
                return Ok(());
            }
            return Err(anyhow::Error::from(error))
                .with_context(|| format!("Failed to terminate PTY root process {}", self.id()));
        }

        match unsafe { WaitForSingleObject(self.process_info.hProcess, Self::TERMINATE_WAIT_MS) } {
            WAIT_OBJECT_0 => Ok(()),
            WAIT_TIMEOUT => {
                anyhow::bail!(
                    "Timed out waiting for PTY root process {} to exit",
                    self.id()
                )
            }
            wait_result => anyhow::bail!(
                "Unexpected wait result {wait_result:?} while terminating PTY root process {}",
                self.id()
            ),
        }
    }
}

impl Drop for PseudoConsoleChild {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.process_info.hThread);
            let _ = CloseHandle(self.process_info.hProcess);
        }
    }
}

#[derive(Error, Debug)]
pub enum PtySpawnError {
    #[error("Could not create anonymous pipes for PTY input/output: {0:#}")]
    CreateAnonymousPipesFailed(#[source] std::io::Error),
    #[error("Could not create pipe for PTY input/output: {0:#}")]
    CreatePipeFailed(#[source] pipes::CreatePipeError),
    #[error("Could not create a pseudoconsole: {0:#}")]
    CreatePseudoConsoleFailed(#[source] windows::core::Error),
    #[error("Failed to initialize the thread attribute list: {0:#}")]
    InitializeThreadAttributeListFailed(#[source] windows::core::Error),
    #[error("Failed to set psuedoconsole attribute to thread attribute list: {0:#}")]
    SetThreadAttributeListFailed(#[source] windows::core::Error),
    #[error("Failed to encode shell command: {0:#}")]
    CreateShellCommandFailed(#[from] EncodingError),
    #[error("Failed to create shell process {detail}: {error:#}")]
    CreateShellProcessFailed {
        detail: String,
        #[source]
        error: windows::core::Error,
    },
    #[error("Failed to load ConPTY functions: {0:#}")]
    LoadConPtyApiFailed(#[from] ConptyApiError),
    #[error("Failed to add Child Exit watcher: {0:#}")]
    ChildExitWatcherFailed(#[source] windows::core::Error),
    #[error("Failed to write shell command bytes to pty: {0:#}")]
    FailedToWriteCommandBytes(#[source] std::io::Error),
    #[error("Shell starter is not supported on this platform: {0}")]
    UnsupportedShellStarter(String),
}

pub(super) fn spawn(
    options: PtyOptions,
    event_loop_tx: mio_channel::Sender<writeable_pty::Message>,
) -> Result<PtySpawnInfo, PtySpawnError> {
    spawn_with_api(options, event_loop_tx, unsafe { ConptyApi::load() }?)
}

fn spawn_with_api(
    mut options: PtyOptions,
    event_loop_tx: mio_channel::Sender<writeable_pty::Message>,
    conpty_api: ConptyApi,
) -> Result<PtySpawnInfo, PtySpawnError> {
    options.start_dir = options.start_dir.filter(|path| path.is_dir()).or_else(|| {
        std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .filter(|path| path.is_dir())
    });
    let environment_block = get_shell_environment_variables(&options);

    let PtyOptions {
        size,
        shell_starter,
        ..
    } = options;

    let pipes::DuplexPipe { client, server } =
        pipes::create_async_anonymous_pipe().map_err(PtySpawnError::CreatePipeFailed)?;

    // Create the pseudoconsole, giving it the handle to the client side of the pipe.
    let pty_handle = match unsafe { conpty_api.create(size.to_coord(), client, 0) } {
        Ok(pty_handle) => pty_handle,
        Err(err) => return Err(PtySpawnError::CreatePseudoConsoleFailed(err)),
    };

    let console = PseudoConsole {
        handle: pty_handle,
        api: conpty_api,
    };
    let pipe = unsafe { mio::windows::NamedPipe::from_raw_handle(server.into_raw_handle()) };
    let _ = unsafe { console.api.show_hide(pty_handle, true) };

    // Spawn the child process, and tell it to communicate via the pseudoconsole.
    // The default zeros the memory.
    let mut startup_info = STARTUPINFOEXW::default();
    startup_info.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
    startup_info.StartupInfo.dwFlags = STARTF_USESTDHANDLES;

    let mut attrs = unsafe {
        ProcThreadAttributeList::new()
            .map_err(PtySpawnError::InitializeThreadAttributeListFailed)?
    };
    attrs
        .set_pty_connection(pty_handle)
        .map_err(PtySpawnError::SetThreadAttributeListFailed)?;
    startup_info.lpAttributeList = attrs.as_mut_ptr();

    // Create the hosted shell process.
    let shell_command = match &shell_starter {
        ShellStarter::Direct(shell_starter) | ShellStarter::MSYS2(shell_starter) => {
            shell_command(shell_starter)?
        }
        ShellStarter::Wsl(wsl_shell_starter) => wsl_shell_command(wsl_shell_starter)?,
        ShellStarter::DockerSandbox(_) => {
            // Docker sandbox shells are only supported on Unix; they should
            // never reach the Windows PTY spawn path. Surface as an error
            // rather than panicking so a rogue persisted/round-tripped
            // sandbox starter degrades gracefully on Windows.
            report_error!("Docker sandbox shell starter reached the Windows PTY spawn path");
            return Err(PtySpawnError::UnsupportedShellStarter(
                "Docker sandbox shells are not supported on Windows".to_owned(),
            ));
        }
    };
    let mut process_information = PROCESS_INFORMATION::default();

    let start_directory = options
        .start_dir
        .map(|path| HSTRING::from(path.as_os_str()));
    // CreateProcessW may modify its command-line buffer. HSTRING storage is immutable.
    let mut command_line = shell_command.to_vec();
    command_line.push(0);

    unsafe {
        CreateProcessW(
            PCWSTR::null(), /* lpApplicationName */
            Some(PWSTR::from_raw(command_line.as_mut_ptr())),
            None,  /* lpProcessAttributes */
            None,  /* lpThreadAttributes */
            false, /* bInheritHandles */
            PROCESS_CREATION_FLAGS(0)
                | EXTENDED_STARTUPINFO_PRESENT
                | CREATE_UNICODE_ENVIRONMENT
                | CREATE_BREAKAWAY_FROM_JOB,
            Some(environment_block.as_ptr() as *const std::ffi::c_void),
            start_directory
                .as_ref()
                .map(|hstring| PCWSTR::from_raw(hstring.as_ptr()))
                .unwrap_or(PCWSTR::null()),
            &startup_info.StartupInfo as *const STARTUPINFOW,
            &mut process_information,
        )
        .map_err(|error| {
            let detail = shell_starter.shell_detail();
            PtySpawnError::CreateShellProcessFailed { detail, error }
        })?;
    }

    let mut child = PseudoConsoleChild {
        process_info: process_information,
    };
    let _ = unsafe { console.api.release(pty_handle) };
    let child_exit_watcher = match ChildExitWatcher::new(child.process_info.hProcess, event_loop_tx)
    {
        Ok(watcher) => watcher,
        Err(error) => {
            let _ = child.kill();
            return Err(PtySpawnError::ChildExitWatcherFailed(error));
        }
    };
    let result = PtySpawnResult {
        child_exit_watcher,
        pipe,
        console,
    };
    Ok(PtySpawnInfo { result, child })
}
#[derive(Error, Debug)]
pub enum EncodingError {
    #[error("Could not encode argument {arg:?}")]
    InvalidArgumentEncoding { arg: OsString },
    #[error(transparent)]
    Other(#[from] windows::core::Error),
}

fn wsl_shell_command(wsl_shell_starter: &WslShellStarter) -> Result<HSTRING, EncodingError> {
    let mut encoded_shell_command = Vec::<u16>::new();

    log::info!(
        "Starting WSL shell process: {:?}",
        wsl_shell_starter.distribution()
    );
    append_quoted(&WslShellStarter::wsl_command(), &mut encoded_shell_command);
    for arg in wsl_shell_starter.args() {
        encoded_shell_command.push(' ' as u16);
        if arg.encode_wide().any(|c| c == 0) {
            return Err(EncodingError::InvalidArgumentEncoding { arg: arg.clone() });
        }
        append_quoted(arg, &mut encoded_shell_command);
    }
    Ok(HSTRING::from_wide(&encoded_shell_command))
}

/// Constructs the shell command in a Windows-native encoding using 16-bit values.
///
/// Windows expects a single string for its command which includes all arguments, so we need to
/// string them together and escape them appropriately.
fn shell_command(shell_starter: &DirectShellStarter) -> Result<HSTRING, EncodingError> {
    let mut encoded_shell_command = Vec::<u16>::new();

    log::info!(
        "Starting direct shell process: {:?}",
        shell_starter.logical_shell_path()
    );
    if shell_starter
        .logical_shell_path()
        .as_os_str()
        .encode_wide()
        .any(|c| c == 0)
    {
        return Err(EncodingError::InvalidArgumentEncoding {
            arg: shell_starter.logical_shell_path().as_os_str().to_owned(),
        });
    }
    append_quoted(
        shell_starter.logical_shell_path().as_os_str(),
        &mut encoded_shell_command,
    );

    for arg in shell_starter.args() {
        encoded_shell_command.push(' ' as u16);
        if arg.encode_wide().any(|c| c == 0) {
            return Err(EncodingError::InvalidArgumentEncoding { arg: arg.clone() });
        }
        append_quoted(arg, &mut encoded_shell_command);
    }
    Ok(HSTRING::from_wide(&encoded_shell_command))
}

/// Appends an argument and properly quotes it.
///
/// See: https://learn.microsoft.com/en-us/archive/blogs/twistylittlepassagesallalike/everyone-quotes-command-line-arguments-the-wrong-way
fn append_quoted(arg: &OsStr, cmdline: &mut Vec<u16>) {
    if !arg.is_empty()
        && !arg.encode_wide().any(|c| {
            c == ' ' as u16
                || c == '\t' as u16
                || c == '\n' as u16
                || c == '\x0b' as u16
                || c == '\"' as u16
        })
    {
        cmdline.extend(arg.encode_wide());
        return;
    }
    cmdline.push('"' as u16);

    let arg: Vec<_> = arg.encode_wide().collect();
    let mut i = 0;
    while i < arg.len() {
        let mut num_backslashes = 0;
        while i < arg.len() && arg[i] == '\\' as u16 {
            i += 1;
            num_backslashes += 1;
        }

        if i == arg.len() {
            for _ in 0..num_backslashes * 2 {
                cmdline.push('\\' as u16);
            }
            break;
        } else if arg[i] == b'"' as u16 {
            for _ in 0..num_backslashes * 2 + 1 {
                cmdline.push('\\' as u16);
            }
            cmdline.push(arg[i]);
        } else {
            for _ in 0..num_backslashes {
                cmdline.push('\\' as u16);
            }
            cmdline.push(arg[i]);
        }
        i += 1;
    }
    cmdline.push('"' as u16);
}

pub struct Pty {
    child_exit_watcher: ChildExitWatcher,
    handle: Box<dyn PtyHandle>,
    pipe: mio::windows::NamedPipe,
    token: mio::Token,
    console: Option<PseudoConsole>,
}

impl Pty {
    pub fn new(
        options: PtyOptions,
        hooks: &dyn super::spawner::PtySpawnHooks,
        event_loop_tx: mio_channel::Sender<writeable_pty::Message>,
        ctx: &mut AppContext,
    ) -> anyhow::Result<Self> {
        let size = options.size;
        PtySpawner::handle(ctx)
            .update(ctx, |pty_spawner, ctx| {
                pty_spawner.spawn_pty(options, hooks, event_loop_tx, ctx)
            })
            .map(|(result, handle)| Self::attach(result, handle, &size))
    }

    fn attach(result: PtySpawnResult, handle: Box<dyn PtyHandle>, size: &SizeInfo) -> Self {
        let mut pty = Self {
            child_exit_watcher: result.child_exit_watcher,
            handle,
            pipe: result.pipe,
            token: PTY_TOKEN,
            console: Some(result.console),
        };
        pty.on_resize(size);
        pty
    }

    pub fn get_pid(&self) -> u32 {
        self.handle.pid()
    }

    /// Closes the pseudoconsole and disconnects from the console host.
    ///
    /// Closing the pseudoconsole ends the console session: the console host terminates every client
    /// process still attached to it. Idempotent so that it can run in both [`EventedPty::kill`] and
    /// `Drop`.
    fn close_pseudoconsole(&mut self) {
        let Some(console) = self.console.take() else {
            return;
        };
        // The event loop has already stopped reading. Disconnect before closing the console
        // so the host cannot deadlock on a full output buffer during panel shutdown.
        let _ = self.pipe.disconnect();
        drop(console);
    }
}

impl EventedReadWrite for Pty {
    type Reader = mio::windows::NamedPipe;
    type Writer = mio::windows::NamedPipe;

    fn register(&mut self, poll: &mio::Poll, interest: mio::Interest) -> std::io::Result<()> {
        poll.registry()
            .register(&mut self.pipe, self.token, interest)?;
        poll.registry().register(
            &mut self.child_exit_watcher,
            SIGNALS_TOKEN,
            mio::Interest::READABLE,
        )
    }

    fn reregister(&mut self, poll: &mio::Poll, interest: mio::Interest) -> std::io::Result<()> {
        poll.registry()
            .reregister(&mut self.pipe, self.token, interest)?;
        poll.registry().reregister(
            &mut self.child_exit_watcher,
            SIGNALS_TOKEN,
            mio::Interest::READABLE,
        )
    }

    fn deregister(&mut self, poll: &mio::Poll) -> std::io::Result<()> {
        poll.registry().deregister(&mut self.pipe)?;
        poll.registry().deregister(&mut self.child_exit_watcher)
    }

    fn reader(&mut self) -> &mut Self::Reader {
        &mut self.pipe
    }

    fn read_token(&self) -> mio::Token {
        self.token
    }

    fn writer(&mut self) -> &mut Self::Writer {
        &mut self.pipe
    }

    fn write_token(&self) -> mio::Token {
        self.token
    }
}

impl EventedPty for Pty {
    fn child_event_token(&self) -> mio::Token {
        SIGNALS_TOKEN
    }

    fn next_child_event(&mut self) -> Option<super::ChildEvent> {
        None
    }

    fn on_resize(&mut self, size: &crate::SizeInfo) {
        let Some(console) = &self.console else {
            return;
        };
        report_if_error!(unsafe {
            console
                .api
                .resize(console.handle, size.to_coord())
                .context("Failed to resize pseudoconsole")
        });
    }

    fn kill(mut self) -> anyhow::Result<()> {
        self.close_pseudoconsole();
        self.handle.kill()
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        self.close_pseudoconsole();
    }
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
