//! Shared deterministic conformance cases for both emulator backends.
//! The fixtures mirror the reusable byte streams from the Q1.0 replay harness.

use ratatui::style::{Color, Modifier};

use super::{Cell, Emulator, MouseEncoding, MouseTracking, ScreenSnapshot};

fn numbered_lines(prefix: &str, first: usize, last: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for n in first..=last {
        out.extend_from_slice(format!("{prefix}{n:03}\r\n").as_bytes());
    }
    out
}

fn row_text(line: &[Cell]) -> String {
    let mut out = String::new();
    for cell in line {
        if cell.wide_cont {
            continue;
        }
        out.push_str(&cell.text);
    }
    out.trim_end().to_owned()
}

fn viewport_text(snapshot: &ScreenSnapshot) -> Vec<String> {
    snapshot.lines.iter().map(|line| row_text(line)).collect()
}

#[test]
fn reports_the_current_cursor_position_for_a_split_query() {
    let mut emulator = Emulator::with_history(24, 80, 0);
    emulator.feed(b"\x1b[3;4H\x1b[6");
    assert!(emulator.take_replies().is_empty());
    emulator.feed(b"n\x1b[1;80Hx\x1b[6n");
    assert_eq!(emulator.take_replies(), b"\x1b[3;4R\x1b[1;80R");
}

#[test]
fn osc52_sequences_do_not_emit_replies() {
    let mut emulator = Emulator::with_history(4, 40, 10);
    emulator.feed(b"\x1b]52;c;SGVsbG8=\x07\x1b]52;c;?\x07\x1b]52;p;?\x1b\\");
    assert!(emulator.take_replies().is_empty());
}

#[test]
fn ascii_attributes_match_the_production_cell_subset() {
    let stream = b"plain\r\n\x1b[1mbold\x1b[0m \x1b[2mdim\x1b[0m \x1b[3mital\x1b[0m \x1b[4munder\x1b[0m \x1b[7minv\x1b[0m\r\n\x1b[31mred\x1b[0m \x1b[38;5;208m256\x1b[0m \x1b[38;2;10;20;30mrgb\x1b[0m \x1b[48;2;1;2;3mbg\x1b[0m\r\n";
    let mut emulator = Emulator::with_history(4, 80, 10);
    emulator.feed(stream);
    let snapshot = emulator.snapshot();
    let rows = viewport_text(&snapshot);
    assert_eq!(rows[0], "plain");
    assert_eq!(rows[1], "bold dim ital under inv");
    assert_eq!(rows[2], "red 256 rgb bg");

    let attrs = &snapshot.lines[1];
    assert!(attrs[0].modifiers.contains(Modifier::BOLD));
    assert!(attrs[5].modifiers.is_empty());
    assert!(attrs[9].modifiers.contains(Modifier::ITALIC));
    assert!(attrs[14].modifiers.contains(Modifier::UNDERLINED));
    assert!(attrs[20].modifiers.contains(Modifier::REVERSED));

    let colors = &snapshot.lines[2];
    assert_eq!(colors[0].fg, Color::Red);
    assert_eq!(colors[4].fg, Color::Indexed(208));
    assert_eq!(colors[8].fg, Color::Rgb(10, 20, 30));
    assert_eq!(colors[12].bg, Some(Color::Rgb(1, 2, 3)));
}

#[test]
fn unicode_wide_and_combining_cells_are_normalized() {
    let stream = "A界B🙂C e\u{301} z\u{0336} 全角テスト\r\n".as_bytes();
    let mut emulator = Emulator::with_history(4, 30, 10);
    emulator.feed(stream);
    let snapshot = emulator.snapshot();
    let text = row_text(&snapshot.lines[0]);
    assert_eq!(text, "A界B🙂C e\u{301} z\u{0336} 全角テスト");

    let cells = &snapshot.lines[0];
    let wide = cells.iter().position(|cell| cell.text == "界").unwrap();
    assert!(cells[wide].wide);
    assert!(cells[wide + 1].wide_cont);
    assert!(cells.iter().any(|cell| cell.text.contains("e\u{301}")));
    assert!(cells.iter().any(|cell| cell.text.contains("z\u{0336}")));
}

