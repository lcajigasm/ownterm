use std::fs;
use std::io::{self, Read, Write};
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use instant::Instant;
use windows::Win32::System::Console::{
    CONSOLE_MODE, CTRL_C_EVENT, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
    GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE, SetConsoleCtrlHandler, SetConsoleMode,
};

use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessHandleCount, OpenProcess, PROCESS_SYNCHRONIZE,
};
use windows::core::{BOOL, Owned};

use super::*;
use crate::shell::ShellType;
use crate::writeable_pty::Message;

const TEST_NAME: &str = "local_tty::windows::tests::conpty_lifecycle_100_cycles";
const ROLE: &str = "OWNTERM_CONPTY_TEST_ROLE";
const CHILD_PID: &str = "OWNTERM_CONPTY_CHILD_PID";
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

extern "system" fn record_interrupt(signal: u32) -> BOOL {
    if signal == CTRL_C_EVENT {
        INTERRUPTED.store(true, Ordering::Release);
    }
    BOOL::from(signal == CTRL_C_EVENT)
}

fn install_interrupt_handler(raw_input: bool) {
    unsafe {
        let input = GetStdHandle(STD_INPUT_HANDLE).unwrap();
        let mut mode = CONSOLE_MODE::default();
        GetConsoleMode(input, &mut mode).unwrap();
        if raw_input {
            mode &= !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT);
        }
        SetConsoleMode(input, mode | ENABLE_PROCESSED_INPUT).unwrap();
        SetConsoleCtrlHandler(None, false).unwrap();
        SetConsoleCtrlHandler(Some(record_interrupt), true).unwrap();
    }
}

fn await_interrupt() {
    let path = PathBuf::from(std::env::var_os(CHILD_PID).unwrap());
    install_interrupt_handler(false);
    fs::write(&path, std::process::id().to_string()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(12);
    while !INTERRUPTED.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "Missing CTRL_C_EVENT");
        thread::sleep(Duration::from_millis(10));
    }
    fs::write(path.with_extension("interrupted"), b"received").unwrap();
}

fn exercise_interrupt(pty: &mut Pty, marker: &Path) {
    assert_eq!(wait_for_child_pid(marker), pty.get_pid());
    let mut poll = mio::Poll::new().unwrap();
    let mut events = mio::Events::with_capacity(8);
    pty.register(&poll, mio::Interest::READABLE | mio::Interest::WRITABLE)
        .unwrap();
    pty.writer().write_all(b"\x03").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !marker.with_extension("interrupted").is_file() {
        assert!(Instant::now() < deadline, "ConPTY did not deliver Ctrl+C");
        poll.poll(&mut events, Some(Duration::from_millis(20)))
            .unwrap();
    }
    pty.deregister(&poll).unwrap();
    fs::remove_file(marker).unwrap();
}

fn handle_count() -> u32 {
    let mut count = 0;
    unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) }.unwrap();
    count
}

fn observe_process(pid: u32) -> Owned<HANDLE> {
    unsafe { Owned::new(OpenProcess(PROCESS_SYNCHRONIZE, false, pid).unwrap()) }
}

fn options(shell: PathBuf, args: &[&str], start_dir: PathBuf) -> PtyOptions {
    PtyOptions {
        size: SizeInfo::new_without_font_metrics(24, 80),
        window_id: None,
        shell_starter: ShellStarter::Direct(DirectShellStarter::new_for_test(
            ShellType::PowerShell,
            shell,
            args.iter().map(OsString::from).collect(),
        )),
        start_dir: Some(start_dir),
        env_vars: Default::default(),
        enable_ssh_wrapper: false,
        reuse_ssh_control_master: false,
        shell_debug_mode: false,
        honor_ps1: false,
        node_version_chip_enabled: false,
        close_fds: true,
    }
}

fn staged_dll(dir: &Path) -> PathBuf {
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let assets = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../app/assets/windows")
        .join(arch);
    let dll = dir.join("conpty.dll");
    fs::create_dir(dir.join(arch)).unwrap();
    fs::copy(assets.join("conpty.dll"), &dll).unwrap();
    fs::copy(
        assets.join("OpenConsole.exe"),
        dir.join(arch).join("OpenConsole.exe"),
    )
    .unwrap();
    dll
}

