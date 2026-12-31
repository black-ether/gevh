use super::test_support::*;
use super::*;
use crate::appearance::tint;
use crate::detail_settings::{DetailSettings, SectionKind, SectionState};
use crate::session::Ingestor;
use ratatui::backend::TestBackend;
use ratatui::style::{Color, Modifier};
use ratatui::Terminal;
use serde_json::json;
use std::path::Path;

fn split_detail(app: &mut App) -> crate::bsp::PaneId {
    let wall = app.win.layout.focus();
    let detail = app
        .win
        .layout
        .split(wall, crate::bsp::Dir::Horizontal, 0.58)
        .unwrap();
    app.set_kind_in(detail, pane::Kind::Detail);
    detail
}

fn open_search(app: &mut App) {
    app.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL), 2);
}

fn submit_search(app: &mut App, query: &str) {
    app.handle_paste(query);
    key(app, KeyCode::Enter);
}

fn retype_query(app: &mut App, query: &str) {
    let search = app.session_search.as_mut().expect("search open");
    search.input.text = query.chars().collect();
    search.input.cursor = search.input.text.len();
    search.submitted = None;
    search.results.clear();
    search.by_resource.clear();
    search.selected = 0;
    search.stale = false;
}

fn results(app: &App) -> &[super::SearchResult] {
    app.session_search
        .as_ref()
        .expect("search open")
        .results
        .as_slice()
}

fn codex_rows(rows: &[serde_json::Value]) -> crate::session::Session {
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in rows {
        reader.push(format!("{row}\n").as_bytes());
    }
    reader.finish()
}

