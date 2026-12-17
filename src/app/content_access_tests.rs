use super::test_support::*;
use super::workspace::{SessionSource, StaticSession};
use super::*;
use crate::session::semantic::{Content, Part};
use crate::session::{import, Session};
use ratatui::{backend::TestBackend, Terminal};
use std::path::Path;

fn load(adapter: &str, file: &str) -> Session {
    import(adapter, &Path::new("tests/fixtures").join(file)).unwrap()
}

#[test]
fn workspace_identity_exposes_summaries_and_content_without_views() {
    let mut ws = Workspace::new();
    let id = ws.insert_synthetic(SessionSource::Static(StaticSession {
        snapshot: load("gev", "gev/need/events.jsonl"),
    }));
    // A fresh workspace has no window or open views; the record still resolves.

    let summary = ws
        .session_summary(id)
        .expect("summary by workspace identity");
    assert_eq!(summary.id, id);
    assert_eq!(summary.harness, "gev");
    assert_eq!(summary.native_id.as_deref(), Some("18f087aff89d4344"));
    assert_eq!(summary.title, crate::session::SessionTitle::Unavailable);
    assert_eq!(
        summary.repository,
        crate::session::SessionRepository::Unavailable
    );
    assert_eq!(summary.lifecycle, "loaded");
    assert!(summary
        .recording
        .as_deref()
        .is_some_and(|path| path.ends_with(Path::new("tests/fixtures/gev/need/events.jsonl"))));

    let access = ws
        .session_access(id)
        .expect("content access by workspace identity");
    assert_eq!(access.info().activity_count, 3);
    assert_eq!(access.info().round_count, 2);
    let first_id = access.activity_ids().next().unwrap().to_owned();
    assert_eq!(access.activity(&first_id).unwrap().turn(), Some("1"));
    let markdown = access.markdown_execution();
    for activity_id in access.activity_ids() {
        assert!(markdown.contains(activity_id));
    }
    assert!(markdown.contains("fixture answer"));

    // Removing the identity makes both accesses unavailable, never falling back.
    assert!(ws.remove_session(id, Mode::Live));
    assert!(ws.session_summary(id).is_none());
    assert!(ws.session_access(id).is_none());
}
#[test]
fn session_access_is_independent_of_selection_mode_and_detail_state() {
    let session = load("codex", "codex.jsonl");
    let mut app = App::from_session(session);
    let id = app.current_session_id();
    let expected_ids: Vec<String> = app
        .snapshot()
        .unwrap()
        .access()
        .activity_ids()
        .map(str::to_owned)
        .collect();
    let before = app.ws.session_access(id).unwrap().markdown_execution();
    assert_eq!(expected_ids.len(), 169);

    // Change presentation state: selection, mode, active Detail and Live follow.
    app.view_mut().sel = Some(37);
    app.view_mut().in_context = true;
    app.view_mut().follow = false;
    app.set_kind(pane::Kind::Detail);
    let pane = app.win.layout.focus();
    app.toggle_live(pane);
    let detail = app.detail_view(pane).expect("Detail tab state");
    assert!(detail.live);

    let during = app.ws.session_access(id).unwrap().markdown_execution();
    assert_eq!(before, during);
    for activity_id in &expected_ids {
        assert!(during.contains(activity_id));
    }
}

