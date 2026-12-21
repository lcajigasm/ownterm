use std::cell::Cell;
use std::rc::Rc;

use objc2_app_kit::{
    NSWorkspace, NSWorkspaceDidWakeNotification, NSWorkspaceWillSleepNotification,
};
use warp_core::channel::{Channel, ChannelState};
use warpui::integration::TestStep;
use warpui::{SingletonEntity, async_assert};

use crate::system::{SystemStats, SystemStatsEvent};
use crate::workspace::auto_handoff::{AutoCloudHandoffController, trigger_auto_handoff_to_cloud};
use crate::workspace::{AutoCloudHandoffTrigger, OneTimeModalModel};

pub fn oss_sleep_wake() -> TestStep {
    let events = Rc::new(Cell::new(0));
    let observed = events.clone();
    TestStep::new("Deliver AppKit sleep and wake without starting cloud handoff")
        .with_action(move |app, _, _| {
            let events = events.clone();
            app.update(|ctx| {
                assert_eq!(ChannelState::channel(), Channel::Oss);
                trigger_auto_handoff_to_cloud(AutoCloudHandoffTrigger::Uri, ctx);
                assert!(!ctx.has_singleton_model::<AutoCloudHandoffController>());
                ctx.subscribe_to_model(&SystemStats::handle(ctx), move |_, event, _| {
                    events.set(match (events.get(), event) {
                        (0, SystemStatsEvent::CpuWillSleep) => 1,
                        (1, SystemStatsEvent::CpuWasAwakened) => 2,
                        _ => 3,
                    });
                });
            });
            let workspace = NSWorkspace::sharedWorkspace();
            let center = workspace.notificationCenter();
            // The workspace notification center is process-local. AppKit expects the
            // NSWorkspace instance as the sender for both power notifications.
            unsafe {
                center.postNotificationName_object(
                    NSWorkspaceWillSleepNotification,
                    Some(&workspace),
                );
                center
                    .postNotificationName_object(NSWorkspaceDidWakeNotification, Some(&workspace));
            }
        })
        .add_assertion(move |app, _| {
            app.read(|ctx| {
                async_assert!(
                    observed.get() == 2
                        && !ctx.has_singleton_model::<AutoCloudHandoffController>()
                        && !OneTimeModalModel::as_ref(ctx).is_any_modal_open()
                )
            })
        })
}
