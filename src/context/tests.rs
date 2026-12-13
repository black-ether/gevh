use super::*;
use crate::appearance::Tone;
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

fn click(app: &mut App, rect: Rect) {
    app.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        },
        5,
    );
}

fn toggle(app: &mut App) {
    let rect = app.hits.mode_buttons[0].1;
    click(app, rect);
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
                        .as_ref()
                        .and_then(|id| s.content.get(id))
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
        s.content[get(3, 0).item.content_id.as_ref().unwrap()],
        "Summary of earlier work"
    );
    let mut app = App::from_session(s);
    app.toggle_wall();
    app.sel = None;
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
    assert!(screen.to_string().contains("04!"));
}

#[test]
fn recorded_copies_stay_neutral_and_missing_or_verified_evidence_is_independent() {
    let mut s = load("gev/need/events.jsonl");
    s.activities[0].round.as_mut().unwrap().inputs[0].evidence = session::Evidence::HashVerified;
    let mut app = App::from_session(s);
    app.toggle_wall();
    app.sel = Some(6);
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
    app.sel = Some(7);
    let text = render(&mut app, 120, 24).to_string();
    assert!(
        text.contains("Round 02")
            && text.contains("Tokens unknown")
            && text.contains("first token")
    );
    let mut app = App::from_session(load("window.jsonl"));
    app.toggle_wall();
    app.open_prompt_workspace();
    app.sel = Some(2);
    let screen = render(&mut app, 128, 24);
    assert!(screen.to_string().contains("sample boundary unavailable"));
    assert_eq!(app.hits.blocks.len(), 3);
}

#[test]
fn wrapped_selection_scroll_follow_and_pin_are_independent() {
    let mut app = App::from_session(load("codex.jsonl"));
    app.open_prompt_workspace();
    let frame = |a: &mut App| render(a, 120, 26);
    frame(&mut app);
    key(&mut app, KeyCode::Right);
    key(&mut app, KeyCode::End);
    let execution = (app.sel, app.follow, app.scroll);
    toggle(&mut app);
    let screen = frame(&mut app);
    assert!(app.in_context);
    assert!(screen.to_string().contains("Content unavailable"));
    let first = app.hits.blocks[0].1;
    assert_eq!(screen.buffer()[(first.x + 1, first.y)].symbol(), "×");
    assert_eq!(
        screen.buffer()[(first.x, first.y)].bg,
        app.session_colors.execution_selection()
    );
    let result = app.context.rows[2].start + 10;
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
    let repeated = app.hits.blocks[app.context.rows[3].start + 10].1;
    click(&mut app, repeated);
    frame(&mut app);
    assert_eq!(app.detail_input(pane).unwrap().number, 3);
    toggle(&mut app);
    assert_eq!((app.sel, app.follow, app.scroll), execution);
    assert!(frame(&mut app).to_string().contains("Round 03"));
    toggle(&mut app);
    frame(&mut app);
    click(&mut app, pin);
    assert!(frame(&mut app).to_string().contains("Round 04"));
    let metadata = app.hits.metadata_buttons[0].1;
    click(&mut app, metadata);
    assert!(frame(&mut app).to_string().contains("Content ID"));
    click(&mut app, metadata);
    app.layout.set_focus(0);
    app.pointer = None;
    app.sel = Some(app.context.rows[1].dot);
    let text = frame(&mut app).to_string();
    assert!(
        text.contains("22776 input")
            && text.contains("Round 02")
            && text.contains("outbound envelope unavailable")
    );
    key(&mut app, KeyCode::Right);
    assert_eq!(app.sel, Some(app.context.rows[2].start));
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(app.sel, Some(app.context.rows[3].start));
    key(&mut app, KeyCode::PageDown);
    frame(&mut app);
    let context = (app.sel, app.scroll);
    assert!(context.1 > 0);
    toggle(&mut app);
    frame(&mut app);
    toggle(&mut app);
    frame(&mut app);
    assert_eq!((app.sel, app.scroll), context);
    for size in [Size::Small, Size::Large] {
        app.size = size;
        render(&mut app, 48, 16);
        key(&mut app, KeyCode::End);
        let screen = render(&mut app, 48, 16);
        assert!(
            screen.to_string().contains("42↳"),
            "{:?} {:?} {} {}",
            app.kind(),
            size,
            app.scroll,
            screen
        );
        assert_eq!(app.hits.blocks.last().unwrap().0, app.arrived - 1);
        assert!(app
            .hits
            .blocks
            .iter()
            .all(|(_, r)| r.width == size.dims().0));
        assert!(app.flow.blocks.windows(2).all(|b| b[1].y >= b[0].y));
    }
}

