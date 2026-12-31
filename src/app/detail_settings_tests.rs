use super::test_support::*;
use super::workspace::{Lifecycle, LiveBinding};
use super::*;
use crate::detail_settings::{DetailSettingAction, SectionKind, SectionState};
use pane::Kind as PaneKind;
use ratatui::{backend::TestBackend, Terminal};
use std::path::Path;

fn detail_pane(app: &mut App) -> crate::bsp::PaneId {
    let wall = app.win.layout.focus();
    let detail = app
        .win
        .layout
        .split(wall, crate::bsp::Dir::Horizontal, 0.62)
        .unwrap();
    app.set_kind_in(detail, PaneKind::Detail);
    detail
}

fn frame_rows(app: &mut App, width: u16, height: u16) -> (Terminal<TestBackend>, Vec<String>) {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
    let rows = terminal
        .backend()
        .buffer()
        .content
        .chunks(width as usize)
        .map(|row| {
            row.iter()
                .map(|c| c.symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect();
    (terminal, rows)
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
fn compact_round_header_layout_settings_missing_and_partial_values() {
    let session = crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let mut app = App::from_session(session);
    let detail = detail_pane(&mut app);
    app.view_mut().sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(160, 30)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    for line in [
        "#1 Turn 01 · Round 01 · ≈7.164 s",
        "21065 input · 12928 cached input · 121 output",
    ] {
        assert!(screen.contains(line), "{screen}");
    }
    assert_eq!(screen.matches("Turn 01 · Round 01").count(), 1, "{screen}");
    for removed in [
        "Model inference",
        "Response recorded",
        "Duration ·",
        "Tokens ·",
        "j/k scroll",
        "Metadata [",
        "Observed ·",
        "Session · 1/",
    ] {
        assert!(!screen.contains(removed), "{removed} leaked in {screen}");
    }

    app.detail_settings.summary_identity = false;
    app.detail_settings.summary_duration = false;
    app.detail_settings.summary_tokens = false;
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(!screen.contains("Turn 01 · Round 01"), "{screen}");
    assert!(!screen.contains("≈7.164"), "{screen}");
    assert!(!screen.contains("21065 input"), "{screen}");

    app.detail_settings.summary_identity = true;
    app.detail_settings.summary_duration = true;
    app.detail_settings.summary_tokens = true;
    app.detail_settings.summary_response_status = true;
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Response recorded"), "{screen}");

    use crate::session::Ingestor;
    use serde_json::json;
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"question"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"answer"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"output_tokens":7}}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r2","usage":{"input_tokens":9,"output_tokens":1}}}),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let mut app = App::from_session(reader.finish());
    let detail = detail_pane(&mut app);
    app.view_mut().sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(240, 24)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(
        screen.contains("#1 Turn 01 · Round 01 · Unavailable"),
        "{screen}"
    );
    assert!(screen.contains("7 output · partial"), "{screen}");
    assert!(!screen.contains("0 input"), "{screen}");
    app.view_mut().sel = Some(1);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(
        screen.contains("#2 Turn 01 · Round 02 · Unavailable · Response unavailable"),
        "{screen}"
    );
    assert!(screen.contains("9 input · 1 output · partial"), "{screen}");
    assert!(screen.contains("Response content unavailable"), "{screen}");
}

#[test]
fn command_execution_information_settings_are_independent() {
    use crate::session::Ingestor;
    use serde_json::json;
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in [
        json!({"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"x","status":"completed","input":"nonliteral expression"}}),
        json!({"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"x","output":"native output"}}),
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:04.000Z","payload":{"type":"item_completed","started_at_ms":1767225602050_u64,"completed_at_ms":1767225602250_u64,"item":{"id":"native-ui","type":"CommandExecution","command":["pwsh","-Command","echo recovered ui"],"cwd":"C:/repo","source":"unified_exec","status":"failed","exit_code":1,"aggregated_output":"native ui output","durationMs":200,"parent_call_id":"x","process_id":7001}}}),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let mut app = App::from_session(reader.finish());
    let detail = detail_pane(&mut app);
    app.view_mut().sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(160, 40)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(
        screen.contains("Outcome · Exit 1 · Failed · 200 ms"),
        "{screen}"
    );
    assert!(screen.contains("Process · 7001"), "{screen}");

    app.detail_settings.execution_exit_code = false;
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Outcome · Failed · 200 ms"), "{screen}");
    assert!(!screen.contains("Exit 1"), "{screen}");

    app.detail_settings.execution_status = false;
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Outcome · 200 ms"), "{screen}");
    assert!(!screen.contains("Outcome · Failed"), "{screen}");

    app.detail_settings.execution_duration = false;
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(!screen.contains("Outcome ·"), "{screen}");

    app.detail_settings.execution_native_process = false;
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(!screen.contains("Process · 7001"), "{screen}");
}

#[test]
fn session_bottom_bar_uses_recorded_start_and_duration_without_fabrication() {
    let session = crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let mut app = App::from_session(session);
    let (_terminal, rows) = frame_rows(&mut app, 160, 24);
    let bottom = rows.last().unwrap();
    let span = app.snapshot().unwrap().recorded_span().unwrap();
    let start = crate::session::recorded_start_label(span.start);
    let duration = crate::session::recorded_duration_label(span).unwrap();
    assert!(bottom.contains(&start), "{bottom}");
    assert!(bottom.contains(&duration), "{bottom}");
    for removed in ["1/42", "read only", "diagnostics", "Round", "(copy path)"] {
        assert!(!bottom.contains(removed), "{removed} in {bottom}");
    }

    let missing = crate::session::Session {
        source: "codex:missing-timestamps".into(),
        session_id: Some("missing-id".into()),
        ..Default::default()
    };
    let mut app = App::from_session(missing);
    let (_terminal, rows) = frame_rows(&mut app, 120, 24);
    let bottom = rows.last().unwrap();
    assert!(!bottom.contains(" min"), "{bottom}");
    assert!(!bottom.contains("00/"), "{bottom}");

    use crate::session::Ingestor;
    use serde_json::json;
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    reader.push(
        format!(
            "{}\n",
            json!({"type":"session_meta","timestamp":"2026-01-01T00:00:00.000Z","payload":{"id":"one","session_id":"one"}})
        )
        .as_bytes(),
    );
    let mut one = App::from_session(reader.finish());
    let (_terminal, rows) = frame_rows(&mut one, 120, 24);
    let bottom = rows.last().unwrap();
    assert!(!bottom.contains(" min"), "{bottom}");
}

#[test]
fn session_identifier_copies_recording_path_for_adapters_live_and_no_path() {
    use crate::app::SessionSource;
    let codex = std::fs::canonicalize("tests/fixtures/codex.jsonl").unwrap();
    let gev = std::fs::canonicalize("tests/fixtures/gev/need/events.jsonl").unwrap();

    for (adapter, path) in [("codex", codex.clone()), ("gev", gev.clone())] {
        let session = crate::session::import(adapter, &path).unwrap();
        let mut app = App::from_session(session);
        let mut terminal = Terminal::new(TestBackend::new(160, 24)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        assert_eq!(app.hits.session_path_buttons.len(), 1);
        let rect = app.hits.session_path_buttons[0].1;
        let row: String = (0..160)
            .map(|x| terminal.backend().buffer()[(x, 23)].symbol())
            .collect();
        assert!(!row.contains("(copy path)"), "{row}");
        click(&mut app, rect);
        assert_eq!(
            app.take_clipboard_copy().as_deref(),
            Some(path.to_string_lossy().as_ref())
        );
        assert!(app
            .feedback
            .as_deref()
            .is_some_and(|text| text.contains("Copied recording path")));
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        assert!(app.hits.session_path_buttons.is_empty());
    }

    let mut recorded = App::load_recording("codex", &codex).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(160, 24)).unwrap();
    terminal
        .draw(|f| crate::ui::draw(f, &mut recorded))
        .unwrap();
    assert_eq!(recorded.hits.session_path_buttons.len(), 1);
    let rect = recorded.hits.session_path_buttons[0].1;
    click(&mut recorded, rect);
    assert_eq!(
        recorded.take_clipboard_copy().as_deref(),
        Some(codex.to_string_lossy().as_ref())
    );

    let snapshot = crate::session::import("codex", &codex).unwrap();
    let mut binding = LiveBinding::waiting(ShellId(7), "codex");
    binding.state = Lifecycle::Following;
    binding.path = Some(codex.clone());
    binding.installed = Some(snapshot);
    let mut app = App::new();
    let live = app.ws.insert_synthetic(SessionSource::Live(binding));
    let view = app.view().id();
    assert!(app.bind_session_view(view, live));
    let mut terminal = Terminal::new(TestBackend::new(160, 24)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    assert_eq!(app.hits.session_path_buttons.len(), 1);
    let rect = app.hits.session_path_buttons[0].1;
    click(&mut app, rect);
    assert_eq!(
        app.take_clipboard_copy().as_deref(),
        Some(codex.to_string_lossy().as_ref())
    );

    let no_path = crate::session::Session {
        source: "memory".into(),
        session_id: Some("plain-session".into()),
        ..Default::default()
    };
    let mut app = App::from_session(no_path);
    let mut terminal = Terminal::new(TestBackend::new(160, 24)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    assert!(app.hits.session_path_buttons.is_empty());
    let row: String = (0..160)
        .map(|x| terminal.backend().buffer()[(x, 23)].symbol())
        .collect();
    let short = crate::session::short_session_id("plain-session");
    assert!(row.contains(&short), "{row}");
    assert!(!row.contains("(copy path)"), "{row}");

    // Truncated/visible identifier hit rects always cover exactly the drawn
    // clickable identifier, and hidden states expose no misleading target.
    let mut long = crate::session::import("codex", &codex).unwrap();
    long.session_id = Some("0123456789abcdef".into());
    long.thread_id = Some("0123456789abcdef".into());
    let mut app = App::from_session(long);
    for width in [160, 120, 100, 80, 60, 40] {
        let mut terminal = Terminal::new(TestBackend::new(width, 24)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let row: String = (0..width)
            .map(|x| terminal.backend().buffer()[(x, 23)].symbol())
            .collect();
        let visible = row.contains("…89abcdef");
        assert_eq!(
            !app.hits.session_path_buttons.is_empty(),
            visible,
            "{width}: {row}"
        );
        for &(session, rect) in &app.hits.session_path_buttons {
            assert_eq!(session, app.inspected_record().unwrap().id());
            assert!(rect.y == 23 && rect.width > 0 && rect.right() <= width);
            let shown: String = (rect.x..rect.right())
                .map(|x| terminal.backend().buffer()[(x, 23)].symbol())
                .collect();
            assert_eq!(shown, "…89abcdef");
        }
    }
}

#[test]
fn detail_settings_popup_keyboard_mouse_persistence_reset_and_sections() {
    let session = crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let mut app = App::from_session(session);
    let detail = detail_pane(&mut app);
    app.view_mut().sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(140, 34)).unwrap();
    frame(&mut app, &mut terminal);
    let gear = app
        .hits
        .detail_settings_buttons
        .iter()
        .find(|(pane, _)| *pane == detail)
        .expect("Detail settings button")
        .1;
    click(&mut app, gear);
    assert_eq!(
        app.detail_settings_menu.as_ref().map(|menu| menu.pane),
        Some(detail)
    );
    frame(&mut app, &mut terminal);
    let popup_text = terminal.backend().to_string();
    for token in [
        "Detail settings",
        "Summary",
        "Turn/round identity",
        "Duration",
        "Token usage",
        "Response status",
        "Sections",
        "User Input",
        "Native expressions",
        "Previous Context",
        "Metadata",
        "Instructions · developer",
        "Poll · Write stdin",
        "Command execution",
        "Tool result status",
        "Execution status",
        "Exit code",
        "Yielded session",
        "Native process identity",
        "Reset defaults",
        "View original evidence",
        "Copy metadata",
        "Hide",
        "Fold",
        "Open",
    ] {
        assert!(popup_text.contains(token), "missing {token}: {popup_text}");
    }
    let popup = app.hits.detail_settings_popup.unwrap();
    assert!(popup.right() <= 140 && popup.bottom() <= 34);

    // Direct mouse state cells set each semantic state.
    click_action(
        &mut app,
        DetailSettingAction::SetSection(SectionKind::UserInput, SectionState::Hide),
    );
    key(&mut app, KeyCode::Esc);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(!screen.contains("example 8"), "{screen}");
    assert_eq!(
        app.detail_settings.explicit_state(SectionKind::UserInput),
        Some(SectionState::Hide)
    );
    click(&mut app, gear);
    frame(&mut app, &mut terminal);
    click_action(
        &mut app,
        DetailSettingAction::SetSection(SectionKind::UserInput, SectionState::Fold),
    );
    key(&mut app, KeyCode::Esc);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("▸ \u{f007} User"), "{screen}");
    assert!(!screen.contains("example 8"), "{screen}");
    click(&mut app, gear);
    frame(&mut app, &mut terminal);
    click_action(
        &mut app,
        DetailSettingAction::SetSection(SectionKind::UserInput, SectionState::Open),
    );
    key(&mut app, KeyCode::Esc);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(
        screen.contains("▾ \u{f007} User") && screen.contains("example 8"),
        "{screen}"
    );
    let prefs = app.appearance_preferences();
    assert!(prefs.contains("detail.section.user_input=Open"), "{prefs}");

    // Manual disclosure is temporary and never rewrites persisted defaults.
    let user_header = app
        .hits
        .detail_section_buttons
        .iter()
        .find(|(pane, _, key)| *pane == detail && key.starts_with("User\u{1f}"))
        .map(|(_, rect, _)| *rect)
        .unwrap();
    click(&mut app, user_header);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(
        screen.contains("▸ \u{f007} User") && !screen.contains("example 8"),
        "{screen}"
    );
    assert_eq!(app.appearance_preferences(), prefs);
    assert_eq!(
        app.detail_settings.explicit_state(SectionKind::UserInput),
        Some(SectionState::Open)
    );
    app.view_mut().sel = Some(1);
    frame(&mut app, &mut terminal);
    app.view_mut().sel = Some(0);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(
        screen.contains("▾ \u{f007} User") && screen.contains("example 8"),
        "{screen}"
    );

    // Keyboard navigation toggles settings and persists across launches.
    key(&mut app, KeyCode::Esc);
    assert!(app.detail_settings_menu.is_none());
    let gear = app
        .hits
        .detail_settings_buttons
        .iter()
        .find(|(pane, _)| *pane == detail)
        .unwrap()
        .1;
    click(&mut app, gear);
    frame(&mut app, &mut terminal);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    assert!(!app.detail_settings.summary_duration);
    let prefs = app.appearance_preferences();
    assert!(prefs.contains("detail.duration=false"), "{prefs}");
    key(&mut app, KeyCode::Esc);

    let mut restored = App::from_session(
        crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap(),
    );
    restored.restore_appearance(&prefs);
    assert_eq!(restored.detail_settings, app.detail_settings);

    // Existing configurations without Detail keys load sensible defaults.
    let mut legacy = App::from_session(crate::session::Session::default());
    legacy.restore_appearance("theme=Ocean\n");
    assert_eq!(legacy.theme.label(), "Ocean");
    assert_eq!(legacy.detail_settings, DetailSettings::default());

    // Reset defaults from the popup restores all defaults.
    click(&mut app, gear);
    frame(&mut app, &mut terminal);
    click_action(&mut app, DetailSettingAction::ResetDefaults);
    assert_eq!(app.detail_settings, DetailSettings::default());
    let prefs = app.appearance_preferences();
    assert!(!prefs.contains("detail.section."), "{prefs}");

    // Narrow supported terminal keeps the popup inside the screen.
    let mut narrow = App::from_session(
        crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap(),
    );
    narrow.detail_settings_menu = Some(DetailSettingsMenu {
        pane: narrow.win.layout.focus(),
        selected: 0,
        scroll: 0,
    });
    let mut terminal = Terminal::new(TestBackend::new(40, 12)).unwrap();
    frame(&mut narrow, &mut terminal);
    let popup = narrow.hits.detail_settings_popup.unwrap();
    assert!(popup.right() <= 40 && popup.bottom() <= 12, "{popup:?}");
    assert!(!narrow.hits.detail_settings_rows.is_empty());
}

#[test]
fn metadata_configurable_disclosure_and_explicit_evidence_copy() {
    let session = crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let mut app = App::from_session(session);
    let detail = detail_pane(&mut app);
    app.view_mut().sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(160, 36)).unwrap();
    app.win.layout.set_focus(detail);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(!screen.contains("Metadata"), "{screen}");
    assert!(app.hits.metadata_buttons.is_empty());
    assert!(!app
        .detail_copy_markdown(detail)
        .unwrap()
        .contains("Activity ID"));

    // Explicit keyboard route works while ordinary Metadata is hidden.
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(
        screen.contains("Metadata") && screen.contains("Response ID"),
        "{screen}"
    );
    assert!(app
        .detail_copy_markdown(detail)
        .unwrap()
        .contains("- Activity ID:"));
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    assert!(!body_text(&app, &terminal, detail).contains("Metadata"));

    // Popup actions preserve evidence and metadata copy with Metadata hidden.
    let gear = app
        .hits
        .detail_settings_buttons
        .iter()
        .find(|(pane, _)| *pane == detail)
        .unwrap()
        .1;
    click(&mut app, gear);
    frame(&mut app, &mut terminal);
    click_action(&mut app, DetailSettingAction::CopyMetadata);
    let metadata = app.take_markdown_copy().unwrap();
    assert!(metadata.contains("- Activity ID:"), "{metadata}");
    assert!(app
        .feedback
        .as_deref()
        .is_some_and(|text| text.contains("Copied metadata")));
    frame(&mut app, &mut terminal);
    assert!(!body_text(&app, &terminal, detail).contains("Metadata"));

    click(&mut app, gear);
    frame(&mut app, &mut terminal);
    click_action(&mut app, DetailSettingAction::OriginalEvidence);
    frame(&mut app, &mut terminal);
    assert!(app.detail_view(detail).unwrap().viewport.metadata);
    assert!(body_text(&app, &terminal, detail).contains("Metadata"));
    key(&mut app, KeyCode::Enter);

    // Metadata Fold/Open participate in the section disclosure system.
    app.detail_settings
        .set_section(SectionKind::Metadata, SectionState::Fold);
    app.set_detail_scroll(detail, u16::MAX);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("▸ Metadata"), "{screen}");
    assert!(!app
        .detail_copy_markdown(detail)
        .unwrap()
        .contains("- Activity ID:"));
    let metadata_header = app
        .hits
        .detail_section_buttons
        .iter()
        .find(|(pane, _, key)| *pane == detail && key == App::METADATA_SECTION_KEY)
        .map(|(_, rect, _)| *rect)
        .expect("Metadata header hit rect");
    click(&mut app, metadata_header);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("▾ Metadata"), "{screen}");
    assert!(app
        .detail_copy_markdown(detail)
        .unwrap()
        .contains("- Activity ID:"));
    assert_eq!(
        app.detail_settings.state(SectionKind::Metadata),
        SectionState::Fold
    );
    assert!(app
        .appearance_preferences()
        .contains("detail.section.metadata=Fold"));

    app.detail_settings
        .set_section(SectionKind::Metadata, SectionState::Open);
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.detail_settings.state(SectionKind::Metadata),
        SectionState::Open
    );
    assert!(app.metadata_section_expanded(detail));
    assert!(app
        .detail_copy_markdown(detail)
        .unwrap()
        .contains("- Activity ID:"));
}

#[test]
fn retained_history_settings_do_not_expand_ordinary_round_contract() {
    use crate::session::Ingestor;
    use serde_json::json;
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in [
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"first question"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"first answer"}}),
        json!({"type":"token_usage_record","payload":{"response_id":"r1","usage":{"input_tokens":4,"output_tokens":2}}}),
        json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"message","role":"user","content":"second question"}}),
        json!({"type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":3},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r2","content":"second answer"}}),
        json!({"type":"token_usage_record","payload":{"response_id":"r2","usage":{"input_tokens":8,"output_tokens":3}}}),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let mut app = App::from_session(reader.finish());
    let detail = detail_pane(&mut app);
    app.view_mut().sel = Some(1);
    app.detail_settings
        .set_section(SectionKind::PreviousContext, SectionState::Open);
    let mut terminal = Terminal::new(TestBackend::new(160, 32)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("second answer"), "{screen}");
    for excluded in ["Previous Context", "first question", "first answer"] {
        assert!(!screen.contains(excluded), "{excluded} in {screen}");
    }
    let copy = app.detail_copy_markdown(detail).unwrap();
    for excluded in ["Previous Context", "first question", "first answer"] {
        assert!(!copy.contains(excluded), "{excluded} in {copy}");
    }
}

