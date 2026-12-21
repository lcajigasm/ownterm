use super::*;

fn shell_starter(shell_type: ShellType, shell_path: &str) -> DirectShellStarter {
    DirectShellStarter::new_for_test(shell_type, PathBuf::from(shell_path), Vec::new())
}

fn env_value(command: &Command, key: &str) -> Option<Option<String>> {
    command
        .get_envs()
        .find(|(env_key, _)| *env_key == std::ffi::OsStr::new(key))
        .map(|(_, value)| value.map(|value| value.to_string_lossy().into_owned()))
}

#[test]
fn host_bash_command_sets_history_size_sentinels() {
    let command = build_host_shell_command(
        shell_starter(ShellType::Bash, "/bin/bash"),
        None,
        HashMap::new(),
        None,
        false,
        false,
        false,
        false,
        true,
    );

    assert_eq!(
        env_value(&command, "HISTFILESIZE"),
        Some(Some(BASH_HISTORY_SIZE_SENTINEL.to_owned()))
    );
    assert_eq!(
        env_value(&command, "HISTSIZE"),
        Some(Some(BASH_HISTORY_SIZE_SENTINEL.to_owned()))
    );
    assert_eq!(
        env_value(&command, "WARP_INITIAL_HISTFILESIZE"),
        Some(Some(BASH_HISTORY_SIZE_SENTINEL.to_owned()))
    );
    assert_eq!(
        env_value(&command, "WARP_INITIAL_HISTSIZE"),
        Some(Some(BASH_HISTORY_SIZE_SENTINEL.to_owned()))
    );
}

#[test]
fn host_non_bash_command_does_not_set_history_size_sentinels() {
    let command = build_host_shell_command(
        shell_starter(ShellType::Zsh, "/bin/zsh"),
        None,
        HashMap::new(),
        None,
        false,
        false,
        false,
        false,
        true,
    );

    assert_eq!(env_value(&command, "HISTFILESIZE"), None);
    assert_eq!(env_value(&command, "HISTSIZE"), None);
    assert_eq!(env_value(&command, "WARP_INITIAL_HISTFILESIZE"), None);
    assert_eq!(env_value(&command, "WARP_INITIAL_HISTSIZE"), None);
}

#[test]
fn docker_sandbox_command_sets_history_size_sentinels() {
    let docker_starter =
        DockerSandboxShellStarter::new(shell_starter(ShellType::Bash, "sbx"), None);
    let command = build_docker_sandbox_command(
        &docker_starter,
        None,
        HashMap::new(),
        false,
        false,
        false,
        false,
        true,
    );

    assert_eq!(
        env_value(&command, "HISTFILESIZE"),
        Some(Some(BASH_HISTORY_SIZE_SENTINEL.to_owned()))
    );
    assert_eq!(
        env_value(&command, "HISTSIZE"),
        Some(Some(BASH_HISTORY_SIZE_SENTINEL.to_owned()))
    );
    assert_eq!(
        env_value(&command, "WARP_INITIAL_HISTFILESIZE"),
        Some(Some(BASH_HISTORY_SIZE_SENTINEL.to_owned()))
    );
    assert_eq!(
        env_value(&command, "WARP_INITIAL_HISTSIZE"),
        Some(Some(BASH_HISTORY_SIZE_SENTINEL.to_owned()))
    );
}

#[test]
fn sandbox_cleanup_targets_one_name_and_preserves_user_files() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let sbx = root.path().join("sbx");
    std::fs::write(
        &sbx,
        r#"#!/bin/sh
test "$#" = 3 && test "$1" = rm && test "$2" = --force && test "$3" = warp-sandbox-test
"#,
    )
    .unwrap();
    std::fs::set_permissions(&sbx, std::fs::Permissions::from_mode(0o700)).unwrap();
    remove_sandbox(&sbx, "warp-sandbox-test").unwrap();
    assert!(remove_sandbox(&sbx, "different-sandbox").is_err());
    let init = root.path().join("init");
    let workspace = root.path().join("workspace");
    std::fs::create_dir(&init).unwrap();
    std::fs::create_dir(&workspace).unwrap();
    std::fs::write(init.join("init.sh"), "").unwrap();
    std::fs::write(workspace.join("user-file"), "preserve").unwrap();
    remove_sandbox_files(&init, &workspace);
    assert!(!init.exists());
    assert_eq!(
        std::fs::read_to_string(workspace.join("user-file")).unwrap(),
        "preserve"
    );
    std::fs::remove_file(workspace.join("user-file")).unwrap();
    remove_sandbox_files(&init, &workspace);
    assert!(!workspace.exists());
}

