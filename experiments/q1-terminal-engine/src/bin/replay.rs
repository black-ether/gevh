//! Deterministic byte-stream replay comparing vt100 0.18.1 and
//! alacritty_terminal 0.26.0 on identical inputs.

use alacritty_terminal::index::{Column, Line, Point};
use q1_terminal_engine::alacritty_engine::AlacrittyEngine;
use q1_terminal_engine::demo::{numbered_lines, Vt100SelectionDemo};
use q1_terminal_engine::vt100_engine::Vt100Engine;
use q1_terminal_engine::{CellSnap, ModesSnap, ScreenSnap};

fn main() {
    println!("== Q1 deterministic replay: vt100 0.18.1 vs alacritty_terminal 0.26.0 ==");
    scenario_ascii_attrs();
    scenario_unicode_wide();
    scenario_wrap_resize();
    scenario_scrollback_eviction();
    scenario_alt_screen();
    scenario_modes();
    selection_conditions();
    println!("== end replay ==");
}

fn vt(rows: u16, cols: u16, history: usize) -> Vt100Engine {
    Vt100Engine::new(rows, cols, history)
}

fn alac(rows: u16, cols: u16, history: usize) -> AlacrittyEngine {
    AlacrittyEngine::with_history(rows, cols, history)
}

fn mode_diffs(a: &ModesSnap, b: &ModesSnap) -> Vec<String> {
    let mut diffs = Vec::new();
    macro_rules! field {
        ($name:literal, $a:expr, $b:expr) => {
            if $a != $b {
                diffs.push(format!("{}: vt100={:?} alacritty={:?}", $name, $a, $b));
            }
        };
    }
    field!("alternate_screen", a.alternate_screen, b.alternate_screen);
    field!("app_cursor", a.app_cursor, b.app_cursor);
    field!("app_keypad", a.app_keypad, b.app_keypad);
    field!("bracketed_paste", a.bracketed_paste, b.bracketed_paste);
    field!("alternate_scroll", a.alternate_scroll, b.alternate_scroll);
    field!("focus_reporting", a.focus_reporting, b.focus_reporting);
    field!("hide_cursor", a.hide_cursor, b.hide_cursor);
    field!("mouse_tracking", a.mouse_tracking, b.mouse_tracking);
    field!("mouse_encoding", a.mouse_encoding, b.mouse_encoding);
    field!("kitty_keyboard", a.kitty_keyboard, b.kitty_keyboard);
    diffs
}

fn cells_equal(a: &CellSnap, b: &CellSnap) -> bool {
    a.symbol == b.symbol
        && a.fg == b.fg
        && a.bg == b.bg
        && a.bold == b.bold
        && a.dim == b.dim
        && a.italic == b.italic
        && a.underline == b.underline
        && a.inverse == b.inverse
        && a.wide == b.wide
        && a.wide_cont == b.wide_cont
}

fn row_cell_diffs(a: &ScreenSnap, b: &ScreenSnap, label: &str) -> Vec<String> {
    let mut diffs = Vec::new();
    let compare = |arows: &[q1_terminal_engine::RowSnap],
                   brows: &[q1_terminal_engine::RowSnap],
                   prefix: &str,
                   diffs: &mut Vec<String>| {
        for r in 0..arows.len().min(brows.len()) {
            let (ar, br) = (&arows[r], &brows[r]);
            if ar.wrapped != br.wrapped {
                diffs.push(format!(
                    "{label} {prefix} row {r}: wrapped vt100={} alacritty={}",
                    ar.wrapped, br.wrapped
                ));
            }
            for c in 0..ar.cells.len().min(br.cells.len()) {
                if !cells_equal(&ar.cells[c], &br.cells[c]) {
                    diffs.push(format!(
                        "{label} {prefix} row {r} col {c}: vt100={:?} alacritty={:?}",
                        ar.cells[c], br.cells[c]
                    ));
                    if diffs.len() >= 12 {
                        return;
                    }
                }
            }
        }
    };
    if a.rows.len() != b.rows.len() {
        diffs.push(format!(
            "{label} viewport row count vt100={} alacritty={}",
            a.rows.len(),
            b.rows.len()
        ));
    }
    compare(&a.rows, &b.rows, "viewport", &mut diffs);
    if a.history.len() != b.history.len() {
        diffs.push(format!(
            "{label} history rows vt100={} alacritty={}",
            a.history.len(),
            b.history.len()
        ));
    }
    compare(&a.history, &b.history, "history", &mut diffs);
    diffs
}

