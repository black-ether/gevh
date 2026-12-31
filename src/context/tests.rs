use super::*;
use crate::appearance::Tone;
use crate::session_view::WallMode;
use crate::{draw, session, App, Size};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{backend::TestBackend, layout::Rect, Terminal};
use std::path::Path;

fn load(name: &str) -> Session {
    let adapter = if name.starts_with("gev/") {
        "gev"
    } else {
        "codex"
    };
    session::import(adapter, &Path::new("tests/fixtures").join(name)).unwrap()
}

fn render(app: &mut App, w: u16, h: u16) -> TestBackend {
    let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
    terminal.draw(|f| draw(f, app)).unwrap();
    terminal.backend().clone()
}

fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::from(code), 5);
}

fn mouse(app: &mut App, kind: MouseEventKind, column: u16, row: u16) {
    app.handle_mouse(
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        },
        5,
    );
}

fn click(app: &mut App, rect: Rect) {
    mouse(app, MouseEventKind::Down(MouseButton::Left), rect.x, rect.y);
}

fn toggle(app: &mut App) {
    // Context tests exercise the two established wall modes directly; the
    // mode control labels select each listed mode.
    let id = app.view().id();
    let target = if app.view().mode == WallMode::Round {
        WallMode::Context
    } else {
        WallMode::Round
    };
    app.switch_wall_mode_in(id, target);
}

#[test]
fn wall_matches_each_headless_input_including_gaps_and_replacements() {
    for (path, rounds, inputs) in [
        ("gev/direct/events.jsonl", 1, 2),
        ("gev/need/events.jsonl", 2, 6),
        ("codex.jsonl", 42, 2680),
        ("window.jsonl", 2, 1),
        ("context-window.jsonl", 4, 16),
    ] {
        let s = load(path);
        let c = Context::new(&s);
        assert_eq!((c.rows.len(), c.count), (rounds, rounds + inputs), "{path}");
        for (n, row) in c.rows.iter().enumerate() {
            let projection = &s.projection(Some(n + 1)).unwrap()["context"];
            assert_eq!(projection["id"], row.id);
            let expected = projection["inputs"].as_array().unwrap();
            assert_eq!(row.dot - row.start, expected.len());
            for (i, v) in expected.iter().enumerate() {
                let input = c.input(&s, row.start + i).unwrap();
                assert_eq!((input.number, input.index), (n + 1, i));
                assert_eq!(serde_json::to_value(input.item).unwrap(), v["occurrence"]);
                assert_eq!(
                    input
                        .item
                        .content_id
                        .as_deref()
                        .and_then(|id| s.content_value(id))
                        .unwrap_or(&serde_json::Value::Null),
                    &v["content"]
                );
            }
            assert!(c.input(&s, row.dot).is_none());
        }
    }
}

#[test]
fn origin_uses_observation_and_compaction_instead_of_text_identity() {
    let s = load("context-window.jsonl");
    let c = Context::new(&s);
    let get = |n: usize, i| c.input(&s, c.rows[n].start + i).unwrap();
    assert_eq!(get(1, 1).item.content_id, get(1, 4).item.content_id);
    assert_eq!((get(1, 1).origin, get(1, 4).origin), (Some(0), Some(1)));
    assert_eq!((get(2, 2).origin, get(2, 3).origin), (Some(1), Some(1)));
    assert_eq!((get(2, 3).prior, get(2, 4).prior), (Some(2), Some(2)));
    assert_eq!((get(3, 0).origin, get(3, 1).origin), (Some(3), Some(3)));
    assert_eq!(get(3, 1).item.content_id, get(2, 6).item.content_id);
    assert!(get(3, 1).prior.is_none());
    assert_eq!(
        s.content_value(get(3, 0).item.content_id.as_deref().unwrap())
            .unwrap()
            .as_str(),
        Some("Summary of earlier work")
    );
    let mut app = App::from_session(s);
    toggle(&mut app);
    app.view_mut().sel = None;
    let screen = render(&mut app, 80, 16);
    let fill = |i: usize| {
        let r = app.hits.blocks[i].1;
        screen.buffer()[(r.x, r.y)].bg
    };
    let p = app.theme.palette();
    assert_eq!(fill(1), p.interval(0, Tone::Input));
    assert_eq!(fill(1), fill(4));
    assert_eq!(fill(7), p.interval(1, Tone::Input));
    assert_eq!(fill(14), p.interval(2, Tone::Output));
    assert_eq!(fill(17), p.interval(3, Tone::Input));
    assert!(screen.to_string().contains("04 "));
}

#[test]
fn recorded_copies_stay_neutral_and_missing_or_verified_evidence_is_independent() {
    let mut s = load("gev/need/events.jsonl");
    std::sync::Arc::make_mut(&mut s.activities[0])
        .round
        .as_mut()
        .unwrap()
        .inputs[0]
        .evidence = session::Evidence::HashVerified;
    let mut app = App::from_session(s);
    toggle(&mut app);
    app.view_mut().sel = Some(6);
    app.open_prompt_workspace();
    let screen = render(&mut app, 120, 24);
    let r = app.hits.blocks[0].1;
    assert_eq!(screen.buffer()[(r.x + 2, r.y)].symbol(), "✓");
    assert_eq!(
        screen.buffer()[(r.x, r.y)].bg,
        app.theme.palette().neutral(Tone::Input)
    );
    let text = screen.to_string();
    assert!(text.contains("Origin unknown") && text.contains("fixture data"));
    app.view_mut().sel = Some(7);
    let text = render(&mut app, 120, 24).to_string();
    assert!(
        text.contains("Round 02")
            && text.contains("Tokens unknown")
            && text.contains("first token")
    );
    let mut app = App::from_session(load("window.jsonl"));
    toggle(&mut app);
    app.open_prompt_workspace();
    app.view_mut().sel = Some(2);
    let screen = render(&mut app, 128, 24);
    assert!(screen.to_string().contains("sample boundary unavailable"));
    assert_eq!(app.hits.blocks.len(), 3);
}

