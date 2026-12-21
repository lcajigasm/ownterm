use super::{
    ALREADY_SETUP_TEXT, InitProjectBlockAction, InitStepKind, ONBOARDING_TEXT, model::InitStep,
    welcome_text,
};

#[test]
fn ownterm_project_setup_omits_cloud_environment_and_rejects_direct_actions() {
    assert!(InitStep::environment_setup().is_none());
    assert!(!InitProjectBlockAction::StartCreateEnvironment.available());
    assert!(!InitProjectBlockAction::SkipCreateEnvironment.available());
    assert!(InitProjectBlockAction::GenerateRules.available());
    assert!(InitProjectBlockAction::SkipRules.available());
    assert!(InitProjectBlockAction::SkipLanguageServers.available());
    assert!(!InitProjectBlockAction::ViewCodebaseContextStatus.available());
    assert!(!InitProjectBlockAction::IndexCodebase("project".into()).available());
    assert!(!InitProjectBlockAction::SkipIndex.available());
    assert!(!welcome_text(false).contains("Warp"));
    assert_eq!(welcome_text(true), ALREADY_SETUP_TEXT);
}

#[test]
fn hosted_project_setup_retains_cloud_environment_step() {
    let _channel = crate::workspace::hosted_workspace_fixture();
    let step = InitStep::environment_setup().expect("hosted environment step");
    assert_eq!(step.kind, InitStepKind::CreateEnvironment);
    assert!(InitProjectBlockAction::StartCreateEnvironment.available());
    assert!(InitProjectBlockAction::SkipCreateEnvironment.available());
    assert_eq!(welcome_text(false), ONBOARDING_TEXT);
}