fn summarize_scenario(name: &str, a: &ScreenSnap, b: &ScreenSnap) {
    let vt_text = a.viewport_text();
    let al_text = b.viewport_text();
    let vt_hist: Vec<String> = a.history.iter().map(|r| r.trimmed_text()).collect();
    let al_hist: Vec<String> = b.history.iter().map(|r| r.trimmed_text()).collect();
    let cell_diffs = row_cell_diffs(a, b, name);
    let mode_diffs = mode_diffs(&a.modes, &b.modes);
    println!("\n-- {name} --");
    println!(
        "viewport text equal={} history text equal={} history rows vt100={} alacritty={} cursor vt100={:?} alacritty={:?} scroll vt100={} alacritty={}",
        vt_text == al_text,
        vt_hist == al_hist,
        a.history.len(),
        b.history.len(),
        a.cursor,
        b.cursor,
        a.scroll_offset,
        b.scroll_offset
    );
    if vt_text != al_text {
        println!("  vt100 viewport: {vt_text:?}");
        println!("  alacritty viewport: {al_text:?}");
    }
    if vt_hist != al_hist {
        let common = vt_hist
            .iter()
            .zip(al_hist.iter())
            .take_while(|(x, y)| x == y)
            .count();
        println!(
            "  history first diff at {common}: vt100={:?} alacritty={:?}",
            vt_hist.get(common),
            al_hist.get(common)
        );
    }
    println!("cell diffs (cap 12): {}", cell_diffs.len());
    for d in &cell_diffs {
        println!("  {d}");
    }
    println!("mode diffs: {}", mode_diffs.len());
    for d in &mode_diffs {
        println!("  {d}");
    }
}

fn scenario_ascii_attrs() {
    let stream = b"plain\r\n\x1b[1mbold\x1b[0m \x1b[2mdim\x1b[0m \x1b[3mital\x1b[0m \x1b[4munder\x1b[0m \x1b[7minv\x1b[0m\r\n\x1b[31mred\x1b[0m \x1b[38;5;208m256\x1b[0m \x1b[38;2;10;20;30mrgb\x1b[0m \x1b[48;2;1;2;3mbg\x1b[0m\r\n";
    let mut v = vt(4, 80, 10);
    let mut a = alac(4, 80, 10);
    v.feed(stream);
    a.feed(stream);
    summarize_scenario("ascii_attributes", &v.snapshot(), &a.snapshot());
}

fn scenario_unicode_wide() {
    let stream = "A界B🙂C e\u{301} z\u{0336} 全角テスト\r\n".as_bytes();
    let mut v = vt(4, 30, 10);
    let mut a = alac(4, 30, 10);
    v.feed(stream);
    a.feed(stream);
    summarize_scenario("unicode_wide_combining", &v.snapshot(), &a.snapshot());
}

fn scenario_wrap_resize() {
    let stream = b"0123456789ABCDEFGHIJ\r\nend\r\n";
    let mut v = vt(4, 10, 10);
    let mut a = alac(4, 10, 10);
    v.feed(stream);
    a.feed(stream);
    summarize_scenario("wrap_before_resize", &v.snapshot(), &a.snapshot());
    v.resize(6, 4);
    a.resize(6, 4);
    summarize_scenario(
        "wrap_after_col_resize_10_to_6",
        &v.snapshot(),
        &a.snapshot(),
    );
    v.resize(30, 4);
    a.resize(30, 4);
    summarize_scenario(
        "wrap_after_col_resize_6_to_30",
        &v.snapshot(),
        &a.snapshot(),
    );
}