#[test]
fn selection_scroll_follow_and_pin_are_independent() {
    let mut app = App::from_session(load("codex.jsonl"));
    app.open_prompt_workspace();
    let frame = |a: &mut App| render(a, 120, 26);
    frame(&mut app);
    key(&mut app, KeyCode::Right);
    key(&mut app, KeyCode::End);
    toggle(&mut app);
    app.view_mut().sel = Some(0); // Inspect the unowned additional_tools input.
    let screen = frame(&mut app);
    assert_eq!(app.view().mode, WallMode::Context);
    assert!(screen.to_string().contains("Content unavailable"));
    let first = app.hits.blocks[0].1;
    assert_eq!(screen.buffer()[(first.x + 1, first.y)].symbol(), "×");
    assert_eq!(
        screen.buffer()[(first.x, first.y)].bg,
        app.session_colors.execution_selection()
    );
    let result = app.context().rows[2].start + 10;
    let target = app.hits.blocks[result].1;
    click(&mut app, target);
    let text = frame(&mut app).to_string();
    for label in [
        "Round 03",
        "Retained",
        "also in round 02",
        "history:11",
        "sample output 24",
    ] {
        assert!(text.contains(label), "{label} {text}");
    }
    let (pane, pin) = app.hits.detail_pin_buttons[0];
    click(&mut app, pin);
    frame(&mut app);
    let repeated = app.hits.blocks[app.context().rows[3].start + 10].1;
    click(&mut app, repeated);
    frame(&mut app);
    assert_eq!(app.detail_input(pane).unwrap().number, 3);
    toggle(&mut app);
    let snapshot = app.snapshot().unwrap();
    let round_id = &app.wall_ids()[app.view().sel.unwrap()];
    let round = snapshot.access().round(round_id).unwrap();
    assert_eq!(*round.model().kind(), Kind::Model);
    assert!(round.executions().any(|execution| execution
        .details()
        .iter()
        .any(|o| o.reference.as_deref() == Some("history:11"))));
    assert!(frame(&mut app).to_string().contains("Round 03"));
    toggle(&mut app);
    frame(&mut app);
    click(&mut app, pin);
    assert!(frame(&mut app).to_string().contains("Round 04"));
    key(&mut app, KeyCode::Enter);
    assert!(frame(&mut app).to_string().contains("Content ID"));
    key(&mut app, KeyCode::Enter);
    app.win.layout.set_focus(0);
    app.view_mut().sel = Some(app.context().rows[1].dot);
    let text = frame(&mut app).to_string();
    assert!(
        text.contains("22776 input")
            && text.contains("Round 02")
            && text.contains("outbound envelope unavailable")
    );
    key(&mut app, KeyCode::Right);
    assert_eq!(app.view().sel, Some(app.context().rows[2].start));
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(app.view().sel, Some(app.context().rows[3].start));
    app.view_mut().sel = Some(app.context().rows[3].start + 1); // Source-backed developer message.
    key(&mut app, KeyCode::PageDown);
    frame(&mut app);
    let context = (app.view().sel, app.view().scroll);
    assert!(context.1 > 0);
    toggle(&mut app);
    frame(&mut app);
    toggle(&mut app);
    frame(&mut app);
    assert_eq!(app.view().sel, context.0);
    assert!(app
        .hits
        .blocks
        .iter()
        .any(|(slot, _)| Some(*slot) == app.view().sel));
    for size in Size::ALL {
        app.view_mut().size = size;
        render(&mut app, 48, 16);
        key(&mut app, KeyCode::End);
        let screen = render(&mut app, 48, 16);
        assert!(
            screen.to_string().contains("42 "),
            "{:?} {:?} {} {}",
            app.kind(),
            size,
            app.view().scroll,
            screen
        );
        assert_eq!(
            app.hits.blocks.last().unwrap().1.y,
            app.hits.wall.y
                + ((app.hits.wall.height + size.dims().2) / size.pitch() - 1) * size.pitch()
        );
        assert!(app
            .hits
            .blocks
            .iter()
            .all(|(_, r)| r.width == size.dims().0));
        assert!(app.view().flow.blocks.windows(2).all(|b| b[1].y >= b[0].y));
    }
}

#[test]
fn selection_maps_observations_and_retains_the_preferred_result() {
    let mut app = App::from_session(load("context-window.jsonl"));
    let round_two = app
        .wall_ids()
        .iter()
        .position(|id| *id == app.context().rows[1].id)
        .unwrap();
    // The Round brick maps to its Context dot, and an input maps to its owning
    // Round brick while the preferred occurrence survives repeated switches.
    app.view_mut().sel = Some(round_two);
    toggle(&mut app);
    assert_eq!(app.view().sel, Some(app.context().rows[1].dot));
    let input = app.context().rows[1].start + 4;
    app.view_mut().sel = Some(input);
    toggle(&mut app);
    assert_eq!(app.view().sel, Some(round_two));
    toggle(&mut app);
    assert_eq!(app.view().sel, Some(input));
    // Find an input owned by a round; its Round brick retains the preferred
    // occurrence across repeated mode switches.
    let owned = (0..app.context().count)
        .find(|&slot| {
            let record = app.ws.default_session();
            let snapshot = record.snapshot().unwrap();
            let projection = record.projection();
            projection
                .context
                .input(snapshot, slot)
                .and_then(|input| {
                    projection
                        .context
                        .execution_id(snapshot, slot)
                        .map(|id| (input, id))
                })
                .and_then(|(_, id)| projection.round_slot_for_activity(snapshot, id))
                .is_some()
        })
        .expect("an occurrence owned by a round");
    let record = app.ws.default_session();
    let snapshot = record.snapshot().unwrap();
    let projection = record.projection();
    let owner = projection
        .context
        .execution_id(snapshot, owned)
        .and_then(|id| projection.round_slot_for_activity(snapshot, id))
        .unwrap();
    app.view_mut().sel = Some(owned);
    toggle(&mut app);
    assert_eq!(app.view().sel, Some(owner));
    toggle(&mut app);
    assert_eq!(app.view().sel, Some(owned));
    toggle(&mut app);
    assert_eq!(app.view().sel, Some(owner));
    toggle(&mut app);
    assert_eq!(app.view().sel, Some(owned));
}

#[test]
fn selection_reveals_same_round_in_both_viewports() {
    for fixture in ["codex.jsonl", "gev/need/events.jsonl"] {
        let mut app = App::from_session(load(fixture));
        let last = app.context().rows.last().unwrap();
        let dot = last.dot;
        let execution = app.wall_ids().iter().position(|id| *id == last.id).unwrap();
        app.view_mut().sel = Some(execution);
        for expected in [dot, execution] {
            toggle(&mut app);
            render(&mut app, 40, 14);
            assert_eq!(app.view().sel, Some(expected));
            assert!(
                app.hits.blocks.iter().any(|(slot, _)| *slot == expected),
                "{fixture} {expected} context={} left={} scroll={} {:?} {:?}",
                app.view().mode.is_context(),
                app.view().left,
                app.view().scroll,
                app.view().flow.block(expected),
                app.hits.blocks.first()
            );
        }
    }
}

#[test]
fn long_context_has_no_sixteen_bit_slot_or_width_limit() {
    let mut flow = crate::layout::Flow::default();
    flow.recompute_rows(70002, 8, Size::Large, 1, Some(4), [70000, 2]);
    assert_eq!(flow.rows, 6);
    assert_eq!(flow.block(69999).unwrap().x, 349995);
    assert_eq!(flow.neighbour(70000, -1), Some(0));
    assert_eq!(flow.visible(3, 3)[0].ev, 70000);
}

