// The code in this file is adapted from the alacritty_terminal crate under the
// Apache license; see: crates/warp_terminal/src/model/LICENSE-ALACRITTY.

//! The main event loop which performs I/O on the pseudoterminal.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::io::{self, ErrorKind, Read, Write};
use std::marker::Send;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use instant::Duration;
use log::error;
use mio::{self, Events, Interest};
use parking_lot::FairMutex;

use super::mio_channel::Receiver;
use crate::event::{ExitReason, ObservedExitStatus};
use crate::event_listener::ChannelEventListener;
use crate::local_tty;
use crate::model::ansi;
use crate::writeable_pty::{InputPermit, Message};

/// Poll for keyboard input, resizes and shutdown between bursts even when the PTY stays ready.
const IO_BUDGET: usize = 64 * 1024;
const MAX_IO_CALLS: usize = 256;
const MAX_RESPONSE_BATCHES: usize = 16;
const MAX_RESPONSE_BYTES: usize = 256 * 1024;
const EXIT_DRAIN_BURSTS: usize = 16;

// A child can request endless status reports without ever reading its input. Give
// synthesized replies a separate budget from keyboard and paste data. Reject whole batches to avoid partial CSI.
struct ResponseBatch(Option<Vec<u8>>);

impl Write for ResponseBatch {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Some(batch) = &mut self.0 {
            if bytes.len() <= MAX_RESPONSE_BYTES - batch.len() {
                batch.extend_from_slice(bytes);
            } else {
                self.0 = None;
            }
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn poll_timeout(
    can_read: bool,
    pending_write: bool,
    sync_timeout: Option<Duration>,
) -> Option<Duration> {
    if can_read || pending_write {
        Some(Duration::ZERO)
    } else {
        sync_timeout
    }
}

fn read_burst(reader: &mut impl Read, buf: &mut [u8], can_read: &mut bool) -> io::Result<usize> {
    let mut filled = 0;
    for _ in 0..MAX_IO_CALLS {
        if filled == buf.len() {
            break;
        }
        match reader.read(&mut buf[filled..]) {
            Ok(0) => {
                *can_read = false;
                break;
            }
            Ok(count) => filled += count,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                *can_read = false;
                break;
            }
            Err(error) if error.kind() == ErrorKind::Interrupted || filled > 0 => break,
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

// The process notification can beat the last PTY read. A descendant can keep the
// slave open indefinitely, so both pending completions and available bytes are bounded.
pub(super) fn drain_exited_output(
    reader: &mut impl Read,
    buf: &mut [u8],
    mut consume: impl FnMut(&[u8]),
    mut wait_for_read: impl FnMut() -> bool,
) {
    for burst in 0..EXIT_DRAIN_BURSTS {
        let mut ready = true;
        let Ok(count) = read_burst(reader, buf, &mut ready) else {
            break;
        };
        if count > 0 {
            consume(&buf[..count]);
        }
        if !ready && (burst + 1 == EXIT_DRAIN_BURSTS || !wait_for_read()) {
            break;
        }
    }
}

#[cfg(windows)]
pub(super) fn exit_readiness(poll: &mut mio::Poll, token: mio::Token) -> impl FnMut() -> bool + '_ {
    let mut events = Events::with_capacity(8);
    let deadline = std::time::Instant::now() + Duration::from_millis(100);
    move || loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return false;
        }
        match poll.poll(&mut events, Some(remaining)) {
            Ok(()) => {
                if events
                    .iter()
                    .any(|event| event.token() == token && event.is_readable())
                {
                    return true;
                }
            }
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return false,
        }
    }
}

pub const CHANNEL_TOKEN: mio::Token = mio::Token(0);
pub const PTY_TOKEN: mio::Token = mio::Token(1);
pub const SIGNALS_TOKEN: mio::Token = mio::Token(2);

/// The main event!.. loop.
///
/// Handles all the PTY I/O and runs the PTY parser which updates terminal
/// state.
pub trait ActiveTerminal: ansi::Handler + Send {
    fn exit(&mut self, reason: ExitReason);
}

pub struct EventLoop<P: local_tty::EventedPty, M: ActiveTerminal> {
    poll: mio::Poll,
    pty: P,
    rx: Receiver<Message>,
    terminal: Arc<FairMutex<M>>,

