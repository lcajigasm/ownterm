use super::{SharedSessionActionSource, TerminalAction};

#[test]
fn ownterm_terminal_actions_keep_local_commands_available() {
    use TerminalAction::*;
    for action in [
        OpenShareModal,
        OpenWorkflowModal,
        ContextMenu(super::ContextMenuAction::OpenWorkflowModal),
        ContextMenu(super::ContextMenuAction::OpenShareSessionModal),
        InputContextMenuItem(super::InputContextMenuAction::SaveAsWorkflow),
        OpenShareSessionModal {
            source: SharedSessionActionSource::CommandPalette,
        },
        CopySharedSessionLink {
            source: SharedSessionActionSource::CommandPalette,
        },
        OpenTeamSettingsPage,
        OpenBillingAndUsagePane,
        AttemptLoginGatedFeature,
        SetupCloudEnvironment(vec![]),
        SetupCloudEnvironmentAndStart(vec![]),
        TriggerEnvironmentSetupSelection(vec![]),
        OpenEnvironmentManagementPane,
        EnterCloudAgentView,
    ] {
        assert!(action.requires_warp_services());
    }
    for action in [
        Copy,
        CopyOutputs,
        CopyCommands,
        ShowFindBar,
        OpenModelSelector,
        OpenInlineHistoryMenu,
        OpenViewMCPPane,
        OpenRulesPane,
        ExitAgentView,
        CancelAmbientAgentTask,
    ] {
        assert!(!action.requires_warp_services());
    }
}
