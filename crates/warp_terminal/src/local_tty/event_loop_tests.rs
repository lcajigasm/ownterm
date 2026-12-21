use super::*;

#[test]
fn continuous_output_yields_to_keyboard_and_shutdown() {
    let mut output = io::repeat(b'x');
    let mut can_read = true;
    let mut buf = vec![0; IO_BUDGET];
    let mut state = State::default();
    let mut sent = Vec::new();
    let mut can_write = true;
    for key in [b'a', b'b', 3] {
        assert_eq!(
            read_burst(&mut output, &mut buf, &mut can_read).unwrap(),
            IO_BUDGET
        );
        assert!(can_read);
        assert_eq!(poll_timeout(can_read, false, None), Some(Duration::ZERO));
        state
            .write_list
            .push_back(Writing::new(Cow::Owned(vec![key])));
        write_burst(&mut sent, &mut state, &mut can_write).unwrap();
    }
    assert_eq!(sent, b"ab\x03");
    let sync = Some(Duration::from_millis(100));
    assert_eq!(poll_timeout(false, false, sync), sync);
    assert_eq!(poll_timeout(false, false, None), None);
}

#[test]
fn large_paste_keeps_order_across_short_and_blocked_writes() {
    let mut state = State::default();
    state.write_list.push_back(Writing::new(Cow::Borrowed(b"")));
    state
        .write_list
        .push_back(Writing::new(Cow::Owned(vec![b'x'; IO_BUDGET + 5])));
    state
        .write_list
        .push_back(Writing::new(Cow::Borrowed(b"end")));
    let mut can_write = true;
    let mut short = [0; 3];
    write_burst(&mut short.as_mut_slice(), &mut state, &mut can_write).unwrap();
    assert_eq!(&short, b"xxx");
    assert!(!can_write);
    can_write = true;
    let mut sent = Vec::new();
    write_burst(&mut sent, &mut state, &mut can_write).unwrap();
    assert_eq!(sent.len(), IO_BUDGET);
    assert!(state.needs_write());
    assert_eq!(poll_timeout(false, true, None), Some(Duration::ZERO));
    write_burst(&mut sent, &mut state, &mut can_write).unwrap();
    assert_eq!(&sent[IO_BUDGET..], b"xxend");
    assert!(!state.needs_write());
}

#[test]
fn short_reads_preserve_output_and_stop_polling_when_drained() {
    let mut buf = [0; 10];
    let mut can_read = true;
    let n = read_burst(&mut &b"hello"[..], &mut buf, &mut can_read).unwrap();
    assert_eq!(&buf[..n], b"hello");
    assert!(!can_read);
}

#[test]
fn polling_continuous_output_observes_coalesced_channel_wakes() {
    let (sender, mut receiver) = local_tty::mio_channel::channel();
    let mut poll = mio::Poll::new().unwrap();
    poll.registry()
        .register(&mut receiver, CHANNEL_TOKEN, Interest::READABLE)
        .unwrap();
    thread::spawn(move || {
        for index in 0_u16..513 {
            sender
                .send(Message::Input(Cow::Owned(index.to_le_bytes().to_vec())))
                .unwrap();
        }
    })
    .join()
    .unwrap();
    let mut events = Events::with_capacity(2);
    let mut received = 0;
    for _ in 0..3 {
        poll.poll(&mut events, poll_timeout(true, false, None))
            .unwrap();
        assert!(events.iter().any(|event| event.token() == CHANNEL_TOKEN));
        for _ in 0..256 {
            let Ok(Message::Input(index)) = receiver.try_recv() else {
                break;
            };
            assert_eq!(received, u16::from_le_bytes(index[..].try_into().unwrap()));
            received += 1;
        }
        if received < 513 {
            receiver.wake();
        }
    }
    assert_eq!(received, 513);
}

#[test]
fn stalled_child_cannot_grow_reply_queue_or_discard_user_input() {
    let mut state = State::default();
    let mut overflow = state.responses();
    overflow.write_all(&vec![0; MAX_RESPONSE_BYTES]).unwrap();
    overflow.write_all(b"X").unwrap();
    state.enqueue_responses(overflow);
    assert!(!state.needs_write());

    for _ in 0..10_000 {
        let mut batch = state.responses();
        batch.write_all(b"\x1b[0n").unwrap();
        state.enqueue_responses(batch);
    }
    assert_eq!(state.write_list.len(), MAX_RESPONSE_BATCHES);
    state
        .write_list
        .push_back(Writing::new(Cow::Borrowed(b"input\x03")));
    let mut sent = Vec::new();
    write_burst(&mut sent, &mut state, &mut true).unwrap();
    assert_eq!(
        sent,
        [
            b"\x1b[0n".repeat(MAX_RESPONSE_BATCHES),
            b"input\x03".to_vec()
        ]
        .concat()
    );
    assert!(!state.needs_write());
    assert!(state.responses().0.is_some());
}

