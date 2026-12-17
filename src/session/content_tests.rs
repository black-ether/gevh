use super::semantic::{Content, Data, Generic, Role};
use super::*;
use serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant};

fn load(adapter: &str, file: &str) -> Session {
    import(adapter, &Path::new("tests/fixtures").join(file)).unwrap()
}

fn sender(adapter: &str, path: &str) -> Ingestor {
    Ingestor::new(adapter, Path::new(path)).unwrap()
}

fn push(reader: &mut Ingestor, row: serde_json::Value) {
    reader.push(format!("{row}\n").as_bytes());
}

#[test]
fn stable_identity_and_typed_field_access() {
    let s = load("gev", "gev/need/events.jsonl");
    let access = s.access();
    let info = access.info();
    assert_eq!(info.activity_count, 3);
    assert_eq!(info.round_count, 2);
    assert_eq!(info.diagnostic_count, 0);
    assert_eq!(info.session_id, Some("18f087aff89d4344"));

    let ids: Vec<&str> = access.activity_ids().collect();
    assert_eq!(ids.len(), 3);
    let model_id = ids[0].to_owned();
    let activity = access.activity(&model_id).expect("stable activity id");
    assert_eq!(activity.id(), model_id);
    assert!(matches!(activity.kind(), Kind::Model));
    assert_eq!(activity.turn(), Some("1"));
    assert_eq!(activity.status(), super::semantic::Status::Completed);
    assert_eq!(
        activity.duration(),
        Some((
            Duration::from_millis(3),
            super::semantic::DurationSource::Recorded
        ))
    );
    assert_eq!(activity.model_name(), Some("fixture"));
    assert!(activity.usage().is_none());
    assert_eq!(activity.round_number(), Some(1));
    assert_eq!(activity.round().unwrap().inputs.len(), 2);
    assert_eq!(activity.round().unwrap().outputs.len(), 1);
    assert_eq!(
        activity.timing().first_observed,
        Some("2026-12-12T14:22:22.297Z")
    );

    let Content::Model(model) = activity.content() else {
        panic!("model activity content");
    };
    assert_eq!(model.name, Some("fixture"));
    assert_eq!(model.outputs[0].role, Role::Assistant);
    assert_eq!(
        model.outputs[0].body.parts.as_deref(),
        Some(&["NEED: lines 2-2"][..])
    );
    let final_round = access.round(ids[2]).unwrap();
    let Content::Model(final_model) = access.activity(ids[2]).unwrap().content() else {
        panic!("final model activity content");
    };
    assert_eq!(
        final_model.outputs[0].body.parts.as_deref(),
        Some(&["fixture answer"][..])
    );
    assert_eq!(final_round.number(), 2);

    let retrieval = access.activity_at(1).unwrap();
    assert!(matches!(retrieval.kind(), Kind::Retrieval));
    let Content::Generic(Generic::Retrieval { query, result }) = retrieval.content() else {
        panic!("retrieval content");
    };
    assert_eq!(query, Some("NEED: lines 2-2"));
    assert!(result
        .unwrap()
        .parts
        .unwrap()
        .join("\n")
        .contains("fixture data"));

    // Reimporting the same source preserves IDs and lookup results.
    let again = load("gev", "gev/need/events.jsonl");
    assert_eq!(again.access().activity_ids().collect::<Vec<_>>(), ids);
    assert_eq!(again.access().activity(&model_id).unwrap().id(), model_id);

    // Unknown identities stay missing rather than falling back.
    assert!(access.activity("missing").is_none());
    assert!(access.activity_at(99).is_none());
    assert!(access.round("missing").is_none());
    assert!(access.content("missing").is_none());
    assert!(access.raw_record(9999).is_none());
}