    /// The event listener is available to the PTY event loop
    /// to emit relevant events to subscribers. The ansi handler
    /// also has a handle to the event listener, so events may also
    /// be emitted at a later stage (i.e. when we have a better idea
    /// of what the bytes from the PTY actually meant).
    event_listener: ChannelEventListener,
}

/// Helper type which tracks how much of a buffer has been written.
struct Writing {
    source: Cow<'static, [u8]>,
    written: usize,
    split: Option<usize>,
    permit: Option<InputPermit>,
}

/// All of the mutable state needed to run the event loop.
///
/// Contains list of items to write, current write state, etc. Anything that
/// would otherwise be mutated on the `EventLoop` goes here.
pub struct State {
    write_list: VecDeque<Writing>,
    writing: Option<Writing>,
    parser: ansi::Processor,
}

impl Default for State {
    fn default() -> State {
        State {
            write_list: VecDeque::new(),
            parser: ansi::Processor::new(),
            writing: None,
        }
    }
}

impl State {
    fn enqueue_input(
        &mut self,
        input: Cow<'static, [u8]>,
        permit: Option<InputPermit>,
        split: Option<usize>,
    ) {
        self.write_list.push_back(Writing {
            permit,
            split,
            ..Writing::new(input)
        });
    }

    fn responses(&self) -> ResponseBatch {
        let queued = self.write_list.len() + usize::from(self.writing.is_some());
        ResponseBatch((queued < MAX_RESPONSE_BATCHES).then(Vec::new))
    }

    fn enqueue_responses(&mut self, responses: ResponseBatch) {
        if let Some(bytes) = responses.0
            && !bytes.is_empty()
        {
            self.write_list.push_back(Writing::new(Cow::Owned(bytes)));
        }
    }

    #[inline]
    fn ensure_next(&mut self) {
        if self.writing.is_none() {
            self.goto_next();
        }
    }

    #[inline]
    fn goto_next(&mut self) {
        self.writing = self.write_list.pop_front();
    }

    #[inline]
    fn take_current(&mut self) -> Option<Writing> {
        self.writing.take()
    }

    #[inline]
    fn needs_write(&self) -> bool {
        self.writing.is_some() || !self.write_list.is_empty()
    }

    #[inline]
    fn set_current(&mut self, new: Option<Writing>) {
        self.writing = new;
    }
}

impl Writing {
    #[inline]
    fn new(c: Cow<'static, [u8]>) -> Writing {
        Writing {
            source: c,
            written: 0,
            split: None,
            permit: None,
        }
    }

    #[inline]
    fn advance(&mut self, n: usize) {
        self.written += n;
    }

    #[inline]
    fn remaining_bytes(&self) -> &[u8] {
        let end = self
            .split
            .filter(|&offset| offset > self.written && offset < self.source.len())
            .unwrap_or(self.source.len());
        &self.source[self.written..end]
    }

