use super::test_support::*;
use super::workspace::{Lifecycle, LiveBinding, SessionSource, StaticSession};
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
    assert_eq!(
        summary.title,
        crate::session::SessionTitle::Established("retrieve fixture".into())
    );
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
    app.view_mut().set_mode(WallMode::Context);
    app.view_mut().sel = Some(37);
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
                assert!(markdown.contains(occurrence.role.as_str()));
                assert!(markdown.contains(occurrence.evidence.as_str()));
                assert!(markdown.contains(&format!("line {}", occurrence.line)));
            }
            for record in &original.records {
                assert!(metadata_text.contains(&record.event));
            }
            assert!(!markdown.contains("Raw record"));
            assert!(!markdown.contains("### Records"));
            assert!(!markdown.contains("\"response_item\""));
            assert!(!markdown.contains("\"payload\":"));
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
                        let linked = s.execution().any(|activity| {
                            activity.id != original.id
                                && activity.details.iter().any(|occurrence| {
                                    occurrence.line == output.body.line
                                        && occurrence.content_id.as_deref()
                                            == output.body.content_id
                                })
                        });
                        if linked {
                            let title = match output.role {
                                crate::session::semantic::Role::Commentary => {
                                    "Agent Feedback · progress"
                                }
                                crate::session::semantic::Role::FinalAnswer => {
                                    "Agent Feedback · final answer"
                                }
                                _ => "Agent Feedback · assistant response",
                            };
                            assert!(
                                content_markdown.contains(&format!("- {title} · #")),
                                "{content_markdown}"
                            );
                        } else if let Some(parts) = &output.body.parts {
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
    for (adapter, file) in [
        ("codex", "context-retention.jsonl"),
        ("codex", "context-window.jsonl"),
        ("codex", "window.jsonl"),
        ("codex", "codex.jsonl"),
        ("gev", "gev/direct/events.jsonl"),
        ("gev", "gev/need/events.jsonl"),
        ("gev", "broken.jsonl"),
    ] {
        let s = load(adapter, file);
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
                assert_eq!(occurrence.round_number(), input.number, "{file}");
                assert_eq!(occurrence.index(), input.index, "{file}");
                assert_eq!(occurrence.line(), input.item.line, "{file}");
                assert_eq!(occurrence.role(), input.item.role, "{file}");
                assert_eq!(occurrence.evidence(), input.item.evidence, "{file}");
                assert_eq!(
                    occurrence.content_id(),
                    input.item.content_id.as_deref(),
                    "{file}"
                );
                assert_eq!(occurrence.origin(), input.origin, "{file}");
                assert_eq!(occurrence.prior(), input.prior, "{file}");
                assert!(detail.contains(&format!("Round {:02}", input.number)));
                assert!(detail.contains(&format!("input {}", input.index + 1)));
                let markdown = occurrence.markdown();
                assert!(markdown.contains(&format!("Round: {}", input.number)));
                assert!(markdown.contains(&format!("Position: {}", input.index + 1)));
                assert!(markdown.contains(&format!("Line: {}", input.item.line)));
                assert!(markdown.contains(input.item.evidence.as_str()));
                if let Some(id) = &input.item.content_id {
                    assert!(markdown.contains(id.as_str()));
                }
                if let Some(origin) = input.origin {
                    assert!(markdown.contains(&format!("Origin: interval {:02}", origin + 1)));
                }
                match input.prior {
                    Some(first) => {
                        assert!(detail.contains(&format!("also in round {first:02}")));
                        assert!(markdown.contains(&format!("also in round {first:02}")));
                        if input.item.evidence == crate::session::Evidence::Unavailable {
                            assert!(detail.contains("Unavailable position also in round"));
                            assert!(
                                markdown.contains("Retention: unavailable position also in round")
                            );
                        } else {
                            assert!(detail.contains("Retained · "));
                            assert!(markdown.contains("Retention: retained · "));
                        }
                    }
                    None => {
                        assert!(detail.contains("Prior retention unknown"));
                        assert!(markdown.contains("Retention: prior retention unknown"));
                    }
                }
            }
        }
    }
}

#[test]
fn execution_detail_copy_respects_metadata_expansion_and_consumes_once() {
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
    app.win.views.get_mut(view).sel = Some(0);
    frame(&mut app, &mut terminal);

    let target = app.slot_id(view, 0);
    let DetailId::Imported(round_id) = target.id else {
        panic!("expected imported round target");
    };
    let snapshot = app.snapshot().unwrap();
    let round = snapshot.access().round(&round_id).unwrap();
    let expected_content = crate::session::round_content_with_expansion(
        snapshot,
        round,
        &std::collections::BTreeMap::new(),
    );
    let expected_full = crate::session::round_document_activity(snapshot, round);
    assert!(expected_full.contains(&format!("- Activity ID: `{round_id}`")));
    assert!(!expected_content.contains("- Activity ID:"));
    let button = app
        .hits
        .detail_copy_buttons
        .iter()
        .find(|(pane, _)| *pane == detail)
        .expect("Detail Copy control")
        .1;
    click(&mut app, button);

    let collapsed = app.take_markdown_copy().unwrap();
    assert_eq!(collapsed, expected_content);
    assert!(!collapsed.contains("\nSession · "));
    assert!(!collapsed.starts_with("#1 Model inference"));
    assert!(!collapsed.contains("- Activity ID:"));
    assert!(collapsed.starts_with("- #1 "));
    assert!(collapsed.contains(" input · "));
    assert!(collapsed.contains(" output"));
    assert_eq!(app.feedback.as_deref(), Some("Copied Markdown"));
    // The clipboard payload is consumed once, never copied repeatedly.
    assert!(app.take_markdown_copy().is_none());

    app.win.layout.set_focus(detail);
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    assert!(app.detail_view(detail).unwrap().viewport.metadata);
    let button = app
        .hits
        .detail_copy_buttons
        .iter()
        .find(|(pane, _)| *pane == detail)
        .expect("Detail Copy control")
        .1;
    click(&mut app, button);
    assert_eq!(
        app.take_markdown_copy().as_deref(),
        Some(expected_full.as_str())
    );
}