#[test]
fn scrollback_eviction_and_display_offsets_match() {
    let mut emulator = Emulator::with_history(5, 40, 5);
    emulator.feed(&numbered_lines("L", 1, 12));
    let snapshot = emulator.snapshot();
    assert_eq!(snapshot.history, 5);
    assert_eq!(snapshot.scrollback, 0);
    assert_eq!(row_text(&snapshot.lines[0]), "L009");
    assert_eq!(row_text(&snapshot.lines[3]), "L012");
    assert_eq!(row_text(&snapshot.lines[4]), "");

    emulator.scroll_to(2);
    let snapshot = emulator.snapshot();
    assert_eq!(snapshot.scrollback, 2);
    assert_eq!(snapshot.cursor, None);
    assert_eq!(row_text(&snapshot.lines[0]), "L007");

    emulator.scroll(-3);
    assert_eq!(emulator.snapshot().scrollback, 0);
    emulator.scroll(3);
    assert_eq!(emulator.snapshot().scrollback, 3);
    emulator.scroll_to(0);
    assert_eq!(emulator.snapshot().scrollback, 0);
}

#[test]
fn wrap_and_resize_preserve_backend_reflow_contract() {
    let stream = b"0123456789ABCDEFGHIJ\r\nend\r\n";
    let mut emulator = Emulator::with_history(4, 10, 10);
    emulator.feed(stream);
    let rows = viewport_text(&emulator.snapshot());
    assert_eq!(&rows[..3], &["0123456789", "ABCDEFGHIJ", "end"]);

    emulator.resize(6, 4);
    let snapshot = emulator.snapshot();
    assert_eq!(snapshot.lines.len(), 4);
    assert!(snapshot.lines.iter().all(|line| line.len() == 6));
    let rows = viewport_text(&snapshot);
    #[cfg(not(feature = "alacritty"))]
    {
        assert_eq!(rows, ["012345", "ABCDEF", "end", ""]);
        assert_eq!(snapshot.history, 0);
    }
    #[cfg(feature = "alacritty")]
    {
        assert_eq!(rows, ["CDEFGH", "IJ", "end", ""]);
        assert_eq!(snapshot.history, 2);
    }

    emulator.resize(30, 4);
    let snapshot = emulator.snapshot();
    let first = row_text(&snapshot.lines[0]);
    #[cfg(not(feature = "alacritty"))]
    assert_eq!(first, "012345");
    #[cfg(feature = "alacritty")]
    assert_eq!(first, "0123456789ABCDEFGHIJ");

    emulator.resize(30, 8);
    let snapshot = emulator.snapshot();
    assert_eq!(snapshot.lines.len(), 8);
    assert!(snapshot.lines.iter().all(|line| line.len() == 30));
}

#[test]
fn input_modes_keep_explicit_1007_and_legacy_modes() {
    let mut emulator = Emulator::with_history(4, 40, 10);
    let initial = emulator.modes();
    assert_eq!(initial.tracking, MouseTracking::None);
    assert_eq!(initial.encoding, MouseEncoding::Default);
    assert!(!initial.alternate_scroll);
    assert!(!initial.alternate);

    emulator.feed(b"\x1b[?1000h");
    assert_eq!(emulator.modes().tracking, MouseTracking::PressRelease);
    emulator.feed(b"\x1b[?1000l\x1b[?9h");
    assert_eq!(emulator.modes().tracking, MouseTracking::Press);
    emulator.feed(b"\x1b[?1000h");
    assert_eq!(emulator.modes().tracking, MouseTracking::PressRelease);
    emulator.feed(b"\x1b[?9l");
    assert_eq!(emulator.modes().tracking, MouseTracking::PressRelease);
    emulator.feed(b"\x1b[?1000l\x1b[?9h\x1b[?9l");
    assert_eq!(emulator.modes().tracking, MouseTracking::None);

    emulator.feed(b"\x1b[?1002h");
    assert_eq!(emulator.modes().tracking, MouseTracking::ButtonMotion);
    emulator.feed(b"\x1b[?1003h");
    assert_eq!(emulator.modes().tracking, MouseTracking::AnyMotion);
    emulator.feed(b"\x1b[?1003l\x1b[?1005h");
    assert_eq!(emulator.modes().encoding, MouseEncoding::Utf8);
    emulator.feed(b"\x1b[?1006h");
    assert_eq!(emulator.modes().encoding, MouseEncoding::Sgr);

    emulator.feed(b"\x1b[?1007h");
    assert!(emulator.modes().alternate_scroll);
    emulator.feed(b"\x1b[?1007l");
    assert!(!emulator.modes().alternate_scroll);

    let before_unsupported = emulator.modes();
    emulator.feed(b"\x1b[?1004h\x1b[>1u");
    assert_eq!(emulator.modes(), before_unsupported);
    assert!(emulator.take_replies().is_empty());

    emulator.feed(b"\x1b[?1047h");
    assert!(!emulator.modes().alternate);
}

