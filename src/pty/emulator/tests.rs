//! Shared deterministic conformance cases for the terminal emulator.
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
    assert_eq!(rows, ["CDEFGH", "IJ", "end", ""]);
    assert_eq!(snapshot.history, 2);

    emulator.resize(30, 4);
    let snapshot = emulator.snapshot();
    let first = row_text(&snapshot.lines[0]);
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
    assert_eq!(rows, ["", "", "ALT1", "ALT2"]);
    assert_eq!(snapshot.cursor, Some((4, 3)));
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

fn select_range(emulator: &mut Emulator, start: (u16, u16), end: (u16, u16)) -> Option<String> {
    emulator.begin_selection(start.0, start.1);
    emulator.extend_selection(end.0, end.1);
    assert!(emulator.finish_selection());
    emulator.selection_text()
}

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

fn screen_text(emulator: &Emulator) -> super::ScreenText {
    emulator.capture_text().expect("capture succeeds")
}

fn captured_rows(capture: &super::ScreenText) -> Vec<&str> {
    capture.rows.iter().map(|row| row.text.as_str()).collect()
}

#[test]
fn text_capture_reflects_overwrites_erases_and_cursor_state() {
    let mut emulator = Emulator::with_history(5, 10, 10);
    emulator.feed(b"alpha\r\nbeta\r\ngamma");
    emulator.feed(b"\x1b[2;1H\x1b[2K");
    emulator.feed(b"\x1b[1;1HXY");
    emulator.feed(b"\x1b[3;2HZ");

    let capture = screen_text(&emulator);
    assert_eq!(captured_rows(&capture), ["XYpha", "", "gZmma", "", ""]);
    assert_eq!(
        capture.dimensions,
        super::TextDimensions {
            columns: 10,
            rows: 5
        }
    );
    assert_eq!(
        capture.cursor,
        super::TextCursor {
            column: 2,
            row: 2,
            visible: true
        }
    );
    assert!(!capture.alternate);
}

#[test]
fn text_capture_shows_final_carriage_return_progress_updates() {
    let mut emulator = Emulator::with_history(2, 20, 0);
    emulator.feed(b"progress 10%");
    emulator.feed(b"\rprogress 100%");
    assert_eq!(captured_rows(&screen_text(&emulator))[0], "progress 100%");
    emulator.feed(b"\rdone\x1b[K");
    let capture = screen_text(&emulator);
    assert_eq!(captured_rows(&capture), ["done", ""]);
    assert_eq!(capture.cursor.column, 4);
}

#[test]
fn text_capture_follows_alternate_screen_entry_and_exit() {
    let mut emulator = Emulator::with_history(4, 20, 10);
    emulator.feed(b"P1\r\nP2");
    let primary_rows = captured_rows(&screen_text(&emulator))
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let primary_cursor = screen_text(&emulator).cursor;

    emulator.feed(b"\x1b[?1049h\x1b[HALT1\r\nALT2");
    let alternate = screen_text(&emulator);
    assert!(alternate.alternate);
    assert_eq!(captured_rows(&alternate), ["ALT1", "ALT2", "", ""]);
    assert_eq!(alternate.cursor.row, 1);

    emulator.feed(b"\x1b[?1049l");
    let restored = screen_text(&emulator);
    assert!(!restored.alternate);
    assert_eq!(
        captured_rows(&restored),
        primary_rows.iter().map(String::as_str).collect::<Vec<_>>()
    );
    assert_eq!(restored.cursor, primary_cursor);
}

#[test]
fn text_capture_preserves_wide_combining_and_whitespace_but_trims_trailing_spaces() {
    let mut emulator = Emulator::with_history(3, 20, 5);
    emulator.feed("  A界B e\u{301}  z\u{0336} \r\nnext   \r\n".as_bytes());
    let capture = screen_text(&emulator);
    assert_eq!(
        captured_rows(&capture),
        ["  A界B e\u{301}  z\u{0336}", "next", ""]
    );
    assert_eq!(
        capture.dimensions,
        super::TextDimensions {
            columns: 20,
            rows: 3
        }
    );
    assert_eq!(
        capture.cursor,
        super::TextCursor {
            column: 0,
            row: 2,
            visible: true
        }
    );
}