#[test]
fn concurrent_redraws_need_one_pending_notification() {
    let (tx, rx) = async_channel::unbounded();
    let listener = ChannelEventListener::builder_for_test::<crate::event::Event>()
        .with_wakeups_tx(tx)
        .build();
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..10_000 {
                    listener.send_wakeup_event();
                }
            });
        }
    });
    assert_eq!(rx.len(), 1);
    rx.try_recv().unwrap();
    listener.send_wakeup_event();
    assert_eq!(rx.len(), 1);
}

#[test]
fn replacement_poll_observes_input_queued_before_handoff() {
    let (sender, mut receiver) = local_tty::mio_channel::channel();
    let mut old = mio::Poll::new().unwrap();
    old.registry()
        .register(&mut receiver, CHANNEL_TOKEN, Interest::READABLE)
        .unwrap();
    sender.send(Message::ShutdownForReplacement).unwrap();
    sender.send(Message::Input(Cow::Borrowed(b"next"))).unwrap();
    let mut events = Events::with_capacity(2);
    old.poll(&mut events, Some(Duration::from_secs(1))).unwrap();
    assert!(matches!(
        receiver.try_recv(),
        Ok(Message::ShutdownForReplacement)
    ));
    old.registry().deregister(&mut receiver).unwrap();
    let mut next = mio::Poll::new().unwrap();
    next.registry()
        .register(&mut receiver, CHANNEL_TOKEN, Interest::READABLE)
        .unwrap();
    next.poll(&mut events, Some(Duration::from_secs(1)))
        .unwrap();
    assert!(events.iter().any(|e| e.token() == CHANNEL_TOKEN));
    assert!(matches!(receiver.try_recv(), Ok(Message::Input(bytes)) if &*bytes == b"next"));
}

#[cfg(unix)]
mod streams {
    use instant::Instant;
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixStream;

    use mio::unix::SourceFd;

    use super::*;
    use crate::SizeInfo;
    use crate::local_tty::{ChildEvent, EventedPty, EventedReadWrite, mio_channel};
    use crate::model::grid::RespectDisplayedOutput;
    use crate::model::grid::grid_handler::GridHandler;
    use crate::model::index::Point;
    use crate::model::secrets::RespectObfuscatedSecrets;

    struct StreamPty(UnixStream);

    impl EventedReadWrite for StreamPty {
        type Reader = UnixStream;
        type Writer = UnixStream;

        fn register(&mut self, poll: &mio::Poll, interest: Interest) -> io::Result<()> {
            poll.registry()
                .register(&mut SourceFd(&self.0.as_raw_fd()), PTY_TOKEN, interest)
        }
        fn reregister(&mut self, poll: &mio::Poll, interest: Interest) -> io::Result<()> {
            poll.registry()
                .reregister(&mut SourceFd(&self.0.as_raw_fd()), PTY_TOKEN, interest)
        }
        fn deregister(&mut self, poll: &mio::Poll) -> io::Result<()> {
            poll.registry()
                .deregister(&mut SourceFd(&self.0.as_raw_fd()))
        }
        fn reader(&mut self) -> &mut Self::Reader {
            &mut self.0
        }
        fn writer(&mut self) -> &mut Self::Writer {
            &mut self.0
        }
        fn read_token(&self) -> mio::Token {
            PTY_TOKEN
        }
        fn write_token(&self) -> mio::Token {
            PTY_TOKEN
        }
    }

    impl EventedPty for StreamPty {
        fn child_event_token(&self) -> mio::Token {
            SIGNALS_TOKEN
        }
        fn next_child_event(&mut self) -> Option<ChildEvent> {
            None
        }
        fn on_resize(&mut self, _: &SizeInfo) {}
        fn kill(self) -> anyhow::Result<()> {
            Ok(())
        }
    }

    impl ActiveTerminal for GridHandler {
        fn exit(&mut self, _: ExitReason) {}
    }

    struct Pane {
        grid: Arc<FairMutex<GridHandler>>,
        sender: mio_channel::Sender<Message>,
        peer: UnixStream,
        event_loop: EventLoop<StreamPty, GridHandler>,
    }

    const TIMEOUT: Duration = Duration::from_secs(10);

    fn pane() -> Pane {
        let (pty, peer) = UnixStream::pair().unwrap();
        pty.set_nonblocking(true).unwrap();
        peer.set_read_timeout(Some(TIMEOUT)).unwrap();
        peer.set_write_timeout(Some(TIMEOUT)).unwrap();
        let grid = Arc::new(FairMutex::new(GridHandler::new_for_test(8, 80)));
        let (sender, receiver) = mio_channel::channel();
        let event_loop = EventLoop::new(
            grid.clone(),
            ChannelEventListener::new_for_test(),
            StreamPty(pty),
            receiver,
        );
        Pane {
            grid,
            sender,
            peer,
            event_loop,
        }
    }

