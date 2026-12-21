use rudder_message::Track;
use virtual_fs::VirtualFS;

use super::*;

#[test]
fn oss_does_not_create_telemetry_client_or_replay_legacy_queue() {
    assert!(!ChannelState::may_transmit_telemetry());
    let api = TelemetryApi::new();
    assert!(api.client.is_none());
    VirtualFS::test("oss_telemetry_legacy_queue", |dirs, _sandbox| {
        let path = dirs.root().join("rudder_telemetry_events.json");
        std::fs::write(&path, "malformed fixture").unwrap();
        warpui::r#async::block_on(
            api.flush_persisted_events_to_rudder(&path, PrivacySettingsSnapshot::mock()),
        )
        .expect("an inactive collector must not read or parse old data");
        assert_eq!(std::fs::read_to_string(path).unwrap(), "malformed fixture");
    });
}

// Tests that events with UGC are not persisted to desk.
#[test]
fn test_persist_events_doesnt_include_ugc_events() {
    let telemetry_api = TelemetryApi::new();

    VirtualFS::test(
        "test_persist_events_doesnt_include_ugc_events",
        |dirs, _sandbox| {
            warpui::telemetry::set_analytics_event_construction_enabled_for_test(true);
            // Add one event without UGC
            let user_id = Some("user".into());
            let anonymous_id = "anonymous_id".to_owned();

            warpui::telemetry::record_event(
                user_id.clone(),
                anonymous_id.clone(),
                "non UGC event name".into(),
                None,  /* payload */
                false, /* contains_ugc  */
                warpui::time::get_current_time(),
            );

            warpui::telemetry::record_event(
                user_id.clone(),
                anonymous_id.clone(),
                "UGC event name".into(),
                None, /* payload */
                true, /* contains_ugc  */
                warpui::time::get_current_time(),
            );

            let file_path = dirs.root().join("rudderstack");

            telemetry_api
                .flush_and_persist_events_at_path(10, PrivacySettingsSnapshot::mock(), &file_path)
                .expect("Should be able to persist events");

            let file_content: Vec<RudderBatchMessage> =
                serde_json::from_reader(File::open(file_path).expect("Failed to open file"))
                    .expect("Failed to parse file");

            assert_eq!(file_content.len(), 1);

            let track = file_content[0].unwrap_track();
            assert_eq!(track.event, "non UGC event name");
            warpui::telemetry::set_analytics_event_construction_enabled_for_test(false);
        },
    );
}

impl RudderBatchMessage {
    fn unwrap_track(&self) -> &Track {
        match self {
            RudderBatchMessage::Track(track) => track,
            _ => panic!("Expected a track event"),
        }
    }
}
