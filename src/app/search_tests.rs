use super::test_support::*;
use super::*;
use crate::detail_settings::{DetailSettings, SectionKind, SectionState};
use crate::session::Ingestor;
use ratatui::{backend::TestBackend, Terminal};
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

#[test]
fn search_matches_codex_and_gev_case_insensitively_with_authoritative_identity() {
    for (adapter, file, query) in [
        ("codex", "tests/fixtures/codex.jsonl", "EXAMPLE 302"),
        (
            "gev",
            "tests/fixtures/gev/need/events.jsonl",
            "FIXTURE ANSWER",
        ),
    ] {
        let session = crate::session::import(adapter, Path::new(file)).unwrap();
        let mut app = App::from_session(session);
        open_search(&mut app);
        submit_search(&mut app, query);
        let found = results(&app);
        assert!(!found.is_empty(), "{adapter}: {query}");
        let session_id = app.current_session_id();
        let revision = app.ws.get(session_id).unwrap().snapshot_revision();
        for result in found {
            assert_eq!(result.session, session_id);
            assert_eq!(result.revision, revision);
            assert!(matches!(
                result.resource,
                super::search::SearchResource::Round(_)
            ));
            assert!(result.round_id.is_some());
            assert!(result.round_number.is_some());
            assert!(result.turn_id.is_some());
            assert!(!result.snippet.is_empty());
            assert!(result.highlight.1 <= result.snippet.chars().count());
        }
        let snapshot = app.snapshot().unwrap();
        for result in found {
            let round_id = result.round_id.as_deref().unwrap();
            let round = snapshot
                .access()
                .round(round_id)
                .expect("authoritative round");
            assert_eq!(result.round_number, Some(round.number()));
        }
    }
}

#[test]
fn search_reports_multiple_matches_in_one_section_and_highlights_each() {
    let session = codex_rows(&[
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"Alpha alpha ALPHA"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"done"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
    ]);
    let mut app = App::from_session(session);
    let detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(detail);
    open_search(&mut app);
    submit_search(&mut app, "aLpHa");
    let found = results(&app);
    assert_eq!(found.len(), 3, "{found:?}");
    assert!(found.iter().all(|result| result.section_label == "User"));
    assert!(found
        .iter()
        .all(|result| result.block_index == found[0].block_index));
    let offsets: std::collections::BTreeSet<_> =
        found.iter().map(|result| result.match_offset).collect();
    assert_eq!(offsets.len(), 3);
    for result in found {
        let chars: Vec<char> = result.snippet.chars().collect();
        let matched: String = chars[result.highlight.0..result.highlight.1]
            .iter()
            .collect();
        assert_eq!(matched.to_lowercase(), "alpha", "{result:?}");
    }
    frame(&mut app, &mut terminal);
    let popup = terminal.backend().to_string();
    assert!(popup.contains("3 matches"), "{popup}");
    assert!(popup.contains("Turn 01 · Round 01 · User"), "{popup}");
    // Keyboard selection moves through all matches without rebuilding documents.
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down);
    assert_eq!(app.session_search.as_ref().unwrap().selected, 2);
    key(&mut app, KeyCode::Up);
    assert_eq!(app.session_search.as_ref().unwrap().selected, 1);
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
    assert_eq!(result.section_label, "User");
    key(&mut app, KeyCode::Enter);
    assert!(app.session_search.is_none());
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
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

    // Folded tool-result content is searchable and the landing temporarily opens it.
    app.win.layout.set_focus(detail);
    open_search(&mut app);
    submit_search(&mut app, "folded-tool-secret");
    assert_eq!(results(&app).len(), 1);
    let result = results(&app)[0].clone();
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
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

    // The same temporary reveal works through continuous Flow with namespaced keys.
    app.detail_settings.flow = true;
    let flow_settings = app.detail_settings.clone();
    app.view_mut().sel = Some(0);
    app.detail_view_mut(detail).flow.reset_navigation();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(detail);
    open_search(&mut app);
    submit_search(&mut app, "hidden-user-prompt");
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("hidden-user-prompt"), "{screen}");
    assert_eq!(
        app.detail_settings.explicit_state(SectionKind::UserInput),
        Some(SectionState::Hide)
    );
    assert_eq!(app.detail_settings, flow_settings);
}