    fn join(handle: JoinHandle<Receiver<Message>>) {
        let deadline = Instant::now() + TIMEOUT;
        while !handle.is_finished() {
            assert!(Instant::now() < deadline, "PTY thread did not exit");
            thread::sleep(Duration::from_millis(1));
        }
        handle.join().unwrap();
    }

    #[test]
    fn child_exit_drains_last_output_and_unfinished_sync_frame() {
        let mut pane = pane();
        pane.peer.write_all(b"\x1b[?2026hfinal").unwrap();
        pane.sender.send(Message::ChildExited).unwrap();
        join(pane.event_loop.spawn());
        assert_eq!(pane.grid.lock().cursor_point(), Point::new(0, 5));
    }

    #[test]
    fn concurrent_output_selection_and_shutdown_preserve_other_pane_paste() {
        let busy = pane();
        let mut interactive = pane();
        let busy_handle = busy.event_loop.spawn();
        let interactive_handle = interactive.event_loop.spawn();
        let mut output = busy.peer;
        let producer = thread::spawn(move || {
            let frame = b"\routput".repeat(1024);
            let mut count = 0;
            while output.write_all(&frame).is_ok() {
                count += 1;
            }
            count
        });
        let mut paste = vec![b'x'; 1024 * 1024];
        paste.extend_from_slice(b"END");
        interactive
            .sender
            .send(Message::Input(Cow::Owned(paste.clone())))
            .unwrap();
        interactive
            .sender
            .send(Message::Input(Cow::Borrowed(b"\x03")))
            .unwrap();
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let selected = busy
                .grid
                .try_lock_for(TIMEOUT)
                .expect("selection lock")
                .bounds_to_string(
                    Point::new(0, 0),
                    Point::new(0, 5),
                    false,
                    RespectObfuscatedSecrets::No,
                    false,
                    RespectDisplayedOutput::No,
                );
            if selected == "output" {
                break;
            }
            assert!(Instant::now() < deadline, "output did not reach the grid");
            thread::yield_now();
        }
        let mut received = vec![0; paste.len() + 1];
        interactive.peer.read_exact(&mut received).unwrap();
        paste.push(3);
        assert_eq!(received, paste);
        busy.sender.send(Message::Shutdown).unwrap();
        interactive.sender.send(Message::Shutdown).unwrap();
        join(busy_handle);
        join(interactive_handle);
        assert!(producer.join().unwrap() > 0);
    }
}

#[test]
fn tiny_reads_and_writes_yield_before_budget_and_resume_without_loss() {
    struct SingleByteReader;
    impl Read for SingleByteReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            buf[0] = b'z';
            Ok(1)
        }
    }

    let mut buffer = vec![0; IO_BUDGET];
    let mut readable = true;
    let count = read_burst(&mut SingleByteReader, &mut buffer, &mut readable).unwrap();
    assert_eq!(count, MAX_IO_CALLS);
    assert!(readable);
    let mut state = State::default();
    for _ in 0..=MAX_IO_CALLS {
        state
            .write_list
            .push_back(Writing::new(Cow::Borrowed(b"z")));
    }
    let mut sent = Vec::new();
    let mut writable = true;
    write_burst(&mut sent, &mut state, &mut writable).unwrap();
    assert!(writable && state.needs_write());
    assert_eq!(sent, buffer[..count]);
    write_burst(&mut sent, &mut state, &mut writable).unwrap();
    assert!(!state.needs_write());
    assert_eq!(sent, vec![b'z'; MAX_IO_CALLS + 1]);
}