fn many_round_session(count: usize) -> crate::session::Session {
    let mut rows = Vec::new();
    for index in 1..=count {
        let stamp = format!("2026-01-01T00:00:{:02}.000Z", index % 60);
        let answer = (0..16)
            .map(|line| format!("answer {index} line {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        rows.extend([
            json!({"timestamp":stamp,"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
            json!({"timestamp":stamp,"type":"response_item","metadata":{"history_sequence":index * 4 - 3},"payload":{"type":"message","role":"user","content":format!("question {index}")}}),
            json!({"timestamp":stamp,"type":"response_item","metadata":{"history_sequence":index * 4 - 2,"sampled_through_sequence":index * 4 - 3},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":format!("r{index}"),"content":answer}}),
            json!({"timestamp":stamp,"type":"token_usage_record","payload":{"turn_id":"t1","response_id":format!("r{index}"),"usage":{"input_tokens":10,"output_tokens":2}}}),
        ]);
    }
    codex_rows(&rows)
}

fn pane_area(app: &App, pane: crate::bsp::PaneId) -> Rect {
    app.hits
        .pane_rects
        .iter()
        .find(|(id, _)| *id == pane)
        .map(|(_, area)| *area)
        .unwrap()
}

/// Detail pane text excluding the inline search bar row (so query text in the
/// bar cannot satisfy content assertions).
fn content_text(app: &App, terminal: &Terminal<TestBackend>, pane: crate::bsp::PaneId) -> String {
    let area = pane_area(app, pane);
    let bar_y = app
        .hits
        .search_bar
        .filter(|bar| bar.pane == pane)
        .map(|bar| bar.rect.y);
    let buffer = terminal.backend().buffer();
    (area.top()..area.bottom())
        .filter(|&y| Some(y) != bar_y)
        .map(|y| {
            (area.left()..area.right())
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Locate the nth occurrence of an ASCII needle in pane content, skipping the
/// inline search bar row. Returns (x, y).
fn find_text(
    app: &App,
    terminal: &Terminal<TestBackend>,
    pane: crate::bsp::PaneId,
    needle: &str,
    occurrence: usize,
) -> Option<(u16, u16)> {
    let area = pane_area(app, pane);
    let bar_y = app
        .hits
        .search_bar
        .filter(|bar| bar.pane == pane)
        .map(|bar| bar.rect.y);
    let buffer = terminal.backend().buffer();
    let mut seen = 0usize;
    for y in area.top()..area.bottom() {
        if Some(y) == bar_y {
            continue;
        }
        let mut row = String::new();
        let mut columns = Vec::new();
        for x in area.left()..area.right() {
            let symbol = buffer[(x, y)].symbol();
            row.push_str(symbol);
            for _ in 0..symbol.chars().count().max(1) {
                columns.push(x);
            }
        }
        if let Some(byte_index) = row.find(needle) {
            let char_index = row[..byte_index].chars().count();
            if seen == occurrence {
                return columns.get(char_index).map(|&x| (x, y));
            }
            seen += 1;
        }
    }
    None
}

fn cell_style(terminal: &Terminal<TestBackend>, point: (u16, u16)) -> (Color, Color, Modifier) {
    let cell = &terminal.backend().buffer()[point];
    (cell.fg, cell.bg, cell.modifier)
}

#[test]
fn search_inline_interaction_persists_query_and_wraps_with_mouse_arrows() {
    let session = codex_rows(&[
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"one alpha two alpha three alpha"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"done"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
    ]);
    let mut app = App::from_session(session);
    app.border_style = crate::appearance::BorderStyle::Vintage;
    let detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(140, 30)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(detail);

    open_search(&mut app);
    assert!(app.session_search.as_ref().unwrap().focused);
    assert_eq!(
        app.session_search.as_ref().unwrap().pane,
        detail,
        "inline bar belongs to the Detail pane"
    );
    submit_search(&mut app, "alpha");
    assert_eq!(results(&app).len(), 3);
    assert!(
        app.session_search.is_some(),
        "search stays open on navigation"
    );
    assert_eq!(app.session_search.as_ref().unwrap().selected, 0);
    frame(&mut app, &mut terminal);
    let bar = app.hits.search_bar.expect("inline bar drawn");
    assert_eq!(bar.pane, detail);
    assert!(bar.rect.height == 1);
    // Bar is at the bottom of the Detail pane and content is not obscured by it.
    assert_eq!(bar.rect.bottom(), pane_area(&app, detail).bottom() - 1);

    key(&mut app, KeyCode::Enter);
    assert_eq!(app.session_search.as_ref().unwrap().selected, 1);
    assert!(app.session_search.is_some());
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT), 2);
    assert_eq!(app.session_search.as_ref().unwrap().selected, 0);
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT), 2);
    assert_eq!(app.session_search.as_ref().unwrap().selected, 2);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.session_search.as_ref().unwrap().selected, 0);

    // Clickable arrows.
    frame(&mut app, &mut terminal);
    let next = app.hits.search_bar.unwrap().next;
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        next.x,
        next.y,
    );
    assert_eq!(app.session_search.as_ref().unwrap().selected, 1);
    assert!(app.session_search.is_some());
    frame(&mut app, &mut terminal);
    let prev = app.hits.search_bar.unwrap().prev;
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        prev.x,
        prev.y,
    );
    assert_eq!(app.session_search.as_ref().unwrap().selected, 0);

    // Clicking Detail releases input focus but does not close the bar.
    let area = pane_area(&app, detail);
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        area.x + 4,
        area.y + 8,
    );
    let search = app.session_search.as_ref().expect("search still open");
    assert!(!search.focused);
    frame(&mut app, &mut terminal);
    assert!(app.hits.search_bar.is_some());

    // Esc releases input focus; Ctrl+F focuses the existing bar again.
    open_search(&mut app);
    assert!(app.session_search.as_ref().unwrap().focused);
    key(&mut app, KeyCode::Esc);
    assert!(app.session_search.is_some());
    assert!(!app.session_search.as_ref().unwrap().focused);
    key(&mut app, KeyCode::Esc); // normal app Esc does not close the bar
    assert!(app.session_search.is_some());
    open_search(&mut app);
    assert!(app.session_search.as_ref().unwrap().focused);

    // Explicit close removes bar and highlights; reopening same session keeps query.
    frame(&mut app, &mut terminal);
    let close = app.hits.search_bar.unwrap().close;
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        close.x,
        close.y,
    );
    assert!(app.session_search.is_none());
    frame(&mut app, &mut terminal);
    assert!(app.hits.search_bar.is_none());
    open_search(&mut app);
    let reopened = app.session_search.as_ref().unwrap();
    assert_eq!(reopened.input.text.iter().collect::<String>(), "alpha");
    assert_eq!(reopened.results.len(), 3, "same-revision results reused");
}