#[test]
fn empty_context_keeps_demo_untouched() {
    let mut app = App::new();
    render(&mut app, 80, 16);
    assert!(app.hits.mode_buttons.is_empty());
    let mut app = App::from_session(Session::default());
    toggle(&mut app);
    let screen = render(&mut app, 80, 16);
    key(&mut app, KeyCode::Right);
    assert!(screen.to_string().contains("No model rounds"));
    assert_eq!(app.view().sel, None);
    assert!(app.hits.blocks.is_empty());
}

#[test]
fn input_detail_keeps_call_arguments_and_results_separate() {
    let mut app = App::from_session(load("context-window.jsonl"));
    app.open_prompt_workspace();
    toggle(&mut app);
    app.view_mut().sel = Some(5);
    let screen = render(&mut app, 120, 24).to_string();
    assert!(
        screen.contains("read_file")
            && screen.contains("Cargo.toml")
            && !screen.contains("Completed")
    );
    assert_eq!(app.hits.file_links.len(), 1);
    app.view_mut().sel = Some(6);
    let screen = render(&mut app, 120, 24).to_string();
    assert!(screen.contains("Completed") && !screen.contains("Cargo.toml"));
    assert!(app.hits.file_links.is_empty());
}

#[test]
fn later_sampling_shifts_slots_without_retargeting_input_or_pin() {
    // A usage-only first round receives its first output after a second response.
    let rows = [
        r#"{"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"same"}}"#,
        r#"{"type":"token_usage_record","payload":{"response_id":"a","usage":{}}}"#,
        r#"{"type":"response_item","metadata":{"history_sequence":2},"payload":{"type":"message","role":"user","content":"same"}}"#,
        r#"{"type":"response_item","metadata":{"sampled_through_sequence":2},"payload":{"type":"message","role":"assistant","response_id":"b","content":"b"}}"#,
        r#"{"type":"response_item","metadata":{"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","response_id":"a","content":"a"}}"#,
        r#"{"type":"token_usage_record","payload":{"response_id":"a","usage":{"total_tokens":31}}}"#,
    ];
    let snapshot = |count| {
        let mut reader =
            session::Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        reader.push(rows[..count].join("\n").as_bytes());
        reader.finish()
    };
    let mut app = App::from_session(snapshot(4));
    app.open_prompt_workspace();
    toggle(&mut app);
    app.view_mut().sel = Some(2);
    render(&mut app, 90, 18);
    let (pane, button) = app.hits.detail_pin_buttons[0];
    click(&mut app, button);
    let pinned = app.detail_view(pane).unwrap().pinned.clone().unwrap();
    assert_eq!(app.detail_input(pane).unwrap().item.line, 3);
    for count in [5, 6] {
        app.install_snapshot(snapshot(count));
        app.sync_wall();
        let screen = render(&mut app, 90, 18);
        assert_eq!(app.view().sel, Some(3));
        assert_eq!(app.detail_input(pane).unwrap().item.line, 3);
        assert_eq!(
            app.detail_view(pane).unwrap().pinned.as_ref(),
            Some(&pinned)
        );
        assert!(screen.to_string().contains("Round 02 · input 2"));
    }
    app.install_snapshot(snapshot(2));
    app.sync_wall();
    render(&mut app, 90, 18);
    assert_eq!(
        app.detail_view(pane).unwrap().pinned,
        None,
        "a non-playback input pin is cleared when its target disappears"
    );
}

#[test]
fn every_unwrapped_slot_is_selectable_at_all_sizes() {
    let mut app = App::from_session(load("codex.jsonl"));
    toggle(&mut app);
    for size in Size::ALL {
        app.view_mut().size = size;
        app.view_mut().sel = Some(0);
        app.view_mut().left = 0;
        app.view_mut().scroll = 0;
        render(&mut app, 40, 12);
        let first = app.view().flow.blocks.as_ptr();
        for i in 0..app.view().slots {
            if i != 0 {
                key(&mut app, KeyCode::Right);
            }
            assert_eq!(app.view().sel, Some(i));
            let top = app.view().scroll_rows(app.hits.wall.height);
            let b = app.view().flow.block(i).unwrap();
            let column = b.x / size.stride();
            assert!((app.view().left_column()
                ..app.view().left_column() + usize::from(app.view().flow.per_row))
                .contains(&column));
            assert!(
                b.y >= top
                    && b.y + usize::from(size.tile_h()) <= top + usize::from(app.hits.wall.height)
            );
        }
        let screen = render(&mut app, 40, 12);
        assert_eq!(first, app.view().flow.blocks.as_ptr());
        let r = app.hits.blocks.last().unwrap().1;
        assert_eq!(
            screen.buffer()[(r.x + (r.width - 1) / 2, r.y)].symbol(),
            "●"
        );
        app.view_mut().sel = None;
        click(&mut app, r);
        assert_eq!(app.view().sel, Some(app.view().slots - 1));
        let before = app.view().scroll;
        app.handle_mouse(
            MouseEvent {
                kind: MouseEventKind::ScrollUp,
                column: r.x,
                row: r.y,
                modifiers: KeyModifiers::NONE,
            },
            5,
        );
        assert!(app.view().scroll < before);
        assert_eq!(app.view().sel, Some(app.view().slots - 1));
    }
}

#[test]
fn toolbar_cycle_and_preferences_are_mode_local() {
    let mut app = App::from_session(load("codex.jsonl"));
    app.restore_appearance("theme=Forest\ncontext_size=invalid\n");
    assert_eq!(app.view().size, Size::Small);
    for mode in [WallMode::Round, WallMode::Context] {
        assert_eq!(app.view().mode, mode);
        for size in [Size::Small, Size::Large, Size::Micro, Size::Compact] {
            let screen = render(&mut app, 40, 12);
            assert_eq!(app.view().size, size);
            assert!(screen.to_string().contains(&size.label().replace('x', "×")));
            key(&mut app, KeyCode::Char('t'));
        }
        let target = if mode.is_context() {
            Size::Large
        } else {
            Size::Compact
        };
        render(&mut app, 40, 12);
        let rect = app
            .hits
            .size_buttons
            .iter()
            .find(|(_, _, s)| *s == target)
            .unwrap()
            .1;
        click(&mut app, rect);
        assert_eq!(app.view().size, target);
        if mode == WallMode::Round {
            toggle(&mut app);
        }
    }
    let prefs = app.appearance_preferences();
    toggle(&mut app);
    assert_eq!(app.appearance_preferences(), prefs);
    let mut reopened = App::from_session(load("codex.jsonl"));
    reopened.restore_appearance(&prefs);
    assert_eq!(reopened.theme.label(), "Forest");
    assert_eq!(reopened.view().size, Size::Compact);
    toggle(&mut reopened);
    assert_eq!(reopened.view().size, Size::Large);
}