#[test]
fn input_budget_survives_partial_writes_and_preserves_interrupt_and_shutdown() {
    use std::sync::mpsc::TrySendError;

    let (sender, receiver) = local_tty::mio_channel::channel();
    let (independent, other) = local_tty::mio_channel::channel();
    let mut state = State::default();
    let paste = vec![b'x'; 1024 * 1024];
    sender
        .send(Message::Input(Cow::Owned(paste.clone())))
        .unwrap();
    let mut held = Vec::new();
    for size in [1024 * 1024, 1024, 1] {
        while let Some(permit) = sender.reserve_input(size) {
            held.push(permit);
        }
    }
    let retry = || sender.clone().send(Message::Input(Cow::Borrowed(b"retry")));
    assert!(
        matches!(retry(), Err(TrySendError::Full(Message::Input(bytes))) if &*bytes == b"retry")
    );
    let (Message::Input(bytes), permit, split) = receiver.try_recv_reserved().unwrap() else {
        panic!("missing paste");
    };
    state.enqueue_input(bytes, permit, split);
    let mut output = Vec::new();
    write_burst(&mut output, &mut state, &mut true).unwrap();
    assert_eq!(output.len(), IO_BUDGET);
    assert!(matches!(retry(), Err(TrySendError::Full(_))));
    independent
        .send(Message::Input(Cow::Borrowed(b"other")))
        .unwrap();
    assert!(matches!(other.try_recv(), Ok(Message::Input(_))));
    sender.send(Message::Input(Cow::Borrowed(b"\x03"))).unwrap();
    sender.send(Message::Shutdown).unwrap();
    assert!(matches!(receiver.try_recv(), Ok(Message::Input(bytes)) if &*bytes == b"\x03"));
    assert!(matches!(receiver.try_recv(), Ok(Message::Shutdown)));
    while state.needs_write() {
        write_burst(&mut output, &mut state, &mut true).unwrap();
    }
    assert_eq!(output, paste);
    retry().unwrap();
}

#[test]
fn input_budget_reserves_both_powershell_writes_or_neither() {
    let (sender, receiver) = local_tty::mio_channel::channel();
    let command = b"\x1b2echo test\r";
    let short = sender.reserve_input(command.len() - 1).unwrap();
    assert!(
        sender
            .send_reserved(Cow::Borrowed(command), Some(2), short)
            .is_err()
    );
    assert!(receiver.try_recv().is_err());
    let permit = sender.reserve_input(command.len()).unwrap();
    sender
        .send_reserved(Cow::Borrowed(command), Some(2), permit)
        .unwrap();
    let (Message::Input(bytes), permit, split) = receiver.try_recv_reserved().unwrap() else {
        panic!("missing command");
    };
    let mut state = State::default();
    state.enqueue_input(bytes, permit, split);
    state.ensure_next();
    let mut current = state.take_current().unwrap();
    assert_eq!(current.remaining_bytes(), b"\x1b2");
    current.advance(2);
    assert_eq!(current.remaining_bytes(), b"echo test\r");
    drop(current);
    assert!(
        sender
            .reserve_input(local_tty::mio_channel::INPUT_LIMIT - local_tty::mio_channel::NODE_COST)
            .is_some()
    );
}

#[test]
fn exit_drain_preserves_late_completion_and_stops_at_the_budget() {
    struct LateFrame(u8);
    impl Read for LateFrame {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0 += 1;
            match self.0 {
                1 => Err(ErrorKind::WouldBlock.into()),
                2 => (&b"final"[..]).read(buf),
                _ => Err(ErrorKind::BrokenPipe.into()),
            }
        }
    }
    let mut delivered = Vec::new();
    let mut waits = 0;
    drain_exited_output(
        &mut LateFrame(0),
        &mut [0; 64],
        |bytes| delivered.extend_from_slice(bytes),
        || {
            waits += 1;
            true
        },
    );
    assert_eq!(delivered, b"final");
    assert_eq!(waits, 1);

    let mut count = 0;
    drain_exited_output(
        &mut io::repeat(0),
        &mut [0; 64],
        |bytes| count += bytes.len(),
        || panic!("already readable"),
    );
    assert_eq!(count, 64 * EXIT_DRAIN_BURSTS);
}

#[test]
fn exit_drain_never_spins_on_eof_or_an_idle_descendant() {
    let mut waits = 0;
    drain_exited_output(
        &mut io::empty(),
        &mut [0; 64],
        |_| panic!("unexpected data"),
        || {
            waits += 1;
            false
        },
    );
    assert_eq!(waits, 1);
}

#[test]
fn queued_interrupt_revalidates_after_a_blocked_write_without_discarding_user_input() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (sender, receiver) = local_tty::mio_channel::channel();
    let active = Arc::new(AtomicBool::new(true));
    let target = active.clone();
    sender
        .send_agent_interrupt(Box::new(move || target.load(Ordering::Acquire)))
        .unwrap();
    sender.send(Message::Input(Cow::Borrowed(b"user"))).unwrap();
    sender.send_agent_interrupt(Box::new(|| true)).unwrap();
    let mut state = State::default();
    for _ in 0..3 {
        let (Message::Input(bytes), permit, split) = receiver.try_recv_reserved().unwrap() else {
            panic!("unexpected control message")
        };
        state.enqueue_input(bytes, permit, split);
    }
    let mut can_write = true;
    write_burst(&mut [].as_mut_slice(), &mut state, &mut can_write).unwrap();
    assert!(!can_write);
    active.store(false, Ordering::Release);
    can_write = true;
    let mut sent = Vec::new();
    write_burst(&mut sent, &mut state, &mut can_write).unwrap();
    assert_eq!(sent, b"user\x03");
    assert!(!state.needs_write());
}
