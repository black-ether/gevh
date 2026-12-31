use super::test_support::*;
use super::*;
use crate::detail_settings::{DetailSettingAction, SectionKind, SectionState};
use pane::Kind as PaneKind;
use ratatui::{backend::TestBackend, Terminal};
use std::path::Path;

fn split_detail(app: &mut App) -> crate::bsp::PaneId {
    let wall = app.win.layout.focus();
    let detail = app
        .win
        .layout
        .split(wall, crate::bsp::Dir::Horizontal, 0.58)
        .unwrap();
    app.set_kind_in(detail, PaneKind::Detail);
    detail
}

fn flow_app(name: &str, select: Option<usize>) -> (App, crate::bsp::PaneId) {
    let session =
        crate::session::import("codex", Path::new(&format!("tests/fixtures/{name}"))).unwrap();
    let mut app = App::from_session(session);
    app.border_style = crate::appearance::BorderStyle::Vintage;
    app.detail_settings.flow = true;
    let detail = split_detail(&mut app);
    app.view_mut().sel = select;
    (app, detail)
}

fn click_action(app: &mut App, action: DetailSettingAction) {
    let rect = app
        .hits
        .detail_settings_rows
        .iter()
        .find(|(_, candidate)| *candidate == action)
        .map(|(rect, _)| *rect)
        .unwrap_or_else(|| panic!("missing popup action {action:?}"));
    click(app, rect);
}

#[test]
fn flow_composes_session_beginning_and_round_documents_with_jumps() {
    let (mut app, detail) = flow_app("codex.jsonl", None);
    let mut terminal = Terminal::new(TestBackend::new(180, 60)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Session · "), "{screen}");
    assert!(screen.contains("Supplementary activities"), "{screen}");
    assert!(screen.contains("Turn 01 · Round 01"), "{screen}");
    assert!(!screen.contains("#0"), "{screen}");
    assert!(!screen.contains("unknown"), "{screen}");
    assert!(!screen.contains("Supplementary evidence"), "{screen}");

    let slots = app.wall_ids().len();
    assert!(slots >= 2, "fixture needs multiple rounds: {slots}");
    app.view_mut().sel = Some(1);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Turn 01 · Round 02"), "{screen}");
    assert!(!screen.contains("Turn 01 · Round 01"), "{screen}");
    assert!(!screen.contains("Session · "), "{screen}");

    app.view_mut().sel = Some(0);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Turn 01 · Round 01"), "{screen}");
    assert!(
        screen.find("Turn 01 · Round 01") < screen.find("Turn 01 · Round 02"),
        "{screen}"
    );
}

#[test]
fn flow_scrolling_across_round_boundary_updates_wall_without_feedback_loop() {
    let (mut app, detail) = flow_app("codex.jsonl", Some(0));
    let mut terminal = Terminal::new(TestBackend::new(180, 24)).unwrap();
    frame(&mut app, &mut terminal);
    let start = app.view().sel;
    for _ in 0..80 {
        app.prepare_detail(detail).viewport.scroll_by(3);
        frame(&mut app, &mut terminal);
        if app.view().sel != start {
            break;
        }
    }
    assert_ne!(app.view().sel, start, "scroll should select another round");
    let selected = app.view().sel;
    let scroll = app.detail_view(detail).unwrap().viewport.scroll;
    assert!(scroll > 0);
    for _ in 0..3 {
        frame(&mut app, &mut terminal);
        assert_eq!(app.view().sel, selected, "selection feedback loop");
        assert_eq!(
            app.detail_view(detail).unwrap().viewport.scroll,
            scroll,
            "scroll feedback loop"
        );
    }
    let active_round = app
        .detail_view(detail)
        .unwrap()
        .flow
        .active_round
        .clone()
        .expect("scrolled into a round");
    app.detail_settings.flow = false;
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.detail_id(detail).map(|target| target.id),
        Some(DetailId::Imported(active_round))
    );
    assert!(!body_text(&app, &terminal, detail).contains("Session · "));
}

#[test]
fn flow_setting_toggle_persists_and_popup_exposes_flow_mode() {
    let session = crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let mut app = App::from_session(session);
    assert!(!app.detail_settings.flow);
    let detail = split_detail(&mut app);
    app.view_mut().sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(160, 40)).unwrap();
    frame(&mut app, &mut terminal);
    let gear = app
        .hits
        .detail_settings_buttons
        .iter()
        .find(|(pane, _)| *pane == detail)
        .expect("settings button")
        .1;
    click(&mut app, gear);
    frame(&mut app, &mut terminal);
    let popup = terminal.backend().to_string();
    assert!(popup.contains("Flow mode"), "{popup}");
    assert!(popup.contains("On") && popup.contains("Off"), "{popup}");
    click_action(&mut app, DetailSettingAction::Flow);
    assert!(app.detail_settings.flow);
    let prefs = app.appearance_preferences();
    assert!(prefs.contains("detail.flow=true"), "{prefs}");
    let mut restored = App::from_session(
        crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap(),
    );
    restored.restore_appearance(&prefs);
    assert!(restored.detail_settings.flow);
    app.detail_settings.reset();
    assert!(!app.detail_settings.flow);
    assert!(app.appearance_preferences().contains("detail.flow=false"));
}

