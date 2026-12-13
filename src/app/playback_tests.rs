use super::*;
use crate::session::Kind;
use ratatui::{backend::TestBackend, Terminal};
use PlaybackAction::*;

fn load(name: &str) -> App {
    App::load_recording("codex", &std::path::Path::new("tests/fixtures").join(name)).unwrap()
}

fn frame(app: &mut App, width: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, 24)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
    let buf = terminal.backend().buffer();
    (0..24)
        .map(|y| {
            (0..width)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn click(app: &mut App, r: Rect) {
    app.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: r.x,
            row: r.y,
            modifiers: KeyModifiers::NONE,
        },
        8,
    );
}

fn button(app: &App, action: PlaybackAction) -> Rect {
    app.hits
        .playback_buttons
        .iter()
        .find(|(a, _)| *a == action)
        .unwrap()
        .1
}

#[test]
fn timeline_controls_across_splits_resize_and_replaced_tabs() {
    for ascii in [false, true] {
        let mut app = load("context-window.jsonl");
        app.ascii_playback = ascii;
        app.open_prompt_workspace();
        for width in [40, 60, 80, 120] {
            let text = frame(&mut app, width);
            let bar = text.lines().nth_back(1).unwrap();
            assert_eq!(app.hits.bottom_buttons.len(), 3, "{bar}");
            assert_eq!(app.hits.playback_buttons.len(), 4);
            assert!(bar.contains("1.0"));
            assert!(bar.contains(if ascii { ">" } else { "" }), "{bar}");
            let toggle = button(&app, Toggle);
            click(&mut app, toggle);
            let text = frame(&mut app, width);
            assert!(text
                .lines()
                .nth_back(1)
                .unwrap()
                .contains(if ascii { "||" } else { "" }));
            assert_eq!(toggle, button(&app, Toggle));
            click(&mut app, toggle);
            assert_eq!(app.next_wakeup(), None);
            let faster = button(&app, Faster);
            click(&mut app, faster);
            assert!(frame(&mut app, width)
                .lines()
                .nth_back(1)
                .unwrap()
                .contains("2.0"));
            let reset = button(&app, Reset);
            click(&mut app, reset);
            assert_eq!(app.playback.as_ref().unwrap().speed(), 1.);
            app.set_kind(pane::Kind::Detail);
            app.layout
                .split(app.layout.focus(), crate::bsp::Dir::Horizontal, 0.5)
                .unwrap();
            frame(&mut app, width);
            assert_eq!(toggle, button(&app, Toggle));
        }
    }
    let mut demo = App::new();
    frame(&mut demo, 80);
    assert!(demo.hits.playback_buttons.is_empty());
    assert!(demo.hits.timeline_toggle.is_none());
    let mut snapshot = App::from_session(crate::session::Session::default());
    frame(&mut snapshot, 80);
    assert!(snapshot.hits.timeline_track.is_none());
    assert!(snapshot.hits.timeline_toggle.is_none());
}