#[test]
fn missing_and_unavailable_information_keeps_its_semantic_state() {
    let s = load("gev", "broken.jsonl");
    let access = s.access();
    let diagnostics: Vec<_> = access.diagnostics().collect();
    assert_eq!(diagnostics.len(), 2);
    assert_eq!(diagnostics[0].line, 2);
    assert_eq!(diagnostics[1].message, "unknown new_version");

    let model = access
        .round(
            s.activities
                .iter()
                .find(|a| a.round.is_some())
                .unwrap()
                .id
                .as_str(),
        )
        .unwrap();
    assert!(model.gaps().iter().any(|gap| gap == "missing request_end"));
    let unavailable = model
        .inputs()
        .chain(model.outputs())
        .find(|occurrence| occurrence.content_id().is_none())
        .expect("fixture keeps an unavailable occurrence");
    assert_eq!(unavailable.evidence(), Evidence::Unavailable);
    assert!(unavailable.content().is_none());
    assert!(unavailable
        .content_markdown()
        .contains("Content unavailable"));
    assert!(unavailable.markdown().contains("Evidence: Unavailable"));

    // Diagnostics exported for the same broken snapshot are preserved.
    let markdown = access.markdown_execution();
    assert!(markdown.contains("## Diagnostics"));
    assert!(markdown.contains("Line 2: malformed record"));
    assert!(markdown.contains("Line 3: unknown new_version"));

    // A retained occurrence with a body keeps recorded evidence and content.
    let available = load("gev", "gev/need/events.jsonl");
    let recorded = available
        .access()
        .rounds()
        .nth(1)
        .unwrap()
        .inputs()
        .nth(1)
        .unwrap();
    assert_eq!(recorded.evidence(), Evidence::Recorded);
    assert!(recorded
        .content()
        .unwrap()
        .as_str()
        .is_some_and(|text| text.contains("fixture data")));

    // Missing counterpart/result gaps remain visible on the activity resource.
    let window = load("codex", "window.jsonl");
    let missing_result = window
        .access()
        .activities()
        .find(|activity| activity.gaps().contains(&"missing result".to_string()))
        .expect("window fixture has an open tool call");
    assert_eq!(missing_result.status(), super::semantic::Status::Incomplete);
    assert!(missing_result.markdown().contains("Gap: missing result"));
}

#[test]
fn activity_and_round_specific_context_occurrence_stay_distinct() {
    let s = load("gev", "gev/need/events.jsonl");
    let access = s.access();
    let model_ids: Vec<_> = access.rounds().map(|round| round.id().to_owned()).collect();
    assert_eq!(model_ids.len(), 2);

    let round1 = access.round(&model_ids[0]).unwrap();
    let round2 = access.round(&model_ids[1]).unwrap();
    assert_eq!(round1.number(), 1);
    assert_eq!(round2.number(), 2);

    let first = round1.inputs().next().unwrap();
    let retained = round2.inputs().next().unwrap();
    assert_eq!(first.content_id(), retained.content_id());
    assert_ne!(first.line(), retained.line());
    assert_eq!(first.round_id(), model_ids[0]);
    assert_eq!(retained.round_id(), model_ids[1]);
    assert_eq!(first.direction(), ContextDirection::Input);
    assert_eq!(first.index(), 0);
    assert_eq!(retained.index(), 0);
    assert_ne!(first.round_number(), retained.round_number());

    // An output occurrence in one round and its retained input in the next
    // share content, not identity.
    let output = round1.occurrence(ContextDirection::Output, 0).unwrap();
    let repeated_input = round2.occurrence(ContextDirection::Input, 2).unwrap();
    assert_eq!(output.content_id(), repeated_input.content_id());
    assert_ne!(output.round_id(), repeated_input.round_id());
    assert_ne!(output.direction(), repeated_input.direction());

    // Original activity access is separate from the occurrence in a round.
    let original = access.activity(&model_ids[0]).unwrap();
    assert_eq!(original.id(), model_ids[0]);
    assert_eq!(original.round_number(), Some(1));
    assert_eq!(first.occurrence().line, first.line());
    assert!(first.content().is_some());
    assert!(matches!(
        output.semantic().content,
        Content::Tool(_) | Content::Message(_)
    ));

    // Round occurrence lookup honors direction and bounds.
    assert!(round2.occurrence(ContextDirection::Input, 99).is_none());
    assert!(access
        .context_occurrence(&model_ids[1], ContextDirection::Input, 3)
        .is_some());
    assert!(access
        .context_occurrence(&model_ids[1], ContextDirection::Input, 4)
        .is_none());
}

#[test]
fn markdown_preserves_original_markdown_whitespace_and_nested_fences() {
    let original = "# Heading\n\n- one\n- two\n\n    indented code\n\n```rust\nfn main() {}\n```\n\n````markdown\n```inner\ninside\n```\n````\n\ntrailing spaces   \nlast line";
    let mut reader = sender("codex", "tests/fixtures/codex.jsonl");
    push(
        &mut reader,
        json!({
            "type":"response_item",
            "metadata":{"history_sequence":1},
            "payload":{"type":"message","role":"user","content":[{"type":"input_text","text":original}]}
        }),
    );
    let s = reader.finish();
    let access = s.access();
    let id = access.activity_ids().next().unwrap().to_owned();
    let content = access.markdown_activity_content(&id).unwrap();
    assert!(content.contains(original), "{content}");
    let full = access.markdown_activity(&id).unwrap();
    assert!(full.contains(original), "{full}");
    assert!(!full.contains('\u{fffd}'), "{full}");
    assert!(!full.contains("────"), "{full}");
    assert!(!full.contains("j/k scroll"), "{full}");
}

