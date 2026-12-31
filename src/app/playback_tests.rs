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
        app.win.ascii_playback = ascii;
        app.open_prompt_workspace();
        let checkout = crate::session::Repository {
            branch: Some("main".into()),
            head: Some("aaaa111122223333444455556666777788889999".into()),
            ..Default::default()
        };
        app.git_repository = Some(checkout);
        for width in [40, 60, 80, 120] {
            let text = frame(&mut app, width);
            let bar = text.lines().nth_back(1).unwrap();
            let bottom = text.lines().last().unwrap();
            assert!(bottom.starts_with("main · aaaa111"), "{bottom}");
            assert!(
                !bottom.contains("Provider") && !bottom.contains("Profile"),
                "{bottom}"
            );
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
            assert_eq!(app.playback().unwrap().speed(), 1.);
            app.set_kind(pane::Kind::Detail);
            app.win
                .layout
                .split(app.win.layout.focus(), crate::bsp::Dir::Horizontal, 0.5)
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
    let checkout = crate::session::Repository {
        branch: Some("main".into()),
        head: Some("aaaa111122223333444455556666777788889999".into()),
        ..Default::default()
    };
    app.git_repository = Some(checkout);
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
    let bottom = hidden.lines().last().unwrap();
    assert!(bottom.contains("main · aaaa111"), "{bottom}");
    assert!(
        !bottom.contains("Provider") && !bottom.contains("Profile"),
        "{bottom}"
    );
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
    assert!(app.playback().unwrap().playing());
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
    assert_eq!(app.view().slots, 0);
    assert!(app.context().rows.is_empty());
    app.advance_playback(t + Duration::from_millis(500));
    let tool = app
        .snapshot()
        .unwrap()
        .execution()
        .find(|a| a.kind == Kind::Tool)
        .unwrap();
    assert_eq!(tool.details.len(), 1);
    let round_id = app
        .snapshot()
        .unwrap()
        .access()
        .rounds()
        .find(|round| {
            round
                .executions()
                .any(|execution| execution.id() == tool.id)
        })
        .expect("a round owns the live tool")
        .id()
        .to_owned();
    let id = app.current_target(DetailId::Imported(round_id.clone()));
    assert_eq!(app.detail_id(pane), Some(id.clone()));
    frame(&mut app, 160);
    assert_eq!(app.hits.file_links.len(), 1);
    app.switch_wall_mode_in(app.view().id(), WallMode::Context);
    assert_eq!(app.detail_id(pane), Some(id.clone()));
    assert!(app.detail_input(pane).is_none());
    frame(&mut app, 160);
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
    assert!(!app.detail_view(pane).unwrap().live);
    app.advance_playback(t + Duration::from_secs(4));
    assert_eq!(app.detail_id(pane), Some(id.clone()));
    // Seeking before the pinned round reveals it again waits on its identity.
    app.seek(Duration::ZERO);
    frame(&mut app, 160);
    assert_eq!(app.detail_view(pane).unwrap().pinned, Some(id.clone()));
    assert_eq!(app.detail_id(pane), None);
    assert!(frame(&mut app, 160).contains("Waiting for pinned item"));
    app.seek(Duration::MAX);
    frame(&mut app, 160);
    assert_eq!(app.detail_id(pane), Some(id));
    click(&mut app, live);
    assert!(app.detail_view(pane).unwrap().pinned.is_none() && app.detail_view(pane).unwrap().live);
    click(&mut app, live);
    assert!(!app.detail_view(pane).unwrap().live);
    assert!(app.detail_input(pane).is_some());
}