fn wait_for_child_pid(path: &Path) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(pid) = fs::read_to_string(path)
            && let Ok(pid) = pid.parse()
        {
            return pid;
        }
        assert!(
            Instant::now() < deadline,
            "ConPTY child did not report its PID"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn conpty_lifecycle_100_cycles() {
    let executable = std::env::current_exe().unwrap();
    let qualified = concat!(module_path!(), "::conpty_lifecycle_100_cycles");
    assert_eq!(qualified.split_once("::").unwrap().1, TEST_NAME);
    match std::env::var(ROLE).as_deref() {
        Ok("interrupt") => return await_interrupt(),
        Ok("child") => {
            thread::sleep(Duration::from_secs(30));
            return;
        }
        Ok("shell") => {
            // The product command wrapper creates a hidden process. This fixture must inherit
            // the console so that panel shutdown can be tested independently of a job object.
            #[expect(
                clippy::disallowed_types,
                reason = "Requires inherited Windows console"
            )]
            let mut child = std::process::Command::new(executable)
                .args(["--exact", TEST_NAME, "--nocapture"])
                .env(ROLE, "child")
                .spawn()
                .unwrap();
            let marker = PathBuf::from(std::env::var_os(CHILD_PID).unwrap());
            fs::write(&marker, child.id().to_string()).unwrap();
            let _ = std::io::stdout().write_all(&vec![b'x'; 512 * 1024]);
            let _ = child.wait();
            return;
        }
        Ok("driver") => {}
        _ => {
            // Keep the process-wide handle counter independent of other tests in this binary.
            #[expect(
                clippy::disallowed_types,
                reason = "Avoid an extra parent job around ConPTY"
            )]
            let output = std::process::Command::new(executable)
                .args(["--exact", TEST_NAME, "--nocapture"])
                .env(ROLE, "driver")
                .output()
                .unwrap();
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "ConPTY lifecycle test did not complete: {output:?}"
            );
            return;
        }
    }

    let fixture = tempfile::tempdir().unwrap();
    let dir = fixture.path();
    let dll = staged_dll(dir);
    let cmd = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/cmd.exe");
    let deleted = dir.join("deleted");
    fs::create_dir(&deleted).unwrap();
    fs::remove_dir(&deleted).unwrap();
    let mut baseline = 0;
    for cycle in 0..=100 {
        let (tx, _) = mio_channel::channel();
        let missing = options(dir.join("missing.exe"), &[], dir.into());
        assert!(matches!(
            spawn_with_api(missing, tx, unsafe { ConptyApi::load_from(&dll) }.unwrap()),
            Err(PtySpawnError::CreateShellProcessFailed { .. })
        ));

        let marker = dir.join("child.pid");
        let (tx, rx) = mio_channel::channel();
        let opts = match cycle {
            0 | 2 | 100 => {
                let mut opts = options(
                    executable.clone(),
                    &["--exact", TEST_NAME, "--nocapture"],
                    dir.into(),
                );
                let role = if cycle == 2 { "interrupt" } else { "shell" };
                opts.env_vars.insert(ROLE.into(), role.into());
                opts.env_vars
                    .insert(CHILD_PID.into(), marker.clone().into_os_string());
                opts
            }
            n if n % 2 == 0 => options(
                cmd.clone(),
                &["/d", "/q", "/c", "exit", "17"],
                deleted.clone(),
            ),
            _ => options(cmd.clone(), &["/d", "/q"], dir.into()),
        };
        let size = opts.size;
        let info =
            spawn_with_api(opts, tx, unsafe { ConptyApi::load_from(&dll) }.unwrap()).unwrap();
        let (result, handle) = info.into_direct();
        let mut pty = Pty::attach(result, handle, &size);
        let root = observe_process(pty.get_pid());
        if cycle == 0 || cycle == 100 {
            let child = observe_process(wait_for_child_pid(&marker));
            fs::remove_file(&marker).unwrap();
            pty.kill().unwrap();
            assert_eq!(
                unsafe { WaitForSingleObject(*child, 10_000) },
                WAIT_OBJECT_0
            );
        } else if cycle % 2 == 1 {
            pty.on_resize(&SizeInfo::new_without_font_metrics(37, 115));
            if cycle % 4 == 1 {
                pty.kill().unwrap();
            } else {
                drop(pty);
            }
        } else {
            if cycle == 2 {
                exercise_interrupt(&mut pty, &marker);
            }
            assert_eq!(unsafe { WaitForSingleObject(*root, 10_000) }, WAIT_OBJECT_0);
            let deadline = Instant::now() + Duration::from_secs(5);
            while !matches!(rx.try_recv(), Ok(Message::ChildExited)) {
                assert!(Instant::now() < deadline, "Missing child exit notification");
                thread::sleep(Duration::from_millis(5));
            }
            drop(pty);
        }
        assert_eq!(unsafe { WaitForSingleObject(*root, 10_000) }, WAIT_OBJECT_0);
        drop(root);
        drop(rx);
        if cycle == 0 {
            baseline = handle_count();
        }
    }

    let final_count = handle_count();
    assert!(
        final_count <= baseline + 4,
        "Handles grew from {baseline} to {final_count}"
    );
}

