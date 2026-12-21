# Local PTY load and shutdown

The [local event loop](src/local_tty/event_loop.rs) owns nonblocking PTY I/O on a dedicated
thread. Reading, writing and waiting on the poller happen outside the terminal mutex. Parsing takes
the per-terminal fair mutex. A synchronized frame may require a longer parser pass when it flushes.

| Resource | Limit per event loop | At the limit |
|---|---|---|
| Input, resize and control messages | 256 dequeues per turn | Wake the receiver again, including after a shell handoff |
| Consecutive resizes | One pending size per uninterrupted sequence | Replace only the pending tail. Input and control messages end the sequence |
| Local input | 16 MiB per PTY across all sender clones, pending commands and partial writes | Reject the whole submission without waiting. Reserve 4 KiB extra for Ctrl+C |
| PTY reads | 64 KiB or 256 calls per turn | Return to the poller with zero timeout while readable |
| PTY writes | 64 KiB or 256 queue iterations per turn | Keep the unsent suffix in order. Wait for readiness on a blocked writer |
| Synthesized replies | 256 KiB per parser batch, admitted only below 16 outstanding writes | Discard an excess batch as a whole. A non-reading child cannot accumulate more than 4 MiB of reply payload |
| Redraw notifications | One pending wake per listener and its clones | Reuse the pending wake. The receiver sees the latest grid |
| Child exit | Up to 16 final read bursts, at most 1 MiB | Flush pending synchronized output. Unix drains ready bytes. ConPTY polls for late named-pipe reads with a shared 100 ms deadline |
| Closing a panel | One background worker per batch | Request shutdown before releasing the manager. Collect finished threads independently. At application exit allow up to ten seconds for pending cleanup. Windows GUI additionally waits for live consoles |

The [input channel](src/local_tty/mio_channel.rs) charges 256 bytes per submission for queue overhead.
For raw input it charges the owned buffer capacity or the borrowed slice length. Commands reserve
the original length plus 64 bytes for shell framing before the controller starts the block. The
reservation follows the payload through the queue and the current write. PowerShell's kill-buffer
chord and remaining bytes share one reservation and use separate writes. The budget is an admission
limit, not a bound on total application memory. It excludes the clipboard, editor, temporary buffers,
resize and shutdown messages, synthesized replies and remote transports.

The [channel tests](src/local_tty/mio_channel_tests.rs) race 100,100 size changes against a
concurrent reader. Each of 100 keys must follow the final size of its group. Other tests cover
cloned senders, a full input budget, Ctrl+C, a shell handoff, shutdown and receiver disconnect.
The channel preserves message order. The OS can still combine window change signals.

When capacity is exhausted, the GUI and TUI report the refusal. A rejected local user command can
restore the draft in an empty editor without replacing newly typed text. Agent commands and shared
commands are never inserted into that editor. Retry after the child resumes reading or split a
large paste. The interrupt reserve admits Ctrl+C in order, so an unresponsive child can still delay
its delivery. Shutdown can abandon pending writes to the closing PTY.

## Reproduce

```sh
cargo test --locked -p warp_terminal --features local_fs --lib local_tty::event_loop::
cargo test --locked -p warp_terminal --features local_fs --lib
```

[Event-loop tests](src/local_tty/event_loop_tests.rs) exercise a blocked writer, short transfers,
single-byte reads and writes, wake coalescing, a replacement receiver, response flooding, and
concurrent redraws. The Unix tests use two socket pairs with independent pollers and real grid
handlers. One peer writes continuously while a selection reads the grid. The other receives a
1 MiB paste, an end marker and Ctrl+C. Both event threads must stop within the test deadline.
Another case signals child exit before the queued output has been parsed and checks that an
unterminated synchronized frame reaches the grid.

These tests exercise byte delivery, selection and worker shutdown. A socket pair does not exercise
terminal line discipline, signal delivery to foreground process groups, GPU rendering, UI event
latency, or Windows ConPTY. The tests do not establish frame-rate or end-to-end latency guarantees.

## Local results

On macOS 27.3 with the `local_fs` feature, the full library suite passed 594 tests with no ignored
cases. The two Unix stream tests passed for 100 additional consecutive runs of the compiled test
binary filtered to `local_tty::event_loop::tests::streams::`. Clippy passed for the crate's test
targets with `--no-deps -- -D warnings`.

## Unix PTY lifecycle

The [Unix lifecycle tests](src/local_tty/unix_tests.rs) run real shells on `openpty` pairs.
Run the following on macOS or Linux with a working `/bin/sh`, `stty`, job control and `/dev/fd`.

```sh
cargo test --locked -p warp_terminal --features local_fs --lib local_tty::unix::tests::
```

The 100-cycle job-control test runs in a separate process to isolate child status and descriptor
counts. Only this process lowers its soft descriptor limit to at most 4096. A control check exposes
one intentionally inheritable descriptor to the shell with descriptor cleanup disabled, then checks
that enabling cleanup hides it. Each cycle uses the production direct PTY spawn and handle, with
descriptor cleanup enabled and shell integration disabled.

1. Launch `/bin/sh -i` with an empty inherited environment and an explicit test prompt.
2. Resize from 24×80 to 37×115 and query the slave dimensions with `stty size`.
3. Start another shell as a foreground job and verify it reads from the terminal.
4. Type Ctrl+Z and check foreground group ownership returns to the interactive shell. Run `fg`,
   check the original foreground group resumes and send a second line to the child.
