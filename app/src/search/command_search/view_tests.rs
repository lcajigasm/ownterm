use warpui::App;
use warpui::platform::WindowStyle;

use super::*;
use crate::cloud_object::model::persistence::CloudModel;
use crate::network::NetworkStatus;
use crate::server::cloud_objects::listener::Listener;
use crate::server::cloud_objects::update_manager::UpdateManager;
use crate::server::server_api::ServerApiProvider;
use crate::server::sync_queue::SyncQueue;
use crate::server::telemetry::context_provider::AppTelemetryContextProvider;
use crate::settings_view::keybindings::KeybindingChangedNotifier;
use crate::system::SystemStats;
use crate::test_util::settings::initialize_settings_for_tests;
use crate::workspaces::team_tester::TeamTesterStatus;
use crate::workspaces::update_manager::TeamUpdateManager;
use crate::workspaces::user_workspaces::UserWorkspaces;

fn initialize_app(app: &mut App) {
    initialize_settings_for_tests(app);

    app.add_singleton_model(|_| ServerApiProvider::new_for_test());
    app.add_singleton_model(|_| AuthStateProvider::new_for_test());
    app.add_singleton_model(AppTelemetryContextProvider::new_context_provider);
    app.add_singleton_model(AuthManager::new_for_test);
    app.add_singleton_model(|_| NetworkStatus::new());
    app.add_singleton_model(|_| SystemStats::new());
    app.add_singleton_model(SyncQueue::mock);
    app.add_singleton_model(CloudModel::mock);
    app.add_singleton_model(UserWorkspaces::default_mock);
    app.add_singleton_model(TeamTesterStatus::mock);
    app.add_singleton_model(TeamUpdateManager::mock);
    app.add_singleton_model(Listener::mock);
    app.add_singleton_model(UpdateManager::mock);
    app.add_singleton_model(|_| Appearance::mock());
    app.add_singleton_model(|_| ResizableData::default());
    app.add_singleton_model(|_| KeybindingChangedNotifier::mock());
    #[cfg(feature = "voice_input")]
    app.add_singleton_model(voice_input::VoiceInput::new);
}

#[test]
fn test_render_view() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);

        let (_window_id, _view) = app.add_window(WindowStyle::NotStealFocus, |ctx| {
            CommandSearchView::new(ServerApiProvider::as_ref(ctx).get_ai_client(), ctx)
        });

        app.update(|_| {
            // This will force a redraw of the window, which lays out the
            // window, including the command search view.
        });
    });
}

#[test]
fn ownterm_oss_command_search_rejects_upgrade_and_stale_server_results() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let (_, view) = app.add_window(WindowStyle::NotStealFocus, |ctx| {
            CommandSearchView::new(ServerApiProvider::as_ref(ctx).get_ai_client(), ctx)
        });
        app.update(|ctx| ctx.set_before_open_url(|_, _| panic!("unexpected upgrade URL")));
        view.update(&mut app, |view, ctx| {
            for action in [
                CommandSearchAction::OpenUpgradeLink("https://example.org/".into()),
                CommandSearchAction::AttemptLoginGatedUpgrade,
                CommandSearchAction::ResultClicked {
                    result_index: usize::MAX,
                    result_action: Box::new(CommandSearchItemAction::TranslateUsingWarpAI),
                },
            ] {
                assert!(action.requires_warp_services());
                view.handle_action(&action, ctx);
            }
            view.handle_result_selected(usize::MAX, CommandSearchItemAction::OpenWarpAI, ctx);
        });
    });
}
