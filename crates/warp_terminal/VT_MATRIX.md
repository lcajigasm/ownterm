# VT compatibility matrix

The Unix PTY [launcher](src/local_tty/unix.rs) sets `TERM=xterm-256color` and
`COLORTERM=truecolor`. The table compares the macOS 27.3 system entry
`/usr/share/terminfo/78/xterm-256color` (ncurses 6.0.20150808) with the Rust parser, grid and
input encoder. A remote host may have a different entry. Check each host separately.

## Reproduce

```sh
infocmp -V
infocmp -x -1 xterm-256color
tput -T xterm-256color cup 2 4 | od -An -tx1
tput -T xterm-256color csr 2 4 | od -An -tx1
tput -T xterm-256color setaf 196 | od -An -tx1
tput -T xterm-256color setab 196 | od -An -tx1
cargo test --locked -p warp_terminal --features local_fs --lib vt_matrix
cargo test --locked -p warp_terminal --features local_fs --lib
```

The [matrix tests](src/model/grid/vt_matrix_tests.rs) run without a shell or GPU. Additional
cases live in the [grid](src/model/grid/grid_handler_tests.rs), [encoder](src/model/escape_sequences_tests.rs)
and [parser](src/model/ansi/fuzz_tests.rs) suites. CSI means ESC followed by `[`.

| Area | Local capability and behavior | Test |
|---|---|---|
| Cursor | `cup 2 4` emits CSI 3;5H. The cursor clamps at the last cell. ESC 7 and ESC 8 save and restore its position (`sc`, `rc`). | `cursor_queries_and_saved_position` |
| Vertical margins | `csr 2 4` emits CSI 3;5r. Origin mode addresses the top margin. Scrolling preserves rows outside the region. | `origin_and_scrolling_margins` |
| Horizontal boundary | `it#8` matches default tab stops. Forward tabs honor custom stops and the last column. Left/right margin mode remains unverified. | `forward_tabs_respect_stops_and_right_margin` |
| Attributes | `bold`, `sitm`, `smul` combine. `sgr0` clears the flags and restores default colors. | `indexed_rgb_attributes_and_reset` |
| Color | `colors#256`, `setaf 196` and `setab 196` select palette entry 196. CSI 38;2;1;2;3m also sets RGB directly. This local entry lacks `Tc` and `RGB`; the launcher advertises truecolor separately. | `indexed_rgb_attributes_and_reset` |
| Status | `u7` requests cursor position. The reply uses one-based row and column as in `u6`. CSI 5n returns CSI 0n. | `cursor_queries_and_saved_position` |
| Device attributes | **Divergence**. `u9` sends CSI c. The grid replies CSI ?62c while `u8` lists CSI ?1;2c. CSI >c returns CSI >0;95;0c. | `cursor_queries_and_saved_position` |
| Mouse | `kmous` lists CSI M. Click, drag and motion tracking are mutually exclusive. Mode 1006 selects SGR reporting. | `mouse_focus_keypad_and_paste_modes`, `test_mouse_actions_to_escape_sequence` |
| Focus and paste | Private modes 1004 and 2004 toggle independently. Grid flags alone do not verify OS focus or clipboard delivery. | `mouse_focus_keypad_and_paste_modes` |
| Mode restoration | `smkx` sets application cursor and keypad modes. `rmkx` clears both. No alternate-screen switching is attempted at grid level. | `mouse_focus_keypad_and_paste_modes` |
| Synchronized output | Mode 2026 buffers a frame. The terminating sequence releases following text even with an embedded variant of the start sequence. No `Sync` capability in this entry. | `flushing_sync_frame_cannot_reactivate_buffer` |

## Recorded vttest cases

The [recordings and expected grids](../../app/src/terminal/ref_tests/data) are existing project
fixtures. Each test feeds the recorded bytes into a fresh grid at the saved size, with no history,
then compares dimensions and every cell including character, flags and colors. All ten matrix tests
passed on macOS 27.3. No new reference data was generated.

