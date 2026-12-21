use super::{Channel, ChannelState, OzConfig, WarpServerConfig, derive_http_origin_from_ws_url};
use crate::channel::{DISABLED_SERVICE_SCHEME, TelemetryConfig};

#[test]
fn wss_becomes_https_and_strips_path() {
    let got = derive_http_origin_from_ws_url("wss://rtc.app.warp.dev/graphql/v2");
    assert_eq!(got.as_deref(), Some("https://rtc.app.warp.dev"));
}

#[test]
fn ws_becomes_http_and_preserves_port() {
    let got = derive_http_origin_from_ws_url("ws://localhost:8080/graphql/v2");
    assert_eq!(got.as_deref(), Some("http://localhost:8080"));
}

#[test]
fn unparseable_input_returns_none() {
    assert!(derive_http_origin_from_ws_url("not a url").is_none());
    assert!(derive_http_origin_from_ws_url("https://app.warp.dev").is_none());
}

#[test]
fn ownterm_strips_hosted_configuration_even_when_given_release_defaults() {
    let mut config = ChannelState::init().config;
    config.server_config = WarpServerConfig::production();
    config.oz_config = OzConfig::production();
    config.telemetry_config = Some(TelemetryConfig {
        telemetry_file_name: "test".into(),
        rudderstack_config: None,
    });
    let local = ChannelState::new(Channel::Oss, config);
    assert!(local.config.telemetry_config.is_none());
    assert!(
        local
            .config
            .server_config
            .server_root_url
            .starts_with(DISABLED_SERVICE_SCHEME)
    );
    assert!(
        local
            .config
            .oz_config
            .oz_root_url
            .starts_with(DISABLED_SERVICE_SCHEME)
    );
    assert!(derive_http_origin_from_ws_url(&local.config.server_config.rtc_server_url).is_none());
}
