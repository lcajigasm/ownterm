"""Run native integration cases on a display, one temporary profile per process."""

import sys
from pathlib import Path

from gui_shell_matrix import run

CASES = (
    "test_single_command",
    "test_ctrl_c",
    "test_add_and_close_session",
    "test_open_and_close_settings",
    "test_session_restoration",
    "test_restore_snapshot_with_deleted_cwd",
    "test_restore_snapshot_with_background_output",
    "test_input_focused_after_executing_command",
    "test_new_session_focuses_input",
    "test_create_session_with_split_pane_while_bootstrapping",
    "test_text_input_on_block_list_while_composing",
    "test_ctrl_tab_session_switching",
    "test_exit_multiple_tabs",
)


if __name__ == "__main__":
    binary = Path(sys.argv[1]).resolve(strict=True)
    results = []
    for case in CASES:
        row = run(binary, Path("/bin/zsh"), case)
        print(row, flush=True)
        results.append(row["status"] == "passed")
    sys.exit(0 if all(results) else 1)