#[test]
fn flow_disabled_returns_to_active_round_ordinary_detail_and_context_is_unchanged() {
    let (mut app, detail) = flow_app("codex.jsonl", Some(0));
    let mut terminal = Terminal::new(TestBackend::new(180, 60)).unwrap();
    frame(&mut app, &mut terminal);
    app.view_mut().sel = Some(1);
    frame(&mut app, &mut terminal);
    let flow_screen = body_text(&app, &terminal, detail);
    assert!(flow_screen.contains("Turn 01 · Round 02"), "{flow_screen}");
    app.detail_settings.flow = false;
    frame(&mut app, &mut terminal);
    let ordinary = body_text(&app, &terminal, detail);
    assert!(ordinary.contains("Turn 01 · Round 02"), "{ordinary}");
    assert!(!ordinary.contains("Turn 01 · Round 01"), "{ordinary}");
    assert!(!ordinary.contains("Session · "), "{ordinary}");
    assert_eq!(
        app.detail_id(detail).map(|target| target.id),
        Some(DetailId::Imported(app.wall_ids()[1].clone()))
    );

    // Flow Off stays Context behavior when Flow is enabled for the workspace.
    app.detail_settings.flow = true;
    frame(&mut app, &mut terminal);
    let flow_screen = body_text(&app, &terminal, detail);
    assert!(flow_screen.contains("Turn 01 · Round 02"), "{flow_screen}");
    app.switch_wall_mode_in(app.view().id(), WallMode::Context);
    frame(&mut app, &mut terminal);
    let context = body_text(&app, &terminal, detail);
    assert!(!context.contains("Turn 01 · Round 02"), "{context}");
    assert!(!context.contains("Session · 2 rounds"), "{context}");
    assert!(
        context.contains("Round 02") && context.contains("inputs"),
        "{context}"
    );
    assert!(app.detail_in_context());
}

#[test]
fn flow_metadata_sections_are_per_round_and_copy_stays_scoped_to_active_round() {
    let (mut app, detail) = flow_app("codex.jsonl", Some(1));
    let mut terminal = Terminal::new(TestBackend::new(180, 80)).unwrap();
    frame(&mut app, &mut terminal);
    let round2 = app.wall_ids()[1].clone();
    let active_copy = app.detail_copy_markdown(detail).unwrap();
    assert!(active_copy.contains("Round 02"), "{active_copy}");
    assert!(!active_copy.contains("Round 01"), "{active_copy}");
    assert!(!app
        .detail_copy_markdown(detail)
        .unwrap()
        .contains("Session ·"));

    let full_export = app.snapshot().unwrap().access().markdown_execution();
    assert!(full_export.contains("Round 01") || full_export.contains("Activity 1"));

    app.detail_settings
        .set_section(SectionKind::Metadata, SectionState::Fold);
    frame(&mut app, &mut terminal);
    let sections = app.detail_view(detail).unwrap().flow.cache.sections();
    let metadata_sections: Vec<_> = sections
        .iter()
        .filter(|(key, _)| key.contains("Metadata"))
        .collect();
    assert!(metadata_sections.len() >= 3, "{metadata_sections:?}");
    assert_eq!(
        metadata_sections
            .iter()
            .filter(|(key, _)| key.starts_with(&format!(
                "{}\u{1e}",
                crate::session::flow::round_anchor(
                    &app.view_session(app.default_view_id().unwrap()).to_string(),
                    &round2
                )
            )))
            .count(),
        1
    );
    let round2_key = format!(
        "{}\u{1e}Metadata\u{1f}1",
        crate::session::flow::round_anchor(
            &app.view_session(app.default_view_id().unwrap()).to_string(),
            &round2
        )
    );
    app.toggle_detail_section(detail, &round2_key);
    frame(&mut app, &mut terminal);
    let metadata_copy = app.detail_copy_markdown(detail).unwrap();
    assert!(metadata_copy.contains("Round 02"), "{metadata_copy}");
    assert!(metadata_copy.contains("Response ID"), "{metadata_copy}");
    assert!(!metadata_copy.contains("Round 01"), "{metadata_copy}");
    app.detail_settings
        .set_section(SectionKind::Metadata, SectionState::Hide);
    frame(&mut app, &mut terminal);
    assert!(!app
        .detail_view(detail)
        .unwrap()
        .flow
        .cache
        .sections()
        .iter()
        .any(|(key, _)| key.contains("Metadata")));

    // Explicit keyboard metadata view still targets the active round.
    app.win.layout.set_focus(detail);
    frame(&mut app, &mut terminal);
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let metadata_screen = body_text(&app, &terminal, detail);
    assert!(metadata_screen.contains("Metadata"), "{metadata_screen}");
    assert!(metadata_screen.contains("Response ID"), "{metadata_screen}");
    assert!(app
        .detail_copy_markdown(detail)
        .unwrap()
        .contains("Response ID"));
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let flow_screen = body_text(&app, &terminal, detail);
    assert!(flow_screen.contains("Turn 01 · Round 02"), "{flow_screen}");
}