#[test]
fn live_prefers_explicit_activity_and_does_not_move_a_panned_wall() {
    let mut app = load("codex.jsonl");
    app.open_prompt_workspace();
    app.switch_wall_mode_in(app.view().id(), WallMode::Context);
    app.view_mut().size = Size::Micro;
    frame(&mut app, 80);
    let (pane, live) = app.hits.live_buttons[0];
    click(&mut app, live);
    let t = Instant::now();
    app.control_at(Toggle, t);
    let mut steps = 0;
    while app.playback().unwrap().playing() {
        steps += 1;
        app.advance_playback(t + Duration::from_millis(steps * 250));
        if app.context().rows.len() > 18 {
            break;
        }
    }
    frame(&mut app, 80);
    app.view_mut().pan_horizontal(true);
    let left = app.view().left;
    assert!(left > 0);
    let selected = app.view().sel.map(|i| app.slot_id(app.view().id(), i));
    app.view_mut().scroll = 3;
    for step in 1..=10 {
        app.advance_playback(t + Duration::from_millis((steps + step) * 250));
        frame(&mut app, 80);
        assert_eq!((app.view().left, app.view().scroll), (left, 3));
        assert_eq!(
            app.view().sel.map(|i| app.slot_id(app.view().id(), i)),
            selected
        );
        assert!(app.detail_view(pane).unwrap().live);
    }
    let view = app.view().id();
    app.switch_wall_mode_in(view, WallMode::Round);
    frame(&mut app, 100);
    assert_eq!(app.view().mode, WallMode::Round);
    app.switch_wall_mode_in(view, WallMode::Context);
    frame(&mut app, 80);
    assert_eq!(app.view().left, left);
    assert!(app.view().scroll <= app.hits.wall_max_scroll);
    assert_eq!(
        app.view().sel.map(|i| app.slot_id(app.view().id(), i)),
        selected
    );
    assert!(app.detail_view(pane).unwrap().live);

    let mut reader =
        crate::session::Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
            .unwrap();
    reader.push(br#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":"active","status":"running"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":"later"}}
"#);
    let app = App::from_session(reader.finish());
    let live = app
        .live_id()
        .expect("the active activity is the live target");
    let DetailId::Imported(id) = &live else {
        panic!("imported live target");
    };
    assert!(app.snapshot().unwrap().resolve(id).is_some());
    if let Some(slot) = app.slot_in_wall(&app.current_target(live.clone()), WallMode::Round) {
        assert_eq!(app.wall_ids()[slot], *id);
    }
}

fn after_progress(screen: &str) -> &str {
    screen.rsplit("▾ Progress").next().unwrap_or("")
}

#[test]
fn playback_animation_clock_pause_speed_and_accounting() {
    let mut app = load("codex.jsonl");
    app.open_prompt_workspace();
    app.show_timeline = false; // Isolate the reveal deadline.
    app.win.reveal_rate = 10;
    frame(&mut app, 120);
    let (pane, live) = app.hits.live_buttons[0];
    click(&mut app, live);
    let t = Instant::now();
    let at = |ms| t + Duration::from_millis(ms);
    app.control_at(Toggle, t);
    app.advance_playback(at(7067));
    app.set_detail_scroll(pane, u16::MAX);
    let first = frame(&mut app, 120);
    assert!(
        first.contains("▾ Progress") && !after_progress(&first).contains("example 16"),
        "{first}"
    );
    assert_eq!(app.playback_frame, Some(at(7100)));
    assert!(!app.advance_playback(at(7099)));
    assert!(app.advance_playback(at(7100)));
    app.control_at(Toggle, at(7367));
    app.set_detail_scroll(pane, u16::MAX);
    let paused = frame(&mut app, 120);
    assert!(
        after_progress(&paused).contains("exam") && !after_progress(&paused).contains("examp"),
        "{paused}"
    );
    assert_eq!(app.next_wakeup(), None);
    assert!(!app.advance_playback(at(9000)));
    assert_eq!(frame(&mut app, 120), paused);
    app.control_at(Faster, at(9000));
    app.control_at(Toggle, at(9000));
    app.advance_playback(at(9150));
    app.set_detail_scroll(pane, u16::MAX);
    let partial = frame(&mut app, 120);
    assert!(
        after_progress(&partial).contains("example")
            && !after_progress(&partial).contains("example 16"),
        "{partial}"
    );
    app.advance_playback(at(9300));
    app.set_detail_scroll(pane, u16::MAX);
    assert!(after_progress(&frame(&mut app, 120)).contains("example 16"));
    assert_eq!(app.playback_frame, None);
    app.control_at(Reset, at(9300));
    app.advance_playback(at(9978));
    let tool = app.detail_id(pane).unwrap();
    assert!(app.context().references.is_empty());
    assert_eq!(app.snapshot().unwrap().raw_records.keys().last(), Some(&17));
    app.set_detail_scroll(pane, u16::MAX);
    let before = frame(&mut app, 120);
    assert!(!before.contains("sample input 17"), "{before}");
    app.advance_playback(at(9997));
    assert_eq!(app.context().references[0].1, 21065);
    assert_eq!(app.detail_id(pane), Some(tool));
    assert!(app.playback_frame.is_some());
    app.set_detail_scroll(pane, u16::MAX);
    let after = frame(&mut app, 120);
    assert!(after.contains("example_tool"), "{after}");
    assert!(!after.contains("sample input 17"), "{after}");
    app.advance_playback(at(11400));
    assert!(app
        .detail_copy_markdown(pane)
        .unwrap()
        .contains("sample input 17"));
}

#[test]
fn session_progress_is_removed_from_default_round_header() {
    let mut app = load("codex.jsonl");
    app.open_prompt_workspace();
    app.view_mut().sel = Some(0);
    let total = app.wall_ids().len();
    let full = frame(&mut app, 120);
    assert!(full.contains("#1 Turn 01 · Round 01"), "{full}");
    assert!(!full.contains(&format!("Session · 1/{total}")), "{full}");
    assert!(!full.contains("Observed · 1/"), "{full}");
    let (pane, pin) = app.hits.detail_pin_buttons[0];
    click(&mut app, pin);
    let t = Instant::now();
    app.control_at(Toggle, t);
    let waiting = frame(&mut app, 120);
    assert!(
        waiting.contains("Waiting for pinned item") && !waiting.contains(&format!("1/{total}")),
        "{waiting}"
    );
    app.advance_playback(t + Duration::from_millis(7367));
    let current = frame(&mut app, 120);
    assert!(!current.contains("Observed · 1/"), "{current}");
    assert!(
        !current.contains(&format!("Session · 1/{total}")),
        "{current}"
    );
    app.advance_playback(t + Duration::from_secs(18));
    app.view_mut().sel = Some(0);
    let narrow = frame(&mut app, 72);
    assert_eq!(app.detail_event_index(pane), Some(0));
    assert!(!narrow.contains("Observed · 1/"), "{narrow}");
    assert!(!narrow.contains(&format!("1/{total}")), "{narrow}");
    app.advance_playback(t + Duration::from_secs(700));
    while app.playback().unwrap().playing() {
        app.advance_playback(t + Duration::from_secs(700));
    }
    let end = frame(&mut app, 120);
    assert!(!end.contains(&format!("Session · 1/{total}")), "{end}");
}
#[test]
fn session_progress_keeps_round_and_source_positions_distinct() {
    let mut app = load("codex.jsonl");
    app.open_prompt_workspace();
    app.switch_wall_mode_in(app.view().id(), WallMode::Context);
    app.view_mut().sel = Some(app.context().rows[2].start + 10);
    let context = frame(&mut app, 160);
    println!("{context}");
    assert!(context.contains("Round 03") && context.contains("first seen 00:00:11"));
    let pin = app.hits.detail_pin_buttons[0].1;
    click(&mut app, pin);
    app.switch_wall_mode_in(app.view().id(), WallMode::Round);
    let pinned = frame(&mut app, 160);
    let total = app.wall_ids().len();
    let position = app
        .slot_in_wall(
            &app.current_target(DetailId::Imported(app.context().rows[2].id.clone())),
            WallMode::Round,
        )
        .unwrap()
        + 1;
    let percent = (100 * position + total / 2) / total;
    let progress = format!("Session · {position}/{total} ({percent}%) · 00:00:28 / 00:11:09");
    assert!(context.contains(&progress), "{context}");
    assert!(
        !pinned.contains(&progress) && pinned.contains("first seen 00:00:11"),
        "{pinned}"
    );
    let mut no_clock = load("context-window.jsonl");
    no_clock.open_prompt_workspace();
    let no_clock_frame = frame(&mut no_clock, 120);
    assert!(!no_clock_frame.contains("Session · 1/"), "{no_clock_frame}");
    let mut gev = App::load_recording(
        "gev",
        std::path::Path::new("tests/fixtures/gev/need/events.jsonl"),
    )
    .unwrap();
    gev.open_prompt_workspace();
    let gev_frame = frame(&mut gev, 120);
    assert!(!gev_frame.contains("Session · 1/"), "{gev_frame}");
}
#[test]
fn rendered_playback_states() {
    let mut app = load("codex.jsonl");
    app.open_prompt_workspace();
    app.win.ascii_playback = false;
    app.win.reveal_rate = 10;
    frame(&mut app, 112);
    let (pane, live) = app.hits.live_buttons[0];
    click(&mut app, live);
    let t = Instant::now();
    let at = |ms| t + Duration::from_millis(ms);
    app.control_at(Toggle, t);
    app.advance_playback(at(7367));
    let progress = frame(&mut app, 112);
    assert!(!progress.contains("Observed · 1/"), "{progress}");
    app.set_detail_scroll(pane, u16::MAX);
    let playing = frame(&mut app, 112);
    assert!(
        playing.contains("")
            && after_progress(&playing).contains("exam")
            && !after_progress(&playing).contains("example 16"),
        "{playing}"
    );
    println!("---playing---\n{playing}");
    app.control_at(Toggle, at(7367));
    app.control_at(Faster, at(7367));
    let paused = frame(&mut app, 112);
    assert!(paused.contains("") && paused.contains("2.0"));
    println!("---paused---\n{paused}");
    app.control_at(Toggle, at(7367));
    app.advance_playback(at(8300));
    app.switch_wall_mode_in(app.view().id(), WallMode::Context);
    let context = frame(&mut app, 112);
    assert!(context.contains("#1 Model inference") && context.contains("21.1k"));
    app.control_at(Toggle, at(8300));
    app.switch_wall_mode_in(app.view().id(), WallMode::Round);
    app.restore_appearance("color_profile=Duration");
    let track = app.hits.timeline_track.unwrap();
    pointer(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        22,
        track.y,
    );
    let preview = frame(&mut app, 112);
    assert!(preview.contains("00:04:27:921"));
    println!("---preview---\n{preview}");
    pointer(&mut app, MouseEventKind::Up(MouseButton::Left), 22, track.y);
    let sought = frame(&mut app, 112);
    assert!(sought.contains("00:04:27:921"));
    println!("---sought---\n{sought}");
    let collapse = app.hits.timeline_toggle.unwrap();
    click(&mut app, collapse);
    let collapsed = frame(&mut app, 112);
    assert!(collapsed.ends_with('▲') && !collapsed.contains("00:04:27:921"));
    println!("---collapsed---\n{collapsed}\n---end---");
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
    assert!(app.playback().unwrap().playing());
    // The playback clock is fixed. Wait only for the real PTY's echo.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if app.pump_shells() {
            let snapshot = app.ws.shells[&shell].screen_snapshot();
            if snapshot.lines.iter().any(|line| {
                let text: String = line.iter().map(|c| c.text.as_str()).collect();
                // The output may share a line with the POSIX prompt
                // ("# GEVH_PLAYBACK_OK"); exclude the echoed command line.
                let text = text.trim();
                text.ends_with("GEVH_PLAYBACK_OK") && !text.starts_with("echo")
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
    assert!(app.ws.shells.is_empty());
    assert!(app.next_wakeup().is_some());
}

#[test]
#[ignore = "requires GEVH_REFERENCE pointing at the private rollout"]
fn private_reference_walls_and_live_detail() {
    let path = std::env::var_os("GEVH_REFERENCE").unwrap();
    let mut app = App::load_recording("codex", std::path::Path::new(&path)).unwrap();
    app.open_prompt_workspace();
    let ids = app.wall_ids().to_vec();
    app.view_mut().sel = Some(88);
    let session = frame(&mut app, 120);
    assert!(session.contains("Session · 89/171 (52%)") && session.contains("/ 00:15:26"));
    app.view_mut().sel = app.wall_ids().iter().position(|id| {
        app.snapshot().unwrap().semantic_activity(id).unwrap().label == "request_user_input_async"
    });
    let tool = frame(&mut app, 120);
    assert!(tool.contains("Call to result · ≈29 ms") && tool.contains("00:00:09 / 00:15:26"));
    let (pane, live) = app.hits.live_buttons[0];
    click(&mut app, live);
    let mut now = Instant::now();
    app.control_at(Toggle, now);
    let mut frames = 0;
    while let Some(delay) = app.playback().unwrap().wakeup(now) {
        now += delay;
        app.advance_playback(now);
        if frames % 8 == 0 {
            app.toggle_wall();
        }
        app.view_mut().size = Size::ALL[frames % 4];
        frame(&mut app, if frames % 2 == 0 { 100 } else { 120 });
        if let Some(DetailTarget {
            id: DetailId::Imported(id),
            ..
        }) = app.detail_id(pane)
        {
            assert!(app.snapshot().unwrap().resolve(&id).is_some());
        }
        frames += 1;
        assert!(frames <= 382);
    }
    assert_eq!(ids, app.wall_ids());
    assert_eq!(app.context().rows.len(), 45);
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
    while let Some(delay) = app.playback().unwrap().wakeup(now) {
        now += delay;
        app.advance_playback(now);
        app.view_mut().sel = None;
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let buf = terminal.backend().buffer();
        for &(index, r) in &app.hits.blocks {
            let v = app
                .snapshot()
                .unwrap()
                .semantic_activity(&app.wall_ids()[index])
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
        if seen[0] {
            break;
        }
    }
    assert!(
        seen[0],
        "eligible model round duration colors were observed"
    );
}

fn pointer(app: &mut App, kind: MouseEventKind, column: u16, row: u16) {
    app.handle_mouse(
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        },
        8,
    );
}

#[test]
fn track_click_drag_and_release_freeze_the_clock_until_commit() {
    use MouseButton::Left;
    use MouseEventKind::{Down, Drag, Up};
    let mut app = load("context-window.jsonl");
    app.open_prompt_workspace();
    frame(&mut app, 110);
    let r = app.hits.timeline_track.unwrap();
    let at = |n| Duration::from_millis(n);
    let x = |n| r.x + (r.width - 1) / 9 * n;
    assert_eq!(x(9), r.right() - 1);
    let (pane, live) = app.hits.live_buttons[0];
    click(&mut app, live);
    pointer(&mut app, Down(Left), x(3), r.y);
    assert!(app.installed_snapshot().is_some());
    pointer(&mut app, Up(Left), x(3), r.y);
    assert!(app.installed_snapshot().is_none());
    assert_eq!(app.playback().unwrap().elapsed(), at(750));
    let tool = app.detail_id(pane).unwrap();
    assert_eq!(app.snapshot().unwrap().raw_records.len(), 4);
    assert_eq!(app.next_wakeup(), None);
    app.playback_control(Faster);
    app.playback_control(Toggle);
    pointer(&mut app, Down(Left), x(3), r.y);
    for n in [4, 8, 1, 2] {
        pointer(&mut app, Drag(Left), x(n), 0);
        let preview = frame(&mut app, 110);
        assert_eq!(app.timeline_preview(), Some(at(u64::from(n) * 250)));
        assert_eq!(
            preview
                .lines()
                .nth_back(1)
                .unwrap()
                .chars()
                .nth(x(n).into()),
            Some('●')
        );
        assert_eq!(app.next_wakeup(), None);
        assert!(!app.advance_playback(Instant::now() + Duration::from_secs(10)));
        assert_eq!(app.snapshot().unwrap().raw_records.len(), 4);
        assert_eq!(app.detail_id(pane), Some(tool.clone()));
    }
    pointer(&mut app, Up(Left), x(2), 0);
    let player = app.playback().unwrap();
    assert_eq!(
        (player.elapsed(), player.speed(), player.playing()),
        (at(500), 2., true)
    );
    assert_eq!(app.detail_id(pane), Some(tool.clone()));
    let details = |app: &App| {
        app.snapshot()
            .unwrap()
            .execution()
            .find(|a| a.kind == Kind::Tool)
            .unwrap()
            .details
            .len()
    };
    assert_eq!(details(&app), 1);
    assert!(frame(&mut app, 110).contains("≈00:00:00:500"));
    pointer(&mut app, Down(Left), x(2), r.y);
    pointer(&mut app, Drag(Left), x(3), r.y);
    pointer(&mut app, Up(Left), x(3), r.y);
    assert_eq!(details(&app), 2);
    app.playback_control(Toggle);
    pointer(&mut app, Down(Left), x(2), r.y);
    pointer(&mut app, Up(Left), x(2), r.y);
    assert_eq!(details(&app), 1);
    assert!(!app.playback().unwrap().playing());
    app.playback_control(Toggle);
    pointer(&mut app, Down(Left), x(2), r.y);
    pointer(&mut app, Drag(Left), 109, 0);
    assert_eq!(app.timeline_preview(), Some(at(2250)));
    pointer(&mut app, Up(Left), 109, 0);
    assert!(app.installed_snapshot().is_some());
    assert!(!app.playback().unwrap().playing());
    pointer(&mut app, Down(Left), x(9), r.y);
    pointer(&mut app, Up(Left), 0, r.y);
    assert_eq!(app.snapshot().unwrap().raw_records.len(), 1);
    assert!(!app.playback().unwrap().playing());
    assert_ne!(app.detail_id(pane), Some(tool));
}

#[test]
fn seek_preserves_pins_selection_and_progress_but_restarts_reveal_only_for_new_content() {
    for profile in ["Duration", "Rounds"] {
        let mut app = load("codex.jsonl");
        app.open_prompt_workspace();
        app.restore_appearance(&format!("color_profile={profile}"));
        app.win.reveal_rate = 10;
        app.view_mut().sel = Some(0);
        frame(&mut app, 120);
        let (pane, pin) = app.hits.detail_pin_buttons[0];
        click(&mut app, pin);
        let pinned = app.detail_id(pane);
        app.seek(Duration::from_millis(7367));
        assert_eq!(app.detail_id(pane), pinned);
        assert_eq!(app.view().sel, Some(0));
        assert!(!frame(&mut app, 120).contains("Observed · 1/"));
        app.set_detail_scroll(pane, u16::MAX);
        let message = frame(&mut app, 120);
        assert!(message.contains("example 16"), "{message}");
        assert!(app.context().references.is_empty());
        app.seek(Duration::from_secs(18));
        app.set_detail_scroll(pane, 0);
        assert!(!frame(&mut app, 120).contains("00:00:07 / 00:11:09"));
        assert!(!app.context().references.is_empty());
        app.seek(Duration::ZERO);
        assert!(frame(&mut app, 120).contains("Waiting for pinned item"));
        assert_eq!(app.detail_view(pane).unwrap().pinned, pinned);
        assert!(app.context().references.is_empty());
        assert!(app.view().sel.is_none_or(|i| i < app.view().slots));
        app.seek(Duration::from_millis(7367));
        assert_eq!(app.detail_id(pane), pinned);
        let live = app.hits.live_buttons[0].1;
        click(&mut app, live);
        let t = Instant::now();
        app.control_at(Toggle, t);
        app.advance_playback(t + Duration::from_millis(1866));
        assert!(app
            .detail_copy_markdown(pane)
            .unwrap()
            .contains("example_tool"));
        app.set_detail_scroll(pane, u16::MAX);
        let partial = frame(&mut app, 120);
        assert!(!partial.contains("sample input 17"), "{partial}");
        app.seek(Duration::from_millis(9233));
        app.set_detail_scroll(pane, u16::MAX);
        let full = frame(&mut app, 120);
        assert!(full.contains("sample input 17"), "{full}");
        assert_eq!(app.context().references[0].1, 21065);
        app.seek(Duration::MAX);
        assert_eq!(app.wall_ids().len(), 42);
        assert_eq!(app.context().rows.len(), 42);
    }
}

#[test]
fn seek_clamps_both_walls_and_keeps_input_pin_by_source() {
    let mut app = load("codex.jsonl");
    app.open_prompt_workspace();
    app.view_mut().sel = Some(app.view().slots - 1);
    app.view_mut().size = Size::Large;
    app.view_mut().scroll = 12;
    frame(&mut app, 80);
    app.switch_wall_mode_in(app.view().id(), WallMode::Context);
    app.view_mut().sel = Some(app.context().rows[2].start + 10);
    frame(&mut app, 160);
    let (pane, pin) = app.hits.detail_pin_buttons[0];
    click(&mut app, pin);
    let input = app.detail_id(pane);
    app.view_mut().scroll = 22;
    app.view_mut().pan_horizontal(true);
    app.seek(Duration::from_secs(40));
    assert_eq!(
        app.view().sel.map(|i| app.slot_id(app.view().id(), i)),
        input
    );
    assert!(app.detail_input(pane).is_some());
    app.seek(Duration::ZERO);
    assert_eq!(
        (app.view().sel, app.view().left, app.view().scroll),
        (None, 0, 0)
    );
    assert!(frame(&mut app, 80).contains("Waiting for pinned item"));
    app.switch_wall_mode_in(app.view().id(), WallMode::Turn);
    frame(&mut app, 80);
    assert!(app.view().scroll <= app.hits.wall_max_scroll);
    app.seek(Duration::MAX);
    assert_eq!(app.detail_id(pane), input);
    assert!(app.detail_input(pane).is_some());
    app.switch_wall_mode_in(app.view().id(), WallMode::Execution);
    assert!(frame(&mut app, 160).contains("first seen 00:00:11"));
}

#[test]
fn millisecond_track_clicks_are_time_based() {
    use MouseButton::Left;
    let mut app = App::load_recording(
        "gev",
        std::path::Path::new("tests/fixtures/gev/need/events.jsonl"),
    )
    .unwrap();
    let text = frame(&mut app, 106);
    assert!(text.contains("00:00:00:013 / 00:00:00:013"));
    let r = app.hits.timeline_track.unwrap();
    for ms in [0, 7, 12, 3, 13] {
        let x = r.x + ms * 4;
        pointer(&mut app, MouseEventKind::Down(Left), x, r.y);
        pointer(&mut app, MouseEventKind::Up(Left), x, r.y);
        assert_eq!(
            app.playback().unwrap().elapsed(),
            Duration::from_millis(ms.into())
        );
        assert!(frame(&mut app, 106).contains(&format!("00:00:00:{ms:03} / 00:00:00:013")));
    }
}

#[test]
#[ignore = "release timing run with GEVH_REFERENCE pointing at the private rollout"]
fn measure_seek_latency() {
    let reference = std::env::var_os("GEVH_REFERENCE").unwrap();
    for (name, adapter, path) in [
        (
            "Codex",
            "codex",
            std::path::Path::new("tests/fixtures/codex.jsonl"),
        ),
        (
            "direct",
            "gev",
            std::path::Path::new("tests/fixtures/gev/direct/events.jsonl"),
        ),
        (
            "NEED",
            "gev",
            std::path::Path::new("tests/fixtures/gev/need/events.jsonl"),
        ),
        (
            "broken",
            "gev",
            std::path::Path::new("tests/fixtures/broken.jsonl"),
        ),
        ("private", "codex", std::path::Path::new(&reference)),
    ] {
        let mut app = App::load_recording(adapter, path).unwrap();
        app.open_prompt_workspace();
        frame(&mut app, 112);
        let total = app.playback().unwrap().total().unwrap().0;
        let mut samples = [vec![], vec![], vec![]];
        for run in 0..=30 {
            for (group, target) in samples.iter_mut().zip([total / 2, total * 9 / 10, total]) {
                let start = Instant::now();
                app.seek(target);
                let latency = start.elapsed();
                if run > 0 {
                    group.push(latency);
                }
                assert_eq!(app.installed_snapshot().is_some(), target == total);
            }
        }
        print!("{name} {total:?}");
        for mut group in samples {
            group.sort_unstable();
            print!(
                " median {:?} p95 {:?}",
                (group[14] + group[15]) / 2,
                group[28]
            );
        }
        println!();
    }
}

#[test]
fn empty_execution_after_seek_has_no_selectable_slot() {
    let mut app = load("codex.jsonl");
    app.seek(Duration::ZERO);
    assert_eq!(app.view().slots, 0);
    app.move_sel_linear(app.view().id(), 1, 8);
    assert_eq!(app.view().sel, None);
    app.move_sel(app.view().id(), 1, 8);
    assert_eq!(app.view().sel, None);
    app.switch_wall_mode_in(app.view().id(), WallMode::Turn);
    app.seek(Duration::from_secs(8));
    assert!(app.view().slots > 0);
    assert_eq!(app.view().sel, Some(0));
}

#[test]
fn seek_and_play_render_the_same_wall_colors_boundaries_and_references() {
    for profile in ["Duration", "Rounds"] {
        let mut played = load("codex.jsonl");
        let mut sought = load("codex.jsonl");
        for app in [&mut played, &mut sought] {
            app.restore_appearance(&format!("color_profile={profile}"));
        }
        let t = Instant::now();
        let at = Duration::from_secs(40);
        played.control_at(Toggle, t);
        played.advance_playback(t + at);
        played.control_at(Toggle, t + at);
        sought.seek(at);
        assert_eq!(sought.wall_groups(), played.wall_groups());
        assert_eq!(sought.context().references, played.context().references);
        assert_eq!(sought.live_id(), played.live_id());
        let render = |app: &mut App| {
            app.view_mut().sel = None;
            let mut terminal = Terminal::new(TestBackend::new(112, 24)).unwrap();
            terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
            terminal.backend().buffer().clone()
        };
        assert_eq!(render(&mut sought), render(&mut played));
        played.switch_wall_mode_in(played.view().id(), WallMode::Context);
        sought.switch_wall_mode_in(sought.view().id(), WallMode::Context);
        assert_eq!(render(&mut sought), render(&mut played));
    }
}

#[test]
fn round_detail_reveal_gates_operation_results_status_and_final_answers() {
    use serde_json::json;
    let output: Vec<String> = (0..15)
        .map(|index| {
            let label = if index == 0 {
                "BEGIN"
            } else if index == 14 {
                "END"
            } else {
                "DATA"
            };
            let mut line = format!("{label}-{index:02}-abcdefghijkl");
            line.truncate(20);
            line
        })
        .collect();
    let output_text = output.join("\n");
    let mut bytes = String::new();
    for row in [
        json!({"timestamp":"2026-01-01T00:00:00.000Z","type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"timestamp":"2026-01-01T00:00:00.000Z","type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"run"}}),
        json!({"timestamp":"2026-01-01T00:00:00.500Z","type":"response_item","metadata":{"history_sequence":2},"payload":{"type":"custom_tool_call","name":"exec","call_id":"x","status":"completed","input":"text(1)"}}),
        json!({"timestamp":"2026-01-01T00:00:01.000Z","type":"event_msg","payload":{"type":"item_completed","item":{"id":"shell","type":"CommandExecution","call_id":"x","command":["sh","-c","run"],"cwd":"src","aggregated_output":output_text,"exit_code":0,"status":"completed","duration_ms":500}}}),
        json!({"timestamp":"2026-01-01T00:00:02.000Z","type":"response_item","metadata":{"history_sequence":3,"sampled_through_sequence":2},"payload":{"type":"message","role":"assistant","id":"answer","phase":"final_answer","response_id":"r1","content":"ZEBRA-QUARTZ-1234567890"}}),
        json!({"timestamp":"2026-01-01T00:00:02.500Z","type":"token_usage_record","payload":{"response_id":"r1","usage":{"input_tokens":1,"output_tokens":1,"total_tokens":2}}}),
    ] {
        bytes.push_str(&row.to_string());
        bytes.push('\n');
    }
    let path = std::env::temp_dir().join(format!("gevh-round-reveal-{}.jsonl", std::process::id()));
    std::fs::write(&path, &bytes).unwrap();
    let mut app = App::load_recording("codex", &path).unwrap();
    app.open_prompt_workspace();
    app.win.reveal_rate = 20;
    let mut terminal = Terminal::new(TestBackend::new(120, 110)).unwrap();
    let mut frame = |app: &mut App| {
        terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
        terminal.backend().to_string()
    };
    frame(&mut app);
    let (_, live) = app.hits.live_buttons[0];
    click(&mut app, live);
    let t = Instant::now();
    let at = |ms| t + Duration::from_millis(ms);
    app.control_at(Toggle, t);
    app.advance_playback(at(1050));
    let partial = frame(&mut app);
    assert!(partial.contains("Round 01"), "{partial}");
    assert!(!partial.contains("BEGIN"), "{partial}");
    assert!(!partial.contains("END-"), "{partial}");
    assert!(
        partial.contains("Outcome · Exit 0 · Completed · 500 ms"),
        "{partial}"
    );
    assert!(!partial.contains("ZEBRA"), "{partial}");

    app.control_at(Toggle, at(1050));
    let paused = frame(&mut app);
    assert!(
        paused.contains("Outcome · Exit 0 · Completed · 500 ms"),
        "{paused}"
    );
    assert!(!paused.contains("BEGIN"), "{paused}");
    app.advance_playback(at(1400));
    assert_eq!(frame(&mut app), paused);
    app.control_at(Toggle, at(1400));
    app.advance_playback(at(1500));
    let resumed = frame(&mut app);
    assert!(!resumed.contains("BEGIN"), "{resumed}");
    assert!(
        resumed.contains("Outcome · Exit 0 · Completed · 500 ms"),
        "{resumed}"
    );

    app.seek(Duration::from_millis(900));
    let earlier = frame(&mut app);
    assert!(!earlier.contains("BEGIN"), "{earlier}");
    assert!(!earlier.contains("Exit 0"), "{earlier}");
    app.seek(Duration::from_millis(1050));
    let sought = frame(&mut app);
    assert!(!sought.contains("BEGIN"), "{sought}");
    assert!(
        sought.contains("Outcome · Exit 0 · Completed · 500 ms"),
        "{sought}"
    );
    app.seek(Duration::from_millis(1950));
    let complete = frame(&mut app);
    assert!(!complete.contains("BEGIN"), "{complete}");
    assert!(
        complete.contains("Outcome · Exit 0 · Completed · 500 ms"),
        "{complete}"
    );

    app.seek(Duration::from_millis(1950));
    let after = Instant::now();
    app.advance_playback(after + Duration::from_millis(100));
    let answer_partial = frame(&mut app);
    assert!(answer_partial.contains("Round 02"), "{answer_partial}");
    assert!(answer_partial.contains("ZE"), "{answer_partial}");
    assert!(!answer_partial.contains("ZEBRA-QUARTZ"), "{answer_partial}");
    app.control_at(Toggle, after + Duration::from_millis(100));
    let answer_paused = frame(&mut app);
    app.advance_playback(after + Duration::from_millis(600));
    assert_eq!(frame(&mut app), answer_paused);
    app.control_at(Toggle, after + Duration::from_millis(600));
    app.advance_playback(after + Duration::from_millis(800));
    let answer_more = frame(&mut app);
    assert!(answer_more.contains("ZEBRA"), "{answer_more}");
    assert!(!answer_more.contains("ZEBRA-QUARTZ"), "{answer_more}");
    app.advance_playback(after + Duration::from_millis(1600));
    let answer_full = frame(&mut app);
    assert!(
        answer_full.contains("ZEBRA-QUARTZ-1234567890"),
        "{answer_full}"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn round_scope_and_steering_stay_correct_across_forward_backward_playback_and_reveal_gating() {
    use serde_json::json;
    let stamp = |ms: u64| format!("2026-01-01T00:00:{:02}.{:03}Z", ms / 1000, ms % 1000);
    let rows = [
        json!({"timestamp":stamp(0),"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"timestamp":stamp(0),"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"start"}}),
        json!({"timestamp":stamp(100),"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"commentary","response_id":"r1","content":"working"}}),
        json!({"timestamp":stamp(200),"type":"response_item","metadata":{"history_sequence":3,"sampled_through_sequence":1},"payload":{"type":"function_call","response_id":"r1","call_id":"call-sleep","name":"sleep","arguments":"{\"duration_ms\":20000}"}}),
        json!({"timestamp":stamp(300),"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":100,"output_tokens":20,"total_tokens":120}}}),
        json!({"timestamp":stamp(400),"type":"response_item","metadata":{"history_sequence":4},"payload":{"type":"function_call_output","call_id":"call-sleep","output":"Wall time: 20.000 seconds\nSleep completed."}}),
        json!({"timestamp":stamp(500),"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r2","usage":{"input_tokens":1,"output_tokens":1,"total_tokens":2}}}),
        json!({"timestamp":stamp(600),"type":"response_item","metadata":{"history_sequence":5},"payload":{"type":"message","role":"user","content":"steer during partial playback"}}),
        json!({"timestamp":stamp(1200),"type":"response_item","metadata":{"history_sequence":6,"sampled_through_sequence":5},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r3","content":"PARTIAL-REVEAL-ANSWER-1234567890"}}),
        json!({"timestamp":stamp(1300),"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r3","usage":{"input_tokens":120,"output_tokens":10,"total_tokens":130}}}),
        json!({"timestamp":stamp(3000),"type":"world_state"}),
    ];
    let mut text = String::new();
    for row in rows {
        text.push_str(&row.to_string());
        text.push('\n');
    }
    let dir = crate::temp::TestDir::new("round-playback-scope");
    let path = dir.join("rollout-round-scope.jsonl");
    std::fs::write(&path, &text).unwrap();

    let mut app = App::load_recording("codex", &path).unwrap();
    app.open_prompt_workspace();
    app.win.reveal_rate = 20;
    let wall = app.win.layout.focus();
    let view = app.view_id(wall, None).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(160, 60)).unwrap();
    let mut frame = |app: &mut App| {
        terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
        terminal.backend().to_string()
    };
    let empty = std::collections::BTreeMap::new();

    // Partial playback: steering is recorded but not yet sampled by a round.
    app.seek(Duration::from_millis(600));
    assert_eq!(app.wall_ids().len(), 2);
    let steering_id = {
        let snapshot = app.snapshot().unwrap();
        assert_eq!(snapshot.access().rounds().count(), 2);
        let steering = snapshot
            .execution()
            .find(|activity| {
                activity.kind == Kind::User
                    && snapshot
                        .semantic_activity(&activity.id)
                        .is_some_and(|view| {
                            matches!(&view.content, crate::session::semantic::Content::Message(message)
                                if message.body.parts.as_ref().is_some_and(|parts| parts.iter().any(|part| part.contains("steer during partial playback"))))
                        })
            })
            .expect("recorded steering activity");
        assert!(snapshot
            .access()
            .activity(&steering.id)
            .unwrap()
            .owner_round_id()
            .is_none());
        let supplement = crate::session::supplementary_document(snapshot);
        assert!(
            supplement.contains("steer during partial playback"),
            "{supplement}"
        );
        assert_eq!(
            supplement.matches("steer during partial playback").count(),
            1
        );
        let rounds: Vec<_> = snapshot.access().rounds().collect();
        assert_eq!(rounds.len(), 2);
        let result_copy = crate::session::round_content_with_expansion(snapshot, rounds[1], &empty);
        assert!(
            result_copy.contains("## Result · Inferred"),
            "{result_copy}"
        );
        assert!(result_copy.contains("Sleep completed."), "{result_copy}");
        let first_copy = crate::session::round_content_with_expansion(snapshot, rounds[0], &empty);
        assert!(!first_copy.contains("Sleep completed."), "{first_copy}");
        assert!(!first_copy.contains("## Result"), "{first_copy}");
        let sleep_execution = rounds[0].executions().next().expect("sleep execution");
        let consumers = sleep_execution.result_consumers();
        assert_eq!(consumers.len(), 1);
        assert_eq!(consumers[0].round_id(), Some(rounds[1].id()));
        assert_eq!(
            consumers[0].attribution(),
            crate::session::ConsumptionAttribution::Inferred
        );
        for round in &rounds {
            let copy = crate::session::round_content_with_expansion(snapshot, *round, &empty);
            assert!(!copy.contains("steer during partial playback"), "{copy}");
            assert!(!copy.contains("Supplementary"), "{copy}");
        }
        steering.id.clone()
    };

    // Before the usage-only accounting record arrives, the result is not yet
    // attributed to a consuming inference.
    app.seek(Duration::from_millis(450));
    assert_eq!(app.wall_ids().len(), 1);
    {
        let snapshot = app.snapshot().unwrap();
        let rounds: Vec<_> = snapshot.access().rounds().collect();
        assert_eq!(rounds.len(), 1);
        assert_eq!(rounds[0].consumed_inputs().count(), 1);
        let sleep_execution = rounds[0].executions().next().expect("sleep execution");
        assert!(sleep_execution.result_consumers().is_empty());
        let copy = crate::session::round_content_with_expansion(snapshot, rounds[0], &empty);
        assert!(!copy.contains("Sleep completed."), "{copy}");
    }

    // Forward seek: the consuming round now owns steering.
    app.seek(Duration::from_millis(1350));
    assert_eq!(app.wall_ids().len(), 3);
    app.win.views.get_mut(view).sel = Some(2);
    {
        let snapshot = app.snapshot().unwrap();
        assert_eq!(snapshot.access().rounds().count(), 3);
        let consuming = snapshot.access().rounds().nth(2).unwrap();
        assert_eq!(
            snapshot
                .access()
                .activity(&steering_id)
                .unwrap()
                .owner_round_id(),
            Some(consuming.id())
        );
        assert!(crate::session::document::supplementary_activities(snapshot).is_empty());
        let consuming_copy =
            crate::session::round_content_with_expansion(snapshot, consuming, &empty);
        assert!(consuming_copy.contains("## Steering"), "{consuming_copy}");
        assert!(
            consuming_copy.contains("steer during partial playback"),
            "{consuming_copy}"
        );
        let rounds: Vec<_> = snapshot.access().rounds().collect();
        let round2_copy = crate::session::round_content_with_expansion(snapshot, rounds[1], &empty);
        assert!(
            round2_copy.contains("## Result · Inferred"),
            "{round2_copy}"
        );
        assert!(round2_copy.contains("Sleep completed."), "{round2_copy}");
        let first_copy = crate::session::round_content_with_expansion(snapshot, rounds[0], &empty);
        assert!(!first_copy.contains("Sleep completed."), "{first_copy}");
        assert!(
            !consuming_copy.contains("Sleep completed."),
            "{consuming_copy}"
        );
        assert!(!consuming_copy.contains("## Result"), "{consuming_copy}");
        for round in rounds.iter().take(2) {
            let copy = crate::session::round_content_with_expansion(snapshot, *round, &empty);
            assert!(!copy.contains("steer during partial playback"), "{copy}");
            assert!(!copy.contains("Supplementary"), "{copy}");
        }
    }

    // Backward seek rebuilds the earlier prefix without future steering/answer.
    app.seek(Duration::from_millis(600));
    assert_eq!(app.wall_ids().len(), 2);
    app.win.views.get_mut(view).sel = Some(0);
    let screen = frame(&mut app);
    assert!(
        !screen.contains("PARTIAL-REVEAL-ANSWER-1234567890"),
        "{screen}"
    );
    let snapshot = app.snapshot().unwrap();
    assert_eq!(snapshot.access().rounds().count(), 2);
    assert!(snapshot
        .access()
        .activity(&steering_id)
        .unwrap()
        .owner_round_id()
        .is_none());
    let supplement = crate::session::supplementary_document(snapshot);
    assert_eq!(
        supplement.matches("steer during partial playback").count(),
        1
    );
    let rounds: Vec<_> = snapshot.access().rounds().collect();
    let round2_copy = crate::session::round_content_with_expansion(snapshot, rounds[1], &empty);
    assert!(
        round2_copy.contains("## Result · Inferred"),
        "{round2_copy}"
    );
    assert!(round2_copy.contains("Sleep completed."), "{round2_copy}");
    for round in &rounds {
        let copy = crate::session::round_content_with_expansion(snapshot, *round, &empty);
        assert!(!copy.contains("steer during partial playback"), "{copy}");
    }

    // Live playback from that prefix reveals the consuming round and gates the
    // final answer progressively before showing it fully.
    let now = Instant::now();
    app.control_at(Toggle, now);
    app.advance_playback(now + Duration::from_millis(650));
    assert_eq!(app.wall_ids().len(), 3);
    app.win.views.get_mut(view).sel = Some(2);
    let partial = frame(&mut app);
    assert!(partial.contains("Round 03"), "{partial}");
    assert!(partial.contains("PA"), "{partial}");
    assert!(
        !partial.contains("PARTIAL-REVEAL-ANSWER-1234567890"),
        "{partial}"
    );
    app.advance_playback(now + Duration::from_millis(2400));
    let complete = frame(&mut app);
    assert!(
        complete.contains("PARTIAL-REVEAL-ANSWER-1234567890"),
        "{complete}"
    );
}