#[test]
fn timeline_visibility_clock_and_display_preferences() {
    let mut app = load("context-window.jsonl");
    let t = Instant::now();
    app.control_at(Faster, t);
    app.control_at(Toggle, t);
    frame(&mut app, 112);
    let track = app.hits.timeline_track.unwrap();
    assert_eq!(track, Rect::new(0, 22, 56, 1));
    assert!(app.advance_playback(t + Duration::from_millis(50)));
    let bar = frame(&mut app, 112);
    assert!(bar.contains("≈00:00:00:100 / ≈00:00:02:"), "{bar}");
    let collapse = app.hits.timeline_toggle.unwrap();
    click(&mut app, collapse);
    let hidden = frame(&mut app, 112);
    assert!(hidden.lines().last().unwrap().ends_with('▲'));
    assert!(app.hits.timeline_track.is_none() && app.hits.playback_buttons.is_empty());
    assert_eq!(app.hits.bottom_buttons.len(), 3);
    assert!(app.playback_frame.is_none());
    let mut restored = load("context-window.jsonl");
    restored.restore_appearance(&app.appearance_preferences());
    assert!(!restored.show_timeline);
    restored.settings_open = true;
    restored.settings_page = SettingsPage::Display;
    assert!(frame(&mut restored, 80).contains("4 Playback timeline"));
    restored.handle_key(KeyEvent::new(KeyCode::Char('4'), KeyModifiers::NONE), 8);
    assert!(restored.show_timeline);

    assert!(app.advance_playback(t + Duration::from_millis(375)));
    let expand = app.hits.timeline_toggle.unwrap();
    click(&mut app, expand);
    app.show_bottom_bar = false;
    let expanded = frame(&mut app, 112);
    let row = expanded.lines().last().unwrap();
    assert!(
        row.contains("2.0") && row.contains("≈00:00:00:750") && row.ends_with('▼'),
        "{row}"
    );
    assert!(app.playback.as_ref().unwrap().playing());
    assert_eq!(app.snapshot().unwrap().raw_records.len(), 4);
    let mut terminal = Terminal::new(TestBackend::new(40, 12)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    assert_eq!(app.hits.timeline_track.unwrap().y, 11);
    let buffer = terminal.backend().buffer();
    assert!((0..40).any(|x| {
        let cell = &buffer[(x, 11)];
        cell.symbol() == "●" && cell.fg == ratatui::style::Color::Red
    }));
}

#[test]
fn live_follows_late_results_across_modes_and_pin_waits_for_evidence() {
    let mut app = load("context-window.jsonl");
    app.open_prompt_workspace();
    frame(&mut app, 160);
    let (pane, live) = app.hits.live_buttons[0];
    click(&mut app, live);
    let t = Instant::now();
    app.control_at(Toggle, t);
    assert_eq!(app.arrived, 1);
    assert!(app.context.rows.is_empty());
    app.advance_playback(t + Duration::from_millis(500));
    let tool = app
        .snapshot()
        .unwrap()
        .execution()
        .find(|a| a.kind == Kind::Tool)
        .unwrap();
    assert_eq!(tool.details.len(), 1);
    let id = DetailId::Imported(tool.id.clone());
    assert_eq!(app.detail_id(pane), Some(id.clone()));
    app.toggle_wall();
    assert_eq!(app.detail_id(pane), Some(id.clone()));
    assert!(app.detail_input(pane).is_none());
    frame(&mut app, 160);
    assert_eq!(app.hits.file_links.len(), 1);
    app.advance_playback(t + Duration::from_millis(750));
    assert_eq!(app.detail_id(pane), Some(id.clone()));
    assert_eq!(
        app.snapshot()
            .unwrap()
            .execution()
            .find(|a| a.kind == Kind::Tool)
            .unwrap()
            .details
            .len(),
        2
    );
    frame(&mut app, 160);
    let pin = app.hits.detail_pin_buttons[0].1;
    click(&mut app, pin);
    assert!(!app.details[&pane].live);
    app.advance_playback(t + Duration::from_secs(4));
    assert_eq!(app.detail_id(pane), Some(id.clone()));
    app.control_at(Toggle, t + Duration::from_secs(5));
    frame(&mut app, 160);
    assert_eq!(app.details[&pane].pinned, Some(id.clone()));
    assert!(app.detail_event_index(pane).is_none());
    app.advance_playback(t + Duration::from_millis(5600));
    assert_eq!(app.detail_id(pane), Some(id));
    frame(&mut app, 160);
    click(&mut app, live);
    assert!(app.details[&pane].pinned.is_none() && app.details[&pane].live);
    click(&mut app, live);
    assert!(!app.details[&pane].live);
    assert!(app.detail_input(pane).is_some());
}

#[test]
fn live_prefers_explicit_activity_and_does_not_move_a_panned_wall() {
    let mut app = load("codex.jsonl");
    app.open_prompt_workspace();
    app.toggle_wall();
    app.size = Size::Micro;
    frame(&mut app, 80);
    let (pane, live) = app.hits.live_buttons[0];
    click(&mut app, live);
    let t = Instant::now();
    app.control_at(Toggle, t);
    let mut steps = 0;
    while app.playback.as_ref().unwrap().playing() {
        steps += 1;
        app.advance_playback(t + Duration::from_millis(steps * 250));
        if app.context.rows.len() > 18 {
            break;
        }
    }
    frame(&mut app, 80);
    app.pan_horizontal(true);
    let left = app.left;
    assert!(left > 0);
    let selected = app.sel.map(|i| app.slot_id(i));
    app.scroll = 3;
    for step in 1..=10 {
        app.advance_playback(t + Duration::from_millis((steps + step) * 250));
        frame(&mut app, 80);
        assert_eq!((app.left, app.scroll), (left, 3));
        assert_eq!(app.sel.map(|i| app.slot_id(i)), selected);
        assert!(app.details[&pane].live);
    }
    app.toggle_wall();
    frame(&mut app, 100);
    // A shell has no destination. Live and the saved pan survive the switch.
    app.sel = app
        .wall_ids
        .iter()
        .position(|id| app.snapshot().unwrap().resolve(id).unwrap().kind == Kind::Command);
    assert!(app.sel.is_some());
    app.toggle_wall();
    frame(&mut app, 80);
    assert_eq!((app.left, app.scroll), (left, 3));
    assert_eq!(app.sel.map(|i| app.slot_id(i)), selected);
    assert!(app.details[&pane].live);

    let mut reader =
        crate::session::Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
            .unwrap();
    reader.push(br#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":"active","status":"running"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":"later"}}
"#);
    let app = App::from_session(reader.finish());
    let active = app
        .snapshot()
        .unwrap()
        .execution()
        .find(|a| a.kind == Kind::Assistant)
        .unwrap();
    assert_eq!(app.live_id, Some(DetailId::Imported(active.id.clone())));
}

#[test]
fn playback_animation_clock_pause_speed_and_accounting() {
    let mut app = load("codex.jsonl");
    app.open_prompt_workspace();
    app.show_timeline = false; // Isolate the reveal deadline.
    app.reveal_rate = 10;
    frame(&mut app, 120);
    let (pane, live) = app.hits.live_buttons[0];
    click(&mut app, live);
    let t = Instant::now();
    let at = |ms| t + Duration::from_millis(ms);
    app.control_at(Toggle, t);
    app.advance_playback(at(7067));
    let first = frame(&mut app, 120);
    assert!(
        first.contains("Progress") && !first.contains("example 16"),
        "{first}"
    );
    assert_eq!(app.playback_frame, Some(at(7100)));
    assert!(!app.advance_playback(at(7099)));
    assert!(app.advance_playback(at(7100)));
    app.control_at(Toggle, at(7367));
    let paused = frame(&mut app, 120);
    assert!(
        paused.contains("exam") && !paused.contains("examp"),
        "{paused}"
    );
    assert_eq!(app.next_wakeup(), None);
    assert!(!app.advance_playback(at(9000)));
    assert_eq!(frame(&mut app, 120), paused);
    app.control_at(Faster, at(9000));
    app.control_at(Toggle, at(9000));
    app.advance_playback(at(9150));
    let partial = frame(&mut app, 120);
    assert!(
        partial.contains("example") && !partial.contains("example 16"),
        "{partial}"
    );
    app.advance_playback(at(9300));
    assert!(frame(&mut app, 120).contains("example 16"));
    assert_eq!(app.playback_frame, None);
    app.control_at(Reset, at(9300));
    app.advance_playback(at(9978));
    let tool = app.detail_id(pane).unwrap();
    assert!(app.context.references.is_empty());
    assert_eq!(app.snapshot().unwrap().raw_records.keys().last(), Some(&17));
    let before = frame(&mut app, 120);
    assert!(!before.contains("sample input 17"));
    app.advance_playback(at(9997));
    assert_eq!(app.context.references[0].1, 21065);
    assert_eq!(app.detail_id(pane), Some(tool));
    assert!(app.playback_frame.is_some());
    let after = frame(&mut app, 120);
    assert!(after.contains("example_tool"));
    assert!(!after.contains("sample input 17"));
    app.advance_playback(at(11400));
    assert!(frame(&mut app, 120).contains("sample input 17"));
}

#[test]
fn session_progress_follows_the_target_not_the_playhead() {
    let mut app = load("codex.jsonl");
    app.open_prompt_workspace();
    app.sel = Some(7);
    let full = frame(&mut app, 120);
    assert!(
        full.contains("Session · 8/169 (5%) · 00:00:07 / 00:11:09"),
        "{full}"
    );
    let (pane, pin) = app.hits.detail_pin_buttons[0];
    click(&mut app, pin);
    let t = Instant::now();
    app.control_at(Toggle, t);
    let waiting = frame(&mut app, 120);
    assert!(waiting.contains("Waiting for pinned item") && !waiting.contains("8/169"));
    app.advance_playback(t + Duration::from_millis(7367));
    let current = frame(&mut app, 120);
    assert!(current.contains("Observed · 8/8 (100%) · 00:00:07 / 00:11:09"));
    app.advance_playback(t + Duration::from_secs(18));
    app.sel = Some(0);
    let narrow = frame(&mut app, 72);
    assert_eq!(app.detail_event_index(pane), Some(7));
    assert!(
        narrow.contains("Observed · 8/") && narrow.contains("00:00:07 / 00:11:09"),
        "{narrow}"
    );
    assert!(!narrow.contains("8/8 ") && !narrow.contains("8/169"));
    app.advance_playback(t + Duration::from_secs(700));
    while app.playback.as_ref().unwrap().playing() {
        app.advance_playback(t + Duration::from_secs(700));
    }
    assert!(frame(&mut app, 120).contains("Session · 8/169 (5%) · 00:00:07 / 00:11:09"));
}

#[test]
fn session_progress_keeps_round_and_source_positions_distinct() {
    let mut app = load("codex.jsonl");
    app.open_prompt_workspace();
    app.toggle_wall();
    app.sel = Some(app.context.rows[2].start + 10);
    let context = frame(&mut app, 160);
    println!("{context}");
    assert!(context.contains("Round 03") && context.contains("first seen 00:00:11"));
    let pin = app.hits.detail_pin_buttons[0].1;
    click(&mut app, pin);
    app.toggle_wall();
    let pinned = frame(&mut app, 160);
    let progress = "Session · 22/169 (13%) · 00:00:28 / 00:11:09";
    assert!(context.contains(progress));
    assert!(pinned.contains(progress) && pinned.contains("first seen 00:00:11"));
    let mut no_clock = load("context-window.jsonl");
    no_clock.open_prompt_workspace();
    assert!(frame(&mut no_clock, 120).contains("Session · 1/13 (8%) · — / ≈00:00:02"));
    let mut gev = App::load_recording(
        "gev",
        std::path::Path::new("tests/fixtures/gev/need/events.jsonl"),
    )
    .unwrap();
    gev.open_prompt_workspace();
    assert!(frame(&mut gev, 120).contains("Session · 1/3 (33%) · 1 ms / 13 ms"));
}

#[test]
fn rendered_playback_states() {
    let mut app = load("codex.jsonl");
    app.open_prompt_workspace();
    app.ascii_playback = false;
    app.reveal_rate = 10;
    frame(&mut app, 112);
    let live = app.hits.live_buttons[0].1;
    click(&mut app, live);
    let t = Instant::now();
    let at = |ms| t + Duration::from_millis(ms);
    app.control_at(Toggle, t);
    app.advance_playback(at(7367));
    let playing = frame(&mut app, 112);
    assert!(playing.contains("Observed · 8/8 (100%) · 00:00:07 / 00:11:09"));
    assert!(playing.contains("") && playing.contains("exam") && !playing.contains("example 16"));
    println!("---playing---\n{playing}");
    app.control_at(Toggle, at(7367));
    app.control_at(Faster, at(7367));
    let paused = frame(&mut app, 112);
    assert!(paused.contains("") && paused.contains("2.0"));
    println!("---paused---\n{paused}");
    app.control_at(Toggle, at(7367));
    app.advance_playback(at(8300));
    app.toggle_wall();
    let context = frame(&mut app, 112);
    assert!(context.contains("example_tool") && context.contains("21.1k"));
    println!("---context---\n{context}\n---end---");
}

#[test]
fn playback_with_a_real_shell_and_resized_workspace() {
    let mut app = load("codex.jsonl");
    app.open_prompt_workspace();
    let t = Instant::now();
    app.control_at(Toggle, t);
    let path = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };
    app.try_open_shell(std::path::Path::new(path)).unwrap();
    let shell = app.focused_shell_id();
    frame(&mut app, 120);
    app.handle_paste("echo GEVH_PLAYBACK_OK");
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 10);
    app.advance_playback(t + Duration::from_secs(8));
    frame(&mut app, 96);
    assert_eq!(app.hits.playback_buttons.len(), 4);
    assert!(app.playback.as_ref().unwrap().playing());
    // The playback clock is fixed. Wait only for the real PTY's echo.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if app.pump_shells() {
            let snapshot = app.shells[&shell].screen_snapshot();
            if snapshot.lines.iter().any(|line| {
                line.iter()
                    .map(|c| c.text.as_str())
                    .collect::<String>()
                    .trim()
                    == "GEVH_PLAYBACK_OK"
            }) {
                break;
            }
        }
        assert!(
            Instant::now() < deadline,
            "PTY did not return command output"
        );
        std::thread::yield_now();
    }
    app.close_focused_tab();
    assert!(app.shells.is_empty());
    assert!(app.next_wakeup().is_some());
}

