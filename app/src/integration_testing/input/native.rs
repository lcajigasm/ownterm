use objc2::runtime::{AnyClass, Bool};
use objc2::{MainThreadMarker, msg_send};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSRange, NSString};
use warpui::integration::TestStep;

/// Exercise the NSTextInputClient boundary on our own window without changing the system input source.
pub fn compose_in_host_view(name: &str, commit: Option<&'static str>) -> TestStep {
    TestStep::new(name).with_action(move |_, _, _| {
        let mtm = MainThreadMarker::new().expect("AppKit needs the main thread");
        // A non-activating test window can receive events without becoming the key window.
        let windows = NSApplication::sharedApplication(mtm).windows();
        let class = AnyClass::get(c"WarpHostView").expect("registered host view");
        let mut hosts = (0..windows.count()).filter_map(|index| {
            let view = windows.objectAtIndex(index).contentView()?;
            // SAFETY: NSView inherits NSObject's isKindOfClass:.
            let is_host: Bool = unsafe { msg_send![&*view, isKindOfClass: class] };
            is_host.as_bool().then_some(view)
        });
        let host = hosts.next().expect("native WarpHostView");
        assert!(hosts.next().is_none(), "ambiguous test window");
        // SAFETY: WarpHostView implements NSTextInputClient and remains retained for each call.
        unsafe {
            let replacement = NSRange::new(isize::MAX as usize, 0);
            for text in ["か", "かな"] {
                let marked = NSString::from_str(text);
                let length = text.encode_utf16().count();
                let _: () = msg_send![&*host, setMarkedText: &*marked, selectedRange: NSRange::new(length, 0), replacementRange: replacement];
                let range: NSRange = msg_send![&*host, markedRange];
                assert_eq!(range, NSRange::new(0, length));
            }
            if let Some(text) = commit {
                let text = NSString::from_str(text);
                let _: () = msg_send![&*host, insertText: &*text, replacementRange: replacement];
            } else {
                let _: () = msg_send![&*host, unmarkText];
            }
            let active: Bool = msg_send![&*host, hasMarkedText];
            assert!(!active.as_bool());
        }
    })
}