#[test]
fn alternate_screen_47_and_1049_restore_primary_screen_and_cursor() {
    let mut emulator = Emulator::with_history(4, 40, 10);
    emulator.feed(b"P1\r\nP2\r\n");
    assert_eq!(emulator.snapshot().cursor, Some((0, 2)));

    emulator.feed(b"\x1b[?47hALT47");
    assert!(emulator.modes().alternate);
    assert!(viewport_text(&emulator.snapshot())
        .iter()
        .any(|row| row == "ALT47"));
    emulator.feed(b"\x1b[?47l");
    let snapshot = emulator.snapshot();
    assert!(!emulator.modes().alternate);
    assert_eq!(&viewport_text(&snapshot)[..2], &["P1", "P2"]);
    assert_eq!(snapshot.cursor, Some((0, 2)));

    let mut emulator = Emulator::with_history(4, 40, 10);
    emulator.feed(b"P1\r\nP2\r\n");
    emulator.feed(b"\x1b[?1049hALT1\r\nALT2");
    assert!(emulator.modes().alternate);
    let snapshot = emulator.snapshot();
    let rows = viewport_text(&snapshot);
    #[cfg(not(feature = "alacritty"))]
    {
        assert_eq!(rows, ["ALT1", "ALT2", "", ""]);
        assert_eq!(snapshot.cursor, Some((4, 1)));
    }
    #[cfg(feature = "alacritty")]
    {
        assert_eq!(rows, ["", "", "ALT1", "ALT2"]);
        assert_eq!(snapshot.cursor, Some((4, 3)));
    }
    emulator.feed(b"\x1b[?1049l");
    let snapshot = emulator.snapshot();
    assert!(!emulator.modes().alternate);
    assert_eq!(&viewport_text(&snapshot)[..2], &["P1", "P2"]);
    assert_eq!(snapshot.cursor, Some((0, 2)));

    let mut emulator = Emulator::with_history(4, 40, 10);
    emulator.feed(b"\x1b[2;3H");
    assert_eq!(emulator.snapshot().cursor, Some((2, 1)));
    emulator.feed(b"\x1b[?1049hALT\x1b[4;10H");
    emulator.feed(b"\x1b[?1049l");
    assert_eq!(emulator.snapshot().cursor, Some((2, 1)));
}

#[cfg(feature = "alacritty")]
fn select_range(emulator: &mut Emulator, start: (u16, u16), end: (u16, u16)) -> Option<String> {
    emulator.begin_selection(start.0, start.1);
    emulator.extend_selection(end.0, end.1);
    assert!(emulator.finish_selection());
    emulator.selection_text()
}

#[cfg(feature = "alacritty")]
#[test]
fn selection_spans_multiple_viewports_and_survives_scroll_and_live_output() {
    let mut emulator = Emulator::with_history(5, 40, 100);
    emulator.feed(&numbered_lines("L", 1, 80));

    // Anchor on L017 in scrollback, then scroll to the live viewport and
    // extend across many viewport lengths to L080.
    emulator.scroll_to(60);
    emulator.begin_selection(0, 0);
    emulator.scroll_to(0);
    emulator.extend_selection(3, 2);
    assert!(emulator.finish_selection());
    let base = emulator.selection_text().expect("selection text");
    let lines: Vec<&str> = base.lines().collect();
    assert_eq!(lines.len(), 64);
    assert_eq!(lines.first(), Some(&"L017"));
    assert_eq!(lines.last(), Some(&"L08"));

    // Highlight follows the visible scrollback range.
    let top = emulator.snapshot();
    assert!(top.lines[0][0].selected);
    assert!(!top.lines[4][0].selected);
    emulator.scroll_to(50);
    let scrolled = emulator.snapshot();
    assert!(scrolled.lines[0][0].selected);
    assert_eq!(emulator.selection_text().as_deref(), Some(base.as_str()));
    emulator.scroll_to(0);
    assert_eq!(emulator.selection_text().as_deref(), Some(base.as_str()));

    // New output shifts retained content without changing the selection.
    emulator.feed(&numbered_lines("L", 81, 90));
    assert_eq!(emulator.selection_text().as_deref(), Some(base.as_str()));
}