#[test]
fn pty_repeated_spawn_failures_and_exits_release_descriptors() {
    let size = SizeInfo::new_without_font_metrics(24, 80);
    // Descriptor numbers are shared across parallel tests. Use an isolated test process.
    if std::env::var_os("OWNTERM_ISOLATED_PTY_TEST").is_none() {
        let status = Command::new(std::env::current_exe().unwrap())
            .arg("pty_repeated_spawn_failures_and_exits_release_descriptors")
            .env("OWNTERM_ISOLATED_PTY_TEST", "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let mut first_fd = None;
    for cycle in 0..100 {
        let missing = Command::new("/nonexistent-ownterm-shell-for-test");
        assert!(spawn_command_in_pty(missing, &size, false).is_err());
        let mut shell = Command::new("/bin/sh");
        shell.args(["-c", "exit 0"]);
        let mut spawned = spawn_command_in_pty(shell, &size, false).unwrap();
        let fd = unsafe { File::from_raw_fd(spawned.result.leader_fd) };
        assert!(spawned.child.wait().unwrap().success());
        assert_eq!(
            fd.as_raw_fd(),
            *first_fd.get_or_insert(fd.as_raw_fd()),
            "PTY descriptor changed at cycle {cycle}"
        );
    }
}

#[test]
fn pty_exec_error_survives_descriptor_cleanup() {
    let size = SizeInfo::new_without_font_metrics(24, 80);
    let temp = tempfile::tempdir().unwrap();
    let mut missing = Command::new(temp.path().join("missing-shell"));
    missing.env_clear();
    match spawn_command_in_pty(missing, &size, true) {
        Ok(mut spawned) => {
            drop(unsafe { File::from_raw_fd(spawned.result.leader_fd) });
            let status = spawned.child.wait().unwrap();
            panic!("missing shell reported as started with eventual status {status}");
        }
        Err(err) => assert_eq!(
            err.downcast_ref::<io::Error>().unwrap().kind(),
            io::ErrorKind::NotFound
        ),
    }

    let mut removed_cwd = Command::new("/bin/sh");
    removed_cwd
        .current_dir(temp.path())
        .env_clear()
        .args(["-c", "exit 0"]);
    temp.close().unwrap();
    assert!(spawn_command_in_pty(removed_cwd, &size, true).is_err());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod lifecycle {
    use std::io::{Read, Write};

    use super::*;
    use crate::local_tty::ObservedExitStatus;

    fn start(args: &[&str], close_fds: bool) -> Pty {
        let mut command = Command::new("/bin/sh");
        command
            .env_clear()
            .env("PATH", "/bin:/usr/bin")
            .env("LC_ALL", "C")
            .env("HOME", "/nonexistent")
            .env("ENV", "/dev/null")
            .env("HISTFILE", "/dev/null")
            .env("PS1", "ready>")
            .args(args);
        attach_command(command, close_fds)
    }

    fn attach_command(command: Command, close_fds: bool) -> Pty {
        let size = SizeInfo::new_without_font_metrics(24, 80);
        let signals = Signals::new([signal_hook::consts::SIGCHLD]).unwrap();
        let info = spawn_command_in_pty(command, &size, close_fds).unwrap();
        let (result, handle) = info.into_direct();
        Pty::attach(
            unsafe { File::from_raw_fd(result.leader_fd) },
            handle,
            signals,
            None,
            &size,
        )
        .unwrap()
    }

    fn until(pty: &mut Pty, marker: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut output = String::new();
        let mut buf = [0; 1024];
        while !output.contains(marker) {
            assert!(
                Instant::now() < deadline && output.len() < 65536,
                "waiting for {marker:?} in {output:?}"
            );
            match pty.fd.read(&mut buf) {
                Ok(0) => panic!("unexpected EOF before {marker:?} in {output:?}"),
                Ok(n) => output.push_str(&String::from_utf8_lossy(&buf[..n])),
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(1))
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => panic!("reading PTY before {marker:?}: {err}, output {output:?}"),
            }
        }
        output
    }

    fn expect_exit(pty: &mut Pty, code: i32) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(ChildEvent::Exited(status)) = pty.next_child_event() {
                assert_eq!(status, ObservedExitStatus::Code(code));
                return;
            }
            // Darwin can wait for the PTY master to drain the shell's final output before
            // completing close. Keep servicing reads until the child exit notification arrives.
            let mut buf = [0; 1024];
            match pty.fd.read(&mut buf) {
                Ok(_) => {}
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) || err.raw_os_error() == Some(libc::EIO) => {}
                Err(err) => panic!("draining shell output: {err}"),
            }
            assert!(
                Instant::now() < deadline,
                "no child exit event for {}",
                pty.get_pid()
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn bash_command(home: &Path) -> Command {
        let mut command = Command::new("/bin/bash");
        command
            .env_clear()
            .env("HOME", home)
            .env("PATH", "/bin:/usr/bin")
            .env("LC_ALL", "C")
            .env("HISTFILE", "/dev/null")
            .env("INPUTRC", "/dev/null")
            .env("PS1", "fixture>")
            .current_dir(home)
            .arg("--noprofile");
        command
    }

    #[test]
    fn pty_deleted_working_directory_recovers_to_clean_interactive_shell() {
        let home = tempfile::tempdir().unwrap();
        let home_path = home.path().canonicalize().unwrap();
        let project = home_path.join("deleted project");
        std::fs::create_dir(&project).unwrap();
        let starter = ShellStarter::Direct(shell_starter(ShellType::Bash, "/bin/bash"));
        let directory = || {
            starter
                .recovery_working_directory(project.to_str(), home_path.to_str())
                .unwrap()
        };
        assert_eq!(directory(), (project.to_str().unwrap().to_owned(), false));
        std::fs::remove_dir(&project).unwrap();
        let (recovered, fallback) = directory();
        assert!(fallback);
        assert_eq!(Path::new(&recovered), home_path);
        std::fs::write(home_path.join(".bashrc"), "exit 97\n").unwrap();
        std::fs::write(home_path.join(".bash_profile"), "exit 98\n").unwrap();
        let mut command = bash_command(&home_path);
        command.current_dir(recovered).args(["--norc", "-i"]);
        let mut pty = attach_command(command, true);
        until(&mut pty, "fixture>");
        pty.fd.write_all(b"pwd -P\n").unwrap();
        let output = until(&mut pty, "fixture>");
        assert!(
            output
                .lines()
                .any(|line| line == home_path.to_str().unwrap()),
            "{output:?}"
        );
        pty.fd.write_all(b"exit 0\n").unwrap();
        expect_exit(&mut pty, 0);
    }

    #[test]
    fn pty_interactive_bash_resumes_slow_rc_and_survives_syntax_error() {
        let home = tempfile::tempdir().unwrap();
        let startup = home.path().join(".bashrc");
        // Synchronize on the shell's read instead of relying on host-specific startup timing.
        std::fs::write(
            &startup,
            "echo rc-waiting\nread -r answer\nexport RC_ANSWER=$answer\nPS1=fixture\\>\nif then\n",
        )
        .unwrap();
        let mut command = bash_command(home.path());
        command.arg("--rcfile").arg(&startup).arg("-i");
        let mut pty = attach_command(command, true);
        let pending = until(&mut pty, "rc-waiting");
        assert!(!pending.contains("fixture>"));
        pty.on_resize(&SizeInfo::new_without_font_metrics(31, 99));
        pty.fd.write_all(b"resumed\n").unwrap();
        let prompt = until(&mut pty, "fixture>");
        assert!(prompt.contains("syntax error"), "{prompt:?}");
        pty.fd
            .write_all(b"echo rc:$RC_ANSWER; stty size\n")
            .unwrap();
        let result = until(&mut pty, "fixture>");
        assert!(
            result.contains("rc:resumed") && result.contains("31 99"),
            "{result:?}"
        );
        pty.fd.write_all(b"exit 0\n").unwrap();
        expect_exit(&mut pty, 0);
    }

    #[test]
    fn pty_panel_close_releases_running_and_stopped_foreground_jobs() {
        #[cfg(target_os = "linux")]
        {
            // A container's PID 1 may never reap orphaned grandchildren. Isolate subreaper
            // status so unrelated tests and their process trees are unaffected.
            if std::env::var_os("OWNTERM_ISOLATED_PTY_REAPER").is_none() {
                let status = Command::new(std::env::current_exe().unwrap())
                    .arg("pty_panel_close_releases_running_and_stopped_foreground_jobs")
                    .arg("--nocapture")
                    .env("OWNTERM_ISOLATED_PTY_REAPER", "1")
                    .status()
                    .unwrap();
                assert!(status.success());
                return;
            }
            assert_eq!(
                unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) },
                0
            );
        }
        for suspend in [false, true] {
            let mut pty = start(&["-i"], true);
            let shell = pty.get_pid() as libc::pid_t;
            until(&mut pty, "ready>");
            pty.fd.write_all(b"stty -echo\n").unwrap();
            until(&mut pty, "ready>");
            pty.fd.write_all(b"/bin/bash --noprofile --norc -c 'echo child:$$; echo child-ready; read -t 15 value'\n").unwrap();
            let output = until(&mut pty, "child-ready");
            let job = unsafe { libc::tcgetpgrp(pty.get_fd()) };
            assert!(
                job > 1
                    && job != shell
                    && output.lines().any(|line| line == format!("child:{job}")),
                "{output:?}"
            );
            if suspend {
                pty.fd.write_all(b"\x1a").unwrap();
                until(&mut pty, "ready>");
                assert_eq!(unsafe { libc::tcgetpgrp(pty.get_fd()) }, shell);
            }
            pty.kill().unwrap();
            assert_eq!(
                unsafe { libc::waitpid(shell, ptr::null_mut(), libc::WNOHANG) },
                -1
            );
            assert_eq!(
                io::Error::last_os_error().raw_os_error(),
                Some(libc::ECHILD)
            );

            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                #[cfg(target_os = "linux")]
                if unsafe { libc::waitpid(job, ptr::null_mut(), libc::WNOHANG) } == job {
                    break;
                }
                if unsafe { libc::kill(job, 0) } == -1
                    && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
                {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "job {job} remained after panel close, suspended={suspend}"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    #[test]
    fn pty_failing_and_blocked_startup_files_can_exit_or_be_closed() {
        let home = tempfile::tempdir().unwrap();
        let startup = home.path().join("startup.sh");
        let args = ["-c", ". \"$1\"", "sh", startup.to_str().unwrap()];
        std::fs::write(&startup, "echo rc-failed; exit 19").unwrap();
        let mut failed = start(&args, true);
        until(&mut failed, "rc-failed");
        expect_exit(&mut failed, 19);
        drop(failed);

        std::fs::write(&startup, "echo rc-blocked; read input").unwrap();
        let mut blocked = start(&args, true);
        until(&mut blocked, "rc-blocked");
        let pid = blocked.get_pid() as libc::pid_t;
        blocked.kill().unwrap();
        assert_eq!(
            unsafe { libc::waitpid(pid, ptr::null_mut(), libc::WNOHANG) },
            -1
        );
        assert_eq!(
            io::Error::last_os_error().raw_os_error(),
            Some(libc::ECHILD)
        );
    }

    #[test]
    fn pty_job_control_resize_eof_and_panel_shutdown_100_cycles() {
        if std::env::var_os("OWNTERM_ISOLATED_JOB_CONTROL").is_none() {
            let status = Command::new(std::env::current_exe().unwrap())
                .arg("pty_job_control_resize_eof_and_panel_shutdown_100_cycles")
                .arg("--nocapture")
                .stderr(Stdio::inherit())
                .env("OWNTERM_ISOLATED_JOB_CONTROL", "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        // Avoid scanning up to a million unused descriptors on every fork in this isolated child.
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        assert_eq!(
            unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) },
            0
        );
        limit.rlim_cur = limit.rlim_cur.min(4096);
        assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) }, 0);
        let source = File::open("/dev/null").unwrap();
        let inherited =
            utils::cvt(unsafe { libc::fcntl(source.as_raw_fd(), libc::F_DUPFD, 64) }).unwrap();
        let sentinel = unsafe { File::from_raw_fd(inherited) };
        let check = format!("test -e /dev/fd/{inherited}");
        for (close, expected) in [(false, 0), (true, 1)] {
            let mut probe = start(&["-c", &check], close);
            expect_exit(&mut probe, expected);
        }
        drop(sentinel);
        drop(source);
        let count_fds = || std::fs::read_dir("/dev/fd").unwrap().count();
        let baseline = count_fds();
        for cycle in 0..100 {
            let mut pty = start(&["-i"], true);
            let pid = pty.get_pid() as libc::pid_t;
            until(&mut pty, "ready>");
            pty.fd.write_all(b"stty -echo\n").unwrap();
            until(&mut pty, "ready>");
            pty.on_resize(&SizeInfo::new_without_font_metrics(37, 115));
            // On Darwin, the first blocking read after SIGCONT can return EINTR.
            pty.fd.write_all(b"stty size; /bin/sh -c 'echo JOB:$$; for i in 1 2 3 4; do if read item; then echo $item; fi; done'\n").unwrap();
            let output = until(&mut pty, "JOB:");
            assert!(output.contains("37 115"), "{output:?}");
            let job = unsafe { libc::tcgetpgrp(pty.get_fd()) };
            assert!(job > 0 && job != pid);
            pty.fd.write_all(b"started\n").unwrap();
            until(&mut pty, "started\r\n");
            pty.fd.write_all(b"\x1a").unwrap();
            let stopped = until(&mut pty, "ready>");
            assert!(stopped.contains("Stopped"), "cycle {cycle}: {stopped:?}");
            assert_eq!(unsafe { libc::tcgetpgrp(pty.get_fd()) }, pid);
            pty.fd.write_all(b"fg\n").unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while unsafe { libc::tcgetpgrp(pty.get_fd()) } != job {
                if Instant::now() > deadline {
                    let mut buf = [0; 1024];
                    let n = pty.fd.read(&mut buf).unwrap_or_default();
                    panic!(
                        "cycle {cycle}: job {job} did not resume in shell {pid}. stopped={stopped:?}, pending={:?}",
                        String::from_utf8_lossy(&buf[..n])
                    );
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            pty.fd.write_all(b"alive\n").unwrap();
            until(&mut pty, "alive\r\n");
            pty.fd.write_all(b"\x03").unwrap();
            until(&mut pty, "ready>");
            pty.fd.write_all(b"echo status:$?\n").unwrap();
            assert!(until(&mut pty, "ready>").contains("status:130"));
            assert_eq!(unsafe { libc::kill(job, 0) }, -1);
            assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH));
            if cycle % 2 == 0 {
                pty.fd.write_all(b"\x04").unwrap();
                expect_exit(&mut pty, 0);
                drop(pty);
            } else {
                pty.kill().unwrap();
            }
            assert_eq!(
                unsafe { libc::waitpid(-1, ptr::null_mut(), libc::WNOHANG) },
                -1
            );
            assert_eq!(
                io::Error::last_os_error().raw_os_error(),
                Some(libc::ECHILD)
            );
            assert_eq!(
                count_fds(),
                baseline,
                "descriptor count changed at cycle {cycle}"
            );
        }
    }
}
