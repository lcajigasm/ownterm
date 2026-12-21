#!/usr/bin/env bash
set -euo pipefail

report=$(mktemp)
trap 'rm -f "$report"' EXIT

run_group() {
  local package=$1
  shift
  local command=(cargo test --locked -p "$package" --lib)
  if [[ "$package" == warp ]]; then
    command+=(--features tui)
  elif [[ "$package" == warpui_core ]]; then
    command+=(--features tui)
  elif [[ "$package" == warp_terminal ]]; then
    command+=(--features local_fs)
  fi
  command+=(--)
  if [[ "$package" != warp_tui ]]; then
    command+=("$@")
  fi
  "${command[@]}" --format pretty --color never | tee "$report"
  python3 - "$report" "$@" <<'PY'
from pathlib import Path
import sys

passed = [line[5:-7] for line in Path(sys.argv[1]).read_text().splitlines()
          if line.startswith("test ") and line.endswith(" ... ok")]
missing = [name for name in sys.argv[2:] if not any(name in test for test in passed)]
if missing:
    sys.exit(f"No passing tests for critical filters {missing}")
PY
}

run_group warp_terminal scrollback_budget_ model::grid::grid_handler::tests local_tty:: resize_while_draining_delivers_last_size_before_each_key model::ansi::tests \
  model::image_map::tests kitty_subpixel_height_preserves_cursor iterm_fractional_percent_survives
if [[ "$(uname -s)" == Darwin ]]; then
  run_group warpui windowing::ime::tests ownterm_appkit_marked_selection
else
  run_group warpui windowing::ime::tests
fi
run_group warpui_core test_spawn_abortable_from_model test_spawn_abortable_from_view test_spawn_stream_local_from_model \
  test_spawn_stream_local_from_view_await_after_closing_window test_transfer_view_stream_continues_in_target_window \
  bounded_driver_ terminal_screen_lifecycle_ raw_mode_guard_ raw_budget_ terminal_bitmap_budget terminal_render_budget
run_group warp_cli ownterm_cli
run_group remote_server ownterm_remote_state_is_separate_from_warp_channels
run_group warp_core child_environment::tests channel::config::tests
run_group ai hooks::runner:: api_keys::tests
run_group warp_logging ownterm_bundle_filters_active_and_rotated_logs ownterm_log_link_aborts
run_group http_client external_client_omits origin_tests
run_group warp terminal::local_tty::terminal_manager::tests::pty_shutdown_ \
  terminal::view::init_project::tests:: ownterm_keeps_local_outlines ownterm_projects_page_ \
  ownterm_agent_settings_ ownterm_budget_ ownterm_openai::budget::tests::budget_ ownterm_inference_ ownterm_profiles_match_graphical_catalog_connection_and_chat cancellation_during_spawn_reaps_the_late_group local_command_executor::tests::unix:: \
  ownterm_memory_warning_stays_local_without_resource_samples ownterm_oss_remote_index_ignores_requests_without_hosted_models test_reward_modal_ oss_nav_drops_cloud_screens_and_empty_umbrellas workspace::one_time_modal_model::tests workspace::auto_handoff::tests workspace::action::tests ownterm_oss_workspace_skips_sleep_modal_and_late_handoff_callbacks ownterm_usage_totals_saturate_without_wrapping_across_requests ownterm_plan_ ownterm_model_errors_offer_provider_or_model_choices ownterm_profiles_only_activate_on_save terminal::model::image_store::tests handles_inline_iterm_image_payload ai::credential_redaction::tests ai::conversation_export::tests \
  settings::privacy::tests settings_view::privacy_page::tests terminal::safe_mode_settings::tests \
  ownterm_skips_updater_artifacts server::telemetry::tests server::cloud_objects::listener::tests \
  settings::cloud_preferences_syncer::tests ai::agent::api::ownterm_openai ai::llms::tests features::tests tui::tests \
  ownterm_never_loads_hosted_credentials_at_startup ownterm_limits_deep_links ownterm_slash_commands \
  ownterm_never_initializes_an_exporter_with_inherited_credentials \
  ownterm_password_editor_reset ownterm_form_saves_rotates_and_revokes_scoped_credentials gui_agent_interrupt_preserves_pty_target shared_session_cancel_action_ local_stop_still_ injection_interrupt_ injection_exit_prompt_ \
  queued_agent_interrupt_rechecks_session_before_sending_etx manual_tool_interrupt_only_targets_the_owned_foreground_command manual_tool_stop_requires_ ai::blocklist::permission_paths::tests ai::blocklist::permissions::tests \
  ai::mcp::file_based_manager::tests ai::mcp::file_mcp_watcher::tests ai::mcp::parsing::tests \
  ai::mcp::templatable_manager::tests ai::blocklist::hooks::pre_tool::tests \
  alt_screen_paste_uses_one_bracketed_write_and_never_submits_plain_text \
  focus_reporting_writes_focus_events_in_normal_screen \
  classifies_next_block_ids_relative_to_the_active_block history_entry_for_restored_block \
  persistence::sqlite::recovery persistence::sqlite::tests::recovery_ abrupt_exit_restores_layout_and_transcript_without_restarting_tools \
  settings_view::project_review::tests mcp_servers::list_page::project_review::tests transport_preview_omits_arguments \
  ownterm_denies_managed_children ownterm_rejects_direct_managed_child_requests \
  ai::blocklist::action_model::approval::tests permission_review::tests escaped_command_review \
  hook_denial_cancels_the_batch_before_the_next_tool_starts executing_an_unedited_run_agents_request_reuses_the_verdict \
  ai::blocklist::hooks::session::tests:: ai::mcp::reconnecting_peer::tests:: test_restore_block_that_wasnt_completed \
  ownterm_oss_rejects_direct_share_modals ownterm_oss_root_rejects_hosted_widgets ownterm_terminal_actions_keep_local_commands_available \
  ownterm_oss_workspace_action_policy ownterm_oss_workspace_skips_legacy_assistant_even_on_restore ownterm_oss_workspace_ignores_hosted_actions \
  ownterm_oss_command_search_keeps_local ownterm_oss_command_search_rejects_upgrade \
  input_budget_rejection_keeps_the_command_draft ownterm_osc_view_rechecks_queued_titles \
  ownterm_osc_view_drops_pending_file_scan ownterm_local_osc_requires_bootstrapped_local_session ownterm_local_osc_rejects_remote_commands_before_login_detection \
  ownterm_queue_ ownterm_unavailable_agent_command_keeps_draft_out_of_queue ownterm_reserves_hosted_command_names_even_when_flags_hide_them \
  ownterm_partial_profile_does_not_grant_tool_permissions ownterm_denylist_bypass_is_unavailable \
  ownterm_catalog_ only_missing_credentials_allow_initializing_an_empty_store \
  restored_layout_only_selects_a_discovered_shell_in_oss \
  test_custom_terminal_page_scroll_binding_applies_when_prompt_is_focused
run_group warp_tui root_view::tests:: terminal_session_view::handoff_tests:: allow_executes_the_exact_displayed_action \
  first_credit_gate_consumes out_of_credits_shortcut_tracks terminal_session_view::tests:: session::tests::profile_test_ mcp_menu::tests project_hook_files_can_only_be_previewed project_trust_guidance ownterm_rejects_direct_managed_child_requests terminal_content_element::tests ownterm_foreground_paste stale_user_pty_bytes multiline_paste_emits_once file_export_success_message_includes_destination_path session::tests tui_permission_prompt::tests tui_generic_tool_call_view::tests tui_shell_command_view::tests tui_file_edits_view::tests key_phases_forward unrequested_modifier
