"""Run reviewed integration cases under the macOS IP sandbox with temporary profiles."""

import argparse
import json
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

CASES = {
    "shell": (
        "test_single_command",
        "test_block_metadata_received",
        "test_ctrl_c",
    ),
    "completion": (
        "test_function_completions",
        "test_builtin_completions",
        "test_keyword_completions",
        "test_native_shell_completions_menu",
        "test_command_runs_cleanly_after_native_shell_completion",
        "test_native_shell_completions_used_when_no_bundled_spec",
        "test_native_shell_completions_skipped_when_a_bundled_spec_answers",
        "test_completions_as_you_type_one_matching_entry_tab",
    ),
    "editing": (
        "test_executable_completions",
        "test_accepting_completion_inserts_space",
        "test_completions_as_you_type",
        "test_completions_as_you_type_execute_on_enter",
        "test_custom_open_completions_menu_binding",
    ),
    "navigation": (
        "test_removing_tabs_out_of_order",
        "test_session_navigation_recency_change_tab",
        "test_session_navigation_recency_navigate_to_tab",
        "test_create_session_with_new_tab_while_bootstrapping",
        "test_new_window_inherits_previous_session_directory",
        "test_pane_group_state_multi_pane",
        "test_pane_group_state_close_pane",
    ),
    "restoration": (
        "test_restore_single_closed_pane",
        "test_restore_multiple_closed_panes",
        "test_closed_panes_cleared_on_rearrangement",
        "test_tab_closes_when_last_visible_pane_closed",
        "test_cycle_active_tab_color_with_keybinding",
    ),
    "settings": (
        "test_change_font_size",
        "test_add_theme_to_warp_config",
        "test_settings_file_hot_reload_applies_new_values",
        "test_settings_error_banner_on_reload_with_invalid_toml",
        "test_settings_error_banner_on_reload_with_invalid_value",
    ),
    "profiles": (
        "test_with_launch_config_with_active_tab_index",
        "test_with_launch_config_with_active_pane",
        "test_with_launch_config_with_no_active_pane",
        "test_launch_config_restores_tab_groups",
        "test_launch_config_restores_tab_groups_into_active_window",
        "test_launch_config_restores_pinned_tab_group_into_pinned_prefix",
    ),
    "drag": (
        "test_reorder_tabs_with_drag",
        "test_detach_tab_to_new_window_with_drag",
        "test_attach_tab_to_other_window_and_continue_drag",
        "test_single_tab_handoff_continues_drag",
        "test_multi_tab_drag_back_to_source_and_out_again",
    ),
    "pipeline": ("test_shell_block_metadata_pipeline",),
    "subshell": (),
}
SPECIAL = {
    ("zsh", "shell"): (
        "test_zsh_bootstraps_with_nounset_option",
        "test_zsh_cursor_mode_vi_bindings_do_not_corrupt_commands",
    ),
    ("bash", "shell"): (
        "test_custom_ps1_expansion_bash",
        "test_bash_honor_ps1_expands_dynamic_prompt_once",
        "test_histcontrol_env_var",
    ),
    ("zsh", "completion"): (
        "test_zsh_native_completions_without_compinit_use_filepaths",
    ),
    ("bash", "subshell"): ("test_can_bootstrap_local_zsh_subshell",),
    ("zsh", "subshell"): ("test_can_bootstrap_local_bash_subshell",),
}
SUCCESS_STEP = re.compile(
    rb"Test step '.*?' succeeded(?: after [0-9]+ attempts)?\.", re.DOTALL
)
SANDBOX = '(version 1)(allow default)(deny network-outbound (remote ip "*:*"))'


def outcome(status, output, tags):
    if status:
        return "failed"
    if b"Skipping test ..." in output:
        return "skipped"
    if b"canceled, running on_finish" in output:
        return "canceled"
    if not tags.is_file() or not SUCCESS_STEP.search(output):
        return "incomplete"
    return "passed"