#[test]
fn middle_drag_follows_both_axes_in_whole_tiles_and_releases_at_every_size() {
    use MouseButton::Middle;
    use MouseEventKind::{Down, Drag, Up};
    let mut app = App::from_session(load("codex.jsonl"));
    toggle(&mut app);
    app.view_mut().sel = Some(0);
    for size in Size::ALL {
        app.view_mut().size = size;
        app.view_mut().left = 0;
        app.view_mut().scroll = 0;
        render(&mut app, 64, 24);
        let wall = app.hits.wall;
        let (x, y) = (wall.x + 30, wall.y + 13);
        let (dx, dy) = (size.stride() as u16, size.pitch());
        let pitch = usize::from(dy);
        mouse(&mut app, Down(Middle), x, y);
        // Real terminals can send a separate move for each cell.
        for i in 1..=dx {
            mouse(&mut app, Drag(Middle), x - i, y);
        }
        assert_eq!((app.view().left, app.view().scroll), (1, 0));
        let frame = render(&mut app, 64, 24);
        assert_eq!(app.hits.blocks[0].0, 1);
        assert_eq!(frame.buffer()[(wall.x + 1, wall.y)].symbol(), "1");
        for i in 1..=dy {
            mouse(&mut app, Drag(Middle), x - dx, y - i);
        }
        assert_eq!((app.view().left, app.view().scroll), (1, pitch));
        mouse(&mut app, Drag(Middle), x - 3 * dx, y - 3 * dy);
        assert_eq!((app.view().left, app.view().scroll), (3, 3 * pitch));
        mouse(&mut app, Drag(Middle), x - 2 * dx, y - 3 * dy);
        assert_eq!((app.view().left, app.view().scroll), (2, 3 * pitch));
        mouse(&mut app, Drag(Middle), x - 2 * dx, y - 2 * dy);
        assert_eq!((app.view().left, app.view().scroll), (2, 2 * pitch));
        mouse(&mut app, Drag(Middle), x + 5, y + 5);
        assert_eq!((app.view().left, app.view().scroll), (0, 0));
        mouse(&mut app, Drag(Middle), x + 5 - dx, y + 5 - dy);
        assert_eq!((app.view().left, app.view().scroll), (1, pitch));
        mouse(&mut app, Up(Middle), 0, 0);
        mouse(&mut app, Drag(Middle), x, y);
        assert_eq!((app.view().left, app.view().scroll), (1, pitch));
        let right = app.view().flow.longest - usize::from(app.view().flow.per_row);
        app.view_mut().left = right - 1;
        key(&mut app, KeyCode::End);
        mouse(&mut app, Down(Middle), x, y);
        mouse(&mut app, Drag(Middle), 0, 0);
        assert_eq!(app.view().left, right);
        assert!(app.view().follow);
        let bottom = app.view().max_scroll(wall.height);
        mouse(&mut app, Drag(Middle), dx, dy);
        mouse(&mut app, Up(Middle), dx, dy);
        assert_eq!(
            (app.view().left, app.view().scroll),
            (right - 1, bottom - pitch)
        );
        assert!(!app.view().follow);
        assert_eq!(app.view().sel, Some(0));
    }
}

#[test]
fn manual_pan_survives_reflow_until_navigation_and_stays_in_context() {
    use MouseButton::Middle;
    use MouseEventKind::{Down, Drag, Up};
    let mut app = App::from_session(load("codex.jsonl"));
    app.open_prompt_workspace();
    let shift = |app: &mut App, code| app.handle_key(KeyEvent::new(code, KeyModifiers::SHIFT), 5);
    render(&mut app, 128, 26);
    let wall = app.hits.wall;
    let selected = app.view().sel;
    mouse(&mut app, Down(Middle), wall.x + 12, wall.y + 5);
    mouse(&mut app, Drag(Middle), wall.x, wall.y);
    mouse(&mut app, Up(Middle), wall.x, wall.y);
    shift(&mut app, KeyCode::Right);
    assert_eq!(
        (app.view().sel, app.view().left, app.view().scroll),
        (selected, 0, 0)
    );
    toggle(&mut app);
    app.view_mut().sel = Some(0);
    render(&mut app, 128, 26);
    let (detail, pin) = app.hits.detail_pin_buttons[0];
    click(&mut app, pin);
    let pinned = app.detail_view(detail).unwrap().pinned.clone().unwrap();
    let area = app
        .hits
        .text_areas
        .iter()
        .find(|a| a.pane == detail)
        .unwrap()
        .rect;
    mouse(&mut app, Down(Middle), area.x + 10, area.y + 3);
    mouse(&mut app, Drag(Middle), wall.x, wall.y);
    mouse(&mut app, Up(Middle), area.x, area.y);
    shift(&mut app, KeyCode::Right);
    assert_eq!(
        (app.view().sel, app.view().left, app.view().scroll),
        (Some(0), 0, 0)
    );
    mouse(&mut app, MouseEventKind::Moved, wall.x + 5, wall.y);
    assert_eq!(app.win.layout.focus(), detail);
    app.win.layout.set_focus(app.hits.wall_bodies[0].0);
    shift(&mut app, KeyCode::Right);
    shift(&mut app, KeyCode::Right);
    shift(&mut app, KeyCode::Left);
    assert_eq!((app.view().sel, app.view().left), (Some(0), 3));
    // Resize before a new frame, while old hits still contain the selection.
    render(&mut app, 100, 18);
    key(&mut app, KeyCode::Left);
    assert_eq!((app.view().sel, app.view().left), (Some(0), 3));
    key(&mut app, KeyCode::Right);
    assert_eq!((app.view().sel, app.view().left), (Some(1), 1));
    render(&mut app, 100, 18);
    let wall = app.hits.wall;
    mouse(&mut app, Down(Middle), wall.x + 10, wall.y + 5);
    mouse(&mut app, Drag(Middle), wall.x, wall.y);
    mouse(&mut app, Up(Middle), wall.x, wall.y);
    let frame = render(&mut app, 100, 18);
    assert_eq!(
        (app.view().sel, app.view().left, app.view().scroll),
        (Some(1), 4, 5)
    );
    assert!(frame.to_string().contains("Round 01"));
    key(&mut app, KeyCode::Char('j'));
    assert_eq!((app.view().left, app.view().scroll), (1, 1));
    assert_eq!(
        app.detail_view(detail).unwrap().pinned.as_ref(),
        Some(&pinned)
    );
}