#[test]
fn search_highlights_current_and_secondary_matches_with_theme_and_clears_on_close() {
    let session = codex_rows(&[
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"Alpha alpha ALPHA"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"done"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
    ]);
    let mut app = App::from_session(session);
    let detail = split_detail(&mut app);
    let settings_before: DetailSettings = app.detail_settings.clone();
    let mut terminal = Terminal::new(TestBackend::new(140, 30)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(detail);
    open_search(&mut app);
    submit_search(&mut app, "aLpHa");
    assert_eq!(results(&app).len(), 3);
    frame(&mut app, &mut terminal);
    let palette = app.theme.palette();
    let secondary_bg = tint(palette.accent, palette.raised, 0.72);
    let first = find_text(&app, &terminal, detail, "Alpha", 0).expect("first match");
    let second = find_text(&app, &terminal, detail, "alpha", 0).expect("second match");
    let third = find_text(&app, &terminal, detail, "ALPHA", 0).expect("third match");
    assert_eq!(cell_style(&terminal, first).1, palette.accent);
    assert_eq!(cell_style(&terminal, second).1, secondary_bg);
    assert_eq!(cell_style(&terminal, third).1, secondary_bg);
    assert_ne!(
        cell_style(&terminal, first).1,
        cell_style(&terminal, second).1
    );

    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let first = find_text(&app, &terminal, detail, "Alpha", 0).expect("first match");
    let second = find_text(&app, &terminal, detail, "alpha", 0).expect("second match");
    assert_eq!(cell_style(&terminal, first).1, secondary_bg);
    assert_eq!(cell_style(&terminal, second).1, palette.accent);

    // Theme changes recolor transient highlights without touching settings.
    app.theme = crate::appearance::Theme::Ocean;
    frame(&mut app, &mut terminal);
    let theme_palette = app.theme.palette();
    let theme_secondary = tint(theme_palette.accent, theme_palette.raised, 0.72);
    let second = find_text(&app, &terminal, detail, "alpha", 0).expect("second match");
    let first = find_text(&app, &terminal, detail, "Alpha", 0).expect("first match");
    assert_eq!(cell_style(&terminal, second).1, theme_palette.accent);
    assert_eq!(cell_style(&terminal, first).1, theme_secondary);

    frame(&mut app, &mut terminal);
    let close = app.hits.search_bar.unwrap().close;
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        close.x,
        close.y,
    );
    assert!(app.session_search.is_none());
    frame(&mut app, &mut terminal);
    let first = find_text(&app, &terminal, detail, "Alpha", 0).expect("first match");
    assert_ne!(cell_style(&terminal, first).1, theme_palette.accent);
    assert_ne!(cell_style(&terminal, first).1, theme_secondary);
    assert_eq!(app.detail_settings, settings_before);
}