#[test]
#[ignore = "requires GEVH_REFERENCE pointing at the private rollout"]
fn private_reference_walls_and_live_detail() {
    let path = std::env::var_os("GEVH_REFERENCE").unwrap();
    let mut app = App::load_recording("codex", std::path::Path::new(&path)).unwrap();
    app.open_prompt_workspace();
    let ids = app.wall_ids.clone();
    app.sel = Some(88);
    let session = frame(&mut app, 120);
    assert!(session.contains("Session · 89/171 (52%)") && session.contains("/ 00:15:26"));
    app.sel = app.wall_ids.iter().position(|id| {
        app.snapshot().unwrap().semantic_activity(id).unwrap().label == "request_user_input_async"
    });
    let tool = frame(&mut app, 120);
    assert!(tool.contains("Call to result · ≈29 ms") && tool.contains("00:00:09 / 00:15:26"));
    let (pane, live) = app.hits.live_buttons[0];
    click(&mut app, live);
    let mut now = Instant::now();
    app.control_at(Toggle, now);
    let mut frames = 0;
    while let Some(delay) = app.playback.as_ref().unwrap().wakeup(now) {
        now += delay;
        app.advance_playback(now);
        if frames % 8 == 0 {
            app.toggle_wall();
        }
        app.size = Size::ALL[frames % 4];
        frame(&mut app, if frames % 2 == 0 { 100 } else { 120 });
        if let Some(DetailId::Imported(id)) = app.detail_id(pane) {
            assert!(app.snapshot().unwrap().resolve(&id).is_some());
        }
        frames += 1;
        assert!(frames <= 382);
    }
    assert_eq!(ids, app.wall_ids);
    assert_eq!(app.context.rows.len(), 45);
    assert!(frames > 10);
    println!("{frames} private playback frames");
}