#[test]
fn pan_keeps_numbers_and_occurrence_anchors_when_short_rounds_scroll_out() {
    let mut app = App::from_session(load("codex.jsonl"));
    toggle(&mut app);
    for size in Size::ALL {
        app.view_mut().size = size;
        app.view_mut().left = 0;
        app.view_mut().sel = Some(0);
        app.view_mut().scroll = 0;
        render(&mut app, 40, 16);
        let wall = app.hits.wall;
        let pan = |app: &mut App, kind, modifiers| {
            app.handle_mouse(
                MouseEvent {
                    kind,
                    column: wall.x + 5,
                    row: wall.y,
                    modifiers,
                },
                wall.height,
            )
        };
        for _ in 0..4 {
            pan(&mut app, MouseEventKind::ScrollRight, KeyModifiers::NONE);
        }
        let frame = render(&mut app, 40, 16);
        assert_eq!(app.view().left_column(), 12);
        assert_eq!(app.view().sel, Some(0));
        assert!(frame.to_string().contains("01 ") && frame.to_string().contains("02 "));
        assert!(!app
            .hits
            .blocks
            .iter()
            .any(|(i, _)| *i <= app.context().rows[0].dot));
        pan(&mut app, MouseEventKind::ScrollUp, KeyModifiers::SHIFT);
        assert_eq!(app.view().left_column(), 9);
        render(&mut app, 50, 18);
        toggle(&mut app);
        render(&mut app, 50, 18);
        assert_eq!(app.view().left_column(), 0);
        // Switching from a Round brick restores the matching Context dot when
        // Context has no preferred occurrence to restore.
        app.view_mut().sel = app
            .wall_ids()
            .iter()
            .position(|id| *id == app.context().rows[0].id);
        assert!(app.view().sel.is_some());
        let view_id = app.view().id();
        {
            let context = app
                .win
                .views
                .get_mut(view_id)
                .state_mut(crate::session_view::WallMode::Context);
            context.sel = None;
            context.initialized = false;
        }
        toggle(&mut app);
        render(&mut app, 40, 16);
        assert_eq!(app.view().sel, Some(app.context().rows[0].dot));
        key(&mut app, KeyCode::Right);
        assert_eq!(app.view().sel, Some(app.context().rows[0].dot + 1));
        let slot = app.view().sel.unwrap();
        let frame = render(&mut app, 40, 16);
        let (i, r) = app
            .hits
            .blocks
            .iter()
            .find(|(i, _)| *i == slot)
            .copied()
            .expect("selected slot is rendered");
        assert_eq!(i, slot);
        assert!(frame.buffer()[(r.x, r.y)].bg == app.session_colors.execution_selection());
        key(&mut app, KeyCode::Char('j'));
        assert_eq!(app.view().sel, Some(app.context().rows[2].start));
    }
}

#[test]
fn hits_pins_and_detail_geometry_survive_both_modes_at_every_size() {
    let mut app = App::from_session(load("codex.jsonl"));
    app.border_style = crate::appearance::BorderStyle::Vintage;
    app.open_prompt_workspace();
    app.glyphs = crate::Glyphs::Emoji;
    for context in [false, true] {
        if context {
            toggle(&mut app);
        }
        app.view_mut().sel = Some(1);
        app.view_mut().follow = false;
        app.view_mut().scroll = 0;
        render(&mut app, 128, 26);
        let panes = app.hits.pane_rects.clone();
        let (pane, button) = app.hits.detail_pin_buttons[0];
        click(&mut app, button);
        let frame = render(&mut app, 128, 26);
        let pinned = app.detail_view(pane).unwrap().pinned.clone().unwrap();
        let detail = panes.iter().find(|(id, _)| *id == pane).unwrap().1;
        for size in Size::ALL {
            app.view_mut().size = size;
            let screen = render(&mut app, 128, 26);
            assert_eq!(app.hits.pane_rects, panes);
            for y in detail.y + 2..detail.bottom() - 1 {
                for x in detail.x + 1..detail.right() - 1 {
                    assert_eq!(screen.buffer()[(x, y)], frame.buffer()[(x, y)]);
                }
            }
            for (i, r) in app.hits.blocks.clone() {
                assert_eq!(r.width, size.dims().0);
                let glyph = screen.buffer()[(r.x + (r.width - 1) / 2, r.y)].symbol();
                if size == Size::Micro {
                    assert_eq!(unicode_width::UnicodeWidthStr::width(glyph), 1);
                    assert_ne!(glyph, " ");
                }
                click(&mut app, Rect::new(r.right() - 1, r.bottom() - 1, 1, 1));
                assert_eq!(app.view().sel, Some(i));
            }
            assert_eq!(
                app.detail_view(pane).unwrap().pinned.as_ref(),
                Some(&pinned)
            );
            app.win.layout.set_focus(0);
            key(&mut app, KeyCode::End);
            render(&mut app, 128, 26);
            assert!(app.view().follow);
            assert_eq!(app.hits.wall_scroll, app.hits.wall_max_scroll);
            key(&mut app, KeyCode::Home);
            app.view_mut().sel = Some(1);
            render(&mut app, 128, 26);
        }
        click(&mut app, button);
        assert!(app.detail_view(pane).unwrap().pinned.is_none());
    }
}

#[test]
fn round_numbers_expand_past_ninety_nine() {
    let mut reader =
        session::Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for id in 1..=101 {
        let row = serde_json::json!({"type":"token_usage_record","payload":{"response_id":id.to_string(),"usage":{}}});
        reader.push(format!("{row}\n").as_bytes());
    }
    let mut app = App::from_session(reader.finish());
    toggle(&mut app);
    app.view_mut().size = Size::Micro;
    render(&mut app, 40, 12);
    key(&mut app, KeyCode::End);
    let frame = render(&mut app, 40, 12).to_string();
    for n in ["099 ●", "100 ●", "101 ●"] {
        assert!(frame.contains(n), "{frame}");
    }
}

#[test]
fn demo_emoji_zoom_keeps_shell_grid_and_fits_each_glyph() {
    let mut app = App::new();
    app.restart_session(crate::Mode::Stress);
    app.glyphs = crate::Glyphs::Emoji;
    app.split_focused(crate::Dir::Horizontal);
    render(&mut app, 120, 24);
    let dimensions = |app: &App| {
        let screen = app.ws.shells.values().next().unwrap().screen_snapshot();
        (screen.lines.len(), screen.lines[0].len())
    };
    let initial = dimensions(&app);
    let panes = app.hits.pane_rects.clone();
    for size in Size::ALL {
        app.view_mut().size = size;
        let screen = render(&mut app, 120, 24);
        assert_eq!(app.hits.pane_rects, panes);
        assert_eq!(dimensions(&app), initial);
        let mut fallback = false;
        for &(i, r) in &app.hits.blocks {
            let event = &app.events()[i];
            let symbol = app.tile_glyph(app.view().size, event);
            let width = unicode_width::UnicodeWidthStr::width(symbol.as_str()) as u16;
            assert!((1..=r.width).contains(&width));
            assert_eq!(
                screen.buffer()[(r.x + (r.width - width) / 2, r.y)].symbol(),
                symbol
            );
            fallback |= symbol == event.glyph.to_string()
                && unicode_width::UnicodeWidthChar::width(event.kind.emoji()) == Some(2);
        }
        assert_eq!(fallback, size == Size::Micro);
    }
}

