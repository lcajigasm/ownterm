# Native OSS startup and network checks

This [macOS probe](../scripts/macos_oss_audit.py) exercises the `ownterm` and `ownterm-tui` executables directly. Use a disposable macOS test account with a graphical login, Python 3.11+, tmux, Zsh, `sandbox-exec` and access to the tagged kernel events in `/usr/bin/log stream`. No administrator rights were needed on the test host. The GUI opens windows. Use a dedicated machine for testing signed builds or real native preferences.

```sh
python3 -B scripts/test_macos_oss_audit.py
python3 -I -B scripts/macos_oss_audit.py \
  --gui target/debug/ownterm --tui target/debug/ownterm-tui \
  --catalog target/debug/ownterm-tui --idle 3
python3 -I -B scripts/macos_oss_audit.py \
  --gui target/debug/ownterm --tui target/debug/ownterm-tui \
  --catalog target/debug/ownterm-tui --case legacy --case inherited --idle 65
python3 -I -B scripts/macos_oss_audit.py \
  --gui target/debug/ownterm --tui target/debug/ownterm-tui \
  --case abort --case recovery --idle 15
python3 -I -B scripts/macos_oss_audit.py \
  --gui target/debug/ownterm --tui target/debug/ownterm-tui \
  --case database --idle 3
```

With no executable arguments, only the sandbox controls run. For a distribution check, point `--gui` at the binary inside the bundle and both TUI options at the installed TUI. Keep copies of the precise candidate binaries and record their SHA-256 digests. A successful startup row alone is insufficient. Require exit status zero, all expected rows and the final control summary with an empty `unexpected` list.

## AppKit power notifications

Build the integration runner and use a temporary home for each profile.

```sh
cargo build --locked -p integration --bin integration
python3 -I -B scripts/macos_oss_audit.py --integration target/debug/integration
```

This opt-in case posts the two workspace notifications inside the test process. It leaves the
computer awake. The OSS workspace must receive both events in order, keep the cloud handoff
controller absent, remain free of service dialogs and complete the menu and shell checks. The
runner repeats the case with legacy settings and inherited synthetic credentials. The same
tagged network guard and three negative controls surround both runs. A passing result covers the
application callback path. Physical sleep, interface changes and distribution builds need separate
checks.

The separate `database` case uses the executable without special test code. It exercises a
recoverable internal error on two consecutive launches with inherited credentials, Sentry and OTLP
settings pointing at the detector. It also checks the recovery launch with the valid database.
It does not simulate a panic. Signal handling is covered by the `abort` and `recovery` pair.

## What is measured

The child environments use a temporary home, Zsh config, working directory and scratch space. A sandbox denies writes to the actual home from the guarded process tree. The test sets `WARP_INTEGRATION` to skip login-item registration and disables keybinding saves. It does not set `OWNTERM_LOCAL_ONLY`. The binaries must start in their normal OSS channel. The GUI shell runs a synthetic check from a Zsh prompt hook. The TUI enters shell mode through a private tmux server, waits until the prompt hook sees the shell session ID, executes a marker command and accepts input again after resume.

| Profile | Stimulus |
| --- | --- |
| empty | No previous app configuration or API keys |
| legacy | Synthetic `.warp`, `.warp-dev`, `.ownterm` and `.ownterm_cli` settings requesting telemetry, crash reporting and cloud conversation storage, plus an obsolete session model |
| inherited | Synthetic Warp API key, user secret, CLI mode, invalid output format, run ID, Sentry DSN and OTLP exporter |
| expired | Synthetic cloud agent OTLP token with a 2020 expiry |
| unreachable | Local server overrides with HTTP and WebSocket ports denied by the sandbox |
| project | Resume under inherited settings, enter a fresh Git repository, verify the root, run a failing command and execute another one. Detect any unauthorized launch of the project MCP fixture |
| database | Create a healthy session, close it cleanly, isolate its SQLite files, insert a synthetic invalid database and start twice. Require fresh error and fallback diagnostics, a working shell and an unchanged fixture each time. Restore the original set, reopen, quit and require a successful read-only SQLite integrity check |
| quit | Request normal termination through NSRunningApplication for the exact GUI PID and executable, or Ctrl+D in the TUI. Require exit status zero |
| interrupted | All inherited environment fixtures and forced termination with SIGKILL |
| restart | New process in the interrupted profile with the same environment |
| abort | Explicit SIGABRT with inherited telemetry, token and server fixtures |
| recovery | New process in the abort profile with the same environment |

The last two cases are opt-in. macOS may generate local crash reports outside the temporary directory or display a dialog. Use a disposable host, with system crash sharing disabled. The release workflow runs the pair separately. The harness observes the termination signal from the GUI child status or tmux pane status before starting the next process. An unexpected signal or a normal exit in place of a crash fails the run.

Each run includes an idle interval, SIGSTOP and SIGCONT on the **test process**. Ordinary teardown terminates the GUI process group or private tmux server. Temporary data is discarded. Elapsed time includes idle and teardown.

### Network controls

The kernel stream predicate selects only sandbox messages containing a random per-run tag. Each front end and case carries a distinct suffix. IP connections and access to the local mDNSResponder Unix socket are denied. Before and after the matrix, the harness requires EPERM **and** corresponding kernel records for IPv4, IPv6 and the resolver socket. This prevents a missing monitor from being reported as success.

