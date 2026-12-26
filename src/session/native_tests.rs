use super::semantic::{Content, DurationSource, Operation, Role, Status, Tokens};
use super::*;
use crate::session::document;
use serde_json::json;
use std::path::Path;
use std::time::Duration;

fn load(file: &str) -> Session {
    import("gev", &Path::new("tests/fixtures/gev/native").join(file)).unwrap()
}

fn record_value(activity: &Activity, key: &str) -> Option<String> {
    activity.records.iter().rev().find_map(|record| {
        record.native.get(key).and_then(|value| match value {
            Value::String(text) => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        })
    })
}

fn tool_call_id(session: &Session, activity: &Activity) -> Option<String> {
    let occurrence = activity
        .details
        .iter()
        .find(|occurrence| occurrence.role == "tool_call")?;
    let value = session.content_value(occurrence.content_id.as_deref()?)?;
    value["provider_call_id"].as_str().map(str::to_owned)
}

#[test]
fn native_fixture_correlates_tool_command_and_result_by_recorded_ids() {
    let session = load("basic/events.jsonl");
    assert!(session.diagnostics.is_empty());
    assert_eq!(session.turns.len(), 1);
    assert_eq!(
        session
            .execution()
            .filter(|activity| activity.kind == Kind::Model)
            .count(),
        2
    );
    assert_eq!(
        session
            .execution()
            .filter(|activity| activity.kind == Kind::Tool)
            .count(),
        1
    );
    assert_eq!(
        session
            .execution()
            .filter(|activity| activity.kind == Kind::Command)
            .count(),
        1
    );

    let model = session
        .execution()
        .find(|activity| activity.kind == Kind::Model)
        .unwrap();
    let model_view = session.semantic_activity(&model.id).unwrap();
    assert_eq!(model_view.status, Status::Completed);
    assert_eq!(
        model_view.duration(),
        Some((Duration::from_millis(4), DurationSource::Recorded))
    );
    assert!(model_view.timing.first_token.is_some());
    let Content::Model(first_model) = model_view.content else {
        panic!("model content")
    };
    assert_eq!(
        first_model.usage.unwrap(),
        Tokens {
            input: Some(120),
            output: Some(24),
            cached_input: None,
            cache_write: None,
            reasoning: Some(12),
            total: None,
        }
    );
    assert_eq!(first_model.outputs[0].role, Role::Commentary);
    assert_eq!(
        first_model.reasoning[0].parts.as_deref(),
        Some(&["Check the fixture output with a simple command."][..])
    );

    let final_model = session
        .execution()
        .filter(|activity| activity.kind == Kind::Model)
        .nth(1)
        .unwrap();
    let Content::Model(final_view) = session.semantic_activity(&final_model.id).unwrap().content
    else {
        panic!("final model content")
    };
    assert_eq!(final_view.outputs[0].role, Role::FinalAnswer);
    assert_eq!(
        final_view.outputs[0].body.parts.as_deref(),
        Some(&["The fixture printed alpha and beta."][..])
    );

    let tool = session
        .execution()
        .find(|activity| activity.kind == Kind::Tool)
        .unwrap();
    let command = session
        .execution()
        .find(|activity| activity.kind == Kind::Command)
        .unwrap();
    assert!(matches!(
        tool.links.as_slice(),
        [Link::Parent { parent, evidence: Evidence::Recorded }] if parent == &model.id
    ));
    assert!(matches!(
        command.links.as_slice(),
        [Link::Parent { parent, evidence: Evidence::Recorded }] if parent == &tool.id
    ));

    let tool_view = session.semantic_activity(&tool.id).unwrap();
    assert_eq!(tool_view.status, Status::Completed);
    let Content::Tool(tool_content) = tool_view.content else {
        panic!("tool content")
    };
    assert_eq!(tool_content.name, Some("shell"));
    assert_eq!(tool_content.calls.len(), 1);
    assert_eq!(
        tool_content.calls[0].command(),
        Some(semantic::Command::Line("printf 'alpha\\nbeta\\n'"))
    );
    assert_eq!(tool_content.results.len(), 1);
    let result_text = match tool_content.results[0].parts.as_ref().unwrap().as_slice() {
        [semantic::Part::Text(text)] => text.to_string(),
        other => panic!("unexpected result parts: {other:?}"),
    };
    assert!(result_text.contains("alpha\nbeta"), "{result_text}");
    assert_eq!(
        record_value(tool, "provider_call_id").as_deref(),
        Some("call_basic_1")
    );

    let command_view = session.semantic_activity(&command.id).unwrap();
    assert_eq!(command_view.status, Status::Completed);
    assert_eq!(
        command_view.duration(),
        Some((Duration::from_millis(25), DurationSource::Recorded))
    );
    let Content::Shell(shell) = command_view.content else {
        panic!("shell content")
    };
    assert_eq!(shell.shell, Some("bash"));
    assert_eq!(
        shell.command,
        Some(semantic::Command::Line("printf 'alpha\\nbeta\\n'"))
    );
    assert_eq!(shell.exit_code, Some(0));
    let output = match shell.output.as_deref().unwrap() {
        [semantic::Part::Text(text)] => text.to_string(),
        other => panic!("unexpected shell output: {other:?}"),
    };
    assert!(output.contains("alpha\nbeta"), "{output}");

    let execution = session.access().execution(&tool.id).unwrap();
    assert_eq!(execution.call_id().as_deref(), Some("call_basic_1"));
    assert_eq!(execution.invocation_id().as_deref(), Some("1"));
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 1);
    let operation = operations[0].command().expect("command operation");
    assert_eq!(operation.script(), Some("printf 'alpha\\nbeta\\n'"));
    assert_eq!(operation.native().unwrap().id(), command.id);
    assert_eq!(operation.exit_code(), Some(0));
    assert_eq!(
        operation.duration(),
        Some((Duration::from_millis(25), DurationSource::Recorded))
    );

    // The result delivered in the next request is correlated by tool_call_id
    // and consumed as recorded context, not by source-line adjacency.
    let round_two = session.access().rounds().nth(1).unwrap();
    let tool_input = round_two
        .inputs()
        .find(|input| input.role() == "tool_output")
        .expect("tool result context input");
    assert_eq!(tool_input.reference().as_deref(), Some("call:call_basic_1"));
    let consumers = execution.result_consumers();
    assert_eq!(consumers.len(), 1);
    assert_eq!(consumers[0].attribution(), ConsumptionAttribution::Recorded);
    assert_eq!(
        consumers[0].round_id(),
        Some(round_two.id()),
        "result consumption points at the next round"
    );

    let detail = document::execution(&session, &execution);
    let detail_text: String = detail
        .blocks
        .iter()
        .filter_map(|block| document::block_text(&block.kind))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(detail_text.contains("printf 'alpha"), "{detail_text}");
    assert!(detail_text.contains("alpha\nbeta"), "{detail_text}");
    assert!(detail_text.contains("Exit code"), "{detail_text}");
    assert!(detail_text.contains("25 ms"), "{detail_text}");

    let markdown = session.markdown().execution();
    for expected in [
        "Check the fixture output with a simple command.",
        "Inspecting the fixture output.",
        "printf 'alpha\\nbeta\\n'",
        "The fixture printed alpha and beta.",
        "Tokens",
    ] {
        assert!(
            markdown.contains(expected),
            "missing {expected:?}\n{markdown}"
        );
    }
    assert!(!markdown.contains("function_call"), "{markdown}");
    assert!(!markdown.contains("custom_tool_call"), "{markdown}");
}

