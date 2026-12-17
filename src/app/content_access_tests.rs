use super::workspace::{SessionSource, StaticSession};
use super::*;
use crate::session::semantic::{Content, Part};
use crate::session::{import, Session};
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