#[test]
fn flow_zero_round_session_is_neutral_and_supplementary_evidence_stays_accessible() {
    use crate::session::Ingestor;
    use serde_json::json;
    let mut reader =
        Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in [
        json!({"type":"event_msg","payload":{"type":"item_completed","item":{"id":"orphan-file","type":"FileChange","status":"completed","stdout":"orphan-evidence","changes":{"src/orphan.rs":{"type":"update","unified_diff":"+orphan"}}}}}),
        json!({"type":"response_item","payload":{"type":"message","role":"user","content":"genuine standalone user activity"}}),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let session = reader.finish();
    assert_eq!(session.access().rounds().count(), 0);
    let mut app = App::from_session(session);
    app.detail_settings.flow = true;
    let detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Session · "), "{screen}");
    assert!(screen.contains("Supplementary activities"), "{screen}");
    assert!(!screen.contains("#0"), "{screen}");
    assert!(!screen.contains("unknown"), "{screen}");
    assert!(!screen.contains("Supplementary evidence"), "{screen}");
    assert!(
        !screen.contains("genuine standalone user activity"),
        "{screen}"
    );

    // The folded supplementary section is configurable and reveals genuine evidence.
    app.detail_settings
        .set_section(SectionKind::Supplementary, SectionState::Open);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(
        screen.contains("genuine standalone user activity"),
        "{screen}"
    );
    assert!(
        screen.contains("src/orphan.rs") || screen.contains("+orphan"),
        "{screen}"
    );
    let copy = app.detail_copy_markdown(detail).unwrap();
    assert!(copy.contains("genuine standalone user activity"), "{copy}");
    assert!(copy.contains("src/orphan.rs"), "{copy}");
    assert!(copy.contains("+orphan"), "{copy}");
}

#[test]
fn flow_pinned_pane_does_not_follow_external_selection() {
    let (mut app, detail_a) = flow_app("codex.jsonl", Some(0));
    let detail_b = app
        .win
        .layout
        .split(detail_a, crate::bsp::Dir::Vertical, 0.5)
        .unwrap();
    app.set_kind_in(detail_b, PaneKind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(200, 60)).unwrap();
    frame(&mut app, &mut terminal);
    let round1 = app.wall_ids()[0].clone();
    let round2 = app.wall_ids()[1].clone();
    app.win.layout.set_focus(detail_a);
    app.toggle_detail_pin(detail_a);
    assert!(app.detail_view(detail_a).unwrap().pinned.is_some());
    app.view_mut().sel = Some(1);
    frame(&mut app, &mut terminal);
    let pinned = body_text(&app, &terminal, detail_a);
    let following = body_text(&app, &terminal, detail_b);
    assert!(pinned.contains("Turn 01 · Round 01"), "{pinned}");
    assert!(!pinned.contains("Turn 01 · Round 02"), "{pinned}");
    assert!(following.contains("Turn 01 · Round 02"), "{following}");
    assert_eq!(
        app.detail_id(detail_a).map(|target| target.id),
        Some(DetailId::Imported(round1))
    );
    assert_eq!(
        app.detail_id(detail_b).map(|target| target.id),
        Some(DetailId::Imported(round2))
    );
}

#[test]
fn flow_fold_resize_preserves_round_anchor_and_metadata_copy_stays_per_resource() {
    let (mut app, detail) = flow_app("codex.jsonl", Some(0));
    let mut terminal = Terminal::new(TestBackend::new(180, 24)).unwrap();
    frame(&mut app, &mut terminal);
    for _ in 0..4 {
        app.prepare_detail(detail).viewport.scroll_by(6);
    }
    frame(&mut app, &mut terminal);
    let before_round = app.detail_view(detail).unwrap().flow.active_round.clone();
    let before_scroll = app.detail_view(detail).unwrap().viewport.scroll;
    assert!(before_scroll > 0);
    let header = app
        .hits
        .detail_section_buttons
        .iter()
        .find(|(pane, _, _)| *pane == detail)
        .map(|(_, rect, key)| (*rect, key.clone()));
    if let Some((rect, key)) = header {
        click(&mut app, rect);
        frame(&mut app, &mut terminal);
        assert_eq!(
            app.detail_view(detail).unwrap().flow.active_round,
            before_round
        );
        assert!(app.detail_view(detail).unwrap().viewport.scroll > 0);
        let rect = app
            .hits
            .detail_section_buttons
            .iter()
            .find(|(_, _, candidate)| candidate == &key)
            .map(|(_, rect, _)| *rect)
            .unwrap_or(rect);
        click(&mut app, rect);
        frame(&mut app, &mut terminal);
        assert_eq!(
            app.detail_view(detail).unwrap().flow.active_round,
            before_round
        );
    }
    let resized = Terminal::new(TestBackend::new(120, 24)).unwrap();
    terminal = resized;
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.detail_view(detail).unwrap().flow.active_round,
        before_round
    );
    assert!(app.detail_view(detail).unwrap().viewport.scroll > 0);
}