#[test]
fn nested_poll_and_instruction_sections_are_independent() {
    use crate::session::Ingestor;
    use serde_json::json;
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"poll"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2},"payload":{"type":"custom_tool_call","turn_id":"t1","name":"exec","call_id":"p1","input":"text(await tools.write_stdin({session_id:42,chars:\"\"}));"}}),
        json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"custom_tool_call_output","turn_id":"t1","call_id":"p1","output":"poll output"}}),
        json!({"type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":3},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"polled"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let mut app = App::from_session(reader.finish());
    let detail = detail_pane(&mut app);
    app.view_mut().sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(180, 70)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Execution · exec"), "{screen}");
    assert!(screen.contains("Poll · Write stdin"), "{screen}");

    app.detail_settings
        .set_section(SectionKind::PollWriteStdin, SectionState::Hide);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(!screen.contains("Poll · Write stdin"), "{screen}");
    assert!(!screen.contains("Poll status"), "{screen}");
    assert!(screen.contains("Execution · exec"), "{screen}");

    app.detail_settings
        .set_section(SectionKind::Execution, SectionState::Hide);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(!screen.contains("Execution · exec"), "{screen}");
    assert!(!screen.contains("Poll"), "{screen}");
}

#[test]
fn instructions_developer_section_setting_is_independent() {
    use crate::session::Ingestor;
    use serde_json::json;
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"developer","content":"INITIAL-ROUTINE-INSTRUCTIONS"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2},"payload":{"type":"message","role":"user","content":"question"}}),
        json!({"type":"response_item","metadata":{"history_sequence":3,"sampled_through_sequence":2},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"answer one"}}),
        json!({"type":"token_usage_record","payload":{"response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
        json!({"type":"response_item","metadata":{"history_sequence":4},"payload":{"type":"message","role":"developer","content":"NEW-HARNESS-INPUT"}}),
        json!({"type":"response_item","metadata":{"history_sequence":5,"sampled_through_sequence":4},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r2","content":"answer two"}}),
        json!({"type":"token_usage_record","payload":{"response_id":"r2","usage":{"input_tokens":11,"output_tokens":3}}}),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let session = reader.finish();
    let round2 = session
        .access()
        .rounds()
        .find(|round| round.number() == 2)
        .expect("round 2")
        .id()
        .to_owned();
    let mut app = App::from_session(session);
    let detail = detail_pane(&mut app);
    let slot = app
        .wall_ids()
        .iter()
        .position(|id| id == &round2)
        .expect("round 2 wall slot");
    app.view_mut().sel = Some(slot);
    let mut terminal = Terminal::new(TestBackend::new(180, 70)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Instructions · developer"), "{screen}");
    assert!(screen.contains("answer two"), "{screen}");

    app.detail_settings
        .set_section(SectionKind::InstructionsDeveloper, SectionState::Open);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("NEW-HARNESS-INPUT"), "{screen}");
    assert!(screen.contains("answer two"), "{screen}");

    app.detail_settings
        .set_section(SectionKind::InstructionsDeveloper, SectionState::Hide);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(!screen.contains("Instructions · developer"), "{screen}");
    assert!(!screen.contains("NEW-HARNESS-INPUT"), "{screen}");
    assert!(screen.contains("answer two"), "{screen}");
}

#[test]
fn tool_result_status_is_independent_from_tool_invocation_and_payload() {
    use crate::session::Ingestor;
    use serde_json::json;
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"apply patch"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2},"payload":{"type":"custom_tool_call","turn_id":"t1","name":"apply_patch","call_id":"p1","input":"*** Begin Patch\n*** Update File: src/a.rs\n+hello\n*** End Patch"}}),
        json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"custom_tool_call_output","turn_id":"t1","call_id":"p1","output":"Success. Updated src/a.rs"}}),
        json!({"type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":3},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"patched"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let mut app = App::from_session(reader.finish());
    let detail = detail_pane(&mut app);
    app.view_mut().sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(180, 70)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Tool · apply_patch"), "{screen}");
    assert!(screen.contains("*** Begin Patch"), "{screen}");
    assert!(screen.contains("Result · recorded"), "{screen}");

    app.detail_settings.tool_result_status = false;
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Tool · apply_patch"), "{screen}");
    assert!(screen.contains("*** Begin Patch"), "{screen}");
    assert!(!screen.contains("Result · recorded"), "{screen}");
    let prefs = app.appearance_preferences();
    assert!(prefs.contains("detail.tool_result_status=false"), "{prefs}");
    app.detail_settings.reset();
    assert!(app.detail_settings.tool_result_status);
}