def run(binary, shell, case, *, palette_capture=None, legacy_menu=False):
    start = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="ownterm-shell-") as home:
        tags = Path(home) / "tags.json"
        env = {
            "PATH": f"{shell.parent}:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin",
            "HOME": home,
            "TMPDIR": home,
            "WARP_INTEGRATION": "1",
            "LANG": "en_US.UTF-8",
            "SHELL": str(shell),
            "WARP_SHELL_PATH": str(shell),
            "RUNTIME_TAGS_OUTPUT_FILE": str(tags),
        }
        if case == "test_ownterm_oss_menus":
            env["WARPUI_USE_REAL_DISPLAY_IN_INTEGRATION_TESTS"] = "1"
            env["CFFIXED_USER_HOME"] = home
            fixture = Path(home) / "import.env"
            fixture.write_text(
                "provider=compatible\nmodel=imported\nbase_url=http://127.0.0.1:19876/v1\napi_key_env=FIXTURE_IMPORT\n"
            )
            fixture.chmod(0o600)
            env["OWNTERM_UI_IMPORT"] = str(fixture)
            if legacy_menu:
                from offline_sessions import profile

                env = profile(Path(home), "abort") | env
        try:
            result = subprocess.run(
                ["/usr/bin/sandbox-exec", "-p", SANDBOX, binary, case],
                cwd=home,
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                timeout=130,
                check=False,
            )
            state = outcome(result.returncode, result.stdout, tags)
            if legacy_menu:
                from offline_sessions import verify_files

                verify_files(Path(home))
            if palette_capture is not None and case == "test_ownterm_oss_menus":
                captures = list(Path(home).rglob("ownterm-palette.png"))
                for line in result.stdout.splitlines():
                    if b"VideoRecorder" in line or b"Test artifacts directory" in line:
                        print(
                            line.decode(errors="replace").replace(home, "<tmp>")[:260]
                        )
                if len(captures) != 1:
                    raise RuntimeError(
                        "Renderer did not produce the expected palette image"
                    )
                if len(captures) == 1 and not captures[0].is_symlink():
                    with palette_capture.open("xb") as file:
                        file.write(captures[0].read_bytes())
                    profiles = captures[0].with_name("ownterm-profiles.png")
                    if profiles.is_file() and not profiles.is_symlink():
                        with palette_capture.with_suffix(".profiles.png").open(
                            "xb"
                        ) as file:
                            file.write(profiles.read_bytes())
            status = result.returncode
            steps = len(SUCCESS_STEP.findall(result.stdout))
            if state == "failed":
                for line in result.stdout.splitlines():
                    if (
                        b"failed after" in line
                        or b"panicked at" in line
                        or b"precondition failed" in line
                    ):
                        print(
                            line.decode(errors="replace").replace(home, "<tmp>")[:240],
                            file=sys.stderr,
                        )
        except subprocess.TimeoutExpired:
            state, status, steps = "timeout", None, None
        return {
            "case": case,
            "shell": str(shell),
            "status": state,
            "code": status,
            "steps": steps,
            "elapsed": round(time.monotonic() - start, 2),
        }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--shell", type=Path, action="append")
    parser.add_argument("--group", choices=CASES, action="append")
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("requires macOS sandbox-exec")
    binary = args.binary.resolve(strict=True)
    shells = args.shell or [Path("/bin/zsh"), Path("/bin/bash")]
    groups = args.group or [
        "shell",
        "pipeline",
        "subshell",
        "completion",
        "editing",
        "navigation",
        "restoration",
        "settings",
        "profiles",
    ]
    errors = 0
    for shell in shells:
        if (
            not shell.is_absolute()
            or shell.name not in {"bash", "zsh"}
            or not shell.is_file()
        ):
            parser.error("provide an absolute path to Bash or Zsh")
        for group in groups:
            for case in CASES[group] + SPECIAL.get((shell.name, group), ()):
                row = run(binary, shell, case)
                print(json.dumps({**row, "group": group}), flush=True)
                errors += row["status"] != "passed"
    return int(bool(errors))


if __name__ == "__main__":
    sys.exit(main())