#[test]
fn structured_tool_content_is_readable_and_fences_are_safe() {
    let nested = "```out\nline one\n```\nstill output";
    let mut reader = sender("codex", "tests/fixtures/codex.jsonl");
    for row in [
        json!({
            "type":"response_item",
            "metadata":{"history_sequence":1},
            "payload":{
                "type":"function_call",
                "call_id":"call",
                "name":"shell",
                "arguments": json!({
                    "path":"src/lib.rs",
                    "cmd":"echo one\necho two",
                    "nested":{"count":2,"ok":true}
                }).to_string()
            }
        }),
        json!({
            "type":"response_item",
            "metadata":{"history_sequence":2},
            "payload":{
                "type":"function_call_output",
                "call_id":"call",
                "output":[{"type":"text","text":nested}]
            }
        }),
    ] {
        push(&mut reader, row);
    }
    let s = reader.finish();
    let access = s.access();
    let id = access
        .activities()
        .find(|activity| matches!(activity.kind(), Kind::Tool))
        .unwrap()
        .id()
        .to_owned();
    let activity = access.activity(&id).unwrap();
    let Content::Tool(tool) = activity.content() else {
        panic!("tool activity");
    };
    let Data::Object(fields) = tool.calls[0].arguments.as_ref().unwrap() else {
        panic!("structured tool arguments");
    };
    assert_eq!(fields["path"].text(), Some("src/lib.rs"));
    assert_eq!(
        tool.calls[0].command(),
        Some(super::semantic::Command::Line("echo one\necho two"))
    );

    let markdown = access.markdown_activity(&id).unwrap();
    assert!(markdown.contains("- `path`: src/lib.rs"), "{markdown}");
    assert!(markdown.contains("- `cmd`:"), "{markdown}");
    assert!(markdown.contains("echo one\necho two"), "{markdown}");
    assert!(markdown.contains("\"count\": 2"), "{markdown}");
    assert!(markdown.contains("\"ok\": true"), "{markdown}");
    // The result contains a three-backtick fence, so the wrapper needs four.
    assert!(
        markdown.contains("````text\n```out\nline one\n```\nstill output\n````"),
        "{markdown}"
    );
}

#[test]
fn complete_execution_markdown_keeps_order_identity_and_has_no_ui_artifacts() {
    let s = load("codex", "codex.jsonl");
    let access = s.access();
    let ids: Vec<String> = access.activity_ids().map(str::to_owned).collect();
    assert_eq!(ids.len(), 169);
    let markdown = access.markdown_execution();

    let mut cursor = 0usize;
    for (index, id) in ids.iter().enumerate() {
        let needle = format!("- Activity ID: `{id}`");
        let position = markdown[cursor..]
            .find(&needle)
            .unwrap_or_else(|| panic!("activity {} {id} missing from execution export", index + 1))
            + cursor;
        assert!(position >= cursor);
        cursor = position + needle.len();
    }
    // Representative body content from the end of the recording is present too.
    assert!(markdown.contains("sample output 24"));
    assert!(markdown.contains("## Session records"));
    for artifact in [
        "────",
        "j/k scroll",
        "Home/End",
        "Metadata [",
        "Waiting for pinned item",
        "Observed · 1/",
        "no event selected",
        "\u{fffd}",
    ] {
        assert!(
            !markdown.contains(artifact),
            "UI artifact {artifact:?} leaked"
        );
    }
}