#[test]
fn search_finds_folded_and_hidden_content_and_navigation_reveals_temporarily() {
    let session = codex_rows(&[
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"hidden-user-prompt"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2},"payload":{"type":"custom_tool_call","turn_id":"t1","name":"exec","call_id":"p1","input":"text(await tools.exec_command({cmd:\"echo folded\"}));"}}),
        json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"custom_tool_call_output","turn_id":"t1","call_id":"p1","output":"line one\nline two\nline three\nline four\nfolded-tool-secret"}}),
        json!({"type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":3},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"done"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
    ]);
    let mut app = App::from_session(session);
    let detail = split_detail(&mut app);
    app.view_mut().sel = Some(0);
    app.detail_settings
        .set_section(SectionKind::UserInput, SectionState::Hide);
    app.detail_settings
        .set_section(SectionKind::ToolResult, SectionState::Fold);
    let settings_before: DetailSettings = app.detail_settings.clone();
    let mut terminal = Terminal::new(TestBackend::new(180, 60)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(detail);

    open_search(&mut app);
    submit_search(&mut app, "HIDDEN-USER-PROMPT");
    assert_eq!(results(&app).len(), 1);
    let result = results(&app)[0].clone();
    assert!(app.session_search.is_some());
    frame(&mut app, &mut terminal);
    let screen = content_text(&app, &terminal, detail);
    assert!(screen.contains("hidden-user-prompt"), "{screen}");
    assert_eq!(app.detail_settings, settings_before);
    assert_eq!(
        app.detail_settings.explicit_state(SectionKind::UserInput),
        Some(SectionState::Hide)
    );
    let view = app.detail_view(detail).unwrap();
    assert!(view
        .viewport
        .section_reveals()
        .contains(&result.section_key));

    retype_query(&mut app, "folded-tool-secret");
    key(&mut app, KeyCode::Enter);
    assert_eq!(results(&app).len(), 1);
    let result = results(&app)[0].clone();
    frame(&mut app, &mut terminal);
    let screen = content_text(&app, &terminal, detail);
    assert!(screen.contains("folded-tool-secret"), "{screen}");
    assert_eq!(
        app.detail_settings.explicit_state(SectionKind::ToolResult),
        Some(SectionState::Fold)
    );
    let view = app.detail_view(detail).unwrap();
    assert_eq!(
        view.viewport.section_expansion().get(&result.section_key),
        Some(&true)
    );
    assert!(view
        .viewport
        .section_reveals()
        .contains(&result.section_key));
    assert_eq!(app.detail_settings, settings_before);

    // Same temporary reveal through continuous Flow with namespaced keys.
    app.detail_settings.flow = true;
    let flow_settings = app.detail_settings.clone();
    app.view_mut().sel = Some(0);
    app.detail_view_mut(detail).flow.reset_navigation();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(detail);
    open_search(&mut app);
    retype_query(&mut app, "hidden-user-prompt");
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let screen = content_text(&app, &terminal, detail);
    assert!(screen.contains("hidden-user-prompt"), "{screen}");
    assert!(app.session_search.is_some());
    assert_eq!(
        app.detail_settings.explicit_state(SectionKind::UserInput),
        Some(SectionState::Hide)
    );
    assert_eq!(app.detail_settings, flow_settings);
}

#[test]
fn search_exact_navigation_scrolls_long_tool_results_and_multiple_matches_in_wrapped_unicode() {
    let mut output_lines: Vec<String> = (0..90)
        .map(|index| format!("tool output line {index:02} padding padding padding"))
        .collect();
    output_lines[5] = "tool output deep-marker-01 near top".into();
    output_lines[45] = "tool output deep-marker-02 middle".into();
    output_lines[85] = "tool output deep-marker-03 bottom".into();
    let output = output_lines.join("\n");
    let session = codex_rows(&[
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"run the long command"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2},"payload":{"type":"custom_tool_call","turn_id":"t1","name":"exec","call_id":"p1","input":"text(await tools.exec_command({cmd:\"long\"}));"}}),
        json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"custom_tool_call_output","turn_id":"t1","call_id":"p1","output":output}}),
        json!({"type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":3},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"done"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
    ]);
    for flow in [false, true] {
        let mut app = App::from_session(session.clone());
        app.detail_settings.flow = flow;
        let detail = split_detail(&mut app);
        let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
        frame(&mut app, &mut terminal);
        app.win.layout.set_focus(detail);
        open_search(&mut app);
        submit_search(&mut app, "DEEP-MARKER");
        assert_eq!(results(&app).len(), 3, "flow={flow}");
        let submitted = app.session_search.as_ref().unwrap().submitted.clone();
        frame(&mut app, &mut terminal);
        let screen = content_text(&app, &terminal, detail);
        assert!(screen.contains("deep-marker-01"), "flow={flow}: {screen}");
        assert!(!screen.contains("deep-marker-03"), "flow={flow}");
        assert!(find_text(&app, &terminal, detail, "deep-marker-01", 0).is_some());

        // Advance to the middle and bottom matches without rerunning search.
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.session_search.as_ref().unwrap().selected, 1);
        frame(&mut app, &mut terminal);
        if flow {
            assert_eq!(
                app.detail_view(detail)
                    .unwrap()
                    .flow
                    .cache
                    .last_prepare_round_docs(),
                0,
                "same-round navigation reuses cached Flow documents"
            );
        }
        let screen = content_text(&app, &terminal, detail);
        assert!(screen.contains("deep-marker-02"), "flow={flow}: {screen}");
        assert!(!screen.contains("deep-marker-01"), "flow={flow}: {screen}");
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.session_search.as_ref().unwrap().selected, 2);
        frame(&mut app, &mut terminal);
        let screen = content_text(&app, &terminal, detail);
        assert!(screen.contains("deep-marker-03"), "flow={flow}: {screen}");
        assert_eq!(
            app.session_search.as_ref().unwrap().submitted,
            submitted,
            "navigation reuses results"
        );
        assert!(app.session_search.is_some());
        if flow {
            let view = app.detail_view(detail).unwrap();
            for place in view.flow.cache.cached_places() {
                if let crate::session::flow::FlowPlace::Round(id) = place {
                    assert!(app.wall_ids().contains(&id));
                }
            }
        }
    }

    // Wrapped long line with Unicode text, case-insensitive match near the end.
    let long_line = format!("{}目标TOKENé tail", "prefix words with spacing ".repeat(24));
    let wrapped_session = codex_rows(&[
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":long_line}}),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"done"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
    ]);
    for flow in [false, true] {
        let mut app = App::from_session(wrapped_session.clone());
        app.detail_settings.flow = flow;
        let detail = split_detail(&mut app);
        let mut terminal = Terminal::new(TestBackend::new(72, 18)).unwrap();
        frame(&mut app, &mut terminal);
        app.win.layout.set_focus(detail);
        open_search(&mut app);
        submit_search(&mut app, "目标tokené");
        assert_eq!(results(&app).len(), 1, "flow={flow}");
        frame(&mut app, &mut terminal);
        let screen = content_text(&app, &terminal, detail);
        assert!(screen.contains("TOKENé"), "flow={flow}: {screen}");
        assert!(screen.contains('目'), "flow={flow}: {screen}");
        let point = find_text(&app, &terminal, detail, "TOKENé", 0)
            .unwrap_or_else(|| panic!("flow={flow}: unicode match not visible"));
        assert_eq!(
            cell_style(&terminal, point).1,
            app.theme.palette().accent,
            "flow={flow}: unicode current highlight"
        );
    }
}