#[test]
fn text_capture_reports_wrapped_rows_and_resize_dimensions() {
    let mut emulator = Emulator::with_history(4, 10, 10);
    emulator.feed(b"0123456789ABCDEFGHIJ\r\nend\r\n");
    let capture = screen_text(&emulator);
    assert_eq!(capture.rows[0].text, "0123456789");
    assert!(capture.rows[0].wrapped, "{capture:?}");
    assert_eq!(capture.rows[1].text, "ABCDEFGHIJ");
    assert!(!capture.rows[1].wrapped, "{capture:?}");
    assert_eq!(capture.rows[2].text, "end");

    emulator.resize(6, 4);
    let resized = screen_text(&emulator);
    assert_eq!(
        resized.dimensions,
        super::TextDimensions {
            columns: 6,
            rows: 4
        }
    );
    assert_eq!(resized.rows.len(), 4);
    assert_eq!(resized.rows[0].text, "CDEFGH");
    assert!(resized.rows[0].wrapped, "{resized:?}");
    assert_eq!(resized.rows[1].text, "IJ");
    assert_eq!(resized.rows[2].text, "end");

    emulator.resize(30, 4);
    let widened = screen_text(&emulator);
    assert_eq!(widened.dimensions.columns, 30);
    assert_eq!(widened.rows[0].text, "0123456789ABCDEFGHIJ");
    assert_eq!(widened.rows[1].text, "end");
}

#[test]
fn text_capture_is_independent_of_scrollback_position_and_preserves_selection_and_cursor() {
    let mut emulator = Emulator::with_history(5, 40, 100);
    emulator.feed(&numbered_lines("L", 1, 60));
    let live = screen_text(&emulator);
    let live_rows: Vec<String> = live.rows.iter().map(|row| row.text.clone()).collect();
    assert_eq!(live_rows[0], "L057");
    assert_eq!(live_rows[3], "L060");
    assert_eq!(live_rows[4], "");

    emulator.scroll_to(12);
    assert_eq!(emulator.snapshot().scrollback, 12);
    emulator.begin_selection(0, 0);
    emulator.extend_selection(0, 4);
    assert!(emulator.finish_selection());
    let selection_before = emulator.selection_text().expect("selection text");

    let captured = screen_text(&emulator);
    assert_eq!(
        captured
            .rows
            .iter()
            .map(|row| row.text.as_str())
            .collect::<Vec<_>>(),
        live_rows.iter().map(String::as_str).collect::<Vec<_>>()
    );
    assert!(captured.cursor.visible);
    assert_eq!(captured.cursor.row, live.cursor.row);
    assert_eq!(emulator.snapshot().scrollback, 12);
    assert_eq!(
        emulator.selection_text().as_deref(),
        Some(selection_before.as_str())
    );
    assert!(emulator.has_selection_state());

    emulator.feed(b"\x1b[?25l");
    let hidden = screen_text(&emulator);
    assert!(!hidden.cursor.visible);
    assert_eq!(emulator.snapshot().scrollback, 12);
}

#[test]
fn text_capture_bounds_geometry_and_allocation_without_truncation() {
    let mut emulator = Emulator::with_history(2, 5, 0);
    emulator.feed(b"12345");

    let geometry = emulator
        .capture_text_with_limits(4, 2, 100)
        .expect_err("columns exceed the capture bound");
    assert_eq!(
        geometry,
        super::TextCaptureError::GeometryLimit {
            columns: 5,
            rows: 2,
            max_columns: 4,
            max_rows: 2
        }
    );
    let rows = emulator
        .capture_text_with_limits(5, 1, 100)
        .expect_err("rows exceed the capture bound");
    assert_eq!(
        rows,
        super::TextCaptureError::GeometryLimit {
            columns: 5,
            rows: 2,
            max_columns: 5,
            max_rows: 1
        }
    );
    assert_eq!(
        emulator
            .capture_text_with_limits(5, 2, 4)
            .expect_err("text exceeds the byte bound"),
        super::TextCaptureError::TextLimitExceeded { limit_bytes: 4 }
    );
    let exact = emulator
        .capture_text_with_limits(5, 2, 5)
        .expect("an exact-size capture is not truncated or rejected");
    assert_eq!(captured_rows(&exact), ["12345", ""]);

    let wide = Emulator::with_history(1, (super::MAX_CAPTURE_COLUMNS + 1) as u16, 0);
    assert!(matches!(
        wide.capture_text(),
        Err(super::TextCaptureError::GeometryLimit {
            columns,
            ..
        }) if columns == super::MAX_CAPTURE_COLUMNS + 1
    ));
    let tall = Emulator::with_history((super::MAX_CAPTURE_ROWS + 1) as u16, 2, 0);
    assert!(matches!(
        tall.capture_text(),
        Err(super::TextCaptureError::GeometryLimit { rows, .. })
            if rows == super::MAX_CAPTURE_ROWS + 1
    ));

    let cell_bound = Emulator::with_history(2, 5, 0);
    assert!(matches!(
        cell_bound.capture_text_with_bounds(5, 2, 9, 100),
        Err(super::TextCaptureError::CellLimitExceeded {
            columns,
            rows,
            cells,
            max_cells,
        }) if columns == 5
            && rows == 2
            && cells == 10
            && max_cells == 9
    ));

    let mut combining = Emulator::with_history(1, 5, 0);
    combining.feed(b"e");
    let mut marks = String::new();
    marks.push('\u{301}');
    marks.push_str(&"\u{301}".repeat(200_000));
    combining.feed(marks.as_bytes());
    assert_eq!(
        combining
            .capture_text_with_bounds(5, 1, 5, 16)
            .expect_err("oversized combining content stops at the early budget check"),
        super::TextCaptureError::TextLimitExceeded { limit_bytes: 16 }
    );
}

