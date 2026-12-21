use super::AIDocumentAction;

#[test]
fn ownterm_plan_actions_keep_local_copy_export_and_editing() {
    for action in [
        AIDocumentAction::CreateWarpDriveNotebook,
        AIDocumentAction::CopyLink("https://example.invalid".into()),
        AIDocumentAction::ShowInWarpDrive,
    ] {
        assert!(action.requires_warp_drive(), "{action:?}");
    }
    for action in [
        AIDocumentAction::SendUpdatedPlan,
        AIDocumentAction::RevertToDocumentVersion,
        AIDocumentAction::CopyAsMarkdown,
        AIDocumentAction::CopyPlanId,
        AIDocumentAction::Export,
        AIDocumentAction::AttachToActiveSession,
    ] {
        assert!(!action.requires_warp_drive(), "{action:?}");
    }
}
