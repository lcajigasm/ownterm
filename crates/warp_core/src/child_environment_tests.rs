use std::ffi::OsStr;

use super::is_client_credential;

#[test]
fn distinguishes_client_keys_from_user_exports() {
    for name in [
        "WARP_CLOUD_AGENT_OTLP_TOKEN",
        "WARP_USER_SECRET",
        "WARP_API_KEY",
        "OWNTERM_API_KEY",
        "OWNTERM_XAI_API_KEY",
        "ownterm_openai_responses_api_key",
    ] {
        assert!(is_client_credential(OsStr::new(name)), "{name}");
    }
    for name in [
        "",
        "OWNTERM_MODEL",
        "OPENAI_API_KEY",
        "OWNTERM_API_KEY_ENV",
        "MY_OWNTERM_API_KEY",
    ] {
        assert!(!is_client_credential(OsStr::new(name)), "{name}");
    }
}