fn axis(app: &App, frame: &TestBackend) -> String {
    let wall = app.hits.wall;
    (wall.x..wall.right())
        .map(|x| frame.buffer()[(x, wall.bottom())].symbol())
        .collect()
}

#[test]
fn references_use_recorded_inputs_and_latest_at_equal_lengths_after_compaction() {
    let mut session = load("context-window.jsonl");
    let mut rounds: Vec<_> = session
        .activities
        .iter_mut()
        .filter_map(|a| std::sync::Arc::make_mut(a).round.as_mut())
        .collect();
    assert_eq!(
        rounds.iter().map(|r| r.inputs.len()).collect::<Vec<_>>(),
        [2, 5, 7, 2]
    );
    for (r, usage) in rounds.iter_mut().zip([
        serde_json::json!({"input_tokens":19_382}),
        serde_json::json!({"total_tokens":82_000}),
        serde_json::json!({"prompt_tokens":27_812,"total_tokens":90_000}),
        serde_json::json!({"input_tokens":0,"total_tokens":44_000}),
    ]) {
        r.usage = Some(usage);
    }
    let mut app = App::from_session(session);
    assert_eq!(app.context().references, [(3, 0), (2, 27812)]);
    toggle(&mut app);
    let frame = render(&mut app, 80, 20);
    let text = axis(&app, &frame);
    assert!(text.contains("↑0") && text.contains("↑27.8k"), "{text}");
    assert_eq!(text.matches('↑').count(), 2);
    app.view_mut().size = Size::Micro;
    let frame = render(&mut app, 40, 12);
    let text = axis(&app, &frame);
    assert!(text.contains("↑0"), "{text}");
    assert!(!text.contains("19.4k"));
    let mut app = App::from_session(load("gev/need/events.jsonl"));
    toggle(&mut app);
    let frame = render(&mut app, 40, 12);
    assert!(axis(&app, &frame).contains("unavailable"));
}

#[test]
fn sampled_markers_share_the_dot_column_and_ignore_vertical_scroll() {
    let mut session = load("codex.jsonl");
    // Deliberately decreasing usage at increasing lengths.
    for (i, r) in session
        .activities
        .iter_mut()
        .filter_map(|a| std::sync::Arc::make_mut(a).round.as_mut())
        .enumerate()
    {
        r.usage = Some(serde_json::json!({"input_tokens":90_000-i*1000,"total_tokens":100_000}));
    }
    let mut app = App::from_session(session);
    toggle(&mut app);
    let refs = app.context().references.clone();
    assert_eq!(refs.len(), 4);
    assert_eq!(refs[0], (41, 49000));
    let mut endpoints = refs
        .iter()
        .map(|&(i, _)| {
            let row = &app.context().rows[i];
            row.dot - row.start
        })
        .collect::<Vec<_>>();
    endpoints.sort_unstable();
    assert!(endpoints.windows(2).all(|p| p[1] - p[0] >= 20));
    app.view_mut().sel = None;
    for (size, theme) in Size::ALL
        .into_iter()
        .zip(["Slate", "Ocean", "Forest", "Plum"])
    {
        app.restore_appearance(&format!("theme={theme}"));
        app.view_mut().size = size;
        for &(n, usage) in &refs {
            let row = &app.context().rows[n];
            let dot = row.dot;
            let length = dot - row.start;
            app.view_mut().left = length.saturating_sub(6);
            app.view_mut().scroll = n * usize::from(size.pitch());
            let frame = render(&mut app, 64, 20);
            let text = axis(&app, &frame);
            let rect = app.hits.blocks.iter().find(|(i, _)| *i == dot).unwrap().1;
            let x = rect.x + (rect.width - 1) / 2;
            assert_eq!(frame.buffer()[(x, rect.y)].symbol(), "●");
            assert_eq!(
                frame.buffer()[(x, app.hits.wall.bottom())].symbol(),
                "↑",
                "{size:?} {text}"
            );
            assert!(text.contains(&format!("{}.0k", usage / 1000)), "{text}");
            assert!(!text.contains("100.0k"));
            key(&mut app, KeyCode::Home);
            let frame = render(&mut app, 64, 20);
            assert_eq!(axis(&app, &frame), text);
        }
    }
}

#[test]
fn latest_reference_switches_at_the_last_whole_column_after_pan_or_resize() {
    let mut app = App::from_session(load("codex.jsonl"));
    toggle(&mut app);
    key(&mut app, KeyCode::End);
    let latest = app.context().rows.last().unwrap();
    let dot = latest.dot;
    let endpoint = dot - latest.start;
    for size in Size::ALL {
        app.view_mut().size = size;
        app.view_mut().left = 0;
        render(&mut app, 64, 20);
        let first_hidden = endpoint - usize::from(app.view().flow.per_row);
        app.view_mut().left = first_hidden;
        let frame = render(&mut app, 64, 20);
        let hidden = axis(&app, &frame);
        assert!(hidden.ends_with("57.4k →"), "{size:?} {hidden}");
        assert_eq!(hidden.matches("57.4k").count(), 1);
        assert!(!app.hits.blocks.iter().any(|(i, _)| *i == dot));
        app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT), 5);
        let frame = render(&mut app, 64, 20);
        let visible = axis(&app, &frame);
        let rect = app.hits.blocks.iter().find(|(i, _)| *i == dot).unwrap().1;
        let x = rect.x + (rect.width - 1) / 2;
        assert_eq!(frame.buffer()[(x, app.hits.wall.bottom())].symbol(), "↑");
        assert_eq!(visible.matches("57.4k").count(), 1);
        assert!(!visible.contains('→'));
        app.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT), 5);
        let frame = render(&mut app, 64, 20);
        assert!(axis(&app, &frame).ends_with("57.4k →"));
        app.view_mut().left = first_hidden;
        let frame = render(&mut app, 64 + size.stride() as u16, 22);
        assert!(axis(&app, &frame).contains("57.4k↑"));
        let frame = render(&mut app, 64, 20);
        assert_eq!(axis(&app, &frame), hidden);
    }
}