fn scenario_scrollback_eviction() {
    let stream = numbered_lines("L", 1, 12);
    let mut v = vt(5, 40, 5);
    let mut a = alac(5, 40, 5);
    v.feed(&stream);
    a.feed(&stream);
    summarize_scenario("scrollback_capacity_5", &v.snapshot(), &a.snapshot());
    v.scroll_to(2);
    a.scroll_to_offset(2);
    summarize_scenario("scrollback_scrolled_up_2", &v.snapshot(), &a.snapshot());
}

fn scenario_alt_screen() {
    let mut v = vt(4, 40, 10);
    let mut a = alac(4, 40, 10);
    v.feed(b"P1\r\nP2\r\n");
    a.feed(b"P1\r\nP2\r\n");
    v.feed(b"\x1b[?1049hALT1\r\nALT2");
    a.feed(b"\x1b[?1049hALT1\r\nALT2");
    summarize_scenario("alt_1049_entered", &v.snapshot(), &a.snapshot());
    v.feed(b"\x1b[?1049l");
    a.feed(b"\x1b[?1049l");
    summarize_scenario("alt_1049_exited", &v.snapshot(), &a.snapshot());
    let mut v47 = vt(4, 40, 10);
    let mut a47 = alac(4, 40, 10);
    v47.feed(b"\x1b[?47hALT");
    a47.feed(b"\x1b[?47hALT");
    summarize_scenario("alt_47_entered", &v47.snapshot(), &a47.snapshot());
    let mut v1047 = vt(4, 40, 10);
    let mut a1047 = alac(4, 40, 10);
    v1047.feed(b"\x1b[?1047hALT");
    a1047.feed(b"\x1b[?1047hALT");
    summarize_scenario("alt_1047_entered", &v1047.snapshot(), &a1047.snapshot());
}

fn scenario_modes() {
    let sequences: &[(&str, &[u8])] = &[
        ("mouse_1000", b"\x1b[?1000h"),
        ("mouse_1002", b"\x1b[?1002h"),
        ("mouse_1003", b"\x1b[?1003h"),
        ("mouse_9_x10", b"\x1b[?9h"),
        ("mouse_utf8_1005", b"\x1b[?1005h"),
        ("mouse_sgr_1006", b"\x1b[?1006h"),
        ("alt_scroll_1007", b"\x1b[?1007h"),
        ("cursor_keys_1", b"\x1b[?1h"),
        ("keypad_=", b"\x1b="),
        ("bracketed_paste_2004", b"\x1b[?2004h"),
        ("focus_1004", b"\x1b[?1004h"),
        ("kitty_keyboard", b"\x1b[>1u"),
        ("hide_cursor_25l", b"\x1b[?25l"),
    ];
    println!("\n-- modes_sequence --");
    for (name, seq) in sequences {
        let mut v = vt(4, 40, 10);
        let mut a = alac(4, 40, 10);
        v.feed(seq);
        a.feed(seq);
        let vm = v.snapshot().modes;
        let am = a.snapshot().modes;
        let diffs = mode_diffs(&vm, &am);
        println!(
            "{name}: diffs={} vt100(mouse={},enc={},alt={},alt_scroll={},focus={},kitty={}) alacritty(mouse={},enc={},alt={},alt_scroll={},focus={},kitty={})",
            diffs.len(),
            vm.mouse_tracking,
            vm.mouse_encoding,
            vm.alternate_screen,
            vm.alternate_scroll,
            vm.focus_reporting,
            vm.kitty_keyboard,
            am.mouse_tracking,
            am.mouse_encoding,
            am.alternate_screen,
            am.alternate_scroll,
            am.focus_reporting,
            am.kitty_keyboard
        );
        for d in diffs {
            println!("  {d}");
        }
    }
}

