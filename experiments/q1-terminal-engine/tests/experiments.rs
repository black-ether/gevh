use alacritty_terminal::index::{Column, Line, Point};
use q1_terminal_engine::alacritty_engine::AlacrittyEngine;
use q1_terminal_engine::demo::{numbered_lines, Vt100SelectionDemo};
use q1_terminal_engine::vt100_engine::Vt100Engine;

#[test]
fn vt100_timeline_requires_offset_walk_and_preserves_selection_by_coordinate() {
    let mut demo = Vt100SelectionDemo::new(8, 40, 100);
    demo.feed(&numbered_lines("L", 1, 40));
    let start = demo.locate("L005").unwrap();
    let end = demo.locate("L035").unwrap();
    demo.select(start, (end.0, end.1 + 3));
    let base = demo.selection_text().unwrap();
    assert_eq!(base.lines().count(), 31);
    demo.engine.scroll_delta(10);
    assert_eq!(demo.selection_text().as_deref(), Some(base.as_str()));
    demo.feed(&numbered_lines("L", 41, 45));
    assert_eq!(demo.selection_text().as_deref(), Some(base.as_str()));
}

#[test]
fn alacritty_selection_and_vt100_shadow_agree_on_bounds_and_eviction() {
    let mut demo = Vt100SelectionDemo::new(8, 40, 10);
    demo.feed(&numbered_lines("L", 1, 20));
    let s = demo.locate("L006").unwrap();
    let e = demo.locate("L018").unwrap();
    demo.select(s, (e.0, e.1 + 3));
    let before = demo.selection_text().unwrap();
    demo.feed(&numbered_lines("L", 21, 25));
    let partial = demo.selection_text().unwrap();
    assert_eq!(before.lines().count(), 13);
    assert_eq!(partial.lines().count(), 10);
    assert_eq!(partial.lines().next(), Some("L009"));
    demo.feed(&numbered_lines("L", 26, 40));
    assert!(demo.selection_text().is_none());

    let mut a = AlacrittyEngine::with_history(8, 40, 10);
    a.feed(&numbered_lines("L", 1, 20));
    let s = a.find_absolute("L006").unwrap();
    let e = a.find_absolute("L018").unwrap();
    a.select_simple(
        Point::new(Line(s.0), Column(s.1)),
        Point::new(Line(e.0), Column(e.1 + 3)),
    );
    let abefore = a.selection_to_string().unwrap();
    assert_eq!(abefore, before);
    a.feed(&numbered_lines("L", 21, 25));
    assert_eq!(a.selection_to_string().unwrap(), partial);
    a.feed(&numbered_lines("L", 26, 40));
    assert!(a.selection_to_string().is_none());
}

#[test]
fn wrapped_selection_reconstructs_without_newline() {
    let long = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut demo = Vt100SelectionDemo::new(5, 10, 20);
    demo.feed(long.as_bytes());
    demo.feed(b"\r\n");
    let timeline = demo.engine.timeline();
    assert!(timeline[0].wrapped);
    let end_row = timeline.iter().position(|r| !r.wrapped).unwrap();
    let last_len = timeline[end_row].trimmed_text().chars().count() as u16;
    demo.select((0, 0), (end_row, last_len - 1));
    assert_eq!(demo.selection_text().as_deref(), Some(long));

    let mut a = AlacrittyEngine::with_history(5, 10, 20);
    a.feed(long.as_bytes());
    a.feed(b"\r\n");
    let tl = a.timeline();
    assert!(tl[0].wrapped);
    let end_row = tl.iter().position(|r| !r.wrapped).unwrap();
    let last_len = tl[end_row].trimmed_text().chars().count();
    a.select_simple(
        Point::new(Line(0), Column(0)),
        Point::new(Line(end_row as i32), Column(last_len - 1)),
    );
    assert_eq!(a.selection_to_string().as_deref(), Some(long));
}

