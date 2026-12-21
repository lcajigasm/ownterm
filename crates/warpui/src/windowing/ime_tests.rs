use super::*;

#[test]
fn disabling_one_window_cancels_only_its_preedit() {
    let mut first = ImeState::default();
    let mut second = ImeState::default();
    assert!(first.enable());
    assert!(first.preedit("に".into(), None).is_some());
    assert!(second.enable());
    assert!(matches!(first.disable(), Some(Event::ClearMarkedText)));
    assert!(first.disable().is_none());
    assert!(!first.is_composing());
    assert!(!first.is_enabled());
    assert!(first.preedit("後".into(), None).is_none());
    assert!(second.is_enabled());
    assert!(second.preedit("ほ".into(), None).is_some());
    assert!(second.is_composing());
    assert!(!second.enable());
    assert!(matches!(
        second.commit("本".into()),
        [Some(Event::ClearMarkedText), Some(Event::TypedCharacters { chars })] if chars == "本"
    ));
    assert!(!second.is_composing());
    assert!(second.disable().is_none());
}

#[test]
fn empty_preedit_and_focus_loss_clear_once_without_disabling_input() {
    let mut ime = ImeState::default();
    ime.enable();
    assert!(ime.preedit(String::new(), None).is_none());
    assert!(ime.preedit("に".into(), None).is_some());
    assert!(matches!(ime.clear(), Some(Event::ClearMarkedText)));
    assert!(!ime.is_composing());
    assert!(ime.is_enabled());
    assert!(ime.preedit("に".into(), None).is_some());
    assert!(matches!(
        ime.preedit(String::new(), None),
        Some(Event::ClearMarkedText)
    ));
    assert!(matches!(
        ime.commit("日".into()),
        [None, Some(Event::TypedCharacters { chars })] if chars == "日"
    ));
    assert!(ime.disable().is_none());
}

#[test]
fn winit_preedit_normalizes_utf8_boundaries_to_scalar_columns() {
    let mut ime = ImeState::default();
    ime.enable();
    for (text, cursor, expected) in [
        ("ascii", Some((2, 4)), 2..4),
        ("猫ñab", Some((3, 5)), 1..2),
        ("猫ñab", Some((5, 3)), 1..2),
        ("é😺a", Some((6, 6)), 2..2),
        ("é😺a", Some((4, usize::MAX)), 1..3),
        ("a\u{301}b", Some((1, 3)), 1..2),
        ("猫", None, 0..0),
    ] {
        let Some(Event::SetMarkedText {
            marked_text,
            selected_range,
        }) = ime.preedit(text.into(), cursor)
        else {
            panic!("expected preedit");
        };
        assert_eq!(marked_text, text);
        assert_eq!(selected_range, expected);
    }
}