#[test]
fn search_navigation_lands_in_ordinary_detail_and_flow_without_preceding_rounds() {
    let round4_id = |app: &App| app.wall_ids()[3].clone();

    for flow in [false, true] {
        let mut app = App::from_session(many_round_session(5));
        app.detail_settings.flow = flow;
        let detail = split_detail(&mut app);
        app.view_mut().sel = Some(0);
        let mut terminal = Terminal::new(TestBackend::new(180, 40)).unwrap();
        frame(&mut app, &mut terminal);
        app.win.layout.set_focus(detail);
        let settings_before = app.detail_settings.clone();
        open_search(&mut app);
        submit_search(&mut app, "answer 4 line 3");
        assert!(app.session_search.is_some());
        frame(&mut app, &mut terminal);
        let round4 = round4_id(&app);
        assert_eq!(app.view().sel, Some(3));
        assert_eq!(
            app.detail_id(detail).map(|target| target.id),
            Some(DetailId::Imported(round4.clone()))
        );
        let view = app.detail_view(detail).unwrap();
        let focused = view.viewport.focused_section().expect("focused section");
        if flow {
            assert_eq!(view.flow.active_round.as_deref(), Some(round4.as_str()));
            let session_key = app.view_session(app.default_view_id().unwrap()).to_string();
            assert!(
                focused.starts_with(&crate::session::flow::round_anchor(&session_key, &round4)),
                "{focused}"
            );
            let built = view.flow.cache.last_prepare_round_docs();
            assert!(built <= 4, "search jump built {built} round documents");
            for place in view.flow.cache.cached_places() {
                if let crate::session::flow::FlowPlace::Round(id) = place {
                    let slot = app.wall_ids().iter().position(|candidate| candidate == &id);
                    assert!(slot.is_some_and(|slot| slot >= 3), "preceding round cached");
                }
            }
        } else {
            assert!(focused.starts_with("Final Answer"), "{focused}");
        }
        let screen = content_text(&app, &terminal, detail);
        assert!(screen.contains("answer 4 line 3"), "{screen}");
        assert!(!screen.contains("Round 01"), "{screen}");
        assert_eq!(app.detail_settings, settings_before);
        // Navigation did not close search.
        assert!(app.hits.search_bar.is_some());
    }
}

