use std::collections::HashSet;

use warpui::App;

use super::{
    NetworkLogWidget, PageTitle, PageType, PrivacyPageView, SecretRedactionWidget,
    missing_redaction_patterns,
};
use crate::settings_view::settings_page::FilteredPageType;

#[test]
fn warn_only_when_redaction_is_enabled_without_active_patterns() {
    let empty = HashSet::new();
    assert!(!missing_redaction_patterns(false, 0, 0, &empty));
    assert!(missing_redaction_patterns(true, 0, 0, &empty));
    assert!(!missing_redaction_patterns(true, 1, 0, &empty));
    assert!(!missing_redaction_patterns(true, 0, 1, &empty));
    let pending = HashSet::from([0, 2]);
    assert!(missing_redaction_patterns(true, 1, 0, &pending));
    assert!(!missing_redaction_patterns(true, 2, 0, &pending));
    assert!(!missing_redaction_patterns(true, 1, 1, &pending));
}

#[test]
fn privacy_search_finds_patterns_and_preserves_page_title() {
    App::test((), |mut app| async move {
        app.update(|ctx| {
            let mut page = PageType::<PrivacyPageView>::new_uncategorized(
                vec![
                    Box::new(SecretRedactionWidget::default()),
                    Box::new(NetworkLogWidget::default()),
                ],
                Some(PageTitle::new("Privacy")),
            );
            for (query, expected) in [("recommended regex", 1), ("asterisks", 1), ("", 2)] {
                page.update_filter(query, ctx);
                let FilteredPageType::Uncategorized { widgets, title, .. } = page.get_filtered()
                else {
                    panic!("expected privacy settings widgets");
                };
                assert!(title.is_some());
                assert_eq!(widgets.len(), expected);
            }
        });
    });
}
