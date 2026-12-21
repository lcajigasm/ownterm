use chrono::{TimeDelta, Utc};
use command::blocking::Command;

use super::*;

#[test]
fn ownterm_never_initializes_an_exporter_with_inherited_credentials() {
    const CHILD: &str = "OWNTERM_TEST_OTLP";
    if std::env::var_os(CHILD).is_none() {
        for mode in ["parent", "worker"] {
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "tracing::tests::ownterm_never_initializes_an_exporter_with_inherited_credentials"])
                .env(CHILD, mode)
                .env("WARP_CLOUD_AGENT_OTLP_ENDPOINT", "http://127.0.0.1:1")
                .env("WARP_CLOUD_AGENT_OTLP_TOKEN", "synthetic-token")
                .env("WARP_CLOUD_AGENT_OTLP_TOKEN_EXPIRES_AT", (Utc::now() + TimeDelta::hours(1)).to_rfc3339())
                .env("WARP_PREWARMED_SANDBOX_ID", "synthetic")
                .env_remove("OZ_RUN_ID")
                .output()
                .unwrap();
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{output:?}"
            );
        }
        return;
    }
    assert_eq!(ChannelState::channel(), Channel::Oss);
    let initialization = if std::env::var(CHILD).unwrap() == "worker" {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("requests.json");
        let config: child_process::ChildProcessTracingConfig =
            serde_json::from_value(serde_json::json!({
                "endpoint": "http://127.0.0.1:1",
                "credential": {
                    "token": "synthetic-token",
                    "expires_at": Utc::now() + TimeDelta::hours(1)
                }
            }))
            .unwrap();
        let handoff = config.write(&file).unwrap();
        let (initialization, _) = init_child_process(&file).unwrap();
        assert!(!handoff.exists());
        initialization
    } else {
        init().unwrap()
    };
    assert!(initialization.provider.is_none());
    assert!(initialization.active_spans.is_none());
    assert!(native::child_process_snapshot().is_none());
}