#[test]
fn progress_sections_are_numbered_in_session_order_and_stable_under_settings() {
    use crate::session::document::{self, BlockKind};
    let session = crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let access = session.access();
    let rounds: Vec<_> = access.rounds().collect();
    let mut numbers = Vec::new();
    for round in &rounds {
        let document = document::round(&session, round);
        for block in &document.blocks {
            if block.section_kind != Some(SectionKind::Progress) {
                continue;
            }
            if let BlockKind::Section(title) = &block.kind {
                assert!(title.starts_with("Progress "), "{title}");
                let number = title
                    .strip_prefix("Progress ")
                    .and_then(|value| value.parse::<usize>().ok())
                    .unwrap_or_else(|| panic!("unnumbered progress section {title}"));
                numbers.push((round.number(), number, title.clone()));
            }
        }
    }
    assert!(numbers.len() >= 2, "{numbers:?}");
    for (index, (_, number, title)) in numbers.iter().enumerate() {
        assert_eq!(*number, index + 1, "{numbers:?}");
        assert_eq!(title, &format!("Progress {}", index + 1));
    }

    let (round_number, ordinal, title) = numbers[0].clone();
    let round = rounds
        .iter()
        .find(|round| round.number() == round_number)
        .expect("round with progress");
    let mut settings = DetailSettings::default();
    settings.set_section(SectionKind::Progress, SectionState::Fold);
    let mut document = document::round(&session, round);
    document.apply_detail_settings(&settings, &std::collections::BTreeMap::new());
    assert!(document.blocks.iter().any(|block| {
        matches!(&block.kind, BlockKind::Section(found) if found == &title) && block.collapsed
    }));

    settings.set_section(SectionKind::Progress, SectionState::Hide);
    let mut document = document::round(&session, round);
    document.apply_detail_settings(&settings, &std::collections::BTreeMap::new());
    assert!(!document.blocks.iter().any(|block| {
        matches!(&block.kind, BlockKind::Section(found) if found.contains("Progress"))
    }));

    settings.set_section(SectionKind::Progress, SectionState::Open);
    let mut document = document::round(&session, round);
    document.apply_detail_settings(&settings, &std::collections::BTreeMap::new());
    assert!(document.blocks.iter().any(|block| {
        matches!(&block.kind, BlockKind::Section(found) if found == &title) && !block.collapsed
    }));
    assert_eq!(ordinal, 1);
}