#[cfg(feature = "alacritty")]
#[test]
fn selection_forward_backward_joins_wrapped_lines_and_preserves_unicode() {
    let long = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut emulator = Emulator::with_history(5, 10, 20);
    emulator.feed(long.as_bytes());
    emulator.feed(b"\r\n");
    let forward = select_range(&mut emulator, (0, 0), (3, 5)).expect("wrapped forward");
    assert_eq!(forward, long);
    emulator.clear_selection();
    let backward = select_range(&mut emulator, (3, 5), (0, 0)).expect("wrapped backward");
    assert_eq!(backward, long);

    let mut unicode = Emulator::with_history(3, 20, 10);
    unicode.feed("A界e\u{301}Z\r\nnext\r\n".as_bytes());
    let forward = select_range(&mut unicode, (0, 0), (0, 4)).expect("unicode forward");
    assert_eq!(forward, "A界e\u{301}Z");
    unicode.clear_selection();
    let backward = select_range(&mut unicode, (0, 4), (0, 0)).expect("unicode backward");
    assert_eq!(backward, "A界e\u{301}Z");
    // A hit on the wide glyph's continuation cell selects the whole glyph.
    unicode.clear_selection();
    let wide = select_range(&mut unicode, (0, 2), (0, 4)).expect("wide continuation");
    assert_eq!(wide, "界e\u{301}Z");
    // Real line breaks stay line breaks.
    unicode.clear_selection();
    let lines = select_range(&mut unicode, (0, 0), (1, 1)).expect("line break");
    assert_eq!(lines, "A界e\u{301}Z\nne");
}

#[cfg(feature = "alacritty")]
#[test]
fn selection_clamps_on_partial_eviction_and_clears_on_full_eviction() {
    let mut emulator = Emulator::with_history(5, 40, 10);
    emulator.feed(&numbered_lines("L", 1, 20));
    emulator.scroll_to(10);
    emulator.begin_selection(0, 0);
    emulator.scroll_to(0);
    emulator.extend_selection(3, 3);
    assert!(emulator.finish_selection());
    let before = emulator.selection_text().expect("selection");
    assert_eq!(before.lines().count(), 14);
    assert_eq!(before.lines().next(), Some("L007"));
    assert_eq!(before.lines().last(), Some("L020"));

    emulator.feed(&numbered_lines("L", 21, 25));
    let partial = emulator.selection_text().expect("partial selection");
    assert_eq!(partial.lines().count(), 9);
    assert_eq!(partial.lines().next(), Some("L012"));
    assert_eq!(partial.lines().last(), Some("L020"));
    assert!(!partial.contains("L006") && !partial.contains("L026"));

    emulator.feed(&numbered_lines("L", 26, 40));
    assert!(emulator.selection_text().is_none());
    assert!(!emulator.has_selection_state());
    assert!(emulator
        .snapshot()
        .lines
        .iter()
        .all(|row| row.iter().all(|cell| !cell.selected)));
}

#[cfg(feature = "alacritty")]
#[test]
fn selection_survives_height_resize_and_clears_on_width_and_alternate_screen() {
    let mut emulator = Emulator::with_history(6, 40, 100);
    emulator.feed(&numbered_lines("P", 1, 40));
    emulator.scroll_to(31);
    emulator.begin_selection(0, 0);
    emulator.scroll_to(21);
    emulator.extend_selection(0, 3);
    assert!(emulator.finish_selection());
    let base = emulator.selection_text().expect("selection");
    assert_eq!(base.lines().count(), 11);

    emulator.resize(40, 4);
    assert_eq!(emulator.selection_text().as_deref(), Some(base.as_str()));
    emulator.resize(40, 6);
    assert_eq!(emulator.selection_text().as_deref(), Some(base.as_str()));

    emulator.resize(20, 6);
    assert!(emulator.selection_text().is_none());
    assert!(!emulator.has_selection_state());

    let mut alternate = Emulator::with_history(6, 40, 100);
    alternate.feed(&numbered_lines("P", 1, 10));
    alternate.scroll_to(4);
    alternate.begin_selection(0, 0);
    alternate.extend_selection(2, 3);
    assert!(alternate.finish_selection());
    assert!(alternate.selection_text().is_some());
    alternate.feed(b"\x1b[?1049hALT");
    assert!(alternate.selection_text().is_none());
    assert!(!alternate.has_selection_state());
    alternate.feed(b"\x1b[?1049l");
    assert!(alternate.selection_text().is_none());
}
