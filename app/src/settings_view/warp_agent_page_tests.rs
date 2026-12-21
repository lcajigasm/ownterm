use warp_core::channel::Channel;
use warpui::App;

use super::{
    AgentAttributionToggleState, CUSTOM_INFERENCE_LEARN_MORE_URL, DETECTION_FEEDBACK_URL,
    GrokSubscriptionButtonAction, HyperlinkUrl, NaturalLanguageDetectionWidget, WISPR_FLOW_URL,
    WarpAgentPageAction, WarpAgentPageView, command_denylist_bypass_available,
    derive_agent_attribution_toggle_state, grok_subscription_button_action,
    toggle_command_denylist_bypass,
};
use crate::settings_view::settings_page::{FilteredPageType, PageType};
use crate::workspaces::workspace::AdminEnablementSetting;

#[test]
fn respect_user_setting_returns_user_pref_unlocked() {
    let state = derive_agent_attribution_toggle_state(
        &AdminEnablementSetting::RespectUserSetting,
        true,
        true,
    );
    assert_eq!(
        state,
        AgentAttributionToggleState {
            is_enabled: true,
            is_forced_by_org: false,
            is_disabled: false,
        }
    );
}

#[test]
fn respect_user_setting_with_user_off_returns_unchecked_unlocked() {
    let state = derive_agent_attribution_toggle_state(
        &AdminEnablementSetting::RespectUserSetting,
        false,
        true,
    );
    assert_eq!(
        state,
        AgentAttributionToggleState {
            is_enabled: false,
            is_forced_by_org: false,
            is_disabled: false,
        }
    );
}

#[test]
fn team_enable_locks_toggle_on_regardless_of_user_pref() {
    let state = derive_agent_attribution_toggle_state(&AdminEnablementSetting::Enable, false, true);
    assert_eq!(
        state,
        AgentAttributionToggleState {
            is_enabled: true,
            is_forced_by_org: true,
            is_disabled: true,
        }
    );
}

#[test]
fn team_disable_locks_toggle_off_regardless_of_user_pref() {
    let state = derive_agent_attribution_toggle_state(&AdminEnablementSetting::Disable, true, true);
    assert_eq!(
        state,
        AgentAttributionToggleState {
            is_enabled: false,
            is_forced_by_org: true,
            is_disabled: true,
        }
    );
}

#[test]
fn ai_globally_disabled_marks_toggle_disabled_but_not_forced() {
    let state = derive_agent_attribution_toggle_state(
        &AdminEnablementSetting::RespectUserSetting,
        true,
        false,
    );
    assert_eq!(
        state,
        AgentAttributionToggleState {
            is_enabled: true,
            is_forced_by_org: false,
            is_disabled: true,
        }
    );
}

#[test]
fn team_force_takes_precedence_over_global_ai_disabled() {
    let state =
        derive_agent_attribution_toggle_state(&AdminEnablementSetting::Enable, false, false);
    assert_eq!(
        state,
        AgentAttributionToggleState {
            is_enabled: true,
            is_forced_by_org: true,
            is_disabled: true,
        }
    );
}

#[test]
fn grok_button_action_reflects_tokens_and_attempt_phase() {
    assert_eq!(
        grok_subscription_button_action(false, None),
        GrokSubscriptionButtonAction::Connect
    );
    assert_eq!(
        grok_subscription_button_action(false, Some(false)),
        GrokSubscriptionButtonAction::Cancel
    );
    assert_eq!(
        grok_subscription_button_action(false, Some(true)),
        GrokSubscriptionButtonAction::Cancelling
    );
    // Stored tokens take precedence regardless of attempt phase.
    assert_eq!(
        grok_subscription_button_action(true, None),
        GrokSubscriptionButtonAction::Disconnect
    );
    assert_eq!(
        grok_subscription_button_action(true, Some(false)),
        GrokSubscriptionButtonAction::Disconnect
    );
    assert_eq!(
        grok_subscription_button_action(true, Some(true)),
        GrokSubscriptionButtonAction::Disconnect
    );
}

#[test]
fn ownterm_denylist_bypass_is_unavailable_to_search_and_direct_actions() {
    App::test((), |mut app| async move {
        app.update(|ctx| {
            assert!(!command_denylist_bypass_available());
            assert!(!toggle_command_denylist_bypass(ctx));
            let mut page = PageType::new_uncategorized(WarpAgentPageView::input_widgets(), None);
            let mut visible = |query: &str| {
                page.update_filter(query, ctx);
                let FilteredPageType::Uncategorized { widgets, .. } = page.get_filtered() else {
                    panic!("expected input widgets");
                };
                widgets.len()
            };
            let initial = visible("");
            assert_eq!(visible("bypass denylist"), 0);
            assert_eq!(visible("include history"), 1);
            assert_eq!(visible(""), initial);
        });
    });
}

#[test]
fn ownterm_agent_settings_hide_warp_feedback_in_both_input_layouts() {
    for agent_view in [true, false] {
        let local = NaturalLanguageDetectionWidget::description(Channel::Oss, agent_view);
        assert!(
            local
                .iter()
                .all(|fragment| fragment.styles.hyperlink.is_none())
        );
        if agent_view {
            assert!(local.is_empty());
        } else {
            assert_eq!(local.len(), 1);
            assert!(local[0].text.contains("Agent Mode"));
        }
        let hosted = NaturalLanguageDetectionWidget::description(Channel::Stable, agent_view);
        assert!(hosted.iter().any(|fragment| {
            fragment
                .styles
                .hyperlink
                .clone()
                .and_then(|link| link.url())
                .as_deref()
                == Some(DETECTION_FEEDBACK_URL)
        }));
    }
}

#[test]
fn ownterm_agent_settings_reject_direct_commercial_links_and_subscription_actions() {
    use WarpAgentPageAction as Action;

    for url in [
        DETECTION_FEEDBACK_URL,
        WISPR_FLOW_URL,
        "mailto:sales@warp.dev",
        "https://app.warp.dev/upgrade",
        &format!("{CUSTOM_INFERENCE_LEARN_MORE_URL}-extra"),
        CUSTOM_INFERENCE_LEARN_MORE_URL,
    ] {
        for action in [
            Action::OpenUrl(url.into()),
            Action::HyperlinkClick(HyperlinkUrl { url: url.into() }),
        ] {
            assert_eq!(
                action.available_on(Channel::Oss),
                url == CUSTOM_INFERENCE_LEARN_MORE_URL
            );
            assert!(action.available_on(Channel::Stable));
        }
    }
    for action in [
        Action::SignupAnonymousUser,
        Action::ToggleCanUseWarpCreditsForFallback,
        Action::ConnectGrokSubscription,
        Action::CancelGrokSubscriptionConnect,
        Action::DisconnectGrokSubscription,
        Action::ConnectChatGPTSubscription,
        Action::CancelChatGPTSubscriptionConnect,
        Action::DisconnectChatGPTSubscription,
    ] {
        assert!(!action.available_on(Channel::Oss));
        assert!(action.available_on(Channel::Stable));
    }
    assert!(Action::OpenAddCustomEndpointModal.available_on(Channel::Oss));
    assert!(Action::ToggleAIInputAutoDetection.available_on(Channel::Oss));
}