fn progress_numbers(session: &crate::session::Session) -> Vec<usize> {
    use crate::session::document::{self, BlockKind};
    let access = session.access();
    let rounds: Vec<_> = access.rounds().collect();
    let mut numbers = Vec::new();
    for round in &rounds {
        let document = document::round(session, round);
        for block in &document.blocks {
            if block.section_kind != Some(SectionKind::Progress) {
                continue;
            }
            let BlockKind::Section(title) = &block.kind else {
                continue;
            };
            let number = title
                .strip_prefix("Progress ")
                .and_then(|value| value.parse::<usize>().ok())
                .unwrap_or_else(|| panic!("unnumbered progress section {title}"));
            numbers.push(number);
        }
    }
    numbers
}

#[test]
fn progress_numbering_stays_stable_across_playback_and_live_growth() {
    let path = Path::new("tests/fixtures/codex.jsonl");
    let full = crate::session::import("codex", path).unwrap();
    let full_numbers = progress_numbers(&full);
    assert!(full_numbers.len() >= 2, "{full_numbers:?}");
    assert_eq!(
        full_numbers,
        (1..=full_numbers.len()).collect::<Vec<_>>(),
        "{full_numbers:?}"
    );

    // Playback exposes a prefix of the recording; numbering must match the
    // session-wide order and extend as later records are revealed.
    let (mut playback, loaded) = crate::session::playback::Playback::load("codex", path).unwrap();
    assert_eq!(progress_numbers(&loaded), full_numbers);
    let mut finalized = None;
    playback.seek(std::time::Duration::from_secs(40), &mut finalized);
    let prefix = playback.open().expect("mid-recording snapshot");
    let prefix_numbers = progress_numbers(prefix);
    assert!(
        !prefix_numbers.is_empty(),
        "expected progress before seek point"
    );
    assert!(prefix_numbers.len() < full_numbers.len());
    assert_eq!(prefix_numbers, full_numbers[..prefix_numbers.len()]);
    playback.seek(std::time::Duration::MAX, &mut finalized);
    let complete = finalized.as_ref().or_else(|| playback.open()).unwrap();
    assert_eq!(progress_numbers(complete), full_numbers);

    // Live growth appends records incrementally; existing progress numbers
    // must remain a stable prefix of the later snapshot's numbering.
    let mut reader = crate::session::Ingestor::new("codex", path).unwrap();
    let bytes = std::fs::read(path).unwrap();
    let mut live_prefix: Option<Vec<usize>> = None;
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        reader.push(line);
        let numbers = progress_numbers(reader.snapshot());
        if numbers.is_empty() {
            continue;
        }
        if let Some(previous) = &live_prefix {
            assert_eq!(
                numbers.get(..previous.len()),
                Some(previous.as_slice()),
                "live growth renumbered progress: {previous:?} -> {numbers:?}"
            );
        }
        live_prefix = Some(numbers);
    }
    let live_numbers = progress_numbers(&reader.finish());
    assert_eq!(live_numbers, full_numbers);
    let prefix = live_prefix.expect("progress appears before EOF");
    assert_eq!(prefix, full_numbers[..prefix.len()]);
}

