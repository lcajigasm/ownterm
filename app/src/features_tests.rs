use std::collections::HashSet;

use super::{FeatureFlag, apply_ownterm_feature_policy};

#[test]
fn ownterm_policy_keeps_local_agent_and_removes_business_features() {
    let mut flags = HashSet::from([
        FeatureFlag::AgentMode,
        FeatureFlag::APIKeyManagement,
        FeatureFlag::SoloUserByok,
        FeatureFlag::CloudMode,
        FeatureFlag::BillingAndUsagePageV2,
    ]);

    apply_ownterm_feature_policy(&mut flags);

    assert!(flags.contains(&FeatureFlag::AgentMode));
    assert!(flags.contains(&FeatureFlag::APIKeyManagement));
    assert!(flags.contains(&FeatureFlag::SoloUserByok));
    assert!(!flags.contains(&FeatureFlag::CloudMode));
    assert!(!flags.contains(&FeatureFlag::BillingAndUsagePageV2));
}

#[test]
fn ownterm_policy_enables_local_agent_features_from_an_empty_set() {
    let mut flags = HashSet::new();

    apply_ownterm_feature_policy(&mut flags);

    assert!(flags.contains(&FeatureFlag::AgentMode));
    assert!(flags.contains(&FeatureFlag::APIKeyManagement));
    assert!(flags.contains(&FeatureFlag::SoloUserByok));
}

#[test]
fn ownterm_policy_removes_features_backed_by_warp_services() {
    let service_backed = [
        FeatureFlag::CocoaSentry,
        FeatureFlag::LogExpensiveFramesInSentry,
        FeatureFlag::WithSandboxTelemetry,
        FeatureFlag::SendTelemetryToFile,
        FeatureFlag::RecordAppActiveEvents,
        FeatureFlag::AutoupdateUIRevamp,
        FeatureFlag::RuntimeFeatureFlags,
        FeatureFlag::ForceLogin,
        FeatureFlag::CloudObjects,
        FeatureFlag::FetchChannelVersionsFromWarpServer,
        FeatureFlag::AgentModeAnalytics,
        FeatureFlag::SharedWithMe,
        FeatureFlag::AIGeneratedOnboardingSuggestions,
        FeatureFlag::WarpPacks,
        FeatureFlag::GlobalAIAnalyticsBanner,
        FeatureFlag::BuildPlanAutoReloadPostPurchaseModal,
        FeatureFlag::ProviderCommand,
        FeatureFlag::IntegrationCommand,
        FeatureFlag::ArtifactCommand,
        FeatureFlag::CloudModeHostSelector,
        FeatureFlag::Autoupdate,
        FeatureFlag::Changelog,
        FeatureFlag::CrashReporting,
        FeatureFlag::SshRemoteServer,
        FeatureFlag::RemoteCodebaseIndexing,
        FeatureFlag::CustomModelRouters,
        FeatureFlag::CreatingSharedSessions,
        FeatureFlag::ViewingSharedSessions,
        FeatureFlag::AgentSharedSessions,
        FeatureFlag::SharedBlockTitleGeneration,
        FeatureFlag::PredictAMQueries,
        FeatureFlag::GlobalAIAnalyticsCollection,
        FeatureFlag::SuperGrok,
        FeatureFlag::ChatGPTSubscription,
        FeatureFlag::GeminiEnterprise,
        FeatureFlag::AgentModeComputerUse,
        FeatureFlag::BackgroundComputerUse,
        FeatureFlag::VideoRecordingEndCard,
        FeatureFlag::CreditEquivalentBillingUsage,
        FeatureFlag::FactorySkillReferences,
        FeatureFlag::FactoryDeferredRepositories,
        FeatureFlag::ManagedMcpCredentialRefresh,
        FeatureFlag::CwdScopedCloudSkills,
        FeatureFlag::SessionAgentMessages,
        FeatureFlag::RestoreLocalSubtree,
        FeatureFlag::SuggestedRules,
    ];
    let mut flags = HashSet::from(service_backed);
    flags.insert(FeatureFlag::ImeMarkedText);

    apply_ownterm_feature_policy(&mut flags);

    for flag in service_backed {
        assert!(!flags.contains(&flag), "{flag:?} should be disabled");
    }
    assert!(flags.contains(&FeatureFlag::ImeMarkedText));
    assert!(flags.contains(&FeatureFlag::LightboxZoom));
}