#[test]
fn width_resize_reflows_in_alacritty_and_truncates_in_vt100() {
    let long = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut vt = Vt100Engine::new(5, 30, 20);
    let mut al = AlacrittyEngine::with_history(5, 30, 20);
    vt.feed(long.as_bytes());
    vt.feed(b"\r\n");
    al.feed(long.as_bytes());
    al.feed(b"\r\n");
    vt.resize(12, 5);
    al.resize(12, 5);
    assert_eq!(vt.timeline()[0].trimmed_text(), "0123456789AB");
    let al_text: String = al
        .timeline()
        .iter()
        .map(|r| r.trimmed_text())
        .collect::<Vec<_>>()
        .join("|");
    assert!(
        al_text.contains("0123456789AB|CDEFGHIJKLMN|OPQRSTUVWXYZ"),
        "{al_text}"
    );
}

#[test]
fn deterministic_row_resize_preserves_alacritty_selection_for_probe_shape() {
    let mut a = AlacrittyEngine::with_history(24, 80, 2000);
    for n in 1..=60 {
        a.feed(format!("PROBE-{n:03}\r\n").as_bytes());
    }
    let s = a.find_absolute("PROBE-005").unwrap();
    let e = a.find_absolute("PROBE-040").unwrap();
    a.select_simple(
        Point::new(Line(s.0), Column(s.1)),
        Point::new(Line(e.0), Column(e.1 + "PROBE-040".len() - 1)),
    );
    let base = a.selection_to_string().unwrap();
    assert_eq!(base.lines().count(), 36);
    a.resize(80, 16);
    assert_eq!(a.selection_to_string().as_deref(), Some(base.as_str()));
    a.resize(80, 24);
    assert_eq!(a.selection_to_string().as_deref(), Some(base.as_str()));
}

#[test]
fn alt_screen_clears_engine_selection_and_vt100_shadow_hides_primary() {
    let mut al = AlacrittyEngine::with_history(6, 40, 100);
    al.feed(&numbered_lines("P", 1, 10));
    let s = al.find_absolute("P003").unwrap();
    let e = al.find_absolute("P008").unwrap();
    al.select_simple(
        Point::new(Line(s.0), Column(s.1)),
        Point::new(Line(e.0), Column(e.1 + 3)),
    );
    assert!(al.selection_to_string().is_some());
    al.feed(b"\x1b[?1049hALT");
    assert!(al.selection_to_string().is_none());
    al.feed(b"\x1b[?1049l");
    assert!(al.selection_to_string().is_none());

    let mut demo = Vt100SelectionDemo::new(6, 40, 100);
    demo.feed(&numbered_lines("P", 1, 10));
    let s = demo.locate("P003").unwrap();
    let e = demo.locate("P008").unwrap();
    demo.select(s, (e.0, e.1 + 3));
    let base = demo.selection_text().unwrap();
    demo.feed(b"\x1b[?1049hALT");
    assert!(demo.selection_text().is_none());
    demo.feed(b"\x1b[?1049l");
    assert_eq!(demo.selection_text().as_deref(), Some(base.as_str()));
}

#[test]
fn mode_sequence_compatibility_gaps() {
    let mut al = AlacrittyEngine::with_history(4, 40, 10);
    al.feed(b"\x1b[?9h");
    assert!(!al
        .modes()
        .contains(alacritty_terminal::term::TermMode::MOUSE_REPORT_CLICK));
    al.feed(b"\x1b[?1000h");
    assert!(al
        .modes()
        .contains(alacritty_terminal::term::TermMode::MOUSE_REPORT_CLICK));
    al.feed(b"\x1b[?47h");
    assert!(!al
        .modes()
        .contains(alacritty_terminal::term::TermMode::ALT_SCREEN));
    al.feed(b"\x1b[?1047h");
    assert!(!al
        .modes()
        .contains(alacritty_terminal::term::TermMode::ALT_SCREEN));
    al.feed(b"\x1b[?1049h");
    assert!(al
        .modes()
        .contains(alacritty_terminal::term::TermMode::ALT_SCREEN));

    let mut vt = Vt100Engine::new(4, 40, 10);
    vt.feed(b"\x1b[?9h");
    assert_eq!(vt.snapshot().modes.mouse_tracking, "press");
    vt.feed(b"\x1b[?47h");
    assert!(vt.snapshot().modes.alternate_screen);
    vt.feed(b"\x1b[?47l\x1b[?1047h");
    assert!(!vt.snapshot().modes.alternate_screen);
}