| Case | Grid (columns × rows) | Replay | Divergence from saved cells | Live vttest |
|---|---|---|---|---|
| `vttest_cursor_movement_1` | 105 × 29 | Pass | None | Pending |
| `vttest_insert` | 105 × 29 | Pass | None | Pending |
| `vttest_origin_mode_1` | 105 × 29 | Pass | None | Pending |
| `vttest_origin_mode_2` | 105 × 29 | Pass | None | Pending |
| `vttest_scroll` | 105 × 29 | Pass | None | Pending |
| `vttest_tab_clear_set` | 116 × 31 | Pass | None | Pending |

## Remaining verification

The local system had no `vttest` executable. For a live run, start `vttest` in a fresh OwnTerm
window outside a multiplexer. Record the binary version, OS, OwnTerm revision, `TERM`, `stty size`
and `infocmp -x "$TERM"` with the results. For each menu case record pass, failure or skip, plus the
observed cursor position, mismatched text or response bytes on failure. Check the original shell
after exit for mode restoration.

The [application reference suite](../../app/src/terminal/ref_tests/mod.rs) additionally exercises
alternate-screen transitions, including `saved_cursor_alt`, `alt_reset` and `wrapline_alt_toggle`.
Run `cargo test --locked -p warp --lib terminal::ref_tests` for that layer. Native focus and mouse
delivery require separate application checks. The [view tests](../../app/src/terminal/view_tests.rs)
include `focus_reporting_writes_focus_events_in_normal_screen` and
`test_alt_screen_select_with_sgr_mouse`.

## Kitty keyboard protocol

Byte expectations follow the [kitty keyboard protocol](https://sw.kovidgoyal.net/kitty/keyboard-protocol/).
Run these filters from the workspace root.

```sh
cargo test --locked -p warp_terminal --features local_fs --lib kitty_key
cargo test --locked -p warp_terminal --features local_fs --lib kitty_modifier
cargo test --locked -p warpui_core --features tui --lib key_phases
cargo test --locked -p warp_tui --lib key_phases
```

| Case | Expected wire bytes or behavior | Coverage |
| --- | --- | --- |
| Flags 10, Ctrl+A | Press `CSI 97;5u`, repeat `CSI 97;5:2u`, release `CSI 97;5:3u` | `test_keyboard_enhancement_event_types`, `kitty_key_event_bytes_and_legacy_fallback` |
| Associated text | Repeated a includes `;97` after the event field. Release omits text. | `kitty_key_event_bytes_and_legacy_fallback` |
| Left Control alone | Press `CSI 57442;5:1u`, release `CSI 57442;1:3u` | `kitty_modifier_release_clears_its_bit` |
| Legacy mode | Repeat emits normal bytes. Key up emits nothing and bypasses keybindings. | `key_phases_preserve_repeats_and_releases_bypass_keymaps`, `key_phases_forward_only_negotiated_reports_to_pty` |
| Nested flags | Push 1, set bits 2, push 8, pop restores 3. A separate grid keeps independent flags. | `kitty_keyboard_nested_negotiation_preserves_each_screen` |
| Depth limit | At depth 4096 evict the oldest frame. Popping all frames restores legacy encoding. | `kitty_keyboard_stack_evicts_oldest_entry_and_resets` |

### Local PTY observations

On macOS, with a temporary home, `TERM=xterm-256color`, and an external PTY harness
answering `CSI ? u` with `CSI ? 0 u`, Neovim 0.13.0 (`nvim --clean -n -i NONE`) emitted
`CSI ? 1049 h`, `CSI ? u`, `CSI > 3 u`, `CSI < u`, `CSI ? 1049 l` in order. With the same
editor inside tmux 3.8a on a fresh socket and `-f /dev/null`, only the two screen switches
were observed on the outer PTY among those sequences. Both exited successfully.

The external harness checks client negotiation. The two-grid test checks parser state separately.
For an end-to-end check, run both clients in OwnTerm, capture key phases and query the flags
before entry and after exit. Include simultaneous left/right modifiers and focus changes. GUI
forwarding of ordinary key releases still needs native event support. Windows skips the kitty
negotiation sequences because ConPTY cannot reliably relay the responses.