#[test]
fn native_parallel_fixture_keeps_invocation_and_completion_order_distinct() {
    let session = load("parallel/events.jsonl");
    assert!(session.diagnostics.is_empty());
    let tools: Vec<_> = session
        .execution()
        .filter(|activity| activity.kind == Kind::Tool)
        .collect();
    let commands: Vec<_> = session
        .execution()
        .filter(|activity| activity.kind == Kind::Command)
        .collect();
    assert_eq!(tools.len(), 3);
    assert_eq!(commands.len(), 3);

    let call_ids: Vec<_> = tools
        .iter()
        .map(|tool| tool_call_id(&session, tool).unwrap())
        .collect();
    assert_eq!(
        call_ids,
        ["call_parallel_1", "call_parallel_2", "call_parallel_3"]
    );
    let commands_in_order: Vec<_> = session
        .execution_order()
        .into_iter()
        .filter(|activity| activity.kind == Kind::Command)
        .map(|activity| {
            let occurrence = activity.details.last().unwrap();
            let value = session
                .content_value(occurrence.content_id.as_deref().unwrap())
                .unwrap();
            value["command"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(
        commands_in_order,
        ["echo one", "echo two", "echo three"],
        "execution bricks stay in invocation/admission order"
    );

    let completion_order: Vec<_> = session
        .raw_records
        .values()
        .filter(|row| row["kind"] == "execution_end")
        .map(|row| row["execution_id"].as_u64().unwrap())
        .collect();
    assert_eq!(completion_order, [3, 2, 1]);
    assert_ne!(completion_order, [1, 2, 3]);

    // Each invocation owns its own command and result even though execution_end
    // rows were recorded in completion order.
    for (index, tool) in tools.iter().enumerate() {
        let provider = format!("call_parallel_{}", index + 1);
        let expected = match index {
            0 => "one",
            1 => "two",
            2 => "three",
            _ => unreachable!(),
        };
        assert_eq!(
            record_value(tool, "provider_call_id").as_deref(),
            Some(provider.as_str())
        );
        let tool_view = session.semantic_activity(&tool.id).unwrap();
        assert_eq!(tool_view.status, Status::Completed);
        let Content::Tool(content) = tool_view.content else {
            panic!("tool content")
        };
        let result_text = match content.results[0].parts.as_ref().unwrap().as_slice() {
            [semantic::Part::Text(text)] => text.to_string(),
            other => panic!("unexpected result parts: {other:?}"),
        };
        assert!(result_text.contains(expected), "{result_text}");
        assert!(matches!(
            tool.links.as_slice(),
            [Link::Parent { parent, evidence: Evidence::Recorded }]
                if parent
                    == session
                        .execution()
                        .find(|activity| activity.kind == Kind::Model)
                        .unwrap()
                        .id
                        .as_str()
        ));
        let command = session
            .execution()
            .find(|activity| {
                activity.kind == Kind::Command
                    && matches!(
                        activity.links.as_slice(),
                        [Link::Parent { parent, .. }] if parent == &tool.id
                    )
            })
            .expect("command owned by this invocation");
        let Content::Shell(shell) = session.semantic_activity(&command.id).unwrap().content else {
            panic!("shell content")
        };
        assert_eq!(
            shell.command,
            Some(semantic::Command::Line(match index {
                0 => "echo one",
                1 => "echo two",
                2 => "echo three",
                _ => unreachable!(),
            }))
        );
        let output = match shell.output.as_deref().unwrap() {
            [semantic::Part::Text(text)] => text.to_string(),
            other => panic!("unexpected shell output: {other:?}"),
        };
        assert!(output.contains(expected), "{output}");
        assert!(output.contains("Exit code") || output.contains(expected));
    }

    let wall = super::wall_projection(&session);
    let model_id = session
        .execution()
        .find(|activity| activity.kind == Kind::Model)
        .unwrap()
        .id
        .clone();
    assert_eq!(wall.bricks.len(), 5, "{:?}", wall.bricks);
    assert_eq!(wall.bricks[0], model_id);
    for (index, tool) in tools.iter().enumerate() {
        assert_eq!(wall.bricks[index + 1], tool.id);
        let action = wall.action(&tool.id).expect("merged Action brick");
        assert_eq!(action.evidence, Evidence::Recorded);
        assert_eq!(
            wall.slot_of(&action.command),
            Some(index + 1),
            "command shares its invocation's brick slot"
        );
        assert_eq!(
            session.semantic_activity(&action.command).unwrap().label,
            "Shell command"
        );
    }
}

#[test]
fn native_files_fixture_renders_file_changes_and_line_stats() {
    let session = load("files/events.jsonl");
    assert!(session.diagnostics.is_empty());
    let files = session
        .execution()
        .find(|activity| activity.kind == Kind::FileChange)
        .expect("file change activity");
    let view = session.semantic_activity(&files.id).unwrap();
    assert_eq!(view.status, Status::Completed);
    let Content::Files(content) = view.content else {
        panic!("files content")
    };
    let changes = content.changes.as_ref().unwrap();
    assert_eq!(changes.len(), 3);
    assert_eq!(
        (changes[0].path, changes[0].operation.as_ref()),
        ("README.md", Some(&Operation::Update))
    );
    assert_eq!(
        (
            changes[0].added_lines,
            changes[0].removed_lines,
            changes[0].binary
        ),
        (Some(1), Some(2), Some(false))
    );
    assert_eq!(
        (changes[1].path, changes[1].operation.as_ref()),
        ("notes/new.txt", Some(&Operation::Add))
    );
    assert_eq!(
        (changes[2].path, changes[2].operation.as_ref()),
        ("old.txt", Some(&Operation::Delete))
    );

    let markdown = session
        .access()
        .activity(&files.id)
        .unwrap()
        .content_markdown();
    for expected in [
        "## Action · Update",
        "- `Path`: README.md",
        "Lines · +1 -2",
        "## Action · Add",
        "- `Path`: notes/new.txt",
        "## Action · Delete",
        "- `Path`: old.txt",
    ] {
        assert!(
            markdown.contains(expected),
            "missing {expected:?}\n{markdown}"
        );
    }
    let wall = super::wall_projection(&session);
    assert!(wall.bricks.contains(&files.id));
    assert!(wall
        .groups
        .values()
        .all(|group| { group.members.iter().all(|member| member.id != files.id) }));
}

#[test]
fn native_incremental_ingestion_matches_offline_import() {
    for file in [
        "basic/events.jsonl",
        "parallel/events.jsonl",
        "files/events.jsonl",
    ] {
        let path = Path::new("tests/fixtures/gev/native").join(file);
        let expected = import("gev", &path).unwrap();
        let mut reader = Ingestor::new("gev", &path).unwrap();
        let mut ids = Vec::new();
        for line in std::fs::read(&path)
            .unwrap()
            .split_inclusive(|byte| *byte == b'\n')
        {
            reader.push(line);
            let snapshot = reader.snapshot();
            for id in &ids {
                assert!(
                    snapshot
                        .activities
                        .iter()
                        .any(|activity| &activity.id == id),
                    "activity ID disappeared in {file}"
                );
            }
            ids = snapshot
                .execution()
                .map(|activity| activity.id.clone())
                .collect();
            assert!(
                snapshot.diagnostics.is_empty(),
                "incremental diagnostics in {file}: {:?}",
                snapshot.diagnostics
            );
        }
        let finished = reader.finish();
        assert_eq!(finished.content, expected.content);
        assert_eq!(
            serde_json::to_value(&finished).unwrap(),
            serde_json::to_value(&expected).unwrap()
        );
    }
}

#[test]
fn legacy_gev_fixtures_keep_their_existing_shape() {
    let direct = import("gev", Path::new("tests/fixtures/gev/direct/events.jsonl")).unwrap();
    assert_eq!(direct.activities.len(), 1);
    assert_eq!(direct.activities[0].kind, Kind::Model);
    let Content::Model(model) = direct.semantic().next().unwrap().content else {
        panic!("legacy model")
    };
    assert_eq!(model.outputs[0].role, Role::Assistant);
    assert!(direct
        .execution()
        .all(|activity| !matches!(activity.kind, Kind::Tool | Kind::Command)));

    let need = import("gev", Path::new("tests/fixtures/gev/need/events.jsonl")).unwrap();
    assert_eq!(need.activities.len(), 3);
    assert_eq!(need.activities[1].kind, Kind::Retrieval);
    assert!(need.diagnostics.is_empty());

    // A manually constructed legacy-shaped request still routes through the
    // legacy branch even with identical event names.
    let dir = crate::temp::TestDir::new("native-legacy-routing");
    let path = dir.join("events.jsonl");
    let rows = [
        json!({"kind":"session_start","session_id":"legacy","ts":"2026-01-01T00:00:00Z"}),
        json!({"kind":"turn_start","session_id":"legacy","turn_id":1,"ts":"2026-01-01T00:00:00Z"}),
        json!({"kind":"request_start","session_id":"legacy","turn_id":1,"request_id":1,"payload":"payloads/missing.json","ts":"2026-01-01T00:00:01Z"}),
        json!({"kind":"request_end","session_id":"legacy","turn_id":1,"request_id":1,"response":"payloads/missing.json","status":200,"outcome":"completed","duration_ms":5,"ts":"2026-01-01T00:00:02Z"}),
    ];
    std::fs::write(
        &path,
        rows.iter()
            .map(|row| format!("{row}\n"))
            .collect::<String>(),
    )
    .unwrap();
    let session = import("gev", &path).unwrap();
    let Content::Model(model) = session.semantic().next().unwrap().content else {
        panic!("legacy model")
    };
    assert_eq!(model.outputs[0].role, Role::Assistant);
    assert!(session
        .execution()
        .all(|activity| !matches!(activity.kind, Kind::Tool | Kind::Command)));
}