#[test]
fn long_context_has_no_sixteen_bit_slot_or_height_limit() {
    let mut flow = crate::layout::Flow::default();
    flow.recompute_rows(70002, 8, Size::Large, 1, 4, [70000, 2]);
    assert_eq!(flow.rows, 210006);
    assert_eq!(flow.neighbour(70000, -1), Some(69999));
    assert_eq!(flow.visible(210003, 3)[0].ev, 70001);
}

#[test]
fn empty_context_keeps_demo_untouched() {
    let mut app = App::new();
    render(&mut app, 80, 16);
    assert!(app.hits.mode_buttons.is_empty());
    let mut app = App::from_session(Session::default());
    app.toggle_wall();
    let screen = render(&mut app, 80, 16);
    key(&mut app, KeyCode::Right);
    assert!(screen.to_string().contains("No model rounds"));
    assert_eq!(app.sel, None);
    assert!(app.hits.blocks.is_empty());
}

#[test]
fn input_detail_keeps_call_arguments_and_results_separate() {
    let mut app = App::from_session(load("context-window.jsonl"));
    app.open_prompt_workspace();
    app.toggle_wall();
    app.sel = Some(5);
    let screen = render(&mut app, 120, 24).to_string();
    assert!(
        screen.contains("read_file") && screen.contains("PLAN.md") && !screen.contains("Completed")
    );
    assert_eq!(app.hits.file_links.len(), 1);
    app.sel = Some(6);
    let screen = render(&mut app, 120, 24).to_string();
    assert!(screen.contains("Completed") && !screen.contains("PLAN.md"));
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
    app.toggle_wall();
    app.sel = Some(2);
    render(&mut app, 90, 18);
    let (pane, button) = app.hits.detail_pin_buttons[0];
    click(&mut app, button);
    let pinned = app.details[&pane].pinned.clone().unwrap();
    assert_eq!(app.detail_input(pane).unwrap().item.line, 3);
    for count in [5, 6] {
        app.imported = Some(snapshot(count));
        app.sync_wall();
        let screen = render(&mut app, 90, 18);
        assert_eq!(app.sel, Some(3));
        assert_eq!(app.detail_input(pane).unwrap().item.line, 3);
        assert_eq!(app.details[&pane].pinned.as_ref(), Some(&pinned));
        assert!(screen.to_string().contains("Round 02 · input 2"));
    }
    app.imported = Some(snapshot(2));
    app.sync_wall();
    assert!(render(&mut app, 90, 18)
        .to_string()
        .contains("Pinned input unavailable"));
    assert_eq!(app.details[&pane].pinned.as_ref(), Some(&pinned));
}

#[test]
fn every_wrapped_slot_is_selectable_at_both_sizes() {
    let mut app = App::from_session(load("codex.jsonl"));
    app.toggle_wall();
    for size in [Size::Small, Size::Large] {
        app.size = size;
        app.sel = Some(0);
        app.scroll = 0;
        render(&mut app, 40, 12);
        let first = app.flow.blocks.as_ptr();
        for i in 0..app.arrived {
            if i != 0 {
                key(&mut app, KeyCode::Right);
            }
            assert_eq!(app.sel, Some(i));
            let top = app.scroll_rows(app.hits.wall.height);
            let b = app.flow.block(i).unwrap();
            assert!(
                b.y >= top
                    && b.y + usize::from(size.tile_h()) <= top + usize::from(app.hits.wall.height)
            );
        }
        let screen = render(&mut app, 40, 12);
        assert_eq!(first, app.flow.blocks.as_ptr());
        let r = app.hits.blocks.last().unwrap().1;
        assert_eq!(screen.buffer()[(r.x + 1, r.y)].symbol(), "●");
        app.sel = None;
        click(&mut app, r);
        assert_eq!(app.sel, Some(app.arrived - 1));
        let before = app.scroll;
        app.handle_mouse(
            MouseEvent {
                kind: MouseEventKind::ScrollUp,
                column: r.x,
                row: r.y,
                modifiers: KeyModifiers::NONE,
            },
            5,
        );
        assert!(app.scroll < before);
        assert_eq!(app.sel, Some(app.arrived - 1));
    }
}