#[test]
fn duration_colors_follow_incremental_snapshots() {
    use crate::appearance::{HEAT, UNTIMED};
    let mut app = load("codex.jsonl");
    app.restore_appearance("color_profile=Duration");
    let mut now = Instant::now();
    app.control_at(Toggle, now);
    let mut terminal = Terminal::new(TestBackend::new(110, 24)).unwrap();
    let mut seen = [false; 3];
    while let Some(delay) = app.playback.as_ref().unwrap().wakeup(now) {
        now += delay;
        app.advance_playback(now);
        app.sel = None;
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let buf = terminal.backend().buffer();
        for &(index, r) in &app.hits.blocks {
            let v = app
                .snapshot()
                .unwrap()
                .semantic_activity(&app.wall_ids[index])
                .unwrap();
            let d = crate::execution::heat_duration(&v);
            let expected = app.session_colors.thresholds.color(d);
            let cell = &buf[(r.x + (r.width - 1) / 2, r.y + (r.height - 1) / 2)];
            if let crate::session::semantic::Content::Model(m) = v.content {
                assert_eq!(cell.fg, expected);
                if m.response_timing.is_some_and(|t| t.heatmap_eligible()) {
                    assert!(HEAT.contains(&expected));
                    seen[0] = true;
                }
            } else {
                assert_eq!(cell.bg, expected);
                seen[if expected == UNTIMED { 1 } else { 2 }] = true;
            }
        }
        if seen.iter().all(|x| *x) {
            break;
        }
    }
    assert_eq!(seen, [true; 3]);
}