#[test]
fn search_includes_supplementary_content_including_sessions_without_rounds() {
    let orphan = json!({"type":"event_msg","payload":{"type":"item_completed","item":{"id":"orphan-file","type":"FileChange","status":"completed","stdout":"orphan-evidence","changes":{"src/orphan.rs":{"type":"update","unified_diff":"+orphan"}}}}});
    let standalone = json!({"type":"response_item","payload":{"type":"message","role":"user","content":"genuine standalone user activity"}});
    let with_rounds = codex_rows(&[
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"request"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"answer"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
        orphan.clone(),
    ]);
    let mut app = App::from_session(with_rounds);
    open_search(&mut app);
    submit_search(&mut app, "orphan-evidence");
    assert!(!results(&app).is_empty());
    assert!(results(&app)
        .iter()
        .all(|result| result.resource == super::search::SearchResource::Overview));
    assert!(results(&app)[0]
        .section_path
        .iter()
        .any(|key| key.contains("Supplementary")));

    let no_rounds = codex_rows(&[orphan, standalone]);
    assert_eq!(no_rounds.access().rounds().count(), 0);
    let mut app = App::from_session(no_rounds);
    open_search(&mut app);
    submit_search(&mut app, "GENUINE STANDALONE USER ACTIVITY");
    assert_eq!(results(&app).len(), 1);
    assert_eq!(
        results(&app)[0].resource,
        super::search::SearchResource::Overview
    );
    app.handle_paste(""); // no-op; query edit below clears then re-submits
    app.session_search.as_mut().unwrap().input.text.clear();
    app.session_search.as_mut().unwrap().input.cursor = 0;
    app.session_search.as_mut().unwrap().submitted = None;
    app.session_search.as_mut().unwrap().results.clear();
    submit_search(&mut app, "orphan-evidence");
    assert!(!results(&app).is_empty());
    assert!(results(&app)
        .iter()
        .all(|result| matches!(result.resource, super::search::SearchResource::Overview)));
    let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
    frame(&mut app, &mut terminal);
    key(&mut app, KeyCode::Enter);
    assert!(app.session_search.is_none());
    let pane = app.win.layout.focus();
    assert_eq!(app.kind_in(pane), pane::Kind::Detail);
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.detail_id(pane).map(|target| target.id),
        Some(DetailId::Supplementary)
    );
    let screen = body_text(&app, &terminal, pane);
    assert!(
        screen.contains("orphan-evidence") || screen.contains("src/orphan.rs"),
        "{screen}"
    );
}

#[test]
fn search_handles_empty_queries_and_no_matches_without_modifying_settings() {
    let session = crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let mut app = App::from_session(session);
    let detail = split_detail(&mut app);
    let settings_before = app.detail_settings.clone();
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(detail);
    open_search(&mut app);
    key(&mut app, KeyCode::Enter);
    assert_eq!(
        app.session_search.as_ref().unwrap().submitted.as_deref(),
        Some("")
    );
    assert!(results(&app).is_empty());
    frame(&mut app, &mut terminal);
    assert!(terminal.backend().to_string().contains("0 matches"));

    submit_search(&mut app, "zzz-no-such-text-qqq");
    assert!(results(&app).is_empty());
    frame(&mut app, &mut terminal);
    assert!(terminal.backend().to_string().contains("0 matches"));
    key(&mut app, KeyCode::Enter); // empty result list does not navigate or close
    assert!(app.session_search.is_some());
    key(&mut app, KeyCode::Esc);
    assert!(app.session_search.is_none());
    assert_eq!(app.detail_settings, settings_before);
}