#[test]
fn invalid_command_encoding_is_rejected_before_create_process() {
    for (path, arg) in [("cmd.exe\0bad", "/d"), ("cmd.exe", "/d\0bad")] {
        let starter =
            DirectShellStarter::new_for_test(ShellType::PowerShell, path.into(), vec![arg.into()]);
        assert!(matches!(
            shell_command(&starter),
            Err(EncodingError::InvalidArgumentEncoding { .. })
        ));
    }
}

const STRESS_NAME: &str = "local_tty::windows::tests::conpty_concurrent_output_paste_and_interrupt";
const AFTER_INTERRUPT: &[u8] = b"ready-again";

fn paste_payload() -> Vec<u8> {
    let mut payload = Vec::with_capacity(1024 * 1024);
    for offset in 0..131_072 {
        write!(payload, "{offset:08x}").unwrap();
    }
    payload
}

fn read_paste(marker: &Path) {
    let expected = paste_payload();
    let mut received = vec![0; expected.len()];
    install_interrupt_handler(true);
    let mut input = io::stdin().lock();
    fs::write(marker, std::process::id().to_string()).unwrap();
    input.read_exact(&mut received).unwrap();
    assert!(
        received == expected,
        "Missing, duplicated or reordered paste bytes"
    );
    assert!(!INTERRUPTED.load(Ordering::Acquire));
    fs::write(marker.with_extension("received"), b"ok").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !INTERRUPTED.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "Missing CTRL_C_EVENT under load");
        thread::sleep(Duration::from_millis(5));
    }
    fs::write(marker.with_extension("interrupted"), b"ok").unwrap();
    let mut suffix = [0; AFTER_INTERRUPT.len()];
    input.read_exact(&mut suffix).unwrap();
    assert_eq!(suffix.as_slice(), AFTER_INTERRUPT);
    fs::write(marker.with_extension("resumed"), b"ok").unwrap();
    let mut output = io::stdout().lock();
    writeln!(output, "\r\nFINAL-PTY-FRAME").unwrap();
    output.flush().unwrap();
}

fn write_continuously() {
    let mut output = io::stdout().lock();
    let deadline = Instant::now() + Duration::from_secs(75);
    let line = "x".repeat(72);
    for sequence in 0.. {
        assert!(Instant::now() < deadline, "Output fixture never closed");
        writeln!(output, "{sequence:06} {line}").unwrap();
        if sequence % 64 == 63 {
            output.flush().unwrap();
            thread::sleep(Duration::from_millis(2));
        }
    }
}

fn stress_panel(
    role: &str,
    marker: &Path,
    dll: &Path,
    poll: &mio::Poll,
) -> (Pty, mio_channel::Receiver<Message>) {
    let mut opts = options(
        std::env::current_exe().unwrap(),
        &["--exact", STRESS_NAME, "--nocapture"],
        dll.parent().unwrap().into(),
    );
    opts.env_vars.insert(ROLE.into(), role.into());
    opts.env_vars
        .insert(CHILD_PID.into(), marker.as_os_str().to_owned());
    let size = opts.size;
    let (tx, rx) = mio_channel::channel();
    let info = spawn_with_api(opts, tx, unsafe { ConptyApi::load_from(dll) }.unwrap()).unwrap();
    let (result, handle) = info.into_direct();
    let mut pty = Pty::attach(result, handle, &size);
    pty.register(poll, mio::Interest::READABLE | mio::Interest::WRITABLE)
        .unwrap();
    (pty, rx)
}

struct ConcurrentPanels {
    poll: mio::Poll,
    events: mio::Events,
    output: Pty,
    input: Pty,
    drained: usize,
}

impl ConcurrentPanels {
    fn transfer_until(&mut self, data: &[u8], done: impl Fn(usize) -> bool, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        let mut written = 0;
        let mut buf = [0; 8192];
        while written < data.len() || !done(self.drained) {
            assert!(
                Instant::now() < deadline,
                "ConPTY stalled at {written}/{} bytes with {} bytes drained",
                data.len(),
                self.drained
            );
            self.poll
                .poll(&mut self.events, Some(Duration::from_millis(10)))
                .unwrap();
            // The production pipes use the same token. Bound each turn so a ready output
            // stream cannot starve the other console's write completion.
            match self.output.reader().read(&mut buf) {
                Ok(0) => panic!("Output panel exited prematurely"),
                Ok(n) => self.drained += n,
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
                Err(err) => panic!("Output panel read: {err}"),
            }
            if written < data.len() {
                let end = (written + 8192).min(data.len());
                match self.input.writer().write(&data[written..end]) {
                    Ok(0) => panic!("ConPTY accepted no input"),
                    Ok(n) => written += n,
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
                    Err(err) => panic!("Input panel write: {err}"),
                }
            }
        }
    }
}