#[test]
fn text_capture_returns_coherent_frames_while_another_thread_feeds_the_emulator() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    let emulator = Arc::new(Mutex::new(Emulator::with_history(24, 80, 10)));
    let stop = Arc::new(AtomicBool::new(false));
    let frames = Arc::new(AtomicUsize::new(0));
    let writer = {
        let emulator = Arc::clone(&emulator);
        let stop = Arc::clone(&stop);
        let frames = Arc::clone(&frames);
        std::thread::spawn(move || {
            let mut frame = 0usize;
            while !stop.load(Ordering::Relaxed) {
                let mark = if frame % 2 == 0 { b'A' } else { b'B' };
                let mut bytes = Vec::with_capacity(24 * 81 + 8);
                bytes.extend_from_slice(b"\x1b[H\x1b[2J");
                for row in 0..24 {
                    bytes.extend(std::iter::repeat_n(mark, 79));
                    if row < 23 {
                        bytes.extend_from_slice(b"\r\n");
                    }
                }
                emulator.lock().expect("emulator lock").feed(&bytes);
                frames.fetch_add(1, Ordering::Relaxed);
                frame += 1;
            }
        })
    };

    while frames.load(Ordering::Relaxed) == 0 {
        std::thread::yield_now();
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut captures = 0usize;
    let mut saw_a = false;
    let mut saw_b = false;
    while (captures < 20 || !saw_a || !saw_b) && Instant::now() < deadline {
        let capture = emulator
            .lock()
            .expect("emulator lock")
            .capture_text()
            .expect("capture");
        assert_eq!(capture.rows.len(), 24);
        assert!(capture.rows.iter().all(|row| row.text.len() == 79));
        assert!(capture.rows.iter().all(|row| {
            let mut chars = row.text.chars();
            let first = chars.next().expect("non-empty row");
            chars.all(|character| character == first)
        }));
        let all_same = capture
            .rows
            .iter()
            .all(|row| row.text == capture.rows[0].text);
        assert!(all_same, "capture mixed two frames");
        saw_a |= capture.rows[0].text.starts_with('A');
        saw_b |= capture.rows[0].text.starts_with('B');
        captures += 1;
    }
    stop.store(true, Ordering::Relaxed);
    writer.join().expect("writer finishes");
    assert!(
        saw_a && saw_b,
        "capture did not observe both frames; captures={captures} frames={}",
        frames.load(Ordering::Relaxed)
    );
    assert!(captures >= 20, "capture loop did not make progress");
    assert!(
        frames.load(Ordering::Relaxed) >= 2,
        "writer made no progress under capture"
    );
}