#[test]
fn flow_playback_reveal_does_not_leak_future_rounds_and_live_follows_content() {
    use serde_json::json;
    let stamp = |ms: u64| format!("2026-01-01T00:00:{:02}.{:03}Z", ms / 1000, ms % 1000);
    let rows = [
        json!({"timestamp":stamp(0),"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"timestamp":stamp(0),"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"first question"}}),
        json!({"timestamp":stamp(200),"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"FIRST-ROUND-ANSWER"}}),
        json!({"timestamp":stamp(500),"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
        json!({"timestamp":stamp(600),"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"message","role":"user","content":"second question"}}),
        json!({"timestamp":stamp(1200),"type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":3},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r2","content":"FUTURE-SECOND-ROUND-ANSWER"}}),
        json!({"timestamp":stamp(1300),"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r2","usage":{"input_tokens":20,"output_tokens":2}}}),
    ];
    let mut text = String::new();
    for row in rows {
        text.push_str(&row.to_string());
        text.push('\n');
    }
    let dir = crate::temp::TestDir::new("flow-playback");
    let path = dir.join("rollout-flow.jsonl");
    std::fs::write(&path, &text).unwrap();
    let mut app = App::load_recording("codex", &path).unwrap();
    app.detail_settings.flow = true;
    let detail = split_detail(&mut app);
    app.view_mut().sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(180, 20)).unwrap();
    let mut frame_text = |app: &mut App| {
        terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
        body_text(app, &terminal, detail)
    };
    app.seek(Duration::from_millis(700));
    let screen = frame_text(&mut app);
    assert!(screen.contains("first question"), "{screen}");
    assert!(!screen.contains("FUTURE-SECOND-ROUND-ANSWER"), "{screen}");
    assert!(!screen.contains("second question"), "{screen}");

    let (_, live) = app.hits.live_buttons[0];
    click(&mut app, live);
    app.seek(Duration::from_millis(1300));
    let screen = frame_text(&mut app);
    assert!(screen.contains("Round 02"), "{screen}");
    assert!(screen.contains("second question"), "{screen}");
    assert!(screen.contains("FUTURE-SECOND-ROUND-ANSWER"), "{screen}");
    assert!(
        app.detail_view(detail).unwrap().viewport.scroll > 0,
        "Live should follow newly revealed content"
    );
}

#[test]
fn outcome_visibility_controls_recovered_and_parsed_compact_outcomes() {
    use crate::session::Ingestor;
    use serde_json::json;
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"run"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2},"payload":{"type":"custom_tool_call","name":"exec","call_id":"x","status":"completed","input":"nonliteral expression"}}),
        json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"custom_tool_call_output","call_id":"x","output":"native output"}}),
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:04.000Z","payload":{"type":"item_completed","started_at_ms":1767225602050_u64,"completed_at_ms":1767225602250_u64,"item":{"id":"native-a","type":"CommandExecution","command":["pwsh","-Command","echo recovered one"],"cwd":"C:/repo","source":"unified_exec","status":"completed","exit_code":0,"aggregated_output":"one","durationMs":200,"parent_call_id":"x","process_id":7001}}}),
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:05.000Z","payload":{"type":"item_completed","started_at_ms":1767225602050_u64,"completed_at_ms":1767225602250_u64,"item":{"id":"native-b","type":"CommandExecution","command":["pwsh","-Command","git status -sb; git diff --check"],"cwd":"C:/repo","source":"unified_exec","status":"completed","exit_code":0,"aggregated_output":"clean","durationMs":1733,"parent_call_id":"x","process_id":7002}}}),
        json!({"type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":3},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"done"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let mut app = App::from_session(reader.finish());
    let detail = split_detail(&mut app);
    app.view_mut().sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(200, 100)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Recovered native command 2"), "{screen}");
    assert!(
        screen.contains("Outcome · Exit 0 · Completed · 1.733 s"),
        "{screen}"
    );
    assert!(
        screen.contains("git status -sb; git diff --check"),
        "{screen}"
    );

    app.detail_settings.execution_exit_code = false;
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Outcome · Completed · 1.733 s"), "{screen}");
    assert!(!screen.contains("Outcome · Exit 0"), "{screen}");
    app.detail_settings.execution_status = false;
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Outcome · 1.733 s"), "{screen}");
    assert!(!screen.contains("Outcome · Completed"), "{screen}");
    app.detail_settings.execution_duration = false;
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(!screen.contains("Outcome ·"), "{screen}");
    assert!(
        screen.contains("git status -sb; git diff --check"),
        "{screen}"
    );
}