#[test]
fn narrow_footer_gives_the_latest_count_precedence_over_the_legend() {
    let mut app = App::from_session(load("codex.jsonl"));
    app.border_style = crate::appearance::BorderStyle::Vintage;
    toggle(&mut app);
    app.view_mut().size = Size::Micro;
    // Three panes leave just seven cells inside the first wall.
    for ratio in [0.5, 0.45] {
        let id = app
            .win
            .layout
            .split(0, crate::Dir::Horizontal, ratio)
            .unwrap();
        app.set_kind_in(id, crate::PaneKind::Detail);
    }
    let frame = render(&mut app, 40, 18);
    assert_eq!(app.hits.wall.width, 7);
    assert_eq!(axis(&app, &frame), "57.4k →");
    app.view_mut().left = app.view().flow.longest - usize::from(app.view().flow.per_row);
    let frame = render(&mut app, 40, 18);
    assert_eq!(axis(&app, &frame), " 57.4k↑");
}

#[test]
fn offscreen_priority_tracks_latest_recorded_input_across_compaction_and_updates() {
    let mut session = load("context-window.jsonl");
    for (r, (len, input)) in session
        .activities
        .iter_mut()
        .filter_map(|a| std::sync::Arc::make_mut(a).round.as_mut())
        .zip([(2, 30700), (31, 58600), (42, 106900), (2, 0)])
    {
        r.inputs.resize(len, r.inputs[0].clone());
        r.usage = Some(serde_json::json!({"input_tokens":input,"total_tokens":999999}));
    }
    let mut app = App::from_session(session);
    toggle(&mut app);
    app.view_mut().size = Size::Micro;
    let frame = render(&mut app, 40, 12);
    let text = axis(&app, &frame);
    assert!(text.contains("↑0") && !text.contains('→'), "{text}");
    app.view_mut().left = 5;
    let frame = render(&mut app, 40, 12);
    assert!(!axis(&app, &frame).contains('→')); // Latest is to the left.
    app.view_mut().left = 0;
    let latest = app
        .installed_snapshot_mut()
        .unwrap()
        .activities
        .iter_mut()
        .filter_map(|a| std::sync::Arc::make_mut(a).round.as_mut())
        .next_back()
        .unwrap();
    latest.usage = Some(serde_json::json!({"total_tokens":999999}));
    app.sync_wall();
    let frame = render(&mut app, 40, 12);
    let text = axis(&app, &frame);
    assert!(text.ends_with("106.9k →"), "{text}");
    assert!(text.contains("↑30.7k") && !text.contains("58.6k"), "{text}");
    let frame = render(&mut app, 60, 12);
    let text = axis(&app, &frame);
    assert!(
        text.contains("↑106.9k") && text.contains("↑58.6k") && !text.contains('→'),
        "{text}"
    );
    app.view_mut().size = Size::Compact;
    let frame = render(&mut app, 60, 12);
    assert!(axis(&app, &frame).ends_with("106.9k →"));
    for r in app
        .installed_snapshot_mut()
        .unwrap()
        .activities
        .iter_mut()
        .filter_map(|a| std::sync::Arc::make_mut(a).round.as_mut())
    {
        r.usage = None;
    }
    app.sync_wall();
    let frame = render(&mut app, 60, 12);
    assert!(axis(&app, &frame).contains("unavailable"));
}

#[test]
fn crowded_labels_keep_the_latest_and_never_overprint() {
    let mut session = load("context-window.jsonl");
    for (i, r) in session
        .activities
        .iter_mut()
        .filter_map(|a| std::sync::Arc::make_mut(a).round.as_mut())
        .enumerate()
    {
        r.usage = Some(serde_json::json!({"input_tokens":106_616+i*100}));
    }
    let mut app = App::from_session(session);
    toggle(&mut app);
    app.view_mut().size = Size::Micro;
    let frame = render(&mut app, 40, 12);
    let text = axis(&app, &frame);
    assert_eq!(text.matches('↑').count(), 1);
    assert!(text.contains("↑106.9k"), "{text}");
}

#[test]
fn retention_requires_a_strictly_earlier_round() {
    let s = load("context-retention.jsonl");
    let context = Context::new(&s);
    let access = s.access();
    let expected = [
        vec![None],
        vec![Some(1), None, None],
        vec![Some(1), Some(2), Some(2), None, None],
        vec![Some(1), Some(2), Some(2), Some(3), Some(3), None, None],
    ];
    for (round_index, round) in access.rounds().enumerate() {
        let start = context.rows[round_index].start;
        for (input_index, occurrence) in round.inputs().enumerate() {
            let input = context
                .input(&s, start + input_index)
                .expect("context input");
            assert_eq!(
                input.prior,
                expected[round_index][input_index],
                "interactive retention round {} input {} line {}",
                round_index + 1,
                input_index + 1,
                occurrence.line()
            );
            assert_eq!(
                occurrence.prior(),
                input.prior,
                "markdown retention round {} input {} line {}",
                round_index + 1,
                input_index + 1,
                occurrence.line()
            );
            let markdown = occurrence.markdown();
            match input.prior {
                Some(first) => assert!(markdown.contains(&format!("also in round {first:02}"))),
                None => assert!(markdown.contains("Retention: prior retention unknown")),
            }
        }
    }
}

#[test]
fn repeated_occurrences_in_one_round_keep_strict_prior_classification() {
    let mut s = load("context-retention.jsonl");
    let round_id = s.access().rounds().nth(1).unwrap().id().to_owned();
    let index = s.activities.iter().position(|a| a.id == round_id).unwrap();
    let round = std::sync::Arc::make_mut(&mut s.activities[index])
        .round
        .as_mut()
        .unwrap();
    let retained = round.inputs[0].clone();
    let fresh = round.inputs[1].clone();
    round.inputs.push(retained);
    round.inputs.push(fresh);
    s.invalidate_semantic_projection();

    let context = Context::new(&s);
    let start = context.rows[1].start;
    let inputs: Vec<_> = (0..context.rows[1].dot - start)
        .map(|i| context.input(&s, start + i).unwrap())
        .collect();
    assert_eq!(inputs.len(), 5);
    assert_eq!((inputs[0].item.line, inputs[0].prior), (1, Some(1)));
    assert_eq!((inputs[1].item.line, inputs[1].prior), (2, None));
    assert_eq!((inputs[2].item.line, inputs[2].prior), (3, None));
    assert_eq!((inputs[3].item.line, inputs[3].prior), (1, Some(1)));
    assert_eq!((inputs[4].item.line, inputs[4].prior), (2, None));

    let round = s.access().round(&round_id).unwrap();
    let occurrences: Vec<_> = round.inputs().collect();
    assert_eq!(occurrences.len(), 5);
    assert_eq!(
        (occurrences[3].line(), occurrences[3].prior()),
        (1, Some(1))
    );
    assert_eq!((occurrences[4].line(), occurrences[4].prior()), (2, None));
    let markdown = round.markdown();
    assert!(markdown.contains("Input 4 ·"));
    assert!(markdown.contains("Input 5 ·"));
    assert_eq!(markdown.matches("also in round 01").count(), 2);
}