fn exercise_concurrent_panels(marker: &Path) {
    let dll = staged_dll(marker.parent().unwrap());
    let poll = mio::Poll::new().unwrap();
    let (input, input_rx) = stress_panel("reader", marker, &dll, &poll);
    let input_process = observe_process(input.get_pid());
    assert_eq!(wait_for_child_pid(marker), input.get_pid());
    let (output, _output_rx) = stress_panel("writer", marker, &dll, &poll);
    let output_process = observe_process(output.get_pid());
    let mut panels = ConcurrentPanels {
        poll,
        events: mio::Events::with_capacity(8),
        output,
        input,
        drained: 0,
    };
    panels.transfer_until(&[], |n| n >= 8192, Duration::from_secs(10));
    let before = panels.drained;
    let received = marker.with_extension("received");
    panels.transfer_until(
        &paste_payload(),
        |n| n > before && received.is_file(),
        Duration::from_secs(30),
    );
    let after_paste = panels.drained;
    let interrupted = marker.with_extension("interrupted");
    panels.transfer_until(
        b"\x03",
        |n| n > after_paste && interrupted.is_file(),
        Duration::from_secs(10),
    );
    let resumed = marker.with_extension("resumed");
    panels.transfer_until(
        AFTER_INTERRUPT,
        |_| resumed.is_file(),
        Duration::from_secs(5),
    );
    assert_eq!(
        unsafe { WaitForSingleObject(*input_process, 5_000) },
        WAIT_OBJECT_0
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while !matches!(input_rx.try_recv(), Ok(Message::ChildExited)) {
        assert!(Instant::now() < deadline, "Missing reader exit under load");
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        unsafe { WaitForSingleObject(*output_process, 0) },
        WAIT_TIMEOUT
    );
    // Close with output pending, without draining or waiting for the producer to stop.
    panels.output.kill().unwrap();
    assert_eq!(
        unsafe { WaitForSingleObject(*output_process, 5_000) },
        WAIT_OBJECT_0
    );
    let mut final_bytes = Vec::new();
    let wait =
        crate::local_tty::event_loop::exit_readiness(&mut panels.poll, panels.input.read_token());
    crate::local_tty::event_loop::drain_exited_output(
        panels.input.reader(),
        &mut [0; 8192],
        |bytes| final_bytes.extend_from_slice(bytes),
        wait,
    );
    assert!(String::from_utf8_lossy(&final_bytes).contains("FINAL-PTY-FRAME"));
    drop(panels.input);
}

#[test]
fn conpty_concurrent_output_paste_and_interrupt() {
    let qualified = concat!(
        module_path!(),
        "::conpty_concurrent_output_paste_and_interrupt"
    );
    assert_eq!(qualified.split_once("::").unwrap().1, STRESS_NAME);
    let marker = || PathBuf::from(std::env::var_os(CHILD_PID).unwrap());
    match std::env::var(ROLE).as_deref() {
        Ok("writer") => return write_continuously(),
        Ok("reader") => return read_paste(&marker()),
        Ok("concurrent") => {
            exercise_concurrent_panels(&marker());
            fs::write(marker().with_extension("complete"), b"ok").unwrap();
            return;
        }
        _ => {}
    }

    // A blocked ClosePseudoConsole won't return to a Rust-side deadline. Keep the watchdog
    // and ownership of the staged DLL outside the process that opens the consoles.
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("input.pid");
    #[expect(
        clippy::disallowed_types,
        reason = "Avoid an extra parent job around ConPTY"
    )]
    let mut driver = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", STRESS_NAME, "--nocapture"])
        .env(ROLE, "concurrent")
        .env(CHILD_PID, &path)
        .spawn()
        .unwrap();
    let handle = HANDLE(driver.as_raw_handle());
    if unsafe { WaitForSingleObject(handle, 90_000) } != WAIT_OBJECT_0 {
        driver.kill().unwrap();
        assert_eq!(unsafe { WaitForSingleObject(handle, 5_000) }, WAIT_OBJECT_0);
        panic!("ConPTY child, transfer or shutdown blocked");
    }
    let status = driver
        .try_wait()
        .unwrap()
        .expect("Signaled driver must have exited");
    assert!(
        status.success() && path.with_extension("complete").is_file(),
        "ConPTY driver failed: {status}"
    );
}
