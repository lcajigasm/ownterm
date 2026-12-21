use super::*;

/// Windows refuses planned shell replacement.
#[cfg(unix)]
#[test]
fn planned_environment_becomes_the_next_recovery_baseline() {
    use crate::terminal::local_tty::shell::DirectShellStarter;
    use crate::terminal::shell::ShellType;

    warpui::App::test((), |mut app| async move {
        let init = app.update(TerminalSurfaceInit::new_for_test);
        let mut resources = ShellRecoveryResources {
            starter: ShellStarter::Direct(DirectShellStarter::new_for_test(
                ShellType::Bash,
                "/bin/bash".into(),
                Vec::new(),
            )),
            original_env: HashMap::from([("WARP_API_KEY".into(), "standby-key".into())]),
            channel_event_proxy: ChannelEventListener::new_for_test(),
            model_events: init.model_events,
        };
        let run_env = HashMap::from([
            ("WARP_API_KEY".into(), "run-key".into()),
            ("CUSTOM_SETUP_VALUE".into(), "run-value".into()),
        ]);
        assert_eq!(resources.adopt_environment(run_env.clone()), run_env);
        let recovered = resources.recovery_environment(Some(HashMap::from([(
            "KUBECONFIG".into(),
            "/run/kubeconfig".into(),
        )])));
        assert_eq!(
            recovered.get(&OsString::from("WARP_API_KEY")).unwrap(),
            "run-key"
        );
        assert_eq!(
            recovered
                .get(&OsString::from("CUSTOM_SETUP_VALUE"))
                .unwrap(),
            "run-value"
        );
        assert_eq!(
            recovered.get(&OsString::from("KUBECONFIG")).unwrap(),
            "/run/kubeconfig"
        );
        let next_env = HashMap::from([("WARP_API_KEY".into(), "next-run-key".into())]);
        resources.adopt_environment(next_env.clone());
        assert_eq!(resources.recovery_environment(None), next_env);
    });
}

#[test]
fn replacement_join_returns_without_waiting_for_a_stuck_loop() {
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        release_rx.recv().unwrap();
        mio_channel::channel().1
    });
    let started = Instant::now();
    let result = warpui::r#async::block_on(join_event_loop(handle, Duration::ZERO));
    assert!(result.err().unwrap().to_string().contains("timeout"));
    assert!(started.elapsed() < Duration::from_secs(1));
    release_tx.send(()).unwrap();
}

#[test]
fn replacement_join_returns_the_original_channel() {
    let (sender, receiver) = mio_channel::channel();
    let handle = std::thread::spawn(move || receiver);
    while !handle.is_finished() {
        std::thread::yield_now();
    }
    let receiver = warpui::r#async::block_on(join_event_loop(handle, Duration::ZERO)).unwrap();
    sender.send(Message::ShutdownForReplacement).unwrap();
    assert!(matches!(
        receiver.try_recv(),
        Ok(Message::ShutdownForReplacement)
    ));
}

#[test]
fn pty_shutdown_does_not_wait_for_a_locked_panel_or_delay_another_panel() {
    let shutdowns = Arc::new(PtyShutdowns::default());
    let (release, stalled) = std::sync::mpsc::channel();
    let (stalled_tx, stalled_rx) = mio_channel::channel();
    let handle = std::thread::spawn(move || {
        stalled.recv_timeout(Duration::from_secs(5)).unwrap();
        stalled_rx
    });
    let started = Instant::now();
    shutdowns.enqueue(handle);
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(!shutdowns.wait(Duration::ZERO));

    let (other_tx, other_rx) = mio_channel::channel();
    shutdowns.enqueue(std::thread::spawn(move || other_rx));
    let deadline = Instant::now() + Duration::from_secs(2);
    while other_tx.send(Message::Shutdown).is_ok() {
        assert!(
            Instant::now() < deadline,
            "second panel receiver was retained"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(stalled_tx.send(Message::Shutdown).is_ok());
    release.send(()).unwrap();
    assert!(shutdowns.wait(Duration::from_secs(2)));
    assert!(stalled_tx.send(Message::Shutdown).is_err());
}

#[test]
fn pty_shutdown_barrier_covers_repeated_and_concurrent_closes() {
    let shutdowns = Arc::new(PtyShutdowns::default());
    assert!(shutdowns.wait(Duration::ZERO));
    for _ in 0..3 {
        let senders = std::thread::scope(|scope| {
            let closers: Vec<_> = (0..4)
                .map(|_| {
                    scope.spawn(|| {
                        let (sender, receiver) = mio_channel::channel();
                        shutdowns.enqueue(std::thread::spawn(move || receiver));
                        sender
                    })
                })
                .collect();
            closers
                .into_iter()
                .map(|closer| closer.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert!(shutdowns.wait(Duration::from_secs(2)));
        assert!(
            senders
                .iter()
                .all(|sender| sender.send(Message::Shutdown).is_err())
        );
    }
}

#[test]
fn pty_shutdown_tui_requests_all_live_panels_before_waiting() {
    struct LivePanel {
        requests: Rc<RefCell<usize>>,
    }

    impl TerminalManagerTrait for LivePanel {
        fn model(&self) -> Arc<FairMutex<TerminalModel>> {
            panic!("shutdown must not acquire the terminal model")
        }

        fn request_pty_shutdown(&mut self) {
            *self.requests.borrow_mut() += 1;
        }

        fn as_any(&self) -> &dyn Any {
            self
        }

        fn as_any_mut(&mut self) -> &mut dyn Any {
            self
        }
    }

    warpui::App::test((), |mut app| async move {
        app.update(|ctx| {
            let requests = Rc::new(RefCell::new(0));
            let panels: Vec<ModelHandle<Box<dyn TerminalManagerTrait>>> = (0..2)
                .map(|_| {
                    let panel = LivePanel {
                        requests: requests.clone(),
                    };
                    ctx.add_model(|_| Box::new(panel) as Box<dyn TerminalManagerTrait>)
                })
                .collect();
            shutdown_tui_pty_event_loops(ctx);
            assert_eq!(*requests.borrow(), panels.len());
        });
    });
}
