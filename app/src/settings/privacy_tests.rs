use settings::schema::SettingSchemaEntry;
use settings::{Setting, SettingSurfaces, SettingsMode};

use warpui::App;

use super::{
    IsCloudConversationStorageEnabled, IsCrashReportingEnabled, IsTelemetryEnabled, PrivacySettings,
};
use crate::ASSETS;

#[test]
fn ownterm_reset_and_preference_reloads_cannot_enable_hosted_reporting() {
    App::test(ASSETS, |mut app| async move {
        app.update(|ctx| {
            let permits = ctx.add_singleton_model(PrivacySettings::mock);
            permits.update(ctx, |settings, ctx| {
                settings.refresh_to_default();
                settings.set_is_telemetry_enabled(true, ctx);
                settings.set_is_crash_reporting_enabled(true, ctx);
                settings.set_is_telemetry_force_enabled(true);
                settings.set_is_cloud_conversation_storage_enabled(true, ctx);
                assert!(!settings.is_telemetry_enabled);
                assert!(!settings.is_crash_reporting_enabled);
                assert!(!settings.is_telemetry_force_enabled());
                assert!(!settings.is_cloud_conversation_storage_enabled);
            });
        });
    });
}

#[test]
fn privacy_settings_apply_to_gui_and_tui() {
    for storage_key in [
        IsTelemetryEnabled::toml_key(),
        IsCrashReportingEnabled::toml_key(),
        IsCloudConversationStorageEnabled::toml_key(),
    ] {
        let entry = inventory::iter::<SettingSchemaEntry>
            .into_iter()
            .find(|entry| entry.storage_key == storage_key)
            .unwrap_or_else(|| panic!("missing schema entry for {storage_key}"));
        let surfaces = (entry.surfaces_fn)();

        assert_eq!(surfaces, SettingSurfaces::ALL, "{storage_key}");
        assert!(surfaces.includes(SettingsMode::Gui), "{storage_key}");
        assert!(surfaces.includes(SettingsMode::Tui), "{storage_key}");
    }
}
