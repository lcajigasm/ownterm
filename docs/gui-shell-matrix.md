# GUI shell integration matrix on macOS

Use a logged-in macOS session with Xcode selected. Run one matrix at a time because the integration driver uses a per-case working directory. Supply the actual shell executable paths. An installation without Homebrew can omit the last shell.

```sh
DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer CARGO_PROFILE_DEV_DEBUG=0 \
  cargo build --locked --offline -p integration --bin integration --features drag_tabs_to_windows
/bin/bash script/ci/bash_continuation_prompt.sh
/opt/homebrew/bin/bash script/ci/bash_continuation_prompt.sh
python3 -B script/ci/test_gui_shell_matrix.py
python3 -I -B script/ci/gui_shell_matrix.py target/debug/integration \
  --shell /bin/zsh --shell /bin/bash --shell /opt/homebrew/bin/bash > matrix.jsonl
python3 -I -B script/ci/gui_shell_matrix.py target/debug/integration --group drag > drag.jsonl
```

The offline build requires cached dependencies. Without `--shell`, the runner uses the system Zsh and Bash. Repeat `--group` to select a subset. Dragging requires the extra build feature. Exit status is nonzero if any case failed, timed out, skipped, canceled or failed to produce both runtime tags and a successful test step. The JSON lines include case, group, shell executable, outcome, process status, completed steps and elapsed seconds. Timing includes application startup and teardown.

Each case launches the native integration binary with a temporary home and working directory, a small environment including both `SHELL` and `WARP_SHELL_PATH`, and a sandbox that denies outbound IP connections. Local IPC remains available. The integration harness supplies its own shell fixtures. This setup tests real PTYs with scripted input. It does not measure attempted network requests or constrain all filesystem reads. Use trusted binaries and review new fixtures before adding them to the allowlist. Cases requiring personal history, SSH credentials or clipboard changes are excluded.

## Coverage

| Group | Checks |
| --- | --- |
| shell | Command execution, block metadata, Ctrl+C, Zsh nounset and vi bindings, Bash prompt expansion and HISTCONTROL |
| pipeline | Directory containing a space, synthetic virtual environment, heredoc, output, exit code 23 and elapsed time |
| subshell | Bootstrap a local Bash from Zsh or Zsh from Bash and check that integration succeeds |
| completion | Functions, builtins, keywords, native completion menu, spec precedence with fixtures, executing a command afterwards, Zsh path fallback |
| editing | Executable discovery, path insertion, aliases while typing, exact matches and custom completion shortcut |
| navigation | Tab ordering and recency, directory inheritance, concurrent panes and closing a busy pane |
| restoration | Reopen one or multiple panes, invalidate undo after rearrangement, close last pane, change tab color via keybinding |
| settings | Font size, theme discovery, hot reload and error banners for invalid settings |
| profiles | Active pane and tab, fallback focus, launch groups and pinned order |
| drag | Reorder, detach, attach, continue a drag and return to the source window |

## Local evidence

The initial Apple Silicon debug build (`b564c00bd8914ec506a8a3d7a740eb4703f2a2dfc70aa9125fbcf7b20bfb36cf`) passed all 74 combinations of shell, completion, navigation, restoration, settings and profiles on system Zsh 5.9 and Homebrew Bash 5.3.20 together. System Bash 3.2.57 passed the 14 shell and completion cases. All three shells passed all five editing cases, bringing the total to 103 passes. The ten drag cases skipped without the build feature. Two crossed subshell tests failed on an assertion limited to the block banner. The current check uses the same visibility predicate as the integration shortcut and still checks the successful bootstrap block.

The first drag-enabled build (`2a1434cf711ddeb49322ffc948e9a6cfb477a60dc9f59e96c14d773fa36eb6f5`) passed all 15 drag and three crossed subshell checks. A heredoc exposed extra `> ` prompts in Bash 3.2 command metadata. The Bash test checks that the integrated editor suppresses that default continuation prompt on Bash 3, restores it when returning to the shell prompt and preserves custom values. Bash 5 keeps its original prompt. The pipeline fixture now keeps its writer alive while Bash assigns the pipeline process group.

The corrected build (`bb49c58b888f11df4ae33e6e11a3d662f52aaace7a9b518bdc1b56bcd9dfc7e3`) passed all 29 targeted checks, including three pipeline runs per shell, the three crossed subshells and 17 shell checks. Reproduce the repetitions by adding `--group pipeline --group pipeline --group pipeline --group subshell --group shell` to the three-shell command above. Both Bash versions also passed the isolated continuation prompt test.

The separate [live pin probe](../script/ci/live_pins.py) passed with two live GUI tabs and one interactive TUI. The tabs expose independent numeric shell session IDs to the probe for 20 seconds. It checks all three persisted model choices, changes one GUI choice and clears the other with `auto`, then verifies the TUI choice remains unchanged after the GUI closes. The orchestrator restarts all three shells with the same home and verifies that the six session IDs are unique. A synthetic legacy pin for a cloud model stays inactive. Only the TUI makes inference requests, all to a loopback fixture. The server verifies the pinned model and the return to the configured default. This check does not exercise a graphical provider request.

```sh
python3 -B script/ci/tui_loopback.py target/debug/ownterm-tui target/debug/integration
```

These checks leave other shells, nested SSH, real monitor arrangements, physical drag gestures, large-repository completion latency and the packaged release for separate validation.
