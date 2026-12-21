use super::{NSRange, marked_character_range};

#[test]
fn ownterm_appkit_marked_selection_counts_characters_not_utf16_units() {
    let text = "猫🦀n\u{303}é";
    for (offset, length, expected) in [
        (0, 0, 0..0),
        (1, 2, 1..2),
        (3, 2, 2..4),
        (5, 1, 4..5),
        (6, 0, 5..5),
        (2, 0, 1..1),
        (3, usize::MAX, 2..5),
        (usize::MAX, 1, 5..5),
    ] {
        assert_eq!(
            marked_character_range(text, NSRange::new(offset, length)),
            expected
        );
    }
    assert_eq!(marked_character_range("", NSRange::new(1, 7)), 0..0);
}