#[test]
fn context_detail_copy_copies_the_selected_occurrence_or_round() {
    let s = load("gev", "gev/need/events.jsonl");
    let mut app = App::from_session(s);
    let pane = app.win.layout.focus();
    app.set_kind_in(pane, pane::Kind::Detail);
    app.view_mut().set_mode(WallMode::Context);
    let mut terminal = Terminal::new(TestBackend::new(120, 26)).unwrap();

    let dot = app.context().rows[0].dot;
    app.view_mut().sel = Some(dot);
    frame(&mut app, &mut terminal);
    let target = app.detail_id(pane).expect("round dot target");
    let DetailId::Imported(round_id) = target.id else {
        panic!("expected round target");
    };
    let access = app.ws.session_access(app.current_session_id()).unwrap();
    let expected_round_content = access.markdown_context_round_content(&round_id).unwrap();
    let expected_round = access.markdown_context_round(&round_id).unwrap();
    assert!(expected_round.contains("# Round 01"));
    assert!(expected_round_content.contains("File: piped input (text)"));
    assert!(!expected_round_content.contains("# Round 01"));
    let button = app.hits.detail_copy_buttons[0].1;
    click(&mut app, button);
    let copied_round_content = app.take_markdown_copy().unwrap();
    assert!(copied_round_content.ends_with(&expected_round_content));
    assert!(copied_round_content.contains("Session · "));
    assert!(!copied_round_content.contains("Round ID"));
    assert!(!copied_round_content.contains("Evidence"));
    assert!(!copied_round_content.contains("- Origin:"));

    app.win.layout.set_focus(pane);
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let button = app.hits.detail_copy_buttons[0].1;
    click(&mut app, button);
    let copied_round = app.take_markdown_copy().unwrap();
    assert_eq!(copied_round, expected_round);
    assert!(copied_round.contains("# Round 01 ·"));
    assert!(copied_round.contains("## Inputs"));
    assert!(copied_round.contains("### Input 2 · user"));
    assert!(copied_round.contains("File: piped input (text)"));
    assert!(!copied_round.contains("{\"role\""));

    // Pinning the Context round keeps it as the copy target while Follow would
    // move to the newly selected occurrence.
    let pin = app.hits.detail_pin_buttons[0].1;
    click(&mut app, pin);
    let start = app
        .context()
        .rows
        .iter()
        .find(|row| row.start != row.dot)
        .expect("round with inputs")
        .start;
    app.view_mut().sel = Some(start);
    frame(&mut app, &mut terminal);
    let button = app.hits.detail_copy_buttons[0].1;
    click(&mut app, button);
    assert_eq!(
        app.take_markdown_copy().as_deref(),
        Some(expected_round.as_str())
    );

    let pin = app.hits.detail_pin_buttons[0].1;
    click(&mut app, pin);
    frame(&mut app, &mut terminal);
    let input = app.detail_input(pane).expect("selected context occurrence");
    let access = app.ws.session_access(app.current_session_id()).unwrap();
    let expected_occurrence_content = access
        .markdown_context_occurrence_content(
            &input.model.id,
            crate::session::ContextDirection::Input,
            input.index,
        )
        .unwrap();
    let expected_occurrence = access
        .markdown_context_occurrence(
            &input.model.id,
            crate::session::ContextDirection::Input,
            input.index,
        )
        .unwrap();
    assert!(expected_occurrence.contains(&format!("- Round ID: `{}`", input.model.id)));
    assert!(expected_occurrence.contains("Content"));
    assert!(!expected_occurrence_content.contains("Round ID"));
    let button = app.hits.detail_copy_buttons[0].1;
    click(&mut app, button);
    let copied_occurrence_content = app.take_markdown_copy().unwrap();
    assert!(copied_occurrence_content.ends_with(&expected_occurrence_content));
    assert!(copied_occurrence_content.contains("Session · "));
    assert!(!copied_occurrence_content.contains("- Direction:"));
    assert!(!copied_occurrence_content.contains("- Evidence:"));

    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let button = app.hits.detail_copy_buttons[0].1;
    click(&mut app, button);
    let copied_occurrence = app.take_markdown_copy().unwrap();
    assert_eq!(copied_occurrence, expected_occurrence);
    assert!(copied_occurrence.contains("## Content"));
    assert!(copied_occurrence.contains("- Direction: Input"));
    assert!(!copied_occurrence.contains("{\"content\""));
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
    let (first, second, first_slot, second_slot) = {
        let ids: Vec<String> = app.wall_ids().to_vec();
        assert!(ids.len() >= 2);
        (ids[0].clone(), ids[1].clone(), 0, 1)
    };
    let snapshot = app.snapshot().unwrap();
    let expected_first =
        crate::session::round_document_activity(snapshot, snapshot.access().round(&first).unwrap());
    let expected_second = crate::session::round_document_activity(
        snapshot,
        snapshot.access().round(&second).unwrap(),
    );

    app.win.views.get_mut(view).sel = Some(first_slot);
    frame(&mut app, &mut terminal);
    app.detail_view_mut(detail).viewport.metadata = true;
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
    app.win.views.get_mut(view).sel = Some(second_slot);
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
    app.detail_view_mut(detail).viewport.metadata = true;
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
fn detail_copy_is_complete_regardless_of_viewport_scroll_and_metadata_state() {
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
    let usage = serde_json::json!({
        "type":"token_usage_record",
        "payload":{"response_id":"r","usage":{}}
    });
    reader.push(format!("{row}\n{usage}\n").as_bytes());
    let mut app = App::from_session(reader.finish());
    let pane = app.win.layout.focus();
    app.set_kind_in(pane, pane::Kind::Detail);
    app.view_mut().sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
    frame(&mut app, &mut terminal);
    assert!(!body_text(&app, &terminal, pane).contains("unique-line-79"));

    let round_id = app
        .detail_id(pane)
        .and_then(|target| match target.id {
            DetailId::Imported(id) => Some(id),
            _ => None,
        })
        .unwrap();
    let snapshot = app.snapshot().unwrap();
    let round = snapshot.access().round(&round_id).unwrap();
    let expected_content = crate::session::round_content_with_expansion(
        snapshot,
        round,
        &std::collections::BTreeMap::new(),
    );
    let expected_full = crate::session::round_document_activity(snapshot, round);
    let button = app.hits.detail_copy_buttons[0].1;
    click(&mut app, button);
    let collapsed = app.take_markdown_copy().unwrap();
    assert_eq!(collapsed, expected_content);
    assert!(!collapsed.contains("\nSession · "));
    assert!(collapsed.contains("unique-line-00"));
    assert!(collapsed.contains("unique-line-79"));
    assert!(!collapsed.contains("- Activity ID:"));

    app.detail_view_mut(pane).viewport.metadata = true;
    app.detail_view_mut(pane).viewport.scroll = 400;
    frame(&mut app, &mut terminal);
    let button = app.hits.detail_copy_buttons[0].1;
    click(&mut app, button);
    let expanded = app.take_markdown_copy().unwrap();
    assert_eq!(expanded, expected_full);
    assert!(expanded.contains("- Activity ID:"));
    assert!(expanded.contains("unique-line-00"));
    assert!(expanded.contains("unique-line-79"));

    app.detail_view_mut(pane).viewport.metadata = false;
    app.detail_view_mut(pane).viewport.scroll = 400;
    frame(&mut app, &mut terminal);
    let button = app.hits.detail_copy_buttons[0].1;
    click(&mut app, button);
    let collapsed = app.take_markdown_copy().unwrap();
    assert_eq!(collapsed, expected_content);
    assert!(!collapsed.contains("\nSession · "));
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
fn global_quit_binding_and_clipboard_copy_remain_unchanged_by_detail_copy() {
    let mut app = App::from_session(load("codex", "codex.jsonl"));
    let pane = app.win.layout.focus();
    app.set_kind_in(pane, pane::Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    frame(&mut app, &mut terminal);
    assert!(!app.hits.detail_copy_buttons.is_empty());
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL), 24);
    assert!(!app.confirm_quit);
    assert!(app.take_markdown_copy().is_none());
    app.handle_key(
        KeyEvent::new(
            KeyCode::Char('Q'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        ),
        24,
    );
    assert!(app.confirm_quit);
    assert!(app.take_markdown_copy().is_none());
    // Existing selection copy API still resolves terminal/rendered selections,
    // not the Markdown queued for the Detail Copy control.
    app.confirm_quit = false;
    app.copy_selection = true;
    assert!(app.take_selection_copy().is_none());
}

#[test]
fn detail_copy_respects_metadata_state_for_assistant_markdown_and_commands() {
    let session = load("codex", "codex.jsonl");
    let mut app = App::from_session(session);
    let mut terminal = Terminal::new(TestBackend::new(180, 30)).unwrap();
    let wall = app.win.layout.focus();
    let detail = app
        .win
        .layout
        .split(wall, crate::bsp::Dir::Horizontal, 0.6)
        .unwrap();
    app.set_kind_in(detail, pane::Kind::Detail);
    let view = app.view_id(wall, None).unwrap();
    frame(&mut app, &mut terminal);
    let mut collapsed = Vec::new();
    for slot in 0..app.slots(app.win.views.get(view)) {
        let DetailId::Imported(round_id) = app.slot_id(view, slot).id else {
            panic!("expected imported round");
        };
        app.win.views.get_mut(view).sel = Some(slot);
        frame(&mut app, &mut terminal);
        let snapshot = app.snapshot().unwrap();
        let round = snapshot.access().round(&round_id).unwrap();
        let expected_content = crate::session::round_content_with_expansion(
            snapshot,
            round,
            &std::collections::BTreeMap::new(),
        );
        let expected_full = crate::session::round_document_activity(snapshot, round);
        let copy = app
            .hits
            .detail_copy_buttons
            .iter()
            .find(|(pane, _)| *pane == detail)
            .expect("Detail Copy control")
            .1;
        click(&mut app, copy);
        let copied = app.take_markdown_copy().unwrap();
        assert_eq!(copied, expected_content);
        assert!(!copied.contains("\nSession · "));
        assert!(!copied.contains("- Activity ID:"));
        assert!(!copied.contains("- Duration:"));
        assert!(!copied.contains("## Evidence"));
        collapsed.push((round_id.clone(), copied));

        app.win.layout.set_focus(detail);
        key(&mut app, KeyCode::Enter);
        frame(&mut app, &mut terminal);
        let copy = app
            .hits
            .detail_copy_buttons
            .iter()
            .find(|(pane, _)| *pane == detail)
            .expect("Detail Copy control")
            .1;
        click(&mut app, copy);
        let expanded = app.take_markdown_copy().unwrap();
        assert_eq!(expanded, expected_full);
        assert!(expanded.contains("- Activity ID:"));
        assert!(expanded.contains("## Evidence"));
        app.detail_view_mut(detail).viewport.metadata = false;
    }
    let all_collapsed = collapsed
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(all_collapsed.contains("example 8"));
    assert!(all_collapsed.contains("example 16"));
    assert!(all_collapsed.contains("Round 01"));
    assert!(all_collapsed.contains("example_tool"));
    assert!(all_collapsed.contains("sample output 24"));
    assert!(!all_collapsed.contains("Original invocation · raw"));
}

#[test]
fn collapsed_detail_copy_is_the_compact_round_document_without_session_progress() {
    let mut app = recording("codex.jsonl");
    app.open_prompt_workspace();
    let pane = app.win.layout.focus();
    app.set_kind_in(pane, pane::Kind::Detail);
    let slot = (0..app.view().slots)
        .find(|&slot| {
            matches!(
                &app.slot_id(app.view().id(), slot).id,
                DetailId::Imported(id)
                    if app.snapshot().unwrap().resolve(id).is_some_and(|a| a.round.is_some())
            )
        })
        .expect("a model brick");
    app.view_mut().sel = Some(slot);
    let mut terminal = Terminal::new(TestBackend::new(140, 28)).unwrap();
    frame(&mut app, &mut terminal);
    let button = app.hits.detail_copy_buttons[0].1;
    click(&mut app, button);
    let copied = app.take_markdown_copy().unwrap();
    assert!(
        copied.starts_with("- #1 Turn 01 · Round 01 · ≈"),
        "{copied}"
    );
    assert!(
        copied.contains("\n- 21065 input · 12928 cached input · 121 output"),
        "{copied}"
    );
    assert!(!copied.contains("\nSession · "), "{copied}");
    assert!(!copied.contains("- Activity ID:"), "{copied}");
    assert!(!copied.contains("## Evidence"), "{copied}");
    assert!(!copied.contains("Raw record"), "{copied}");
}

#[test]
fn detail_copy_metadata_state_is_independent_per_pane_with_follow_and_pin() {
    let mut app = App::from_session(load("codex", "codex.jsonl"));
    let mut terminal = Terminal::new(TestBackend::new(220, 34)).unwrap();
    let wall = app.win.layout.focus();
    let right = app
        .win
        .layout
        .split(wall, crate::bsp::Dir::Horizontal, 0.62)
        .unwrap();
    let top = app
        .win
        .layout
        .split(right, crate::bsp::Dir::Vertical, 0.5)
        .unwrap();
    app.set_kind_in(top, pane::Kind::Detail);
    app.set_kind_in(right, pane::Kind::Detail);
    let view = app.view_id(wall, None).unwrap();
    let (first, second, first_slot, second_slot) = {
        let ids = app.wall_ids().to_vec();
        assert!(ids.len() >= 2);
        (ids[0].clone(), ids[1].clone(), 0, 1)
    };
    let snapshot = app.snapshot().unwrap();
    let first_content = crate::session::round_content_with_expansion(
        snapshot,
        snapshot.access().round(&first).unwrap(),
        &std::collections::BTreeMap::new(),
    );
    let first_full =
        crate::session::round_document_activity(snapshot, snapshot.access().round(&first).unwrap());
    let second_content = crate::session::round_content_with_expansion(
        snapshot,
        snapshot.access().round(&second).unwrap(),
        &std::collections::BTreeMap::new(),
    );
    assert!(!first_content.contains("- Activity ID:"));
    assert!(first_full.contains("- Activity ID:"));
    assert!(!second_content.contains("- Activity ID:"));

    app.win.views.get_mut(view).sel = Some(first_slot);
    frame(&mut app, &mut terminal);
    app.detail_view_mut(top).viewport.metadata = true;
    let copy = |app: &App, pane: crate::bsp::PaneId| {
        app.hits
            .detail_copy_buttons
            .iter()
            .find(|(p, _)| *p == pane)
            .expect("Detail Copy control")
            .1
    };
    let rect = copy(&app, top);
    click(&mut app, rect);
    assert_eq!(
        app.take_markdown_copy().as_deref(),
        Some(first_full.as_str())
    );
    let rect = copy(&app, right);
    click(&mut app, rect);
    let collapsed = app.take_markdown_copy().unwrap();
    assert_eq!(collapsed, first_content);
    assert!(!collapsed.contains("\nSession · "));
    assert!(!collapsed.contains("- Activity ID:"));

    let pin = app
        .hits
        .detail_pin_buttons
        .iter()
        .find(|(pane, _)| *pane == top)
        .expect("pinned Detail control")
        .1;
    click(&mut app, pin);
    app.win.views.get_mut(view).sel = Some(second_slot);
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.detail_id(top),
        Some(app.current_target(DetailId::Imported(first)))
    );
    assert!(app.detail_view(top).unwrap().viewport.metadata);
    assert!(!app.detail_view(right).unwrap().viewport.metadata);
    let rect = copy(&app, top);
    click(&mut app, rect);
    assert_eq!(
        app.take_markdown_copy().as_deref(),
        Some(first_full.as_str())
    );
    let rect = copy(&app, right);
    click(&mut app, rect);
    let collapsed = app.take_markdown_copy().unwrap();
    assert_eq!(collapsed, second_content);
    assert!(!collapsed.contains("\nSession · "));
    assert!(!collapsed.contains("- Activity ID:"));
}

fn temp_export_dir(label: &str) -> crate::temp::TestDir {
    crate::temp::TestDir::new(label)
}

fn live_snapshot(snapshot: Session) -> SessionSource {
    let mut binding = LiveBinding::waiting(ShellId(0), "gev");
    binding.state = Lifecycle::Following;
    binding.installed = Some(snapshot);
    SessionSource::Live(binding)
}

#[test]
fn export_control_writes_complete_execution_markdown_under_presentation_filtering() {
    let mut app = App::from_session(load("codex", "codex.jsonl"));
    let id = app.current_session_id();
    // Context mode, a narrow viewport and a parked selection must not narrow
    // the export to the currently visible or currently projected bricks.
    app.view_mut().set_mode(WallMode::Context);
    app.view_mut().sel = Some(1);
    app.view_mut().follow = false;
    app.view_mut().scroll = 0;
    let mut terminal = Terminal::new(TestBackend::new(120, 18)).unwrap();
    frame(&mut app, &mut terminal);
    let button = app
        .hits
        .export_buttons
        .iter()
        .find(|(pane, _)| *pane == app.win.layout.focus())
        .expect("Session Export control")
        .1;
    let dir = temp_export_dir("control");
    let path = dir.join("full-session.md");

    click(&mut app, button);
    assert!(app.export_menu.is_some(), "export menu should open");
    frame(&mut app, &mut terminal);
    let evidence = app
        .hits
        .export_menu_rows
        .iter()
        .find(|(_, kind)| *kind == crate::export::SessionExportKind::Evidence)
        .expect("Complete evidence export action")
        .0;
    click(&mut app, evidence);
    let prompt = app.export_prompt.as_ref().expect("export path prompt");
    assert!(prompt.saved.is_none() && prompt.error.is_none());
    assert_eq!(prompt.kind, crate::export::SessionExportKind::Evidence);
    assert!(
        prompt
            .input
            .text
            .iter()
            .collect::<String>()
            .ends_with(".md"),
        "default export filename should carry a Markdown extension"
    );
    assert!(!path.exists(), "opening the prompt must not write a file");

    {
        let prompt = app.export_prompt.as_mut().unwrap();
        let text: Vec<char> = path.to_string_lossy().chars().collect();
        prompt.input.cursor = text.len();
        prompt.input.text = text;
    }
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 18);
    let prompt = app.export_prompt.as_ref().expect("saved feedback prompt");
    assert_eq!(
        prompt.saved.as_deref(),
        Some(path.to_string_lossy().as_ref())
    );
    assert!(prompt.error.is_none());
    assert!(app
        .feedback
        .as_deref()
        .is_some_and(|text| text.contains(&path.to_string_lossy().to_string())));

    let expected = app.ws.session_access(id).unwrap().markdown_execution();
    let written = std::fs::read_to_string(&path).unwrap();
    assert_eq!(written, expected);
    assert!(written.contains("## Activity 1 ·"));
    assert!(written.contains("## Activity 169 ·"));
    assert!(written.contains("sample output 24"));
    assert!(written.contains("example 302"));
    assert!(written.contains("```text\nsample output 24\n```"));
    assert!(!written.contains("## Session records"));
    assert!(!written.contains("Raw record"));
    assert!(!written.contains("\"type\": \"response_item\""));
    assert!(app
        .ws
        .session_access(id)
        .unwrap()
        .markdown_context()
        .contains("## Round 01"));
    assert!(!written.contains("## Round 01"));
    let all_ids: Vec<String> = app
        .ws
        .session_access(id)
        .unwrap()
        .activity_ids()
        .map(str::to_owned)
        .collect();
    assert_eq!(all_ids.len(), 169);
    for id in &all_ids {
        assert!(written.contains(&format!("- Activity ID: `{id}`")));
    }

    frame(&mut app, &mut terminal);
    let screen = terminal.backend().to_string();
    assert!(screen.contains("Saved session export to:"));
    assert!(screen.contains(&path.to_string_lossy().to_string()));
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 18);
    assert!(app.export_prompt.is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn transcript_export_ui_action_uses_current_settings_and_writes_distinct_file() {
    let mut app = App::from_session(load("codex", "codex.jsonl"));
    let id = app.current_session_id();
    app.detail_settings
        .set_section(SectionKind::Progress, SectionState::Hide);
    let mut terminal = Terminal::new(TestBackend::new(120, 18)).unwrap();
    frame(&mut app, &mut terminal);
    let button = app
        .hits
        .export_buttons
        .iter()
        .find(|(pane, _)| *pane == app.win.layout.focus())
        .expect("Session Export control")
        .1;
    let dir = temp_export_dir("transcript-control");
    let path = dir.join("transcript.md");
    click(&mut app, button);
    frame(&mut app, &mut terminal);
    let transcript_row = app
        .hits
        .export_menu_rows
        .iter()
        .find(|(_, kind)| *kind == crate::export::SessionExportKind::Transcript)
        .expect("Transcript export action")
        .0;
    click(&mut app, transcript_row);
    let prompt = app.export_prompt.as_ref().expect("transcript path prompt");
    assert_eq!(prompt.kind, crate::export::SessionExportKind::Transcript);
    let default = prompt.input.text.iter().collect::<String>();
    assert!(default.ends_with("-transcript.md"), "{default}");
    {
        let prompt = app.export_prompt.as_mut().unwrap();
        let text: Vec<char> = path.to_string_lossy().chars().collect();
        prompt.input.cursor = text.len();
        prompt.input.text = text;
    }
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 18);
    let prompt = app.export_prompt.as_ref().unwrap();
    assert_eq!(
        prompt.saved.as_deref(),
        Some(path.to_string_lossy().as_ref())
    );
    let written = std::fs::read_to_string(&path).unwrap();
    let expected = crate::session::transcript_with_settings(
        app.snapshot().expect("installed snapshot"),
        &app.detail_settings,
    );
    assert_eq!(written, expected);
    assert!(!written.contains("Progress 1"), "{written}");
    assert!(written.contains("### Round 01"));
    assert!(!written.contains("\n## Metadata"));
    assert_ne!(
        written,
        app.ws.session_access(id).unwrap().markdown_execution()
    );
    assert!(app
        .write_session_transcript_export(id, &path.to_string_lossy())
        .is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn transcript_export_live_snapshot_is_coherent_and_isolated() {
    let partial = load("gev", "gev/need/events.jsonl");
    let full = load("codex", "codex.jsonl");
    let mut app = App::new();
    let live_id = app.ws.insert_synthetic(live_snapshot(partial.clone()));
    let dir = temp_export_dir("transcript-live");
    let first_path = dir.join("first.md");
    let second_path = dir.join("second.md");
    app.write_session_transcript_export(live_id, &first_path.to_string_lossy())
        .unwrap();
    let first = std::fs::read_to_string(&first_path).unwrap();
    assert_eq!(
        first,
        crate::session::transcript_with_settings(&partial, &app.detail_settings)
    );
    assert!(first.contains("fixture answer"));
    assert!(!first.contains("sample output 24"));

    app.ws
        .get_mut(live_id)
        .unwrap()
        .install_snapshot(full.clone());
    let missing = dir.join("missing").join("transcript.md");
    assert!(app
        .write_session_transcript_export(live_id, &missing.to_string_lossy())
        .is_err());
    assert_eq!(std::fs::read_to_string(&first_path).unwrap(), first);

    app.write_session_transcript_export(live_id, &second_path.to_string_lossy())
        .unwrap();
    let second = std::fs::read_to_string(&second_path).unwrap();
    assert_eq!(
        second,
        crate::session::transcript_with_settings(&full, &app.detail_settings)
    );
    assert!(second.contains("sample output 24"));
    assert!(!second.contains("fixture answer"));
    assert_eq!(std::fs::read_to_string(&first_path).unwrap(), first);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn transcript_export_is_complete_independently_of_playback_position() {
    let path = std::path::Path::new("tests/fixtures/codex.jsonl");
    let mut app = App::load_recording("codex", path).unwrap();
    let id = app.current_session_id();
    app.seek(std::time::Duration::ZERO);
    assert!(app.snapshot().unwrap().access().info().round_count < 42);
    let full = crate::session::import("codex", path).unwrap();
    let expected = crate::session::transcript_with_settings(&full, &app.detail_settings);
    let dir = temp_export_dir("transcript-playback");
    let output = dir.join("complete.md");
    app.write_session_transcript_export(id, &output.to_string_lossy())
        .unwrap();
    let written = std::fs::read_to_string(&output).unwrap();
    assert_eq!(written, expected);
    assert!(written.contains("### Round 42"));
    assert!(written.contains("example 302"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn export_filename_sanitization_and_default_derivation() {
    use super::export::sanitize_export_filename;
    assert_eq!(
        sanitize_export_filename(r#"a/b\c:d*e?f"g<h>i|j"#),
        "a_b_c_d_e_f_g_h_i_j"
    );
    assert_eq!(sanitize_export_filename(" .. "), "session");
    assert_eq!(sanitize_export_filename("CON"), "_CON");
    assert_eq!(sanitize_export_filename("lpt1.txt"), "_lpt1.txt");
    assert_eq!(sanitize_export_filename("trailing... "), "trailing");
    assert!(!sanitize_export_filename("a\0b\nc").contains(['\0', '\n']));

    let mut snapshot = load("gev", "gev/need/events.jsonl");
    snapshot.metadata.title = crate::session::SessionTitle::Established("Plan: One/Two?".into());
    let app = App::from_session(snapshot);
    let name = app
        .default_export_filename(app.current_session_id())
        .expect("default filename");
    assert_eq!(name, "gev-Plan_ One_Two_.md");
    assert!(!name.contains(['/', '\\', ':', '?', '*']));

    let mut snapshot = load("gev", "gev/need/events.jsonl");
    snapshot.metadata.title = crate::session::SessionTitle::Established("CON".into());
    let app = App::from_session(snapshot);
    let name = app
        .default_export_filename(app.current_session_id())
        .unwrap();
    assert_eq!(name, "gev-CON.md");
    let transcript = app
        .default_export_filename_kind(
            app.current_session_id(),
            crate::export::SessionExportKind::Transcript,
        )
        .unwrap();
    assert_eq!(transcript, "gev-CON-transcript.md");
}

#[test]
fn export_never_overwrites_and_reports_the_real_path_or_failure() {
    let mut app = App::from_session(load("gev", "gev/need/events.jsonl"));
    let id = app.current_session_id();
    let dir = temp_export_dir("overwrite");
    let path = dir.join("existing.md");
    std::fs::write(&path, "keep me").unwrap();

    let error = app
        .write_session_export(id, &path.to_string_lossy())
        .unwrap_err();
    assert!(error.contains("already exists"), "{error}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "keep me");

    let pane = app.win.layout.focus();
    app.open_export_prompt(pane);
    {
        let prompt = app.export_prompt.as_mut().unwrap();
        let text: Vec<char> = path.to_string_lossy().chars().collect();
        prompt.input.cursor = text.len();
        prompt.input.text = text;
    }
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 18);
    let prompt = app.export_prompt.as_ref().unwrap();
    assert!(prompt.saved.is_none());
    assert!(prompt
        .error
        .as_deref()
        .unwrap_or_default()
        .contains("already exists"));
    assert!(app
        .feedback
        .as_deref()
        .is_some_and(|text| text.contains("Export failed") && text.contains("already exists")));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "keep me");

    let new_path = dir.join("new.md");
    let saved = app
        .write_session_export(id, &new_path.to_string_lossy())
        .unwrap();
    assert_eq!(saved, std::path::absolute(&new_path).unwrap());
    assert!(new_path.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn live_snapshot_export_is_coherent_and_failure_isolated() {
    let partial = load("gev", "gev/need/events.jsonl");
    let full = load("codex", "codex.jsonl");
    let mut app = App::new();
    let live_id = app.ws.insert_synthetic(live_snapshot(partial.clone()));
    let dir = temp_export_dir("live");
    let first_path = dir.join("first.md");
    let second_path = dir.join("second.md");

    app.write_session_export(live_id, &first_path.to_string_lossy())
        .unwrap();
    let first = std::fs::read_to_string(&first_path).unwrap();
    assert_eq!(first, partial.access().markdown_execution());
    assert!(first.contains("fixture answer"));
    assert!(!first.contains("sample output 24"));

    // A live update replaces the installed snapshot atomically.
    app.ws
        .get_mut(live_id)
        .unwrap()
        .install_snapshot(full.clone());
    let before = app.ws.session_access(live_id).unwrap().markdown_execution();
    let missing = dir.join("missing").join("export.md");
    let error = app
        .write_session_export(live_id, &missing.to_string_lossy())
        .unwrap_err();
    assert!(error.contains("Cannot create"), "{error}");
    assert_eq!(
        app.ws.session_access(live_id).unwrap().markdown_execution(),
        before
    );
    assert!(app.ws.get(live_id).unwrap().live().is_some());

    app.write_session_export(live_id, &second_path.to_string_lossy())
        .unwrap();
    let second = std::fs::read_to_string(&second_path).unwrap();
    assert_eq!(second, before);
    assert_eq!(second, full.access().markdown_execution());
    assert!(second.contains("sample output 24"));
    assert!(!second.contains("fixture answer"));
    assert_eq!(std::fs::read_to_string(&first_path).unwrap(), first);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn exported_markdown_matches_existing_gev_and_codex_fixtures() {
    let dir = temp_export_dir("fixtures");
    for (adapter, file, expected_tokens) in [
        (
            "gev",
            "gev/need/events.jsonl",
            vec!["fixture answer", "NEED: lines 2-2", "fixture data"],
        ),
        (
            "codex",
            "codex.jsonl",
            vec!["sample output 24", "example 302", "## Action"],
        ),
        (
            "gev",
            "broken.jsonl",
            vec![
                "## Diagnostics",
                "Line 2: malformed record",
                "Content unavailable",
            ],
        ),
    ] {
        let app = App::from_session(load(adapter, file));
        let id = app.current_session_id();
        let path = dir.join(format!("{}.md", file.replace(['/', '.'], "_")));
        app.write_session_export(id, &path.to_string_lossy())
            .unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        let expected = app.ws.session_access(id).unwrap().markdown_execution();
        assert_eq!(written, expected, "{adapter} {file}");
        for token in expected_tokens {
            assert!(written.contains(token), "{adapter} {file}: missing {token}");
        }
        assert!(!written.contains('\u{fffd}'));
    }
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn detail_copy_outputs_human_readable_markdown_for_representative_content() {
    use crate::session::Ingestor;
    let assistant_markdown = "# Title\n\n- item one\n- item two\n\n```rust\nfn main() {}\n```";
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in [
        serde_json::json!({
            "type":"response_item",
            "metadata":{"history_sequence":1},
            "payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"plain user text\nsecond line"}]}
        }),
        serde_json::json!({
            "type":"response_item",
            "metadata":{"history_sequence":2},
            "payload":{"type":"message","role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":assistant_markdown}]}
        }),
        serde_json::json!({
            "type":"response_item",
            "metadata":{"history_sequence":3,"sampled_through_sequence":2},
            "payload":{"type":"reasoning","summary":[{"type":"summary_text","text":"Visible reasoning line"}]}
        }),
        serde_json::json!({
            "type":"event_msg",
            "payload":{
                "type":"item_completed",
                "item":{
                    "id":"cmd1","type":"CommandExecution",
                    "command":["pwsh.exe","-NoProfile","-Command","first\nsecond"],
                    "cwd":"repo","parsed_cmd":[{"path":"src/a.rs"}],
                    "exit_code":0,"duration":{"secs":0,"nanos":12},
                    "aggregated_output":"line one\nline two","status":"completed"
                }
            }
        }),
        serde_json::json!({
            "type":"response_item",
            "metadata":{"history_sequence":4},
            "payload":{
                "type":"function_call","call_id":"x","name":"shell",
                "arguments": serde_json::json!({
                    "cmd":"echo one\necho two","path":"src/lib.rs"
                }).to_string()
            }
        }),
        serde_json::json!({
            "type":"response_item",
            "metadata":{"history_sequence":5},
            "payload":{
                "type":"function_call_output","call_id":"x",
                "output":[{"type":"text","text":"tool result\nline two"}]
            }
        }),
        serde_json::json!({
            "type":"event_msg",
            "payload":{
                "type":"item_completed",
                "item":{
                    "id":"file1","type":"FileChange",
                    "changes":{
                        "src/example.rs":{"type":"update","unified_diff":"@@ -1 +1 @@\n-old\n+new"},
                        "src/new.rs":{"type":"add","content":"new\nfile"}
                    },
                    "stdout":"wrote file","stderr":"warning text","status":"completed"
                }
            }
        }),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let mut app = App::from_session(reader.finish());
    let mut terminal = Terminal::new(TestBackend::new(180, 30)).unwrap();
    let wall = app.win.layout.focus();
    let detail = app
        .win
        .layout
        .split(wall, crate::bsp::Dir::Horizontal, 0.6)
        .unwrap();
    app.set_kind_in(detail, pane::Kind::Detail);
    let view = app.view_id(wall, None).unwrap();
    frame(&mut app, &mut terminal);
    let mut copied = Vec::new();
    let mut expanded_all = Vec::new();
    for slot in 0..app.slots(app.win.views.get(view)) {
        app.win.views.get_mut(view).sel = Some(slot);
        app.detail_view_mut(detail).viewport.metadata = false;
        frame(&mut app, &mut terminal);
        let button = app
            .hits
            .detail_copy_buttons
            .iter()
            .find(|(pane, _)| *pane == detail)
            .expect("Detail Copy control")
            .1;
        click(&mut app, button);
        copied.push(
            app.take_markdown_copy()
                .unwrap_or_else(|| panic!("no copied Markdown for slot {slot}")),
        );
        app.detail_view_mut(detail).viewport.metadata = true;
        frame(&mut app, &mut terminal);
        let button = app
            .hits
            .detail_copy_buttons
            .iter()
            .find(|(pane, _)| *pane == detail)
            .expect("Detail Copy control")
            .1;
        click(&mut app, button);
        expanded_all.push(app.take_markdown_copy().unwrap());
        app.detail_view_mut(detail).viewport.metadata = false;
    }
    let all = copied.join("\n----\n");
    for expected in [
        "plain user text\nsecond line",
        assistant_markdown,
        "## Thinking",
        "Visible reasoning line",
        "## Tool · shell",
        "- `cmd`:",
        "echo one\necho two",
        "- `path`: src/lib.rs",
    ] {
        assert!(all.contains(expected), "missing {expected:?}\n{all}");
    }
    assert!(!all.contains("tool result\nline two"), "{all}");
    let expanded = expanded_all.join("\n----\n");
    for expected in [
        "plain user text\nsecond line",
        assistant_markdown,
        "Visible reasoning line",
        "echo one\necho two",
        "tool result\nline two",
    ] {
        assert!(
            expanded.contains(expected),
            "missing {expected:?}\n{expanded}"
        );
    }
    for excluded in ["src/example.rs", "warning text", "Supplementary evidence"] {
        assert!(
            !expanded.contains(excluded),
            "round copy leaked {excluded:?}\n{expanded}"
        );
    }
    let supplementary =
        crate::session::supplementary_document(app.snapshot().expect("session snapshot"));
    for expected in [
        "src/example.rs",
        "new\nfile",
        "warning text",
        "first\nsecond",
        "Supplementary:",
    ] {
        assert!(
            supplementary.contains(expected),
            "missing {expected:?} from supplementary\n{supplementary}"
        );
    }
    for forbidden in [
        "Raw record",
        "### Records",
        "response_item",
        "input_text",
        "output_text",
        "summary_text",
        "aggregated_output",
        "unified_diff",
        "original_token_count",
        "history_sequence",
        "\"arguments\"",
        "\"call_id\"",
    ] {
        assert!(!all.contains(forbidden), "leaked {forbidden:?}\n{all}");
    }
}
