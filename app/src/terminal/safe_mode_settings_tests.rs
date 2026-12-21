use settings::Setting;

use super::{
    HideSecretsInBlockList, SafeModeEnabled, SafeModeSettings, SecretDisplayMode,
    SecretDisplayModeSetting, get_effective_secret_display_mode,
};

#[test]
fn explicit_display_choice_takes_precedence_over_legacy_hiding() {
    for legacy in [true, false] {
        let mut settings = SafeModeSettings {
            safe_mode_enabled: SafeModeEnabled::new(Some(true)),
            secret_display_mode: SecretDisplayModeSetting::new(None),
            hide_secrets_in_block_list: HideSecretsInBlockList::new(Some(legacy)),
        };
        let expected = if legacy {
            SecretDisplayMode::Asterisks
        } else {
            SecretDisplayMode::Strikethrough
        };
        assert_eq!(get_effective_secret_display_mode(&settings), expected);
        for mode in SecretDisplayMode::all_modes() {
            settings.secret_display_mode = SecretDisplayModeSetting::new(Some(mode));
            assert_eq!(get_effective_secret_display_mode(&settings), mode);
        }
    }
}