#[test]
fn search_navigation_does_not_retarget_a_pinned_detail_pane() {
    let mut app = App::from_session(many_round_session(5));
    app.detail_settings.flow = true;
    let detail_a = split_detail(&mut app);
    let detail_b = app
        .win
        .layout
        .split(detail_a, crate::bsp::Dir::Vertical, 0.5)
        .unwrap();
    app.set_kind_in(detail_b, pane::Kind::Detail);
    app.view_mut().sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(200, 70)).unwrap();
    frame(&mut app, &mut terminal);
    let round1 = app.wall_ids()[0].clone();
    app.win.layout.set_focus(detail_a);
    app.toggle_detail_pin(detail_a);
    let pinned = app.detail_view(detail_a).unwrap().pinned.clone();
    assert_eq!(
        pinned.as_ref().map(|target| target.id.clone()),
        Some(DetailId::Imported(round1))
    );
    frame(&mut app, &mut terminal);

    open_search(&mut app);
    assert_eq!(
        app.session_search.as_ref().unwrap().pane,
        detail_b,
        "pinned pane is not the search host"
    );
    submit_search(&mut app, "answer 3 line 2");
    frame(&mut app, &mut terminal);
    assert_eq!(app.detail_view(detail_a).unwrap().pinned, pinned);
    let pinned_screen = content_text(&app, &terminal, detail_a);
    assert!(pinned_screen.contains("Round 01"), "{pinned_screen}");
    assert!(!pinned_screen.contains("Round 03"), "{pinned_screen}");
    let following_screen = content_text(&app, &terminal, detail_b);
    assert!(following_screen.contains("Round 03"), "{following_screen}");
    assert_eq!(
        app.detail_view(detail_b)
            .unwrap()
            .flow
            .active_round
            .as_deref(),
        app.wall_ids().get(2).map(String::as_str)
    );
    assert!(app.session_search.is_some());
}

#[test]
fn search_results_invalidate_on_live_snapshot_revision_and_resubmit() {
    let session1 = codex_rows(&[
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"old-live-token"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"old answer"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
    ]);
    let session2 = codex_rows(&[
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"old-live-token"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"old answer"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
        json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"message","role":"user","content":"new-live-token"}}),
        json!({"type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":3},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r2","content":"new answer"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r2","usage":{"input_tokens":10,"output_tokens":2}}}),
    ]);
    let mut app = App::from_session(session1);
    let detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(140, 30)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(detail);
    open_search(&mut app);
    submit_search(&mut app, "old-live-token");
    let before = results(&app).to_vec();
    assert!(!before.is_empty());
    let session_id = app.current_session_id();
    app.ws
        .get_mut(session_id)
        .unwrap()
        .install_snapshot(session2);
    app.sync_session(session_id);
    let search = app.session_search.as_ref().unwrap();
    assert!(search.stale, "stale flag");
    assert!(search.results.is_empty(), "stale results cleared");
    assert_eq!(search.submitted, None);
    assert_eq!(
        search.input.text.iter().collect::<String>(),
        "old-live-token"
    );
    assert!(!app.activate_session_search_selected());
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Stale"), "{screen}");
    assert!(app.hits.search_bar.is_some());
    key(&mut app, KeyCode::Enter);
    let refreshed = app.session_search.as_ref().unwrap();
    assert!(!refreshed.stale);
    assert!(!refreshed.results.is_empty());
    assert!(refreshed.revision > before[0].revision);
    assert!(app.session_search.is_some());
    assert!(app.session_search.as_ref().unwrap().focused);
}