The optional catalog check first requires a blocked live request from `ownterm-tui` on port 29997 and a blocked command from `zsh` on port 29998. The child process name, port and case must all match. An isolated third process is then allowed to contact one ephemeral localhost port. The synthetic server must receive exactly one unauthenticated GET to `/v1/models` and the CLI must report the supplied model. Denials in any application startup profile remain failures even on those same ports. Output contains record counts, process names and ports, without prompts, user credentials or raw application logs.

### Boundaries

* Kernel sandbox reports can be coalesced or dropped. A clean run means no **observed** unexpected tagged denials. It cannot rule out every DNS API, system service, Mach IPC operation, internal timer, cached answer or exporter initialization.
* Process suspension differs from physical sleep. SIGKILL tests interrupted state recovery without invoking a crash reporter. SIGABRT exercises signal handling, but does not prove that the app emitted a report or that OS diagnostics were suppressed. A real operating system sleep/wake cycle still needs dedicated validation.
* An expired telemetry token exercises inherited variables. A saved expired account in native secure storage needs an isolated test account. The test does not write real account records or inspect a user's keychain.
* A prompt hook proves execution in the GUI PTY. It does not establish that every window, welcome view or menu is free of hosted actions. Starting in a temporary project directory does not exercise each interactive project-open path.
* Cross-platform distribution packages, updater-enabled builds and hosted CI require their own evidence. See [OSS surfaces](OSS-SURFACES.md) and the [Linux tracing guard](../script/ci/network_guard.py).

## Observations

### ARM64 optimized GUI from the development tree

On 2026-12-18, the standalone optimized GUI with SHA-256
`2d37fd5d73944b3f4c6329e917fd4b264c2b8a074baeabfa49c28c4f06d8d192`
passed nine startup cases, a SIGABRT and recovery pair, two 65-second idle checks and
the four-launch database exercise. No unexpected tagged denial was observed. This was
an intermediate build before the latest auxiliary process cancellation changes.
It was neither a signed package nor the published 0.13.5 binary.

The corresponding intermediate TUI executable with SHA-256
`77a26cce643b4dfd6e8ccae092aa78716f273548605694d98b11371d4016dc86`
passed the same 17 launches and the explicit catalog and shell attribution checks.
All four TUI runs recorded the three controls at each boundary on the first attempt.
Both executables predate the separate inference probe for named profiles.

Two earlier runs had incomplete IPv4 evidence after the test and were discarded.
The monitor now prints each incomplete series and allows up to five separately
tagged series at each boundary. All three destinations must appear together in
one series. In the successful database run, the first three closing series lacked
the IPv4 record. The fourth was complete. This loss limits the sensitivity of the
monitor. Repeat the checks with independent tracing before inferring network silence.


In a separate macOS ARM64 debug run, ten cases passed with three seconds of idle time. Both clients exited normally on request, died from each expected signal and opened a working shell after each restart in the matching profile. All six network controls were observed with no unexpected tagged denial. The first attempt stopped because tmux reported a signal name instead of a number. The harness now checks both representations.

| Debug executable | SHA-256 for the ten shutdown and recovery cases |
| --- | --- |
| ownterm | `5a955fc331b306eb13312187bd2524a0a016b7f0477761c176a0f9d70e2e8d72` |
| ownterm-tui | `951819c2ed4521f43d1809db696adb787f0df23f78c7b0bd65904111f94f3706` |

On macOS 27.3 arm64, both unbundled debug executables passed all seven startup profiles (14 sessions with three seconds of idle time). Both control triplets were observed, both explicit commands were attributed to the expected executable and port, and the fixture returned its catalog with a single request. The kernel monitor recorded zero unexpected tagged denials. All six portable test cases passed.

| Executable | SHA-256 for the 14-session run |
| --- | --- |
| ownterm | `670e7905d8af007e9bc5894373a196b952e8bf4c29ee8afe982a12faa1733edb` |
| ownterm-tui | `7ffc66e8441db28c117d2ac5546fea278fd29e79ba9e26b686dad08cd7e0b712` |

An earlier TUI attempt accepted keystrokes as soon as the UI displayed shell mode but timed out waiting for command output. The current probe waits separately for the shell readiness marker. It exercises command execution once ready. Immediate input during bootstrap needs separate coverage.

A second matrix used 65 seconds of idle time for the legacy and inherited profiles in both interfaces. All four sessions passed, the explicit command and catalog controls passed again, and the monitor recorded zero unexpected tagged denials during the longer interval.


On macOS arm64, a subsequent run added the project case and completed all 16 sessions
with three seconds of idle time, both control triplets and zero unexpected tagged denials.
The project check requires a fresh command after resume, a valid Git root and no MCP
startup marker. The first attempt was inconclusive because the kernel stream missed the
initial IPv4 control. The probe now waits for all three controls before starting the clients.
It still requires all three at the end.

| Local debug executable | SHA-256 for the 16-session run |
| --- | --- |
| ownterm | `b85ee648133b4007e0cf197066ad590cf6bf6e20fe77a2de738c3d1f65311fc1` |
| ownterm-tui | `65af9c00401978dfa8ae5323401ac6e53cc53631a788b7a0a4cb78dac2b558ff` |
