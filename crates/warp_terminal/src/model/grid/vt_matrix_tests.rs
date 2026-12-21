use std::io;
use std::path::Path;

use warpui_core::color::ColorU;

use crate::SizeInfo;
use crate::model::TermMode;
use crate::model::ansi::{Color, Processor};
use crate::model::grid::cell::Flags;
use crate::model::grid::grid_handler::GridHandler;
use crate::model::grid::{Dimensions, GridStorage};

fn feed(grid: &mut GridHandler, bytes: &[u8]) -> Vec<u8> {
    let mut replies = Vec::new();
    Processor::new().parse_bytes(grid, bytes, &mut replies);
    replies
}

#[test]
fn cursor_queries_and_saved_position() {
    let mut grid = GridHandler::new_for_test(6, 12);
    let replies = feed(
        &mut grid,
        b"\x1b[3;5H\x1b7\x1b[999;999H\x1b[6n\x1b8\x1b[6n\x1b[5n",
    );
    assert_eq!(replies, b"\x1b[6;12R\x1b[3;5R\x1b[0n");
    assert_eq!(feed(&mut grid, b"\x1b[c\x1b[>c"), b"\x1b[?62c\x1b[>0;95;0c");
}

#[test]
fn origin_and_scrolling_margins() {
    let mut grid = GridHandler::new_for_test(6, 12);
    feed(
        &mut grid,
        b"A\x1b[6;1HZ\x1b[3;5r\x1b[?6h\x1b[1;1Hx\r\ny\r\nz\r\nw",
    );
    assert!(grid.is_mode_set(TermMode::ORIGIN));
    let first_column: String = (0..6).map(|row| grid.grid_storage()[row][0].c).collect();
    assert_eq!(first_column, "A\0yzwZ");
    assert_eq!(feed(&mut grid, b"\x1b[?6l\x1b[r\x1b[6n"), b"\x1b[1;1R");
}

#[test]
fn indexed_rgb_attributes_and_reset() {
    let mut grid = GridHandler::new_for_test(2, 8);
    feed(
        &mut grid,
        b"\x1b[1;3;4m\x1b[38;5;196m\x1b[48;5;196mA\x1b[38;2;1;2;3mB\x1b(B\x1b[mC",
    );
    let row = &grid.grid_storage()[0];
    assert!(
        row[0]
            .flags
            .contains(Flags::BOLD | Flags::ITALIC | Flags::UNDERLINE)
    );
    assert_eq!(row[0].fg, Color::Indexed(196));
    assert_eq!(row[0].bg, Color::Indexed(196));
    assert_eq!(row[1].fg, Color::Spec(ColorU::new(1, 2, 3, 255)));
    assert_eq!(row[2].flags, row[4].flags);
    assert_eq!(row[2].fg, row[4].fg);
    assert_eq!(row[2].bg, row[4].bg);
}

#[test]
fn mouse_focus_keypad_and_paste_modes() {
    let mut grid = GridHandler::new_for_test(2, 8);
    feed(&mut grid, b"\x1b[?1h\x1b=\x1b[?1000;1004;1006;2004h");
    let modes = [
        TermMode::APP_CURSOR,
        TermMode::APP_KEYPAD,
        TermMode::FOCUS_IN_OUT,
        TermMode::SGR_MOUSE,
        TermMode::BRACKETED_PASTE,
    ];
    for mode in modes {
        assert!(grid.is_mode_set(mode), "mode {:#x}", mode.bits());
    }
    assert!(grid.is_mode_set(TermMode::MOUSE_REPORT_CLICK));
    feed(&mut grid, b"\x1b[?1002h");
    assert!(!grid.is_mode_set(TermMode::MOUSE_REPORT_CLICK));
    assert!(grid.is_mode_set(TermMode::MOUSE_DRAG));
    feed(&mut grid, b"\x1b[?1003h");
    assert!(!grid.is_mode_set(TermMode::MOUSE_DRAG));
    assert!(grid.is_mode_set(TermMode::MOUSE_MOTION));
    feed(&mut grid, b"\x1b[?1l\x1b>\x1b[?1003;1004;1006;2004l");
    for mode in modes {
        assert!(!grid.is_mode_set(mode), "mode {:#x}", mode.bits());
    }
    assert!(!grid.is_mode_set(TermMode::MOUSE_MOTION));
}

fn replay(name: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../app/src/terminal/ref_tests/data")
        .join(name);
    let read = |file| std::fs::read(dir.join(file)).unwrap();
    let size: SizeInfo = serde_json::from_slice(&read("size.json")).unwrap();
    let expected: GridStorage = serde_json::from_slice(&read("grid.json")).unwrap();
    let mut handler = GridHandler::new_for_test(size.rows(), size.columns());
    Processor::new().parse_bytes(&mut handler, &read("alacritty.recording"), &mut io::sink());
    let actual = handler.grid_storage();
    assert_eq!(actual.total_rows(), expected.total_rows());
    assert_eq!(actual.visible_rows(), expected.visible_rows());
    assert_eq!(actual.columns(), expected.columns());
    for row in 0..expected.total_rows() {
        for col in 0..expected.columns() {
            assert_eq!(
                actual[row][col], expected[row][col],
                "row {row}, column {col}"
            );
        }
    }
}

macro_rules! recordings {
    ($($name:ident),+) => {
        $(#[test]
        fn $name() {
            replay(stringify!($name));
        })+
    };
}

recordings!(
    vttest_cursor_movement_1,
    vttest_insert,
    vttest_origin_mode_1,
    vttest_origin_mode_2,
    vttest_scroll,
    vttest_tab_clear_set
);