    #[inline]
    fn finished(&self) -> bool {
        self.written >= self.source.len()
    }
}

fn write_burst(writer: &mut impl Write, state: &mut State, can_write: &mut bool) -> io::Result<()> {
    let mut budget = IO_BUDGET;
    for _ in 0..MAX_IO_CALLS {
        if budget == 0 {
            break;
        }
        state.ensure_next();
        let Some(mut current) = state.take_current() else {
            break;
        };
        // The foreground block can change while the PTY is backpressured.
        if let Some(guard) = current
            .permit
            .as_ref()
            .and_then(|permit| permit.interrupt_guard.as_ref())
            && !guard()
        {
            continue;
        }
        let bytes = current.remaining_bytes();
        if bytes.is_empty() {
            continue;
        }
        match writer.write(&bytes[..bytes.len().min(budget)]) {
            Ok(0) => {
                state.set_current(Some(current));
                *can_write = false;
                break;
            }
            Ok(n) => {
                budget -= n;
                current.advance(n);
                if !current.finished() {
                    state.set_current(Some(current));
                }
            }
            Err(error)
                if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) =>
            {
                state.set_current(Some(current));
                *can_write = error.kind() == ErrorKind::Interrupted;
                break;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

enum ChannelResult {
    Continue,
    TerminateLoop { child_exited: bool },
    ReplaceShell,
}

impl<P, M> EventLoop<P, M>
where
    P: local_tty::EventedPty + Send + 'static,
    M: ActiveTerminal + 'static,
{
    /// Create a new event loop.
    pub fn new(
        terminal: Arc<FairMutex<M>>,
        event_listener: ChannelEventListener,
        pty: P,
        rx: Receiver<Message>,
    ) -> EventLoop<P, M> {
        EventLoop {
            poll: mio::Poll::new().expect("create mio Poll"),
            pty,
            rx,
            terminal,
            event_listener,
        }
    }

    fn channel_event(&mut self, state: &mut State) -> ChannelResult {
        for _ in 0..256 {
            let Ok((msg, permit, split)) = self.rx.try_recv_reserved() else {
                return ChannelResult::Continue;
            };
            match msg {
                Message::Input(input) => state.enqueue_input(input, permit, split),
                Message::Shutdown => {
                    return ChannelResult::TerminateLoop {
                        child_exited: false,
                    };
                }
                Message::Resize(size) => self.pty.on_resize(&size),
                Message::ShutdownForReplacement => return ChannelResult::ReplaceShell,
                Message::ChildExited => return ChannelResult::TerminateLoop { child_exited: true },
            }
        }

        // Wakes can coalesce. A full batch may leave messages without another readiness event.
        self.rx.wake();
        ChannelResult::Continue
    }

    fn pty_read(
        &mut self,
        state: &mut State,
        buf: &mut [u8],
        can_read: &mut bool,
    ) -> io::Result<()> {
        let count = read_burst(self.pty.reader(), buf, can_read)?;
        if count == 0 {
            return Ok(());
        }
        let mut responses = state.responses();
        state
            .parser
            .parse_bytes(&mut *self.terminal.lock(), &buf[..count], &mut responses);
        state.enqueue_responses(responses);
        if count > state.parser.sync_output_buffer_len().unwrap_or(0) {
            self.event_listener.send_wakeup_event();
        }
        Ok(())
    }

    fn finish_child_output(&mut self, state: &mut State, buf: &mut [u8]) {
        #[cfg(windows)]
        let wait = exit_readiness(&mut self.poll, self.pty.read_token());
        #[cfg(not(windows))]
        let wait = || false;
        drain_exited_output(
            self.pty.reader(),
            buf,
            |bytes| {
                state
                    .parser
                    .parse_bytes(&mut *self.terminal.lock(), bytes, &mut io::sink());
            },
            wait,
        );
        if state.parser.sync_output_buffer_len().is_some() {
            state
                .parser
                .finish_sync_output(&mut *self.terminal.lock(), &mut io::sink());
        }
    }

    /// Runs the event loop on its own thread until the shell exits or a shutdown is requested.
    /// The thread yields the loop's message receiver so the same channel can feed a replacement
    /// event loop.
    pub fn spawn(mut self) -> JoinHandle<Receiver<Message>> {
        #[cfg(test)]
        let feature_flag_overrides = warp_core::features::get_overrides();

        thread::Builder::new()
            .name("PTY reader".into())
            .spawn(move || {
                // Make sure any overridden feature flags are also overridden
                // in the PTY reader thread.
                #[cfg(test)]
                warp_core::features::set_overrides(feature_flag_overrides);

                let mut state = State::default();
                let mut buf = [0u8; IO_BUDGET];

                // Keep track of whether we've "drained" read and write
                // readiness.  Once we receive a read or write readiness event,
                // we won't receive another until the operation would block.
                // These let us know whether we should keep processing reads
                // and writes, even without receiving a new readiness event.
                let mut can_read = false;
                let mut can_write = false;

                self.poll
                    .registry()
                    .register(&mut self.rx, CHANNEL_TOKEN, Interest::READABLE)
                    .unwrap();

                // Register TTY through EventedRW interface.
                self.pty
                    .register(&self.poll, Interest::READABLE | Interest::WRITABLE)
                    .unwrap();

                let mut events = Events::with_capacity(1024);

                // True if the child exiting caused the event loop to wind down
                // (e.g. CTRL D or `exit`) rather than the inverse.
                let mut child_exited = false;
                let mut replacing_shell = false;

                'event_loop: loop {
                    events.clear();
                    let timeout = poll_timeout(
                        can_read,
                        can_write && state.needs_write(),
                        state.parser.sync_output_remaining_timeout(),
                    );
                    if let Err(err) = self.poll.poll(&mut events, timeout) {
                        match err.kind() {
                            ErrorKind::Interrupted => continue,
                            _ => panic!("EventLoop polling error: {err:?}"),
                        }
                    }

                    if state.parser.sync_output_remaining_timeout() == Some(Duration::ZERO) {
                        let mut terminal_response_sequences = state.responses();
                        state.parser.finish_sync_output(
                            &mut *self.terminal.lock(),
                            &mut terminal_response_sequences,
                        );
                        self.event_listener.send_wakeup_event();
                        state.enqueue_responses(terminal_response_sequences);
                    }

                    for event in events.iter() {
                        match event.token() {
                            token if token == CHANNEL_TOKEN => {
                                match self.channel_event(&mut state) {
                                    ChannelResult::Continue => {}
                                    ChannelResult::ReplaceShell => {
                                        replacing_shell = true;
                                        break 'event_loop;
                                    }
                                    ChannelResult::TerminateLoop {
                                        child_exited: exited,
                                    } => {
                                        if exited {
                                            self.finish_child_output(&mut state, &mut buf);
                                            self.terminal.lock().exit(
                                                ExitReason::ShellProcessExited {
                                                    status: ObservedExitStatus::Unavailable,
                                                },
                                            );
                                            child_exited = true;
                                            self.event_listener.send_wakeup_event();
                                        }
                                        break 'event_loop;
                                    }
                                }
                            }

                            token if token == self.pty.child_event_token() => {
                                if let Some(local_tty::ChildEvent::Exited(status)) =
                                    self.pty.next_child_event()
                                {
                                    self.finish_child_output(&mut state, &mut buf);
                                    self.terminal
                                        .lock()
                                        .exit(ExitReason::ShellProcessExited { status });
                                    child_exited = true;
                                    self.event_listener.send_wakeup_event();
                                    break 'event_loop;
                                }
                            }

                            token
                                if token == self.pty.read_token()
                                    || token == self.pty.write_token() =>
                            {
                                #[cfg(unix)]
                                if event.is_read_closed() || event.is_write_closed() {
                                    can_read = event.is_readable() || event.is_read_closed();
                                    can_write = false;
                                    continue;
                                }

                                if event.is_readable() {
                                    can_read = true;
                                }
                                if event.is_writable() {
                                    can_write = true;
                                }
                            }
                            _ => (),
                        }
                    }

                    if can_read {
                        match self.pty_read(&mut state, &mut buf, &mut can_read) {
                            Ok(_) => {}
                            Err(err) => {
                                // On Linux, a `read` on the master side of a PTY can fail
                                // with `EIO` if the client side hangs up.  In that case,
                                // just loop back round for the inevitable `Exited` event.
                                // This sucks, but checking the process is either racy or
                                // blocking.
                                #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                                if err.raw_os_error() == Some(libc::EIO) {
                                    can_read = false;
                                    continue;
                                }

                                error!("Error reading from PTY in event loop: {err}");
                                break 'event_loop;
                            }
                        }
                    }

                    if state.needs_write()
                        && can_write
                        && let Err(err) = write_burst(self.pty.writer(), &mut state, &mut can_write)
                    {
                        error!("Error writing to PTY in event loop: {err}");
                        break 'event_loop;
                    }
                }

                // The evented instances are not dropped here so deregister them explicitly.
                let _ = self.poll.registry().deregister(&mut self.rx);
                let _ = self.pty.deregister(&self.poll);

                // Terminate the PTY process, if it's not the initiator of the shutdown.
                if !child_exited {
                    let res = self.pty.kill();
                    if let Err(err) = res {
                        log::warn!("Failed to kill PTY process: {err:#}");
                    }
                }
                if !child_exited && !replacing_shell {
                    self.terminal.lock().exit(ExitReason::PtyDisconnected);
                }
                self.rx
            })
            .expect("thread spawn works")
    }
}

#[cfg(test)]
#[path = "event_loop_tests.rs"]
mod tests;