#[test]
fn search_playback_does_not_expose_future_or_unrevealed_content() {
    let stamp = |ms: u64| format!("2026-01-01T00:00:{:02}.{:03}Z", ms / 1000, ms % 1000);
    let rows = [
        json!({"timestamp":stamp(0),"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"timestamp":stamp(0),"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"early playback question"}}),
        json!({"timestamp":stamp(1200),"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"PARTIAL-REVEAL-ANSWER-1234567890"}}),
        json!({"timestamp":stamp(1300),"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
        json!({"timestamp":stamp(3000),"type":"world_state"}),
    ];
    let mut text = String::new();
    for row in rows {
        text.push_str(&row.to_string());
        text.push('\n');
    }
    let dir = crate::temp::TestDir::new("search-playback");
    let path = dir.join("rollout.jsonl");
    std::fs::write(&path, &text).unwrap();
    let mut app = App::load_recording("codex", &path).unwrap();
    app.win.reveal_rate = 1;

    // Seek before the future record: it is absent from the snapshot.
    app.seek(Duration::from_millis(600));
    open_search(&mut app);
    submit_search(&mut app, "PARTIAL-REVEAL-ANSWER");
    assert!(results(&app).is_empty());
    assert!(app.session_search.is_some());
    app.close_session_search();

    // Play forward so the record is delivered but its reveal is still partial.
    let now = Instant::now();
    app.control_at(crate::session::playback::PlaybackAction::Toggle, now);
    play_to(&mut app, now + Duration::from_millis(650));
    assert!(!app.wall_ids().is_empty());
    assert!(app.snapshot().unwrap().raw_records.len() >= 3);
    open_search(&mut app);
    assert_eq!(
        app.session_search
            .as_ref()
            .unwrap()
            .input
            .text
            .iter()
            .collect::<String>(),
        "PARTIAL-REVEAL-ANSWER"
    );
    key(&mut app, KeyCode::Enter);
    assert!(results(&app).is_empty(), "unrevealed content leaked");
    app.close_session_search();

    // Once the reveal boundary passes, explicit resubmission finds it.
    app.advance_playback(now + Duration::from_millis(650 + 2400));
    open_search(&mut app);
    key(&mut app, KeyCode::Enter);
    assert!(!results(&app).is_empty(), "revealed content missing");
}

#[test]
fn search_highlights_are_transient_for_clipboard_and_transcript_output() {
    let session = codex_rows(&[
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"clipboard-token and more clipboard-token"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"done"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
    ]);
    let mut app = App::from_session(session);
    let detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(140, 30)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(detail);
    let markdown_before = app.detail_copy_markdown(detail).unwrap();
    let transcript_before = app.snapshot().unwrap().markdown().transcript();
    let settings_before: DetailSettings = app.detail_settings.clone();

    open_search(&mut app);
    submit_search(&mut app, "clipboard-token");
    assert_eq!(results(&app).len(), 2);
    frame(&mut app, &mut terminal);
    let markdown_during = app.detail_copy_markdown(detail).unwrap();
    let transcript_during = app.snapshot().unwrap().markdown().transcript();
    assert_eq!(markdown_before, markdown_during);
    assert_eq!(transcript_before, transcript_during);
    assert!(!markdown_during.contains('\u{1b}'));

    app.close_session_search();
    frame(&mut app, &mut terminal);
    assert_eq!(app.detail_copy_markdown(detail).unwrap(), markdown_before);
    assert_eq!(
        app.snapshot().unwrap().markdown().transcript(),
        transcript_before
    );
    assert_eq!(app.detail_settings, settings_before);
}

#[test]
fn search_popup_supports_configurable_shortcut() {
    let session = codex_rows(&[
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"alpha"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"done"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
    ]);
    let mut app = App::from_session(session);
    let _detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
    frame(&mut app, &mut terminal);
    app.shortcuts.restore_preferences("Ctrl+f = F7\n");
    app.handle_key(KeyEvent::new(KeyCode::F(7), KeyModifiers::NONE), 2);
    assert!(app.session_search.is_some());
    assert!(app.session_search.as_ref().unwrap().focused);
    submit_search(&mut app, "alpha");
    assert_eq!(results(&app).len(), 1);
}

#[test]
fn search_measure_external_recording() {
    let Ok(path) = std::env::var("GEVH_SEARCH_MEASURE") else {
        return;
    };
    let query = std::env::var("GEVH_SEARCH_QUERY").unwrap_or_else(|_| "example".into());
    let started = std::time::Instant::now();
    let session = crate::session::import("codex", Path::new(&path)).unwrap();
    let ingestion = started.elapsed();
    let app = App::from_session(session);
    let id = app.current_session_id();
    let revision = app.ws.get(id).unwrap().snapshot_revision();
    let snapshot = app.snapshot().unwrap();
    let mut samples = Vec::new();
    let mut count = 0usize;
    for _ in 0..5 {
        let started = std::time::Instant::now();
        let found = super::search::search_session(id, revision, snapshot, &query, None);
        samples.push(started.elapsed());
        count = found.len();
    }
    samples.sort();
    println!(
        "MEASURE path={path} activities={} rounds={} query={query:?} ingestion_ms={:.3} search_median_us={} search_min_us={} search_max_us={} matches={count}",
        snapshot.activities.len(),
        snapshot.access().rounds().count(),
        ingestion.as_secs_f64() * 1000.0,
        samples[samples.len() / 2].as_micros(),
        samples[0].as_micros(),
        samples[samples.len() - 1].as_micros(),
    );
}

#[test]
fn search_finds_native_gev_reasoning_commands_results_and_file_changes() {
    for (fixture, query) in [
        ("basic/events.jsonl", "simple command"),
        ("basic/events.jsonl", "printf 'alpha"),
        ("basic/events.jsonl", "alpha\nbeta"),
        ("parallel/events.jsonl", "echo three"),
        ("parallel/events.jsonl", "Parallel batch finished"),
        ("files/events.jsonl", "notes/new.txt"),
        ("files/events.jsonl", "Lines · +1 -2"),
    ] {
        let session =
            crate::session::import("gev", &Path::new("tests/fixtures/gev/native").join(fixture))
                .unwrap();
        let app = App::from_session(session);
        let id = app.current_session_id();
        let revision = app.ws.get(id).unwrap().snapshot_revision();
        let snapshot = app.snapshot().unwrap();
        let found = super::search::search_session(id, revision, snapshot, query, None);
        assert!(
            !found.is_empty(),
            "native {fixture} search {query:?} returned no results"
        );
    }
}

#[test]
fn search_and_selection_follow_reflowed_thinking_prose() {
    let prose = "first prose line\nsecond-line-token\n\n continues here\n\nclosing paragraph";
    let session = codex_rows(&[
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"question"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"reasoning","response_id":"r1","summary":[{"type":"summary_text","text":prose}]}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
    ]);
    for flow in [false, true] {
        let mut app = App::from_session(session.clone());
        app.detail_settings.flow = flow;
        app.detail_settings
            .set_section(SectionKind::Thinking, SectionState::Open);
        let detail = split_detail(&mut app);
        app.view_mut().sel = Some(0);
        let mut terminal = Terminal::new(TestBackend::new(160, 30)).unwrap();
        frame(&mut app, &mut terminal);
        let screen = content_text(&app, &terminal, detail);
        assert!(
            screen.contains("first prose line second-line-token continues here"),
            "flow={flow}: {screen}"
        );
        assert!(
            screen.contains("closing paragraph"),
            "flow={flow}: {screen}"
        );

        app.win.layout.set_focus(detail);
        open_search(&mut app);
        submit_search(&mut app, "second-line-token");
        assert_eq!(results(&app).len(), 1, "flow={flow}");
        frame(&mut app, &mut terminal);
        let token = find_text(&app, &terminal, detail, "second-line-token", 0)
            .unwrap_or_else(|| panic!("flow={flow}: reflowed token not visible"));
        assert_eq!(
            cell_style(&terminal, token).1,
            app.theme.palette().accent,
            "flow={flow}: reflowed search highlight"
        );
        app.close_session_search();
        frame(&mut app, &mut terminal);

        let start = find_text(&app, &terminal, detail, "second-line-token", 0)
            .unwrap_or_else(|| panic!("flow={flow}: reflowed paragraph start not visible"));
        let end = find_text(&app, &terminal, detail, "continues here", 0)
            .unwrap_or_else(|| panic!("flow={flow}: reflowed paragraph end not visible"));
        mouse(
            &mut app,
            MouseEventKind::Down(MouseButton::Left),
            start.0,
            start.1,
        );
        mouse(
            &mut app,
            MouseEventKind::Drag(MouseButton::Left),
            end.0 + "continues here".len() as u16 - 1,
            end.1,
        );
        mouse(
            &mut app,
            MouseEventKind::Up(MouseButton::Left),
            end.0 + "continues here".len() as u16 - 1,
            end.1,
        );
        frame(&mut app, &mut terminal);
        let copied = app
            .take_selection_copy()
            .unwrap_or_else(|| panic!("flow={flow}: selection copy unavailable"));
        assert_eq!(copied, "second-line-token continues here", "flow={flow}");
    }
}