#[test]
fn pin_and_settings_buttons_are_separated_with_disjoint_hit_regions() {
    let session = crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let mut app = App::from_session(session);
    let detail = detail_pane(&mut app);
    app.view_mut().sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(140, 30)).unwrap();
    frame(&mut app, &mut terminal);
    let pin = app
        .hits
        .detail_pin_buttons
        .iter()
        .find(|(pane, _)| *pane == detail)
        .expect("pin button")
        .1;
    let settings = app
        .hits
        .detail_settings_buttons
        .iter()
        .find(|(pane, _)| *pane == detail)
        .expect("settings button")
        .1;
    assert!(!pin.intersects(settings), "{pin:?} {settings:?}");
    assert!(settings.right() < pin.left(), "{settings:?} {pin:?}");
    assert_eq!(pin.y, settings.y);
    assert_eq!(pin.height, 1);
    assert_eq!(settings.height, 1);
}

#[test]
fn bottom_bar_removes_mode_and_glyph_indicator_but_keeps_text_emoji_switch() {
    let session = crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let mut app = App::from_session(session);
    let (_terminal, rows) = frame_rows(&mut app, 160, 24);
    let bottom = rows.last().unwrap();
    for removed in ["(copy path)", " text ", " emoji ", " · Round"] {
        assert!(!bottom.contains(removed), "{removed} in {bottom}");
    }
    assert!(
        bottom.contains("id1") && bottom.contains("Untitled"),
        "{bottom}"
    );

    app.handle_key(
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('e'),
            crossterm::event::KeyModifiers::NONE,
        ),
        24,
    );
    assert_eq!(app.glyphs, Glyphs::Emoji);
    let (_terminal, rows) = frame_rows(&mut app, 160, 24);
    let bottom = rows.last().unwrap();
    assert!(
        !bottom.contains(" text ") && !bottom.contains(" emoji "),
        "{bottom}"
    );
    assert!(!bottom.contains(" · Round"), "{bottom}");
}