#[test]
fn context_markdown_preserves_round_order_boundaries_and_repetition() {
    let s = load("gev", "gev/need/events.jsonl");
    let access = s.access();
    let round1 = access.rounds().next().unwrap();
    let round1_user = round1.occurrence(ContextDirection::Input, 1).unwrap();
    let markdown = access.markdown_context();

    let round1_at = markdown.find("## Round 01").unwrap();
    let round2_at = markdown.find("## Round 02").unwrap();
    assert!(round1_at < round2_at);
    let second = &markdown[round2_at..];
    let input_headings = [
        "#### Input 1 · system",
        "#### Input 2 · user",
        "#### Input 3 · assistant",
        "#### Input 4 · user",
    ];
    let mut previous = 0usize;
    for heading in input_headings {
        let found = second
            .find(heading)
            .unwrap_or_else(|| panic!("missing {heading}"));
        assert!(found >= previous, "{heading} out of order");
        previous = found;
    }

    let content_id = round1_user.content_id().unwrap();
    let marker = format!("Content ID: `{content_id}`");
    assert!(
        markdown.matches(&marker).count() >= 2,
        "retained content was deduplicated"
    );

    // The same content in a later round keeps a distinct occurrence document.
    let round2 = access.round(access.rounds().nth(1).unwrap().id()).unwrap();
    let repeated = round2.occurrence(ContextDirection::Input, 1).unwrap();
    assert_eq!(repeated.content_id(), round1_user.content_id());
    let first_doc = round1_user.markdown();
    let repeated_doc = repeated.markdown();
    assert_eq!(round1_user.content_markdown(), repeated.content_markdown());
    assert!(first_doc.contains("Round ID:"));
    assert!(repeated_doc.contains("Round ID:"));
    assert_ne!(first_doc, repeated_doc);
    assert!(first_doc.contains(round1.id()));
    assert!(repeated_doc.contains(round2.id()));

    // Compaction replacement history is also retained across rounds.
    let window = load("codex", "context-window.jsonl");
    let repeated = window.access().markdown_context();
    assert!(
        repeated.matches("Continue").count() >= 2,
        "retained replacement-history content must repeat across rounds"
    );
    assert_eq!(repeated.matches("## Round 01").count(), 1);
    assert_eq!(repeated.matches("## Round 04").count(), 1);
}

#[test]
fn markdown_snapshot_is_coherent_during_incremental_ingestion() {
    let bytes = std::fs::read("tests/fixtures/codex.jsonl").unwrap();
    let split = bytes
        .iter()
        .enumerate()
        .filter(|(_, byte)| **byte == b'\n')
        .nth(19)
        .map(|(index, _)| index + 1)
        .unwrap();
    let mut reader = sender("codex", "tests/fixtures/codex.jsonl");
    reader.push(&bytes[..split]);
    let snapshot = reader.snapshot();
    let access = snapshot.access();
    let old_ids: Vec<String> = access.activity_ids().map(str::to_owned).collect();
    assert!(!old_ids.is_empty());
    let old_markdown = access.markdown_execution();
    for id in &old_ids {
        assert!(old_markdown.contains(id));
    }
    let old_count = old_ids.len();

    let bytes_after = bytes[split..].to_vec();
    reader.push(&bytes_after);
    let snapshot = reader.snapshot();
    let access = snapshot.access();
    assert!(access.info().activity_count > old_count);
    for id in &old_ids {
        assert!(access.activity(id).is_some(), "id {id} moved after append");
    }
    let new_id = access
        .activity_ids()
        .find(|id| !old_ids.iter().any(|old| old == id))
        .expect("new activity after append")
        .to_owned();
    assert!(!old_markdown.contains(&new_id));
    let new_markdown = access.markdown_execution();
    assert!(new_markdown.contains(&new_id));
    assert!(new_markdown.contains(&old_ids[0]));
    // The earlier serialization remained a complete earlier snapshot.
    assert!(!old_markdown.contains(new_id.as_str()));
    let new_count = access.info().activity_count;
    let finished = reader.finish();
    assert_eq!(finished.activities.len(), new_count);
}

#[test]
fn bounded_lightweight_enumeration_and_field_lookup_on_large_fixture() {
    let s = load("codex", "codex.jsonl");
    let access = s.access();
    let ids: Vec<String> = access.activity_ids().map(str::to_owned).collect();
    let target = ids[42].clone();
    let markdown = access.markdown_execution();
    assert!(markdown.len() > 10_000, "fixture should be representative");

    let start = Instant::now();
    let mut observed = 0usize;
    for _ in 0..500 {
        let count = access
            .activities()
            .map(|activity| {
                let _ = activity.status();
                let _ = activity.timing();
                let _ = activity.round_number();
                let _ = activity.records().len();
                activity.links().len()
            })
            .sum::<usize>();
        let field = access.activity(&target).unwrap();
        assert_eq!(field.id(), target);
        assert_eq!(field.records().len(), 2);
        let _ = field.usage();
        observed += count;
    }
    let elapsed = start.elapsed();
    assert!(observed > 0);
    assert!(
        elapsed < Duration::from_secs(2),
        "lightweight access took {elapsed:?}; it must not serialize the session"
    );
}