fn selection_conditions() {
    println!("\n== selection behavior across conditions ==");
    // 1. Multi-viewport selection, scroll preservation, new output.
    {
        let mut v = Vt100SelectionDemo::new(8, 40, 100);
        v.feed(&numbered_lines("L", 1, 40));
        let start = v.locate("L005").unwrap();
        let end = v.locate("L035").unwrap();
        let end = (end.0, end.1 + 3);
        v.select(start, end);
        let baseline = v.selection_text();
        v.engine.scroll_delta(10);
        let after_scroll = v.selection_text();
        v.feed(&numbered_lines("L", 41, 45));
        let after_output = v.selection_text();

        let mut a = alac(8, 40, 100);
        a.feed(&numbered_lines("L", 1, 40));
        let s = a.find_absolute("L005").unwrap();
        let e = a.find_absolute("L035").unwrap();
        a.select_simple(
            Point::new(Line(s.0), Column(s.1)),
            Point::new(Line(e.0), Column(e.1 + 3)),
        );
        let abase = a.selection_to_string();
        a.scroll_display(10);
        let ascroll = a.selection_to_string();
        a.feed(&numbered_lines("L", 41, 45));
        let aoutput = a.selection_to_string();

        println!(
            "multi_viewport_selection: vt100 len={:?} alacritty len={:?} equal={}",
            baseline.as_ref().map(|s| s.len()),
            abase.as_ref().map(|s| s.len()),
            baseline == abase
        );
        println!(
            "  scroll_preserved: vt100={} alacritty={}",
            baseline == after_scroll,
            abase == ascroll
        );
        println!(
            "  new_output_preserved: vt100={} alacritty={}",
            baseline == after_output,
            abase == aoutput
        );
        println!(
            "  baseline first/last: vt100={:?}/{:?} alacritty={:?}/{:?}",
            baseline.as_ref().map(|s| s.lines().next()),
            baseline.as_ref().map(|s| s.lines().last()),
            abase.as_ref().map(|s| s.lines().next()),
            abase.as_ref().map(|s| s.lines().last())
        );
    }

    // 2. Scrollback eviction (bounded capacity).
    {
        let mut v = Vt100SelectionDemo::new(8, 40, 10);
        v.feed(&numbered_lines("L", 1, 20));
        let start = v.locate("L006").unwrap();
        let end = v.locate("L018").unwrap();
        v.select(start, (end.0, end.1 + 3));
        let before = v.selection_text();
        v.feed(&numbered_lines("L", 21, 25));
        let partial = v.selection_text();
        v.feed(&numbered_lines("L", 26, 40));
        let full = v.selection_text();
        let v_timeline = v.engine.timeline();
        let v_first = v_timeline.first().map(|r| r.trimmed_text());
        let v_last = v_timeline.last().map(|r| r.trimmed_text());

        let mut a = alac(8, 40, 10);
        a.feed(&numbered_lines("L", 1, 20));
        let s = a.find_absolute("L006").unwrap();
        let e = a.find_absolute("L018").unwrap();
        a.select_simple(
            Point::new(Line(s.0), Column(s.1)),
            Point::new(Line(e.0), Column(e.1 + 3)),
        );
        let abefore = a.selection_to_string();
        a.feed(&numbered_lines("L", 21, 25));
        let apartial = a.selection_to_string();
        a.feed(&numbered_lines("L", 26, 40));
        let afull = a.selection_to_string();

        println!(
            "eviction: before vt100={:?} alacritty={:?} equal={}",
            before.as_ref().map(|s| s.lines().count()),
            abefore.as_ref().map(|s| s.lines().count()),
            before == abefore
        );
        println!(
            "  partial_evict5 rows: vt100 lines={:?} first={:?} alacritty lines={:?} first={:?}",
            partial.as_ref().map(|s| s.lines().count()),
            partial.as_ref().and_then(|s| s.lines().next()),
            apartial.as_ref().map(|s| s.lines().count()),
            apartial.as_ref().and_then(|s| s.lines().next()),
        );
        println!(
            "  full_evict: vt100={:?} alacritty={:?}",
            full.as_ref().map(|s| s.lines().count()),
            afull.as_ref().map(|s| s.lines().count())
        );
        println!(
            "  retained timeline vt100 first={v_first:?} last={v_last:?} alacritty first={:?} last={:?}",
            a.timeline_texts().first(),
            a.timeline_texts().last()
        );
    }

    // 3. Wrapped lines.
    {
        let long = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
        let mut v = Vt100SelectionDemo::new(5, 10, 20);
        v.feed(long.as_bytes());
        v.feed(b"\r\n");
        let timeline = v.engine.timeline();
        let wrapped = timeline[0].wrapped;
        let v_end_row = timeline.iter().position(|r| !r.wrapped).unwrap_or(0);
        let v_last_len = timeline[v_end_row].trimmed_text().chars().count() as u16;
        v.select((0, 0), (v_end_row, v_last_len.saturating_sub(1)));
        let vtext = v.selection_text();

        let mut a = alac(5, 10, 20);
        a.feed(long.as_bytes());
        a.feed(b"\r\n");
        let atl = a.timeline();
        let awrapped = atl[0].wrapped;
        let a_end_row = atl.iter().position(|r| !r.wrapped).unwrap_or(0);
        let a_last_len = atl[a_end_row].trimmed_text().chars().count();
        a.select_simple(
            Point::new(Line(0), Column(0)),
            Point::new(Line(a_end_row as i32), Column(a_last_len.saturating_sub(1))),
        );
        let atext = a.selection_to_string();
        println!(
            "wrapped_selection: wrapped vt100={wrapped} alacritty={awrapped}; text vt100={:?} alacritty={:?} equal={}",
            vtext, atext, vtext == atext
        );
        println!(
            "  equals original long line: vt100={} alacritty={}",
            vtext.as_deref() == Some(long),
            atext.as_deref() == Some(long)
        );
    }

    // 4. Width resize: reflow vs truncation and selection.
    {
        let long = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
        let mut v = Vt100SelectionDemo::new(5, 30, 20);
        v.feed(long.as_bytes());
        v.feed(b"\r\n");
        v.select((0, 0), (0, 29));
        let vbefore = v.selection_text();
        v.resize(12, 5);
        let vafter = v.selection_text();

        let mut a = alac(5, 30, 20);
        a.feed(long.as_bytes());
        a.feed(b"\r\n");
        a.select_simple(
            Point::new(Line(0), Column(0)),
            Point::new(Line(0), Column(29)),
        );
        let abefore = a.selection_to_string();
        a.resize(12, 5);
        let aafter = a.selection_to_string();
        let asel_after = a.has_selection();
        // Re-select after resize to inspect reflow even though column resize
        // cleared the old selection.
        a.select_simple(
            Point::new(Line(0), Column(0)),
            Point::new(Line(0), Column(11)),
        );
        let afirst = a.selection_to_string();
        println!(
            "width_resize: before vt100={:?} alacritty={:?} equal={}",
            vbefore,
            abefore,
            vbefore == abefore
        );
        println!(
            "  after 30->12: vt100={:?} alacritty(selection_present={}, text={:?}) reflowed={:?}",
            vafter, asel_after, aafter, afirst
        );
        println!(
            "  timeline after resize: vt100={:?} alacritty={:?}",
            v.engine
                .timeline()
                .iter()
                .map(|r| r.trimmed_text())
                .collect::<Vec<_>>(),
            a.timeline_texts()
        );
    }

    // 5. Row/height resize survival.
    {
        let mut v = Vt100SelectionDemo::new(8, 40, 100);
        v.feed(&numbered_lines("L", 1, 30));
        let s = v.locate("L004").unwrap();
        let e = v.locate("L027").unwrap();
        v.select(s, (e.0, e.1 + 3));
        let before = v.selection_text();
        v.resize(40, 4);
        let shorter = v.selection_text();
        v.resize(40, 12);
        let taller = v.selection_text();

        let mut a = alac(8, 40, 100);
        a.feed(&numbered_lines("L", 1, 30));
        let s = a.find_absolute("L004").unwrap();
        let e = a.find_absolute("L027").unwrap();
        a.select_simple(
            Point::new(Line(s.0), Column(s.1)),
            Point::new(Line(e.0), Column(e.1 + 3)),
        );
        let abefore = a.selection_to_string();
        a.resize(40, 4);
        let ashorter = a.selection_to_string();
        a.resize(40, 12);
        let ataller = a.selection_to_string();
        println!(
            "height_resize: rows 8->4->12 preserved vt100={}/{} alacritty={}/{}",
            before == shorter,
            before == taller,
            abefore == ashorter,
            abefore == ataller
        );
        println!(
            "  line counts before/short/tall: vt100={:?}/{:?}/{:?} alacritty={:?}/{:?}/{:?}",
            before.as_ref().map(|s| s.lines().count()),
            shorter.as_ref().map(|s| s.lines().count()),
            taller.as_ref().map(|s| s.lines().count()),
            abefore.as_ref().map(|s| s.lines().count()),
            ashorter.as_ref().map(|s| s.lines().count()),
            ataller.as_ref().map(|s| s.lines().count()),
        );
    }

    // 6. Alternate-screen transitions.
    {
        let mut v = Vt100SelectionDemo::new(6, 40, 100);
        v.feed(&numbered_lines("P", 1, 10));
        let s = v.locate("P003").unwrap();
        let e = v.locate("P008").unwrap();
        v.select(s, (e.0, e.1 + 3));
        let before = v.selection_text();
        v.feed(b"\x1b[?1049hALT1\r\nALT2");
        let during = v.selection_text();
        let alt_mode = v.engine.snapshot().modes.alternate_screen;
        v.feed(b"\x1b[?1049l");
        let after = v.selection_text();

        let mut a = alac(6, 40, 100);
        a.feed(&numbered_lines("P", 1, 10));
        let s = a.find_absolute("P003").unwrap();
        let e = a.find_absolute("P008").unwrap();
        a.select_simple(
            Point::new(Line(s.0), Column(s.1)),
            Point::new(Line(e.0), Column(e.1 + 3)),
        );
        let abefore = a.selection_to_string();
        a.feed(b"\x1b[?1049hALT1\r\nALT2");
        let aduring = a.selection_to_string();
        let aalt = a
            .modes()
            .contains(alacritty_terminal::term::TermMode::ALT_SCREEN);
        a.feed(b"\x1b[?1049l");
        let aafter = a.selection_to_string();
        println!(
            "alt_screen_transition: vt100 during={:?} after_preserved={} (alt={}); alacritty during={:?} after={:?} before_present={} alt={}",
            during.as_ref().map(|s| s.len()),
            before == after,
            alt_mode,
            aduring.as_ref().map(|s| s.len()),
            aafter.as_ref().map(|s| s.len()),
            abefore.is_some(),
            aalt
        );
    }

    // 7. Selection while live output arrives at the bottom (no eviction).
    {
        let mut v = Vt100SelectionDemo::new(8, 40, 100);
        v.feed(&numbered_lines("L", 1, 10));
        let s = v.locate("L008").unwrap();
        let e = v.locate("L010").unwrap();
        v.select(s, (e.0, e.1 + 3));
        let before = v.selection_text();
        v.feed(&numbered_lines("L", 11, 16));
        let after = v.selection_text();

        let mut a = alac(8, 40, 100);
        a.feed(&numbered_lines("L", 1, 10));
        let s = a.find_absolute("L008").unwrap();
        let e = a.find_absolute("L010").unwrap();
        a.select_simple(
            Point::new(Line(s.0), Column(s.1)),
            Point::new(Line(e.0), Column(e.1 + 3)),
        );
        let abefore = a.selection_to_string();
        a.feed(&numbered_lines("L", 11, 16));
        let aafter = a.selection_to_string();
        println!(
            "live_output_preserved: vt100={} alacritty={} vt100 text={:?} alacritty text={:?}",
            before == after,
            abefore == aafter,
            after,
            aafter
        );
    }
}