#[test]
fn access_and_markdown_agree_with_existing_detail_information() {
    for (adapter, file) in [("codex", "codex.jsonl"), ("gev", "gev/need/events.jsonl")] {
        let s = load(adapter, file);
        let access = s.access();
        for activity in access.activities() {
            let original = s.resolve(activity.id()).unwrap();
            let canonical = s.semantic_activity(activity.id()).unwrap();
            let via_access = activity.semantic();
            assert_eq!(
                serde_json::to_value(&canonical).unwrap(),
                serde_json::to_value(&via_access).unwrap(),
                "{}",
                activity.id()
            );
            assert_eq!(via_access.id, activity.id());
            assert_eq!(via_access.label, canonical.label);
            assert_eq!(via_access.status, canonical.status);
            assert_eq!(
                via_access.timing.first_observed,
                canonical.timing.first_observed
            );
            assert_eq!(
                via_access.timing.last_observed,
                canonical.timing.last_observed
            );
            assert_eq!(via_access.duration(), canonical.duration());

            let markdown = access.markdown_activity(activity.id()).unwrap();
            let content_markdown = access.markdown_activity_content(activity.id()).unwrap();
            let metadata: Vec<String> = crate::execution::metadata(&s, original)
                .iter()
                .map(|line| line.to_string())
                .collect();
            let metadata_text = metadata.join("\n");
            assert!(metadata_text.contains(&format!("Activity ID {}", activity.id())));
            assert!(metadata_text.contains(&format!("Source {}", s.source)));
            assert!(markdown.contains(&format!("- Activity ID: `{}`", activity.id())));
            assert!(markdown.contains(&format!("- Source: `{}`", s.source)));
            for gap in &original.gaps {
                assert!(markdown.contains(&format!("Gap: {gap}")));
            }
            for occurrence in original
                .details
                .iter()
                .chain(original.round.iter().flat_map(|round| &round.outputs))
            {
                assert!(markdown.contains(&occurrence.role));
                assert!(markdown.contains(occurrence.evidence.as_str()));
                assert!(markdown.contains(&format!("line {}", occurrence.line)));
            }
            for record in &original.records {
                assert!(markdown.contains(&format!("Line {}", record.line)));
                assert!(markdown.contains(&record.event));
                assert!(metadata_text.contains(&record.event));
            }
            for link in &original.links {
                match link {
                    crate::session::Link::Parent { parent, .. }
                    | crate::session::Link::RequestedBy(parent) => {
                        assert!(markdown.contains(parent));
                        assert!(metadata_text.contains(parent));
                    }
                    crate::session::Link::UnresolvedThread(thread)
                    | crate::session::Link::ReplacesWindow(thread) => {
                        assert!(markdown.contains(thread));
                    }
                }
            }
            // Content visible through Detail is present in the serializer's output.
            match &canonical.content {
                Content::Message(message) => {
                    if let Some(parts) = &message.body.parts {
                        for part in parts {
                            if !part.is_empty() {
                                assert!(content_markdown.contains(part));
                            }
                        }
                    }
                }
                Content::Model(model) => {
                    for reasoning in &model.reasoning {
                        if let Some(parts) = &reasoning.parts {
                            for part in parts {
                                if !part.is_empty() {
                                    assert!(content_markdown.contains(part));
                                }
                            }
                        }
                    }
                    for output in &model.outputs {
                        if let Some(parts) = &output.body.parts {
                            for part in parts {
                                if !part.is_empty() {
                                    assert!(content_markdown.contains(part));
                                }
                            }
                        }
                    }
                }
                Content::Tool(tool) => {
                    for result in &tool.results {
                        if let Some(parts) = &result.parts {
                            for part in parts {
                                if let Part::Text(text) = part {
                                    if !text.is_empty() {
                                        assert!(content_markdown.contains(text.as_ref()));
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

#[test]
fn context_occurrence_access_matches_detail_input_metadata() {
    let s = load("gev", "gev/need/events.jsonl");
    let index = crate::context::Context::new(&s);
    let access = s.access();
    let palette = crate::appearance::Theme::default().palette();
    for round in access.rounds() {
        for occurrence in round.inputs() {
            let slot = index
                .slot(round.id(), None)
                .and_then(|dot| dot.checked_sub(round.round().inputs.len()))
                .map(|start| start + occurrence.index())
                .unwrap();
            let input = index.input(&s, slot).expect("context input");
            let view = s.semantic_input(input.model, input.item);
            let detail: Vec<String> =
                crate::execution::input_detail(&s, input, &view, &palette, false, None)
                    .iter()
                    .map(|line| line.to_string())
                    .collect();
            let detail = detail.join("\n");
            assert_eq!(occurrence.round_number(), input.number);
            assert_eq!(occurrence.index(), input.index);
            assert_eq!(occurrence.line(), input.item.line);
            assert_eq!(occurrence.role(), input.item.role);
            assert_eq!(occurrence.evidence(), input.item.evidence);
            assert_eq!(occurrence.content_id(), input.item.content_id.as_deref());
            assert_eq!(occurrence.origin(), input.origin);
            assert_eq!(occurrence.prior(), input.prior);
            assert!(detail.contains(&format!("Round {:02}", input.number)));
            assert!(detail.contains(&format!("input {}", input.index + 1)));
            let markdown = occurrence.markdown();
            assert!(markdown.contains(&format!("Round: {}", input.number)));
            assert!(markdown.contains(&format!("Position: {}", input.index + 1)));
            assert!(markdown.contains(&format!("Line: {}", input.item.line)));
            assert!(markdown.contains(input.item.evidence.as_str()));
            if let Some(id) = &input.item.content_id {
                assert!(markdown.contains(id));
            }
            if let Some(origin) = input.origin {
                assert!(markdown.contains(&format!("Origin: interval {:02}", origin + 1)));
            }
            if let Some(first) = input.prior {
                assert!(markdown.contains(&format!("also in round {first:02}")));
            }
        }
    }
}

#[test]
fn execution_detail_copy_copies_complete_selected_activity() {
    let s = load("codex", "codex.jsonl");
    let mut app = App::from_session(s);
    let mut terminal = Terminal::new(TestBackend::new(180, 30)).unwrap();
    let wall = app.win.layout.focus();
    let detail = app
        .win
        .layout
        .split(wall, crate::bsp::Dir::Horizontal, 0.6)
        .unwrap();
    app.set_kind_in(detail, pane::Kind::Detail);
    frame(&mut app, &mut terminal);
    let view = app.view_id(wall, None).unwrap();
    app.win.views.get_mut(view).sel = Some(42);
    frame(&mut app, &mut terminal);

    let target = app.slot_id(view, 42);
    let DetailId::Imported(activity_id) = target.id else {
        panic!("expected imported activity target");
    };
    let expected = app
        .ws
        .session_access(app.current_session_id())
        .unwrap()
        .markdown_activity(&activity_id)
        .unwrap();
    assert!(expected.contains(&format!("- Activity ID: `{activity_id}`")));
    let button = app
        .hits
        .detail_copy_buttons
        .iter()
        .find(|(pane, _)| *pane == detail)
        .expect("Detail Copy control")
        .1;
    click(&mut app, button);

    assert_eq!(app.take_markdown_copy().as_deref(), Some(expected.as_str()));
    assert_eq!(app.feedback.as_deref(), Some("Copied Markdown"));
    // The clipboard payload is consumed once, never copied repeatedly.
    assert!(app.take_markdown_copy().is_none());
}

#[test]
fn context_detail_copy_copies_the_selected_occurrence_or_round() {
    let s = load("gev", "gev/need/events.jsonl");
    let mut app = App::from_session(s);
    let pane = app.win.layout.focus();
    app.set_kind_in(pane, pane::Kind::Detail);
    app.view_mut().in_context = true;
    let mut terminal = Terminal::new(TestBackend::new(120, 26)).unwrap();

    let dot = app.context().rows[0].dot;
    app.view_mut().sel = Some(dot);
    frame(&mut app, &mut terminal);
    let target = app.detail_id(pane).expect("round dot target");
    let DetailId::Imported(round_id) = target.id else {
        panic!("expected round target");
    };
    let expected_round = app
        .ws
        .session_access(app.current_session_id())
        .unwrap()
        .markdown_context_round(&round_id)
        .unwrap();
    assert!(expected_round.contains("# Round 01"));
    let button = app.hits.detail_copy_buttons[0].1;
    click(&mut app, button);
    assert_eq!(
        app.take_markdown_copy().as_deref(),
        Some(expected_round.as_str())
    );

    let start = app
        .context()
        .rows
        .iter()
        .find(|row| row.start != row.dot)
        .expect("round with inputs")
        .start;
    app.view_mut().sel = Some(start);
    frame(&mut app, &mut terminal);
    let input = app.detail_input(pane).expect("selected context occurrence");
    let expected_occurrence = app
        .ws
        .session_access(app.current_session_id())
        .unwrap()
        .markdown_context_occurrence(
            &input.model.id,
            crate::session::ContextDirection::Input,
            input.index,
        )
        .unwrap();
    assert!(expected_occurrence.contains(&format!("- Round ID: `{}`", input.model.id)));
    assert!(expected_occurrence.contains("Content"));
    let button = app.hits.detail_copy_buttons[0].1;
    click(&mut app, button);
    assert_eq!(
        app.take_markdown_copy().as_deref(),
        Some(expected_occurrence.as_str())
    );
}

#[test]
fn pinned_detail_copy_resolves_its_own_target_while_follow_tracks_selection() {
    let mut app = App::from_session(load("codex", "codex.jsonl"));
    let mut terminal = Terminal::new(TestBackend::new(180, 30)).unwrap();
    let wall = app.win.layout.focus();
    let detail = app
        .win
        .layout
        .split(wall, crate::bsp::Dir::Horizontal, 0.6)
        .unwrap();
    app.set_kind_in(detail, pane::Kind::Detail);
    let view = app.view_id(wall, None).unwrap();
    let (first, second) = {
        let access = app.ws.session_access(app.current_session_id()).unwrap();
        let activities: Vec<String> = access.activity_ids().map(str::to_owned).collect();
        (activities[12].clone(), activities[77].clone())
    };
    let expected_first = app
        .ws
        .session_access(app.current_session_id())
        .unwrap()
        .markdown_activity(&first)
        .unwrap();
    let expected_second = app
        .ws
        .session_access(app.current_session_id())
        .unwrap()
        .markdown_activity(&second)
        .unwrap();

    app.win.views.get_mut(view).sel = Some(12);
    frame(&mut app, &mut terminal);
    let copy = app
        .hits
        .detail_copy_buttons
        .iter()
        .find(|(pane, _)| *pane == detail)
        .unwrap()
        .1;
    click(&mut app, copy);
    assert_eq!(
        app.take_markdown_copy().as_deref(),
        Some(expected_first.as_str())
    );

    let pin = app
        .hits
        .detail_pin_buttons
        .iter()
        .find(|(pane, _)| *pane == detail)
        .unwrap()
        .1;
    click(&mut app, pin);
    app.win.views.get_mut(view).sel = Some(77);
    frame(&mut app, &mut terminal);
    let copy = app
        .hits
        .detail_copy_buttons
        .iter()
        .find(|(pane, _)| *pane == detail)
        .unwrap()
        .1;
    click(&mut app, copy);
    assert_eq!(
        app.take_markdown_copy().as_deref(),
        Some(expected_first.as_str())
    );

    let pin = app
        .hits
        .detail_pin_buttons
        .iter()
        .find(|(pane, _)| *pane == detail)
        .unwrap()
        .1;
    click(&mut app, pin);
    frame(&mut app, &mut terminal);
    let copy = app
        .hits
        .detail_copy_buttons
        .iter()
        .find(|(pane, _)| *pane == detail)
        .unwrap()
        .1;
    click(&mut app, copy);
    assert_eq!(
        app.take_markdown_copy().as_deref(),
        Some(expected_second.as_str())
    );
}

#[test]
fn detail_copy_is_independent_of_viewport_scroll_and_metadata_folding() {
    use crate::session::Ingestor;
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let body = (0..80)
        .map(|row| format!("unique-line-{row:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    let row = serde_json::json!({
        "type":"response_item",
        "metadata":{"history_sequence":1},
        "payload":{"type":"message","role":"assistant","content":body}
    });
    reader.push(format!("{row}\n").as_bytes());
    let mut app = App::from_session(reader.finish());
    let pane = app.win.layout.focus();
    app.set_kind_in(pane, pane::Kind::Detail);
    app.view_mut().sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
    frame(&mut app, &mut terminal);
    assert!(!body_text(&app, &terminal, pane).contains("unique-line-79"));

    app.detail_view_mut(pane).viewport.metadata = true;
    app.detail_view_mut(pane).viewport.scroll = 400;
    frame(&mut app, &mut terminal);
    let activity = app
        .detail_id(pane)
        .and_then(|target| match target.id {
            DetailId::Imported(id) => Some(id),
            _ => None,
        })
        .unwrap();
    let expected = app
        .ws
        .session_access(app.current_session_id())
        .unwrap()
        .markdown_activity(&activity)
        .unwrap();
    assert!(expected.contains("unique-line-00"));
    assert!(expected.contains("unique-line-79"));
    let button = app.hits.detail_copy_buttons[0].1;
    click(&mut app, button);
    assert_eq!(app.take_markdown_copy().as_deref(), Some(expected.as_str()));
}

#[test]
fn invalid_removed_and_demo_targets_reject_copy_without_stale_content() {
    // No selected resource in the demo Detail.
    let mut app = App::new();
    let pane = app.win.layout.focus();
    app.set_kind_in(pane, pane::Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    frame(&mut app, &mut terminal);
    let button = app.hits.detail_copy_buttons[0].1;
    click(&mut app, button);
    assert!(app.take_markdown_copy().is_none());
    assert!(app
        .feedback
        .as_deref()
        .unwrap()
        .contains("Copy unavailable"));

    // A valid activity copy followed by removal of the session must reject a
    // stale click on the last frame's control instead of reusing old content.
    let mut app = App::from_session(load("codex", "codex.jsonl"));
    let pane = app.win.layout.focus();
    app.set_kind_in(pane, pane::Kind::Detail);
    app.view_mut().sel = Some(3);
    frame(&mut app, &mut terminal);
    let button = app.hits.detail_copy_buttons[0].1;
    click(&mut app, button);
    assert!(app.take_markdown_copy().is_some());
    let session = app.current_session_id();
    assert!(app.remove_session_record(session));
    // A click on the last frame's rect cannot copy stale content.
    click(&mut app, button);
    assert!(app.take_markdown_copy().is_none());
    // The redrawn Detail rejects its now-unavailable target explicitly.
    frame(&mut app, &mut terminal);
    let button = app.hits.detail_copy_buttons[0].1;
    click(&mut app, button);
    assert!(app.take_markdown_copy().is_none());
    assert!(app
        .feedback
        .as_deref()
        .unwrap()
        .contains("Copy unavailable"));

    // A pinned target that disappears from the projection is rejected too.
    let mut app = App::from_session(load("codex", "codex.jsonl"));
    let pane = app.win.layout.focus();
    app.set_kind_in(pane, pane::Kind::Detail);
    app.view_mut().sel = Some(3);
    frame(&mut app, &mut terminal);
    let session = app.current_session_id();
    app.detail_view_mut(pane).pinned = Some(DetailTarget::new(
        session,
        DetailId::Imported("missing-activity".into()),
    ));
    let button = app.hits.detail_copy_buttons[0].1;
    click(&mut app, button);
    assert!(app.take_markdown_copy().is_none());
    assert!(app
        .feedback
        .as_deref()
        .unwrap()
        .contains("Copy unavailable"));
}

#[test]
fn global_ctrl_c_semantics_and_clipboard_copy_remain_unchanged_by_detail_copy() {
    let mut app = App::from_session(load("codex", "codex.jsonl"));
    let pane = app.win.layout.focus();
    app.set_kind_in(pane, pane::Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    frame(&mut app, &mut terminal);
    assert!(!app.hits.detail_copy_buttons.is_empty());
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL), 24);
    assert!(app.confirm_quit);
    assert!(app.take_markdown_copy().is_none());
    // Existing selection copy API still resolves terminal/rendered selections,
    // not the Markdown queued for the Detail Copy control.
    app.confirm_quit = false;
    app.copy_selection = true;
    assert!(app.take_selection_copy().is_none());
}
