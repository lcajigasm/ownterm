# Checking release clients before packaging

The [release workflow](../.github/workflows/release.yml) downloads the GUI and
TUI artifacts for each target in a read-only job without signing credentials.
It records the source revision, target and both SHA-256 digests. The same bytes
must still be present after execution, at Linux and Windows package assembly,
and at archive staging. macOS signing changes those bytes. The signed files
and final archives require their own verification.

| Job | Required evidence | Further checks |
| --- | --- | --- |
| Linux ARM64 and x86_64 | ELF machine, network namespace, syscall controls, interactive PTY, Xvfb window, catalog, aborted and restarted clients | Installed packages, Wayland and real GPU |
| macOS ARM64 and x86_64 | Mach-O CPU type, kernel sandbox records, fresh and inherited profiles, interrupted session, restart and diagnostics | Both jobs use macos-15. An Intel client running under translation does not establish native Intel compatibility. Verify the signed app and DMG separately. |
| Windows x86_64 | PE32+ machine, [PowerShell child and interactive ConPTY](release-verification.md#interactive-windows-checks), CLI configuration, local workflows and rejected hosted commands | Inherited service probes cover specific endpoints. Full traffic tracing and installed packages still require separate tests. |

## Linux reproducibility

Use a disposable Linux VM with Xvfb, xauth, xdotool, tmux, Zsh, strace, iproute2,
Mesa and the client runtime libraries. The regular CI job creates a network
namespace with loopback via unshare. Release CI creates the namespace before
dropping privileges and runs the same client suite. Run from the repository root.

```sh
python3 -B script/ci/test_network_guard.py
OWNTERM_REQUIRE_NETWORK_ISOLATION=1 OWNTERM_CHECK_ABORT_RESTART=1 \
  bash script/test_network_denied.sh /path/to/ownterm-tui /path/to/ownterm
```

Each client also runs with five separate startup profiles. They cover an empty
home, legacy preferences, inherited CLI and reporting variables, an expired
export token, and unreachable service URLs. Each profile must run the Zsh prompt
probe. The unreachable case pauses and resumes the client with SIGSTOP and
SIGCONT. OS sleep, network transitions and interactive user commands require
separate testing. A synthetic credential split across file read boundaries must
still be detected by the profile scan.

The abort check sends SIGABRT only to the client it just launched. Use a
disposable runner because the OS can capture crash diagnostics. It sets the
core size limit to zero, creates a fresh profile per client, requests reporting
in synthetic settings and supplies fake credentials and reporting endpoints.
The prompt hook must run a test command with a session ID. After the signal,
the same executable must start in that profile under a new PID and run the test
command again. A failure to render, a missing process trace, a matching credential in the
profile or an Internet socket destination fails the check. See
[the macOS probe](macos-oss-audit.md) for the separate SIGKILL procedure.

When testing legacy preferences, the Linux fixture creates both historical dot
directories and active XDG settings. It watches `ownterm/settings.toml` for the
GUI and `owntermtui/cli/settings.toml` for the TUI under XDG_CONFIG_HOME. An inotify
content read must occur during the first launch, before the driver scans the
profile for its synthetic credential. Reading the other client's settings or
checking only metadata fails this control.

## Published baseline tested locally

On Ubuntu 24.04 ARM64 with the published 0.13.5 binaries, both clients read their
legacy settings and reached a shell. With additional inherited variables, the TUI
aborted and restarted successfully. The GUI rejected the invalid WARP_OUTPUT_FORMAT
before opening a window. This is a startup failure in the published baseline.
The working tree parses the OSS arguments separately. Repeat both cases on the
new Linux clients.


The v0.13.5 Linux ARM64 tarball had SHA-256
`cf196010053613082ee2df693c97cd16c824ce28e3516f430be101c82bc5fabd`.
The GUI digest was `68ed083b7de5f64e36afb7d387093f4cae04574efa3820c7480f7d8a403e3555`
and the TUI digest was `857c1f105614a86f300b5889245afe374a60ff26e8247eef9a84da278ed447fa`.

On Ubuntu 24.04 ARM64 in Docker with `--network none --init --ulimit core=0`,
the installer staged both files. Eight detector tests, the negative controls,
offline version, one loopback GET to `/v1/models` and both clean interactive
sessions passed. A live catalog query to a closed local port was correctly
rejected by the detector.

The first SIGABRT restart test checked only rendering. Requiring a shell prompt
exposed **two attempted connections to 127.0.0.1 port 9** in the published
TUI, one per process. The guard correctly failed the stronger test. A second
trace with process creation events attributed both calls to threads of
`ownterm-tui`. Both clients reached the prompt again after abort. The current
source uses `ownterm-disabled` for inactive services. Keep the failed baseline
separate from verification of the new Linux binaries.

The Ubuntu 22.04 ARM64
loader reported missing GLIBC_2.38 and GLIBC_2.39 even though its exit code was
zero. The installer rejected the update and retained both previous files.

These observations verify the detector using published binaries. The release
job must run again on the candidate. A baseline run cannot establish results for
new CLI commands or a future package.