#[test]
#[ignore = "measurement: run with --ignored --nocapture"]
fn measure_text_capture_latency_and_allocation() {
    use std::sync::Mutex;
    use std::time::Instant;

    fn allocated_bytes(capture: &super::ScreenText) -> usize {
        let rows = capture.rows.capacity() * std::mem::size_of::<super::ScreenTextRow>();
        let strings: usize = capture.rows.iter().map(|row| row.text.capacity()).sum();
        rows + strings
    }

    fn measure(
        label: &str,
        columns: u16,
        rows: u16,
        fill: impl FnOnce(&mut Emulator),
        samples: usize,
        expect_text_limit: bool,
    ) {
        let mut emulator = Emulator::with_history(rows, columns, 0);
        fill(&mut emulator);
        let emulator = Mutex::new(emulator);
        let mut total = std::time::Duration::ZERO;
        let mut lock_hold = std::time::Duration::ZERO;
        let mut max_hold = std::time::Duration::ZERO;
        let mut allocation = 0usize;
        let mut text_bytes = 0usize;
        for _ in 0..samples {
            let call_start = Instant::now();
            let guard = emulator.lock().expect("measurement lock");
            let hold_start = Instant::now();
            let captured = guard.capture_text();
            let hold = hold_start.elapsed();
            drop(guard);
            total += call_start.elapsed();
            lock_hold += hold;
            max_hold = max_hold.max(hold);
            match captured {
                Ok(capture) if !expect_text_limit => {
                    allocation = allocated_bytes(&capture);
                    text_bytes = capture.rows.iter().map(|row| row.text.len()).sum();
                }
                Err(super::TextCaptureError::TextLimitExceeded { limit_bytes })
                    if expect_text_limit =>
                {
                    allocation = 0;
                    text_bytes = limit_bytes;
                }
                other => panic!("{label}: unexpected capture result {other:?}"),
            }
        }
        let text_label = if expect_text_limit {
            "text limit bytes"
        } else {
            "text bytes"
        };
        println!(
            "{label}: mean latency {:.1}us, mean lock hold {:.1}us, max lock hold {:.1}us, retained allocation {} bytes, {text_label} {} bytes",
            total.as_secs_f64() * 1e6 / samples as f64,
            lock_hold.as_secs_f64() * 1e6 / samples as f64,
            max_hold.as_secs_f64() * 1e6,
            allocation,
            text_bytes,
        );
    }

    for (label, columns, rows) in [
        ("80x24", 80u16, 24u16),
        ("200x60", 200, 60),
        ("400x120", 400, 120),
    ] {
        measure(
            label,
            columns,
            rows,
            |emulator| {
                let unicode = "界e\u{301}";
                let mut stream = Vec::new();
                for row in 0..rows {
                    let prefix = format!("{row:04} representative terminal output ");
                    stream.extend_from_slice(prefix.as_bytes());
                    let remaining =
                        usize::from(columns).saturating_sub(prefix.len() + unicode.len());
                    stream.extend(std::iter::repeat_n(b'.', remaining));
                    stream.extend_from_slice(unicode.as_bytes());
                    if row + 1 < rows {
                        stream.extend_from_slice(b"\r\n");
                    }
                }
                emulator.feed(&stream);
            },
            50,
            false,
        );
    }

    let max_columns = super::MAX_CAPTURE_COLUMNS as u16;
    let max_rows_at_max_columns = (super::MAX_CAPTURE_CELLS / super::MAX_CAPTURE_COLUMNS) as u16;
    measure(
        "max-empty 4096x512",
        max_columns,
        max_rows_at_max_columns,
        |_| {},
        10,
        false,
    );
    let max_rows = super::MAX_CAPTURE_ROWS as u16;
    let max_columns_at_max_rows = (super::MAX_CAPTURE_CELLS / super::MAX_CAPTURE_ROWS) as u16;
    measure(
        "max-empty 1024x2048",
        max_columns_at_max_rows,
        max_rows,
        |_| {},
        10,
        false,
    );
    measure(
        "max-filled 4096x512",
        max_columns,
        max_rows_at_max_columns,
        |emulator| {
            let mut row = Vec::with_capacity(usize::from(max_columns) + 2);
            for index in 0..usize::from(max_columns) {
                row.push(if index % 16 == 0 { b'#' } else { b'a' });
            }
            let mut stream = Vec::new();
            for r in 0..max_rows_at_max_columns {
                stream.extend_from_slice(&row);
                if r + 1 < max_rows_at_max_columns {
                    stream.extend_from_slice(b"\r\n");
                }
            }
            emulator.feed(&stream);
        },
        5,
        false,
    );
    measure(
        "max-oversized-combining 4096x512",
        max_columns,
        max_rows_at_max_columns,
        |emulator| {
            // Put the oversized cell at the final screen cell so the capture
            // scans the full permitted grid before stopping at the budget.
            let row = max_rows_at_max_columns - 1;
            let prefix = format!("\x1b[{};{}H", row + 1, max_columns);
            emulator.feed(prefix.as_bytes());
            emulator.feed(b"e");
            let marks = b"\xcc\x81".repeat(super::MAX_CAPTURE_TEXT_BYTES / 2 + 1);
            emulator.feed(&marks);
        },
        1,
        true,
    );
}