#[test]
fn retention_preserves_missing_reference_and_unavailable_evidence_rules() {
    let mut s = load("context-retention.jsonl");
    let round_id = s.access().rounds().nth(1).unwrap().id().to_owned();
    let index = s.activities.iter().position(|a| a.id == round_id).unwrap();
    let round = std::sync::Arc::make_mut(&mut s.activities[index])
        .round
        .as_mut()
        .unwrap();
    round.inputs[0].evidence = session::Evidence::Unavailable;
    round.inputs[1].reference = None;
    round.inputs[2].evidence = session::Evidence::Unavailable;
    s.invalidate_semantic_projection();

    let context = Context::new(&s);
    let start = context.rows[1].start;
    let retained = context.input(&s, start).unwrap();
    let missing_reference = context.input(&s, start + 1).unwrap();
    let unavailable_new = context.input(&s, start + 2).unwrap();
    assert_eq!(retained.prior, Some(1));
    assert_eq!(missing_reference.prior, None);
    assert_eq!(unavailable_new.prior, None);

    let access = s.access();
    let round = access.round(&round_id).unwrap();
    let occurrences: Vec<_> = round.inputs().collect();
    assert_eq!(occurrences[0].prior(), Some(1));
    assert_eq!(occurrences[1].prior(), None);
    assert_eq!(occurrences[2].prior(), None);

    let markdown = round.markdown();
    assert!(markdown.contains("Retention: unavailable position also in round 01"));
    assert_eq!(
        markdown
            .matches("Retention: prior retention unknown")
            .count(),
        3
    );
    assert_eq!(
        occurrences[1]
            .markdown()
            .matches("Retention: prior retention unknown")
            .count(),
        1
    );
    assert_eq!(
        occurrences[2]
            .markdown()
            .matches("Retention: prior retention unknown")
            .count(),
        1
    );
    let palette = crate::appearance::Theme::default().palette();
    let detail = |input: crate::context::Input<'_>| {
        let view = s.semantic_input(input.model, input.item);
        crate::execution::input_detail(&s, input, &view, &palette, false, None)
            .iter()
            .map(|line| line.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let detail_retained = detail(retained);
    assert!(detail_retained.contains("Unavailable position also in round 01"));
    assert!(detail(missing_reference).contains("Prior retention unknown"));
    assert!(detail(unavailable_new).contains("Prior retention unknown"));
}

#[test]
fn compaction_reintroduction_keeps_reference_evidence_semantics() {
    let s = load("context-window.jsonl");
    let context = Context::new(&s);
    let start = context.rows[3].start;
    let replacement_a = context.input(&s, start).unwrap();
    let replacement_b = context.input(&s, start + 1).unwrap();
    assert_eq!(replacement_a.item.line, replacement_b.item.line);
    assert!(replacement_a.item.reference.is_none());
    assert!(replacement_b.item.reference.is_none());
    assert_eq!(replacement_a.prior, None);
    assert_eq!(replacement_b.prior, None);
    let access = s.access();
    let prior = access.rounds().nth(2).unwrap();
    let earlier = prior.inputs().last().unwrap();
    assert_eq!(earlier.line(), 7);
    assert_eq!(
        earlier.content_id(),
        replacement_b.item.content_id.as_deref()
    );
    assert_eq!(earlier.prior(), None);
    let round4 = access.rounds().nth(3).unwrap();
    assert_eq!(
        round4
            .occurrence(crate::session::ContextDirection::Input, 1)
            .unwrap()
            .prior(),
        None
    );

    let mut reintroduced = load("context-window.jsonl");
    let round_id = reintroduced
        .access()
        .rounds()
        .nth(3)
        .unwrap()
        .id()
        .to_owned();
    let index = reintroduced
        .activities
        .iter()
        .position(|a| a.id == round_id)
        .unwrap();
    let round = std::sync::Arc::make_mut(&mut reintroduced.activities[index])
        .round
        .as_mut()
        .unwrap();
    round.inputs[0].line = 7;
    round.inputs[0].reference = Some("history:7".into());
    reintroduced.invalidate_semantic_projection();

    let context = Context::new(&reintroduced);
    let start = context.rows[3].start;
    assert_eq!(context.input(&reintroduced, start).unwrap().prior, Some(3));
    assert_eq!(context.input(&reintroduced, start + 1).unwrap().prior, None);
    let occurrence = reintroduced
        .access()
        .context_occurrence(&round_id, crate::session::ContextDirection::Input, 0)
        .unwrap();
    assert_eq!(occurrence.prior(), Some(3));
}

#[test]
fn published_snapshot_keeps_retention_from_its_own_revision() {
    let path = Path::new("tests/fixtures/context-retention.jsonl");
    let bytes = std::fs::read(path).unwrap();
    let split = bytes
        .iter()
        .enumerate()
        .filter(|(_, byte)| **byte == b'\n')
        .nth(3)
        .map(|(index, _)| index + 1)
        .unwrap();
    let mut reader = crate::session::Ingestor::new("codex", path).unwrap();
    reader.push(&bytes[..split]);
    let old = reader.snapshot().clone();
    assert_eq!(old.access().rounds().count(), 2);
    let old_markdown = old.access().markdown_context();
    let old_context = Context::new(&old);
    assert_eq!(
        old_context
            .input(&old, old_context.rows[0].start)
            .unwrap()
            .prior,
        None
    );
    assert_eq!(
        old_context
            .input(&old, old_context.rows[1].start)
            .unwrap()
            .prior,
        Some(1)
    );
    let old_round2 = old.access().rounds().nth(1).unwrap();
    assert_eq!(
        old.access()
            .context_occurrence(old_round2.id(), crate::session::ContextDirection::Input, 0)
            .unwrap()
            .prior(),
        Some(1)
    );

    reader.push(&bytes[split..]);
    let new = reader.finish();
    assert_eq!(new.access().rounds().count(), 4);
    let new_context = Context::new(&new);
    assert_eq!(
        new_context
            .input(&new, new_context.rows[3].start + 3)
            .unwrap()
            .prior,
        Some(3)
    );
    assert_eq!(
        new_context
            .input(&new, new_context.rows[3].start + 6)
            .unwrap()
            .prior,
        None
    );

    // The previously published snapshot remains isolated from later ingestion.
    assert_eq!(old.access().rounds().count(), 2);
    assert_eq!(old.access().markdown_context(), old_markdown);
    let old_context_after = Context::new(&old);
    assert_eq!(
        old_context_after
            .input(&old, old_context_after.rows[0].start)
            .unwrap()
            .prior,
        None
    );
    assert_eq!(
        old_context_after
            .input(&old, old_context_after.rows[1].start)
            .unwrap()
            .prior,
        Some(1)
    );
}
