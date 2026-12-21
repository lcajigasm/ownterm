use warpui::EntityId;

use super::WorkspaceAction;
use crate::pane_group::TerminalPaneId;
use crate::workspace::PaneViewLocator;
use crate::workspace::tab_settings::{
    VerticalTabsDisplayGranularity, VerticalTabsPrimaryInfo, VerticalTabsTabItemMode,
    VerticalTabsViewMode,
};

#[test]
fn vertical_tabs_view_mode_change_does_not_save_workspace_state() {
    assert!(
        !WorkspaceAction::SetVerticalTabsViewMode(VerticalTabsViewMode::Compact)
            .should_save_app_state_on_action()
    );
}

#[test]
fn vertical_tabs_panel_toggle_still_saves_workspace_state() {
    assert!(WorkspaceAction::ToggleVerticalTabsPanel.should_save_app_state_on_action());
}

#[test]
fn settings_popup_toggle_does_not_save_workspace_state() {
    assert!(!WorkspaceAction::ToggleVerticalTabsSettingsPopup.should_save_app_state_on_action());
}

#[test]
fn display_granularity_change_does_not_save_workspace_state() {
    assert!(
        !WorkspaceAction::SetVerticalTabsDisplayGranularity(VerticalTabsDisplayGranularity::Panes)
            .should_save_app_state_on_action()
    );
    assert!(
        !WorkspaceAction::SetVerticalTabsDisplayGranularity(VerticalTabsDisplayGranularity::Tabs)
            .should_save_app_state_on_action()
    );
}

#[test]
fn tab_item_mode_change_does_not_save_workspace_state() {
    assert!(
        !WorkspaceAction::SetVerticalTabsTabItemMode(VerticalTabsTabItemMode::FocusedSession)
            .should_save_app_state_on_action()
    );
    assert!(
        !WorkspaceAction::SetVerticalTabsTabItemMode(VerticalTabsTabItemMode::Summary)
            .should_save_app_state_on_action()
    );
}

#[test]
fn primary_info_change_does_not_save_workspace_state() {
    assert!(
        !WorkspaceAction::SetVerticalTabsPrimaryInfo(VerticalTabsPrimaryInfo::Command)
            .should_save_app_state_on_action()
    );
    assert!(
        !WorkspaceAction::SetVerticalTabsPrimaryInfo(VerticalTabsPrimaryInfo::WorkingDirectory)
            .should_save_app_state_on_action()
    );
    assert!(
        !WorkspaceAction::SetVerticalTabsPrimaryInfo(VerticalTabsPrimaryInfo::Branch)
            .should_save_app_state_on_action()
    );
}

#[test]
fn pane_name_actions_save_workspace_state() {
    let locator = PaneViewLocator {
        pane_group_id: EntityId::new(),
        pane_id: TerminalPaneId::dummy_terminal_pane_id().into(),
    };

    assert!(WorkspaceAction::RenamePane(locator).should_save_app_state_on_action());
    assert!(WorkspaceAction::ResetPaneName(locator).should_save_app_state_on_action());
    // GH-9351: the keyboard-bindable variant must persist app state on the
    // same conditions as the locator-based one, since both ultimately drive
    // `rename_pane` which mutates `pane_configuration`.
    assert!(WorkspaceAction::RenameActivePane.should_save_app_state_on_action());
}

#[test]
fn ownterm_oss_workspace_action_policy_preserves_local_tools() {
    use super::{
        CommandSearchOptions, PaletteMode, PaletteSource, SettingsSection, SettingsTabAction,
    };
    use crate::search::QueryFilter;

    for action in [
        #[cfg(debug_assertions)]
        WorkspaceAction::OpenOpenWarpLaunchModal,
        #[cfg(debug_assertions)]
        WorkspaceAction::ResetOpenWarpLaunchModalState,
        WorkspaceAction::Crash,
        WorkspaceAction::Panic,
        WorkspaceAction::ToggleAIAssistant,
        WorkspaceAction::ClickedAIAssistantIcon,
        WorkspaceAction::ShowAIAssistantWarmWelcome,
        WorkspaceAction::ClickedAIAssistantWarmWelcome,
        WorkspaceAction::AddAmbientAgentTab,
        WorkspaceAction::ShowUpgrade,
        WorkspaceAction::AttemptLoginGatedAIUpgrade,
        WorkspaceAction::OpenPromptSuggestionsUnavailableModal,
        WorkspaceAction::ImportToTeamDrive,
        WorkspaceAction::CreatePersonalNotebook,
        WorkspaceAction::OpenShareSessionModal(0),
        WorkspaceAction::CheckForUpdate,
        WorkspaceAction::CopyAccessTokenToClipboard,
        WorkspaceAction::ShowTeamSwitcherMenu,
        WorkspaceAction::TogglePalette {
            mode: PaletteMode::WarpDrive,
            source: PaletteSource::Keybinding,
        },
        WorkspaceAction::ShowSettingsPageWithSearch {
            section: Some(SettingsSection::BillingAndUsage),
            search_query: String::new(),
        },
        WorkspaceAction::DispatchToSettingsTab(SettingsTabAction::SelectAndRefresh(
            SettingsSection::Account,
        )),
        WorkspaceAction::ShowCommandSearch(CommandSearchOptions {
            filter: Some(QueryFilter::EnvironmentVariables),
            ..Default::default()
        }),
        #[cfg(target_os = "macos")]
        WorkspaceAction::InstallOz,
    ] {
        assert!(action.requires_warp_services(), "{action:?}");
    }
    for action in [
        WorkspaceAction::DumpDebugInfo,
        WorkspaceAction::DumpHeapProfile,
        WorkspaceAction::OpenViewTreeDebugWindow,
        WorkspaceAction::ToggleShowMemoryStats,
        #[cfg(target_os = "macos")]
        WorkspaceAction::SampleProcess,
        WorkspaceAction::AddAgentTab,
        WorkspaceAction::AddDockerSandboxTab,
        WorkspaceAction::OpenMCPServerCollection,
        WorkspaceAction::ShowSettingsPage(SettingsSection::WarpAgent),
        WorkspaceAction::ShowSettingsPage(SettingsSection::Privacy),
        WorkspaceAction::SendFeedback,
        WorkspaceAction::FixSettingsWithOz {
            error_description: "invalid TOML".into(),
        },
        WorkspaceAction::ViewUserDocs,
        WorkspaceAction::ViewPrivacyPolicy,
        WorkspaceAction::ViewLatestChangelog,
        WorkspaceAction::ToggleConversationListView,
        WorkspaceAction::TogglePalette {
            mode: PaletteMode::Files,
            source: PaletteSource::Keybinding,
        },
        WorkspaceAction::ShowCommandSearch(CommandSearchOptions {
            filter: Some(QueryFilter::Workflows),
            ..Default::default()
        }),
    ] {
        assert!(!action.requires_warp_services(), "{action:?}");
    }
}
