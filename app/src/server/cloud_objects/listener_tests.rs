use warpui::App;

use super::{Channel, Listener};
use crate::ASSETS;

#[test]
fn oss_listener_needs_no_client_or_reconnect_subscriptions() {
    App::test(ASSETS, |mut app| async move {
        app.update(|ctx| {
            let handle = ctx.add_singleton_model(|ctx| {
                Listener::new(
                    Channel::Oss,
                    |_| panic!("OSS requested a cloud object client"),
                    ctx,
                )
            });
            let listener = handle.as_ref(ctx);
            assert!(listener.cloud_objects_client.is_none());
            assert!(listener.subscription_ready_tx.is_closed());
            assert!(listener.current_subscription_abort_handle.is_none());
            assert!(listener.pending_refresh_abort_handle.is_none());
        });
    });
}
