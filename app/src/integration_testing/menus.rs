use warp_core::channel::{Channel, ChannelState};
use warpui::AppContext;
use warpui::platform::menu::MenuItem;

use crate::app_menus;

// Resolve the same dynamic titles, disabled states and submenus as a native menu opening.
// Never invoke the callbacks that execute the menu commands.
fn collect_items(
    parent: &str,
    items: Vec<MenuItem>,
    entries: &mut Vec<(String, bool)>,
    ctx: &mut AppContext,
) {
    for item in items {
        if let MenuItem::Custom(mut item) = item {
            let changes = (item.updater)(&item.properties, ctx);
            item.properties.apply(&changes);
            let path = format!("{parent}/{}", item.properties.name);
            if let Some(children) = changes.submenu.unwrap_or(item.submenu) {
                collect_items(&path, children, entries, ctx);
            }
            entries.push((path, !item.properties.disabled));
        }
    }
}

pub fn oss_menu_entries(ctx: &mut AppContext) -> Vec<(String, bool)> {
    assert_eq!(ChannelState::channel(), Channel::Oss);
    let mut entries = Vec::new();
    for menu in app_menus::menu_bar(ctx).menus {
        collect_items(&menu.title, menu.menu_items, &mut entries, ctx);
        entries.push((menu.title, true));
    }
    collect_items("Dock", app_menus::dock_menu().menu_items, &mut entries, ctx);
    entries
}

#[cfg(target_os = "macos")]
pub fn native_menu_entries() -> Result<Vec<String>, String> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSMenu};

    fn walk(menu: &NSMenu, parent: &str, paths: &mut Vec<String>) {
        for index in 0..menu.numberOfItems() {
            let Some(item) = menu.itemAtIndex(index) else {
                continue;
            };
            let submenu = item.submenu();
            let title = if parent.is_empty() {
                submenu
                    .as_ref()
                    .map(|child| child.title())
                    .unwrap_or_else(|| item.title())
            } else {
                item.title()
            };
            let path = if parent.is_empty() {
                title.to_string()
            } else {
                format!("{parent}/{title}")
            };
            if let Some(submenu) = submenu {
                walk(&submenu, &path, paths);
            }
            paths.push(path);
        }
    }

    let main_thread =
        MainThreadMarker::new().ok_or("AppKit menu inspection requires the main thread")?;
    let menu = NSApplication::sharedApplication(main_thread)
        .mainMenu()
        .ok_or("AppKit has no main menu")?;
    let mut paths = Vec::new();
    walk(&menu, "", &mut paths);
    Ok(paths)
}

#[cfg(target_os = "macos")]
pub fn open_palette_from_native_menu() {
    perform_native_menu_action("View", "Command Palette");
}

#[cfg(target_os = "macos")]
pub fn perform_native_menu_action(section: &str, title: &str) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    let main_thread = MainThreadMarker::new().expect("AppKit needs the main thread");
    let bar = NSApplication::sharedApplication(main_thread)
        .mainMenu()
        .expect("main menu");
    for index in 0..bar.numberOfItems() {
        let Some(menu) = bar.itemAtIndex(index).and_then(|item| item.submenu()) else {
            continue;
        };
        if menu.title().to_string() != section {
            continue;
        }
        for item_index in 0..menu.numberOfItems() {
            if menu
                .itemAtIndex(item_index)
                .is_some_and(|item| item.title().to_string() == title)
            {
                menu.performActionForItemAtIndex(item_index);
                return;
            }
        }
    }
    panic!("No {section} / {title} entry");
}