#[test]
fn search_navigation_lands_in_ordinary_detail_and_flow_without_preceding_rounds() {
    let round4_id = |app: &App| app.wall_ids()[3].clone();

    // Ordinary Detail.
    let mut app = App::from_session(many_round_session(5));
    app.detail_settings.flow = false;
    let detail = split_detail(&mut app);
    app.view_mut().sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(180, 40)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(detail);
    let settings_before = app.detail_settings.clone();
    open_search(&mut app);
    submit_search(&mut app, "answer 4 line 3");
    assert_eq!(results(&app)[0].round_number, Some(4));
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let round4 = round4_id(&app);
    assert_eq!(app.view().sel, Some(3));
    assert_eq!(
        app.detail_id(detail).map(|target| target.id),
        Some(DetailId::Imported(round4.clone()))
    );
    let view = app.detail_view(detail).unwrap();
    let focused = view.viewport.focused_section().expect("focused section");
    assert!(focused.starts_with("Final Answer"), "{focused}");
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("answer 4 line 3"), "{screen}");
    assert!(!screen.contains("Round 01"), "{screen}");
    assert_eq!(app.detail_settings, settings_before);

    // Flow: direct jump builds the target Round document, not preceding Rounds.
    let mut app = App::from_session(many_round_session(5));
    app.detail_settings.flow = true;
    let detail = split_detail(&mut app);
    app.view_mut().sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(180, 30)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(detail);
    let settings_before = app.detail_settings.clone();
    open_search(&mut app);
    submit_search(&mut app, "answer 4 line 3");
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let round4 = round4_id(&app);
    assert_eq!(app.view().sel, Some(3));
    let view = app.detail_view(detail).unwrap();
    assert_eq!(view.flow.active_round.as_deref(), Some(round4.as_str()));
    let focused = view.viewport.focused_section().expect("focused section");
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
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("answer 4 line 3"), "{screen}");
    assert!(!screen.contains("Round 01"), "{screen}");
    assert_eq!(app.detail_settings, settings_before);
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

    // Open and run search from the pinned pane; only unpinned panes are retargeted.
    open_search(&mut app);
    submit_search(&mut app, "answer 3 line 2");
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    assert_eq!(app.detail_view(detail_a).unwrap().pinned, pinned);
    let pinned_screen = body_text(&app, &terminal, detail_a);
    assert!(pinned_screen.contains("Round 01"), "{pinned_screen}");
    assert!(!pinned_screen.contains("Round 03"), "{pinned_screen}");
    let following_screen = body_text(&app, &terminal, detail_b);
    assert!(following_screen.contains("Round 03"), "{following_screen}");
    assert_eq!(
        app.detail_view(detail_b)
            .unwrap()
            .flow
            .active_round
            .as_deref(),
        app.wall_ids().get(2).map(String::as_str)
    );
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
    key(&mut app, KeyCode::Enter);
    let refreshed = app.session_search.as_ref().unwrap();
    assert!(!refreshed.stale);
    assert!(!refreshed.results.is_empty());
    assert!(refreshed.revision > before[0].revision);
}

#[test]
fn search_popup_supports_configurable_shortcut_mouse_and_scroll() {
    let content = (0..12)
        .map(|index| format!("alpha-{index}"))
        .collect::<Vec<_>>()
        .join(" ");
    let session = codex_rows(&[
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":content}}),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"done"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
    ]);
    let mut app = App::from_session(session);
    let detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(140, 30)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(detail);
    app.shortcuts.restore_preferences("Ctrl+f = F7\n");
    app.handle_key(KeyEvent::new(KeyCode::F(7), KeyModifiers::NONE), 2);
    assert!(app.session_search.is_some());
    submit_search(&mut app, "alpha");
    assert_eq!(results(&app).len(), 12);
    frame(&mut app, &mut terminal);
    let rows = app.hits.session_search_rows.clone();
    assert!(!rows.is_empty());
    let (_, second_index) = rows[1];
    let wheel = MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: rows[0].0.x,
        row: rows[0].0.y,
        modifiers: KeyModifiers::NONE,
    };
    app.handle_mouse(wheel, 2);
    assert_eq!(app.session_search.as_ref().unwrap().selected, 1);
    let click_point = rows[1].0;
    app.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: click_point.x,
            row: click_point.y,
            modifiers: KeyModifiers::NONE,
        },
        2,
    );
    assert!(app.session_search.is_none());
    assert_eq!(second_index, 1);
    frame(&mut app, &mut terminal);
    let view = app.detail_view(detail).unwrap();
    assert!(view.viewport.focused_section().is_some());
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
    key(&mut app, KeyCode::Esc);

    // Play forward so the record is delivered but its reveal is still partial.
    let now = Instant::now();
    app.control_at(crate::session::playback::PlaybackAction::Toggle, now);
    play_to(&mut app, now + Duration::from_millis(650));
    assert!(app.wall_ids().len() >= 1);
    assert!(app.snapshot().unwrap().raw_records.len() >= 3);
    open_search(&mut app);
    submit_search(&mut app, "PARTIAL-REVEAL-ANSWER");
    assert!(results(&app).is_empty(), "unrevealed content leaked");
    key(&mut app, KeyCode::Esc);

    // Once the reveal boundary passes, the same search finds it.
    app.advance_playback(now + Duration::from_millis(650 + 2400));
    open_search(&mut app);
    submit_search(&mut app, "PARTIAL-REVEAL-ANSWER");
    assert!(!results(&app).is_empty(), "revealed content missing");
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
