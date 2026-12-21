use std::os::windows::io::AsRawHandle;
use std::process::Stdio;
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

use command::blocking::Command;
use instant::Instant;

use super::*;
use crate::local_tty::event_loop::CHANNEL_TOKEN;

#[test]
pub fn test_event_is_emitted_when_child_exits() {
    const WAIT_TIMEOUT: Duration = Duration::from_secs(10);

    let mut poll = mio::Poll::new().unwrap();

    let (tx, mut rx) = mio_channel::channel();

    let mut child = Command::new("cmd.exe")
        .arg("/d")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let child_handle = HANDLE(child.as_raw_handle());
    let mut child_exit_watcher = ChildExitWatcher::new(child_handle, tx).unwrap();
    // We need to register the receiver with the poller so that it can be woken up when the child exits.
    poll.registry()
        .register(&mut rx, CHANNEL_TOKEN, Interest::READABLE)
        .unwrap();
    // This doesn't actually do anything, but we're calling it anyway for "completeness".
    child_exit_watcher
        .register(poll.registry(), CHANNEL_TOKEN, Interest::READABLE)
        .unwrap();

    child.kill().unwrap();

    // Poll until the event arrives or the overall timeout elapses.
    let mut events = mio::Events::with_capacity(10);
    let deadline = Instant::now() + WAIT_TIMEOUT;
    loop {
        events.clear();
        poll.poll(
            &mut events,
            Some(deadline.saturating_duration_since(Instant::now())),
        )
        .unwrap();

        if events.iter().any(|event| event.token() == CHANNEL_TOKEN) {
            break;
        }

        assert!(
            Instant::now() < deadline,
            "timed out waiting for child-exit event; receiver state: {:?}",
            rx.try_recv()
        );
    }
    // Verify that at least one `ChildEvent::Exited` was received.
    assert!(matches!(rx.try_recv(), Ok(Message::ChildExited)));
}

#[test]
fn unregistering_before_exit_releases_the_channel() {
    use windows::Win32::System::Threading::GetCurrentProcess;

    for _ in 0..100 {
        let (tx, rx) = mio_channel::channel();
        let watcher = ChildExitWatcher::new(unsafe { GetCurrentProcess() }, tx).unwrap();
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));
        drop(watcher);
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Disconnected)));
    }
}