5. Type Ctrl+C and verify the shell reports 130 and the child process no longer exists.
6. Alternate Ctrl+D with the explicit `Pty::kill` shutdown path. Check for exit code 0 on EOF.
   Require `waitpid` to report no remaining direct children and `/dev/fd` to match baseline each time.

Additional cases check missing executables, a removed working directory, a sourced startup file
exiting with status 19, and shutdown while a startup file blocks on input. The missing-executable
regression uses `close_fds=true`. It reproduced a false successful spawn before the fix because the
pre-exec descriptor cleanup closed Rust's error pipe before `exec` could report failure.

This covers the direct Unix backend. It does not drive the panel UI, exercise the server-owned
backend, launch a Docker sandbox, suspend the host OS, test detached descendants or validate ConPTY.
The startup fixtures explicitly source a temporary file. They do not load user configuration.

On macOS 27.3 the targeted eight Unix tests passed in 36.42 seconds. A separate complete
`warp_terminal` library run with `local_fs` passed 606 tests, with zero skipped, in 35.61 seconds.
Both runs included the 100-cycle test.

On Linux ARM64 the eight Unix tests passed in 2.37 seconds. The full library suite passed 606
tests in 2.15 seconds with zero failures and zero skipped. Both runs included the same 100-cycle
test. The environment was Ubuntu 22.04.5, LinuxKit 7.0.14, Rust 1.94.0 and `/bin/sh` linked to
dash. Docker supplied a disposable environment with 3 CPUs and 4 GiB RAM. The build and tests
used the workspace sources and lockfile offline with no host mounts. These are execution times
after compilation and do not measure shell startup latency. Windows remains unverified.

## macOS display and input

Run the following on a Mac with a display and Metal support.

```bash
cargo build --locked -p integration --bin integration
python3 -B script/ci/gui_oss_dispatch.py target/debug/integration
python3 -B script/ci/gui_pty_input_budget.py target/debug/integration
cargo build --locked -p warp --bin ownterm
python3 -B script/ci/gui_oss_stress.py target/debug/ownterm
```

The first probe runs the integration binary on the OSS channel with a temporary
home and outbound IP traffic blocked. It rejects hosted authentication errors.
Drag across live output and invoke Copy and Split Pane Right through AppKit.
Once both processes are active, open the command palette from the native menu,
close it and assert that input returns to the raw reader. Paste 1 MiB of ordered
offsets through Edit → Paste and interrupt the reader. A new command must leave
the expected file after the next prompt. Closing the focused session from File
must leave one visible pane. Undo can retain a hidden pane. Interrupt the writer
and check that its burst count increased during and after the paste.

On macOS ARM64 the writer advanced from 97 to 130 to 157 bursts. The reader
received all 1,048,576 bytes.

The second probe repeats the split with a raw PTY reader that pauses for two seconds while the
writer stays active. It tests a paste one byte below the raw payload limit (16,776,959 bytes)
and another one byte above (16,776,961 bytes). The first must arrive in order, the second must
deliver zero bytes, and both must allow Ctrl+C, a subsequent command and closing the split.
The integration clipboard and test actions exercise the actual GUI event handling. The test
does not inspect the error toast visually.

The third probe runs the OSS executable directly. It tests a PTY response
and concurrent output in a restored split independently of the integration
bindings. These probes do not measure GPU frame latency or test the physical keyboard.

### Input budget results

On macOS the integration binary before the limit delivered bytes from the oversized paste,
triggering the negative control. With the limit the two cases passed together in 23.89 seconds.
The raw PTY received all 16,776,959 bytes in the first case and zero in the second. Both runs
confirmed the other pane made progress during the two-second pause, the reader and writer
received Ctrl+C, and a new command succeeded after the reader exited.

The matching local terminal library run passed 609 tests, including the two input-budget cases.
The controller test `input_budget_rejection_keeps_the_command_draft_and_does_not_start_a_block`
also passed. It verifies the rejection event carries the user draft, neither a command prefix nor
a lifecycle start occurs on refusal, and submission succeeds after capacity returns. Windows
ConPTY and native system clipboard and menu events remain unverified.

## Windows ConPTY

Run on a native Windows x86-64 checkout with the packaged ConPTY DLL and OpenConsole assets in place. The tests use the current test executable as the console program. No interactive PowerShell profile is needed.

```powershell
cargo test --locked -p warp_terminal --features local_fs --lib local_tty::windows:: -- --test-threads=1 --format pretty --color never
```

Check for both named tests in the output.

- `conpty_lifecycle_100_cycles` checks startup, resize, Ctrl+C, process exit and handle counts over repeated cycles.
- `conpty_concurrent_output_paste_and_interrupt` starts two ConPTY sessions under the same poller. The reader must receive 1,048,576 bytes in order, observe Ctrl+C, accept another input and signal process exit while the writer continues. The writer must then close with output still pending. A supervising process limits the test to 90 seconds.

The Windows-target type check of the terminal tests passed from macOS ARM64 using Rust 1.100.1, the Windows GNU LLVM target and Zig 0.14.1. This checks Rust types and platform guards only. Native execution, PowerShell, cmd, WSL and GPU interaction require Windows.