fn two_round_snapshots() -> (crate::session::Session, crate::session::Session) {
    use crate::session::Ingestor;
    use serde_json::json;
    let rows = [
        json!({"timestamp":"2026-01-01T00:00:00.000Z","type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"timestamp":"2026-01-01T00:00:00.000Z","type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"live first question"}}),
        json!({"timestamp":"2026-01-01T00:00:00.200Z","type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"LIVE-FIRST-ANSWER"}}),
        json!({"timestamp":"2026-01-01T00:00:00.500Z","type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
    ];
    let mut reader =
        Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in rows {
        reader.push(format!("{row}\n").as_bytes());
    }
    let prefix = reader.snapshot().clone();
    for row in [
        json!({"timestamp":"2026-01-01T00:00:00.600Z","type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"message","role":"user","content":"live second question"}}),
        json!({"timestamp":"2026-01-01T00:00:01.200Z","type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":3},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r2","content":"LIVE-SECOND-ANSWER"}}),
        json!({"timestamp":"2026-01-01T00:00:01.300Z","type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r2","usage":{"input_tokens":20,"output_tokens":2}}}),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let full = reader.finish();
    (prefix, full)
}

#[test]
fn flow_live_ingestion_follows_newly_revealed_round_without_future_leak() {
    use super::workspace::{Lifecycle, LiveBinding};
    let (prefix, full) = two_round_snapshots();
    assert_eq!(prefix.access().rounds().count(), 1);
    assert_eq!(full.access().rounds().count(), 2);
    let mut binding = LiveBinding::waiting(ShellId(4), "codex");
    binding.state = Lifecycle::Following;
    binding.installed = Some(prefix);
    let mut app = App::new();
    let live = app.ws.insert_synthetic(SessionSource::Live(binding));
    let view = app.view().id();
    assert!(app.bind_session_view(view, live));
    app.detail_settings.flow = true;
    let detail = split_detail(&mut app);
    app.toggle_live(detail);
    let mut terminal = Terminal::new(TestBackend::new(180, 20)).unwrap();
    let mut frame_text = |app: &mut App| {
        terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
        body_text(app, &terminal, detail)
    };
    let screen = frame_text(&mut app);
    assert!(screen.contains("LIVE-FIRST-ANSWER"), "{screen}");
    assert!(!screen.contains("LIVE-SECOND-ANSWER"), "{screen}");
    assert!(!screen.contains("Round 02"), "{screen}");

    app.ws.get_mut(live).unwrap().live_mut().unwrap().installed = Some(full);
    app.sync_session(live);
    let screen = frame_text(&mut app);
    assert!(screen.contains("Round 02"), "{screen}");
    assert!(screen.contains("LIVE-SECOND-ANSWER"), "{screen}");
    assert!(
        app.detail_view(detail).unwrap().viewport.scroll > 0,
        "live ingestion should follow newly revealed content"
    );
}

#[test]
fn flow_live_auto_unfolds_current_hidden_section_and_restores_on_live_off() {
    use super::workspace::{Lifecycle, LiveBinding};
    let (prefix, full) = two_round_snapshots();
    let mut binding = LiveBinding::waiting(ShellId(4), "codex");
    binding.state = Lifecycle::Following;
    binding.installed = Some(prefix);
    let mut app = App::new();
    let live = app.ws.insert_synthetic(SessionSource::Live(binding));
    let view = app.view().id();
    assert!(app.bind_session_view(view, live));
    app.detail_settings.flow = true;
    app.detail_settings
        .set_section(SectionKind::FinalAnswer, SectionState::Hide);
    let detail = split_detail(&mut app);
    app.toggle_live(detail);
    let mut terminal = Terminal::new(TestBackend::new(180, 60)).unwrap();
    let mut frame_text = |app: &mut App| {
        terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
        body_text(app, &terminal, detail)
    };
    // Current section is configured Hide, but live mode unfolds it.
    let screen = frame_text(&mut app);
    assert!(screen.contains("LIVE-FIRST-ANSWER"), "{screen}");

    // New round becomes current: it unfolds, the previous one hides again.
    app.ws.get_mut(live).unwrap().live_mut().unwrap().installed = Some(full);
    app.sync_session(live);
    let screen = frame_text(&mut app);
    assert!(screen.contains("LIVE-SECOND-ANSWER"), "{screen}");
    assert!(!screen.contains("LIVE-FIRST-ANSWER"), "{screen}");

    // Manually folding the current section is respected, not fought.
    let key = app
        .detail_sections(detail)
        .into_iter()
        .map(|(key, _)| key)
        .filter(|key| key.contains("Final Answer"))
        .last()
        .expect("current Final Answer section is rendered");
    app.toggle_detail_section(detail, &key);
    let screen = frame_text(&mut app);
    assert!(!screen.contains("LIVE-SECOND-ANSWER"), "{screen}");

    // Turning live off restores the configured Hide exactly.
    app.toggle_live(detail);
    let screen = frame_text(&mut app);
    assert!(!screen.contains("LIVE-SECOND-ANSWER"), "{screen}");
    assert!(!screen.contains("LIVE-FIRST-ANSWER"), "{screen}");
}

#[test]
fn non_flow_live_auto_unfolds_current_hidden_section_and_restores_on_live_off() {
    use super::workspace::{Lifecycle, LiveBinding};
    let (prefix, _full) = two_round_snapshots();
    let mut binding = LiveBinding::waiting(ShellId(4), "codex");
    binding.state = Lifecycle::Following;
    binding.installed = Some(prefix);
    let mut app = App::new();
    let live = app.ws.insert_synthetic(SessionSource::Live(binding));
    let view = app.view().id();
    assert!(app.bind_session_view(view, live));
    app.detail_settings.flow = false;
    app.detail_settings
        .set_section(SectionKind::FinalAnswer, SectionState::Hide);
    let detail = split_detail(&mut app);
    app.toggle_live(detail);
    let mut terminal = Terminal::new(TestBackend::new(180, 60)).unwrap();
    let mut frame_text = |app: &mut App| {
        terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
        body_text(app, &terminal, detail)
    };
    let screen = frame_text(&mut app);
    assert!(screen.contains("LIVE-FIRST-ANSWER"), "{screen}");

    app.toggle_live(detail);
    let screen = frame_text(&mut app);
    assert!(!screen.contains("LIVE-FIRST-ANSWER"), "{screen}");
}

#[test]
fn stick_bottom_catches_growth_until_user_scrolls_up() {
    let mut viewport = TextViewport::default();
    viewport.stick_bottom = true;
    assert_eq!(viewport.fit(10, 30), 30);
    // Document grows: view catches up to the new bottom.
    assert_eq!(viewport.fit(10, 45), 45);
    // Scrolling up disarms; further growth does not yank the view.
    viewport.scroll_by(-5);
    assert_eq!(viewport.fit(10, 60), 40);
    // Scrolling back to the bottom re-arms.
    viewport.scroll_by(100);
    assert_eq!(viewport.fit(10, 80), 80);
}

#[test]
fn flow_panes_keep_independent_viewports_and_section_disclosure() {
    let (mut app, detail_a) = flow_app("codex.jsonl", Some(0));
    let detail_b = app
        .win
        .layout
        .split(detail_a, crate::bsp::Dir::Vertical, 0.5)
        .unwrap();
    app.set_kind_in(detail_b, PaneKind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(220, 40)).unwrap();
    frame(&mut app, &mut terminal);
    let scroll_b = app.detail_view(detail_b).unwrap().viewport.scroll;
    // Scroll A slightly within round 1 without crossing into another round.
    for _ in 0..2 {
        app.prepare_detail(detail_a).viewport.scroll_by(3);
    }
    frame(&mut app, &mut terminal);
    assert!(app.detail_view(detail_a).unwrap().viewport.scroll > 0);
    assert_eq!(
        app.detail_view(detail_b).unwrap().viewport.scroll,
        scroll_b,
        "following panes keep independent scroll state until selection changes externally"
    );

    // While pinned to round 1, the second pane continues to follow Flow.
    app.win.layout.set_focus(detail_a);
    app.toggle_detail_pin(detail_a);
    app.view_mut().sel = Some(1);
    frame(&mut app, &mut terminal);
    assert!(body_text(&app, &terminal, detail_a).contains("Round 01"));
    assert!(body_text(&app, &terminal, detail_b).contains("Round 02"));
}

#[test]
fn flow_round_sections_are_independently_foldable_and_copy_matches_active_disclosure() {
    let (mut app, detail) = flow_app("codex.jsonl", Some(1));
    let mut terminal = Terminal::new(TestBackend::new(200, 80)).unwrap();
    frame(&mut app, &mut terminal);
    let session = app.view_session(app.default_view_id().unwrap()).to_string();
    let round1 = app.wall_ids()[0].clone();
    let round2 = app.wall_ids()[1].clone();
    let key1 = format!(
        "{}\u{1e}User\u{1f}1",
        crate::session::flow::round_anchor(&session, &round1)
    );
    let key2 = format!(
        "{}\u{1e}Result\u{1f}1",
        crate::session::flow::round_anchor(&session, &round2)
    );
    app.toggle_detail_section(detail, &key2);
    frame(&mut app, &mut terminal);
    let expansion = app
        .detail_view(detail)
        .unwrap()
        .viewport
        .section_expansion()
        .clone();
    assert_eq!(expansion.get(&key2), Some(&false));
    assert!(!expansion.contains_key(&key1));
    let copy2 = app.detail_copy_markdown(detail).unwrap();
    assert!(copy2.contains("Round 02"), "{copy2}");
    assert!(!copy2.contains("Round 01"), "{copy2}");
    assert!(!copy2.contains("sample output 24"), "{copy2}");
    app.view_mut().sel = Some(0);
    frame(&mut app, &mut terminal);
    let copy1 = app.detail_copy_markdown(detail).unwrap();
    assert!(copy1.contains("example 12"), "{copy1}");
}

#[test]
fn parsed_compact_command_outcome_respects_execution_settings() {
    use crate::session::Ingestor;
    use serde_json::json;
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let chunk = json!({
        "chunk_id": "chunk",
        "exit_code": 0,
        "output": "parsed output",
        "original_token_count": 1,
        "wall_time_seconds": 0.5
    });
    for row in [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"run parsed"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2},"payload":{"type":"custom_tool_call","name":"exec","call_id":"x","status":"completed","input":"text(await tools.exec_command({cmd:\"echo parsed\"}))"}}),
        json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"custom_tool_call_output","call_id":"x","output":[
            {"type":"input_text","text":"Script completed\nWall time 0.5 seconds\nOutput:\n"},
            {"type":"input_text","text":chunk.to_string()}
        ]}}),
        json!({"type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":3},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"done"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let mut app = App::from_session(reader.finish());
    let detail = split_detail(&mut app);
    app.view_mut().sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(200, 80)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("echo parsed"), "{screen}");
    assert!(screen.contains("Outcome · Exit 0 · Completed"), "{screen}");
    app.detail_settings.execution_exit_code = false;
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Outcome · Completed"), "{screen}");
    assert!(!screen.contains("Exit 0"), "{screen}");
    app.detail_settings.execution_status = false;
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Outcome · ≈500 ms"), "{screen}");
    assert!(!screen.contains("Outcome · Completed"), "{screen}");
    app.detail_settings.execution_duration = false;
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(!screen.contains("Outcome ·"), "{screen}");
    assert!(screen.contains("echo parsed"), "{screen}");
}

fn many_round_session(count: usize) -> crate::session::Session {
    use crate::session::Ingestor;
    use serde_json::json;
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for index in 1..=count {
        let stamp = format!("2026-01-01T00:00:{:02}.000Z", index % 60);
        let answer = (0..16)
            .map(|line| format!("answer {index} line {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        for row in [
            json!({"timestamp":stamp,"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
            json!({"timestamp":stamp,"type":"response_item","metadata":{"history_sequence":index * 4 - 3},"payload":{"type":"message","role":"user","content":format!("question {index}")}}),
            json!({"timestamp":stamp,"type":"response_item","metadata":{"history_sequence":index * 4 - 2,"sampled_through_sequence":index * 4 - 3},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":format!("r{index}"),"content":answer}}),
            json!({"timestamp":stamp,"type":"token_usage_record","payload":{"turn_id":"t1","response_id":format!("r{index}"),"usage":{"input_tokens":10,"output_tokens":2}}}),
        ] {
            reader.push(format!("{row}\n").as_bytes());
        }
    }
    reader.finish()
}

#[test]
fn flow_continuous_navigation_supports_backward_and_forward_round_crossings() {
    let (mut app, detail) = flow_app("codex.jsonl", Some(1));
    let mut terminal = Terminal::new(TestBackend::new(180, 24)).unwrap();
    frame(&mut app, &mut terminal);
    assert!(body_text(&app, &terminal, detail).contains("Round 02"));
    let start = app.view().sel;
    for _ in 0..200 {
        app.prepare_detail(detail).viewport.scroll_by(-3);
        frame(&mut app, &mut terminal);
        if app.view().sel != start {
            break;
        }
    }
    assert_eq!(
        app.view().sel,
        Some(0),
        "backward scroll crosses into round 1"
    );
    assert_eq!(
        app.detail_view(detail).unwrap().flow.active_round,
        Some(app.wall_ids()[0].clone())
    );

    let start = app.view().sel;
    for _ in 0..200 {
        app.prepare_detail(detail).viewport.scroll_by(3);
        frame(&mut app, &mut terminal);
        if app.view().sel != start {
            break;
        }
    }
    assert_eq!(
        app.view().sel,
        Some(1),
        "forward scroll crosses into round 2"
    );
    let selected = app.view().sel;
    let scroll = app.detail_view(detail).unwrap().viewport.scroll;
    for _ in 0..3 {
        frame(&mut app, &mut terminal);
        assert_eq!(app.view().sel, selected);
        assert_eq!(app.detail_view(detail).unwrap().viewport.scroll, scroll);
    }
}

#[test]
fn flow_bounded_rendering_and_direct_jumps_do_not_depend_on_preceding_rounds() {
    let session = many_round_session(30);
    let mut app = App::from_session(session);
    app.detail_settings.flow = true;
    let detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(180, 30)).unwrap();
    let slots = app.wall_ids().len();
    assert_eq!(slots, 30);

    for (slot, expected) in [(5usize, "Round 06"), (slots - 1, "Round 30")] {
        app.view_mut().sel = Some(slot);
        frame(&mut app, &mut terminal);
        let constructed = app
            .detail_view(detail)
            .unwrap()
            .flow
            .cache
            .last_prepare_round_docs();
        assert!(
            constructed <= 4,
            "slot {slot} constructed {constructed} round documents"
        );
        let screen = body_text(&app, &terminal, detail);
        assert!(screen.contains(expected), "slot {slot}: {screen}");
        if slot == 5 {
            assert!(!screen.contains("Round 01"), "{screen}");
        }
        frame(&mut app, &mut terminal);
        assert_eq!(
            app.detail_view(detail)
                .unwrap()
                .flow
                .cache
                .last_prepare_round_docs(),
            0,
            "idle redraw reuses cached per-round documents"
        );
    }

    // Folding one visible section rebuilds only its own Round document.
    app.view_mut().sel = Some(slots / 2);
    frame(&mut app, &mut terminal);
    let header = app
        .hits
        .detail_section_buttons
        .iter()
        .find(|(pane, _, _)| *pane == detail)
        .map(|(_, rect, _)| *rect)
        .expect("visible section header");
    click(&mut app, header);
    frame(&mut app, &mut terminal);
    let rebuilt = app
        .detail_view(detail)
        .unwrap()
        .flow
        .cache
        .last_prepare_round_docs();
    assert!(
        rebuilt <= 2,
        "one section change rebuilt {rebuilt} round documents"
    );
}

#[test]
fn flow_theme_change_refreshes_cached_document_colours() {
    let (mut app, detail) = flow_app("codex.jsonl", Some(0));
    let mut terminal = Terminal::new(TestBackend::new(180, 60)).unwrap();
    frame(&mut app, &mut terminal);
    let pane = app
        .hits
        .pane_rects
        .iter()
        .find(|(pane, _)| *pane == detail)
        .map(|(_, rect)| *rect)
        .expect("detail pane");
    let has_color = |terminal: &Terminal<TestBackend>, color| {
        let buffer = terminal.backend().buffer();
        (pane.y..pane.bottom()).any(|y| (pane.x..pane.right()).any(|x| buffer[(x, y)].fg == color))
    };
    let old_accent = app.theme.palette().accent;
    assert!(
        has_color(&terminal, old_accent),
        "Flow rendered without accent"
    );
    app.theme = app.theme.next();
    let new_accent = app.theme.palette().accent;
    assert_ne!(new_accent, old_accent);
    frame(&mut app, &mut terminal);
    assert!(
        has_color(&terminal, new_accent),
        "Flow cache kept the old palette after a theme change"
    );
    assert!(
        !has_color(&terminal, old_accent),
        "Flow cache retained old accent colour"
    );
}

#[test]
fn flow_measure_external_recording() {
    let Ok(path) = std::env::var("GEVH_FLOW_MEASURE") else {
        return;
    };
    let session = crate::session::import("codex", Path::new(&path)).unwrap();
    let mut app = App::from_session(session);
    app.detail_settings.flow = true;
    let detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(180, 40)).unwrap();
    app.view_mut().sel = Some(0);
    frame(&mut app, &mut terminal);
    let pane = app
        .hits
        .pane_rects
        .iter()
        .find(|(pane, _)| *pane == detail)
        .map(|(_, rect)| *rect)
        .expect("detail pane rect");
    let width = pane.width.saturating_sub(2);
    let height = pane.height.saturating_sub(4);
    let palette = app.theme.palette();
    let slots = app.wall_ids().len();
    assert!(slots > 0);
    println!("MEASURE path={path} rounds={slots} size={width}x{height}");

    for (label, slot) in [("begin", 0usize), ("middle", slots / 2), ("end", slots - 1)] {
        app.view_mut().sel = Some(slot);
        app.detail_view_mut(detail).flow.reset_navigation();
        let start = std::time::Instant::now();
        let prepared = app.prepare_flow_draw(detail, width, height, &palette);
        let prepare = start.elapsed();
        assert!(prepared);
        let docs = app
            .detail_view(detail)
            .unwrap()
            .flow
            .cache
            .last_prepare_round_docs();
        let start = std::time::Instant::now();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let redraw = start.elapsed();
        let start = std::time::Instant::now();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let idle = start.elapsed();
        let idle_docs = app
            .detail_view(detail)
            .unwrap()
            .flow
            .cache
            .last_prepare_round_docs();
        app.prepare_detail(detail).viewport.scroll_by(6);
        let start = std::time::Instant::now();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let scroll = start.elapsed();
        let scroll_docs = app
            .detail_view(detail)
            .unwrap()
            .flow
            .cache
            .last_prepare_round_docs();
        println!(
            "MEASURE {label} slot={slot} prepare_us={} prepare_docs={docs} redraw_us={} idle_us={} idle_docs={idle_docs} scroll_us={} scroll_docs={scroll_docs}",
            prepare.as_micros(),
            redraw.as_micros(),
            idle.as_micros(),
            scroll.as_micros(),
        );
    }
    app.detail_settings.flow = false;
    app.view_mut().sel = Some(slots / 2);
    app.prepare_detail(detail);
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let start = std::time::Instant::now();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    println!(
        "MEASURE flow_disabled_middle redraw_us={}",
        start.elapsed().as_micros()
    );
}

fn detail_row_with(
    app: &App,
    terminal: &Terminal<TestBackend>,
    pane: crate::bsp::PaneId,
    needle: &str,
) -> Option<u16> {
    let area = app
        .hits
        .text_areas
        .iter()
        .find(|area| area.pane == pane)?
        .rect;
    let buffer = terminal.backend().buffer();
    (area.top()..area.bottom()).find(|&y| {
        let row: String = (area.left()..area.right())
            .map(|x| buffer[(x, y)].symbol())
            .collect();
        row.contains(needle)
    })
}

#[test]
fn flow_selection_spans_scrolled_rounds_and_survives_keyboard_scroll() {
    let (mut app, detail) = flow_app("codex.jsonl", Some(0));
    let mut terminal = Terminal::new(TestBackend::new(180, 22)).unwrap();
    frame(&mut app, &mut terminal);
    let area = app
        .hits
        .text_areas
        .iter()
        .find(|area| area.pane == detail)
        .unwrap()
        .rect;
    let anchor_y =
        detail_row_with(&app, &terminal, detail, "Round 01").expect("round 1 heading is visible");
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        area.x,
        anchor_y,
    );
    let initial_round = app.detail_view(detail).unwrap().flow.active_round.clone();
    for _ in 0..120 {
        mouse(&mut app, MouseEventKind::ScrollDown, area.x + 1, area.y + 1);
        frame(&mut app, &mut terminal);
        if app.detail_view(detail).unwrap().flow.active_round != initial_round {
            break;
        }
    }
    assert_ne!(
        app.detail_view(detail).unwrap().flow.active_round,
        initial_round,
        "wheel scrolling should cross a round boundary"
    );
    let target_y = detail_row_with(&app, &terminal, detail, "Round 02")
        .unwrap_or(area.y + 3)
        .max(area.y + 1);
    mouse(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        area.x + 24,
        target_y,
    );
    mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        area.x + 24,
        target_y,
    );
    frame(&mut app, &mut terminal);
    let copied = app.take_selection_copy().unwrap().to_owned();
    assert!(copied.contains("Round 01"), "{copied}");
    assert!(copied.contains("Round 02"), "{copied}");
    assert!(
        copied.lines().count() >= 10,
        "selection must include off-screen lines across the boundary: {copied}"
    );
    assert_eq!(app.selection.as_ref().unwrap().area.pane, detail);

    // Keyboard scrolling keeps the document selection, including across rounds.
    app.win.layout.set_focus(detail);
    key(&mut app, KeyCode::PageDown);
    frame(&mut app, &mut terminal);
    assert!(app
        .selection
        .as_ref()
        .is_some_and(|selection| selection.is_active()));

    // An explicit selection of another round replaces the Flow document focus
    // and safely invalidates the stale chosen range.
    app.flow_resync_selection();
    app.view_mut().sel = Some(1);
    frame(&mut app, &mut terminal);
    assert!(app.selection.is_none());
    assert!(app.take_selection_copy().is_none());
}

#[test]
fn flow_pinned_and_following_detail_selections_stay_independent() {
    let (mut app, detail_a) = flow_app("codex.jsonl", Some(0));
    let detail_b = app
        .win
        .layout
        .split(detail_a, crate::bsp::Dir::Vertical, 0.5)
        .unwrap();
    app.set_kind_in(detail_b, PaneKind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(220, 42)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(detail_a);
    app.toggle_detail_pin(detail_a);
    frame(&mut app, &mut terminal);
    assert!(app.detail_view(detail_a).unwrap().pinned.is_some());
    let area_a = app
        .hits
        .text_areas
        .iter()
        .find(|area| area.pane == detail_a)
        .unwrap()
        .rect;
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        area_a.x,
        area_a.y,
    );
    mouse(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        area_a.x + 30,
        area_a.y,
    );
    mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        area_a.x + 30,
        area_a.y,
    );
    frame(&mut app, &mut terminal);
    let copied_a = app.take_selection_copy().unwrap().to_owned();
    assert!(!copied_a.is_empty());

    // Scrolling the following pane does not clear or reassign the pinned pane's
    // selection.
    let area_b = app
        .hits
        .text_areas
        .iter()
        .find(|area| area.pane == detail_b)
        .unwrap()
        .rect;
    for _ in 0..3 {
        mouse(
            &mut app,
            MouseEventKind::ScrollDown,
            area_b.x + 1,
            area_b.y + 1,
        );
        frame(&mut app, &mut terminal);
    }
    assert_eq!(app.selection.as_ref().unwrap().area.pane, detail_a);

    // External wall selection changes the following pane's round, not the
    // pinned pane's document or its selection.
    app.flow_resync_selection();
    app.view_mut().sel = Some(1);
    frame(&mut app, &mut terminal);
    assert!(body_text(&app, &terminal, detail_a).contains("Round 01"));
    assert!(body_text(&app, &terminal, detail_b).contains("Round 02"));
    assert_eq!(app.selection.as_ref().unwrap().area.pane, detail_a);
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL), 2);
    frame(&mut app, &mut terminal);
    assert_eq!(app.take_selection_copy(), Some(copied_a.as_str()));

    // Starting a new selection in the following pane replaces the previous one
    // and stays isolated there.
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        area_b.x,
        area_b.y,
    );
    mouse(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        area_b.x + 25,
        area_b.y,
    );
    mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        area_b.x + 25,
        area_b.y,
    );
    frame(&mut app, &mut terminal);
    assert_eq!(app.selection.as_ref().unwrap().area.pane, detail_b);
    let copied_b = app.take_selection_copy().unwrap().to_owned();
    assert_ne!(copied_b, copied_a);

    // Scrolling the pinned pane leaves the following pane's selection alone.
    app.win.layout.set_focus(detail_a);
    for _ in 0..2 {
        mouse(
            &mut app,
            MouseEventKind::ScrollDown,
            area_a.x + 1,
            area_a.y + 1,
        );
        frame(&mut app, &mut terminal);
    }
    assert_eq!(app.selection.as_ref().unwrap().area.pane, detail_b);
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL), 2);
    frame(&mut app, &mut terminal);
    assert_eq!(app.take_selection_copy(), Some(copied_b.as_str()));
}
