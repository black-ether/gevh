use super::semantic::{Content, DurationSource, Operation, Role, Status, Tokens};
use super::*;
use crate::session::document;
use serde_json::json;
use std::path::Path;
use std::time::Duration;

fn load(file: &str) -> Session {
    import("gev", &Path::new("tests/fixtures/gev/native").join(file)).unwrap()
}

struct RoundSpec {
    messages: Vec<Value>,
    calls: Vec<String>,
}

fn gev_round_session(name: &str, turns: Vec<(&str, Vec<RoundSpec>)>) -> Session {
    let dir = crate::temp::TestDir::new(name);
    let payloads = dir.join("payloads");
    std::fs::create_dir_all(&payloads).unwrap();
    let path = dir.join("events.jsonl");
    let session_id = "cumulative";
    let mut rows = vec![json!({
        "kind":"session_start",
        "session_id":session_id,
        "ts":"2026-01-01T00:00:00Z",
    })];
    let mut request_id = 0usize;
    let turn_count = turns.len();
    for (turn_index, (question, rounds)) in turns.into_iter().enumerate() {
        let turn_id = turn_index + 1;
        let turn_requests = rounds.len();
        rows.push(json!({
            "kind":"turn_start",
            "session_id":session_id,
            "turn_id":turn_id,
            "question":question,
            "ts":"2026-01-01T00:00:00Z",
        }));
        for round in rounds {
            request_id += 1;
            let request_name = format!("payloads/request-{request_id}.json");
            std::fs::write(
                payloads.join(format!("request-{request_id}.json")),
                serde_json::to_vec(&json!({"messages":round.messages,"model":"fixture-model"}))
                    .unwrap(),
            )
            .unwrap();
            rows.push(json!({
                "kind":"request_start",
                "session_id":session_id,
                "turn_id":turn_id,
                "request_id":request_id,
                "payload":request_name,
                "protocol":"openai_chat_completions_shell",
                "ts":"2026-01-01T00:00:01Z",
            }));
            let (response, calls) = if round.calls.is_empty() {
                (
                    json!({
                        "content":"done",
                        "native":{
                            "finish_reason":"stop",
                            "protocol":"openai_chat_completions_shell",
                            "tool_calls":[],
                        },
                    }),
                    Vec::new(),
                )
            } else {
                let tool_calls: Vec<Value> = round
                    .calls
                    .iter()
                    .enumerate()
                    .map(|(position, call_id)| {
                        json!({
                            "provider_call_id":call_id,
                            "name":"shell",
                            "arguments":json!({"command":format!("echo {call_id}")}).to_string(),
                            "ordinal":position,
                            "provider_index":position,
                        })
                    })
                    .collect();
                let event_calls: Vec<Value> = round
                    .calls
                    .iter()
                    .enumerate()
                    .map(|(position, call_id)| {
                        json!({
                            "name":"shell",
                            "ordinal":position,
                            "provider_call_id":call_id,
                        })
                    })
                    .collect();
                (
                    json!({
                        "content":format!("calling {}", round.calls.join(",")),
                        "native":{
                            "finish_reason":"tool_calls",
                            "protocol":"openai_chat_completions_shell",
                            "tool_calls":tool_calls,
                        },
                    }),
                    event_calls,
                )
            };
            let response_name = format!("payloads/response-{request_id}.json");
            std::fs::write(
                payloads.join(format!("response-{request_id}.json")),
                serde_json::to_vec(&response).unwrap(),
            )
            .unwrap();
            rows.push(json!({
                "kind":"request_end",
                "session_id":session_id,
                "turn_id":turn_id,
                "request_id":request_id,
                "response":response_name,
                "protocol":"openai_chat_completions_shell",
                "finish_reason":if calls.is_empty() { "stop" } else { "tool_calls" },
                "tool_calls":calls,
                "status":200,
                "outcome":"completed",
                "duration_ms":1,
                "ts":"2026-01-01T00:00:02Z",
            }));
        }
        rows.push(json!({
            "kind":"turn_end",
            "session_id":session_id,
            "turn_id":turn_id,
            "outcome":"answered",
            "requests":turn_requests,
            "ts":"2026-01-01T00:00:03Z",
        }));
    }
    rows.push(json!({
        "kind":"session_end",
        "session_id":session_id,
        "requests":request_id,
        "turns":turn_count,
        "ts":"2026-01-01T00:00:04Z",
    }));
    let bytes: String = rows.iter().map(|row| format!("{row}\n")).collect();
    std::fs::write(&path, bytes).unwrap();
    import("gev", &path).unwrap()
}

fn cumulative_tool_session(rounds: usize) -> Session {
    let mut specs = Vec::new();
    for round in 1..=rounds {
        let mut messages = vec![
            json!({"role":"system","content":"system"}),
            json!({"role":"user","content":"Run cumulative tool rounds"}),
        ];
        for done in 1..round {
            messages.push(json!({"role":"assistant","content":format!("step {done}")}));
            messages.push(json!({
                "role":"tool",
                "tool_call_id":format!("call-{done}"),
                "content":format!("output {done}"),
            }));
        }
        let calls = if round < rounds {
            vec![format!("call-{round}")]
        } else {
            Vec::new()
        };
        specs.push(RoundSpec { messages, calls });
    }
    gev_round_session(
        "native-cumulative-tool-results",
        vec![("Run cumulative tool rounds", specs)],
    )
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

fn tool_id_by_call(session: &Session, call_id: &str) -> String {
    session
        .activities
        .iter()
        .find(|activity| {
            activity.kind == Kind::Tool
                && record_value(activity, "provider_call_id").as_deref() == Some(call_id)
        })
        .unwrap_or_else(|| panic!("missing tool for {call_id}"))
        .id
        .clone()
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
fn native_cumulative_snapshots_consume_only_new_tool_results() {
    let session = cumulative_tool_session(11);
    assert!(session.diagnostics.is_empty(), "{:?}", session.diagnostics);
    let rounds: Vec<_> = session.access().rounds().collect();
    assert_eq!(rounds.len(), 11);
    for (index, round) in rounds.iter().enumerate() {
        let number = index + 1;
        let consumed_tools: Vec<_> = round
            .consumed_inputs()
            .filter(|input| input.role() == "tool_output")
            .collect();
        if number == 1 {
            assert!(
                consumed_tools.is_empty(),
                "round 1: {:?}",
                consumed_tools
                    .iter()
                    .map(|input| input.reference())
                    .collect::<Vec<_>>()
            );
            continue;
        }
        let expected_call = format!("call-{}", number - 1);
        assert_eq!(
            consumed_tools.len(),
            1,
            "round {number} should consume only {:?}, got {:?}",
            expected_call,
            consumed_tools
                .iter()
                .map(|input| input.reference())
                .collect::<Vec<_>>()
        );
        let consumed = consumed_tools[0];
        assert_eq!(
            consumed.reference(),
            Some(format!("call:{expected_call}").as_str())
        );
        assert_eq!(
            consumed.origin_execution_id(),
            Some(tool_id_by_call(&session, &expected_call).as_str()),
            "round {number} result should link to its producing execution"
        );
    }
    let last = rounds.last().unwrap();
    let consumed: Vec<_> = last
        .consumed_inputs()
        .filter(|input| input.role() == "tool_output")
        .collect();
    assert_eq!(consumed.len(), 1);
    assert_eq!(consumed[0].reference(), Some("call:call-10"));
}

#[test]
fn native_replayed_history_in_later_turn_consumes_no_tool_results() {
    let system = json!({"role":"system","content":"system"});
    let first_user = json!({"role":"user","content":"first question"});
    let assistant = json!({"role":"assistant","content":"step 1"});
    let first_result = json!({
        "role":"tool",
        "tool_call_id":"call-replay",
        "content":"replayed output",
    });
    let second_user = json!({"role":"user","content":"second question"});
    let session = gev_round_session(
        "native-replay-tool-results",
        vec![
            (
                "first question",
                vec![
                    RoundSpec {
                        messages: vec![system.clone(), first_user.clone()],
                        calls: vec!["call-replay".into()],
                    },
                    RoundSpec {
                        messages: vec![
                            system.clone(),
                            first_user.clone(),
                            assistant.clone(),
                            first_result.clone(),
                        ],
                        calls: Vec::new(),
                    },
                ],
            ),
            (
                "second question",
                vec![RoundSpec {
                    messages: vec![system, first_user, assistant, first_result, second_user],
                    calls: Vec::new(),
                }],
            ),
        ],
    );
    assert!(session.diagnostics.is_empty(), "{:?}", session.diagnostics);
    let rounds: Vec<_> = session.access().rounds().collect();
    assert_eq!(rounds.len(), 3);
    assert_eq!(
        rounds[1]
            .consumed_inputs()
            .filter(|input| input.role() == "tool_output")
            .count(),
        1
    );
    assert_eq!(
        rounds[2]
            .consumed_inputs()
            .filter(|input| input.role() == "tool_output")
            .count(),
        0
    );
}

#[test]
fn native_identical_tool_output_text_keeps_distinct_call_identities() {
    let system = json!({"role":"system","content":"system"});
    let user = json!({"role":"user","content":"run two calls"});
    let assistant = json!({"role":"assistant","content":"step 1"});
    let session = gev_round_session(
        "native-duplicate-tool-output",
        vec![(
            "run two calls",
            vec![
                RoundSpec {
                    messages: vec![system.clone(), user.clone()],
                    calls: vec!["call-a".into(), "call-b".into()],
                },
                RoundSpec {
                    messages: vec![
                        system,
                        user,
                        assistant,
                        json!({"role":"tool","tool_call_id":"call-a","content":"same output"}),
                        json!({"role":"tool","tool_call_id":"call-b","content":"same output"}),
                    ],
                    calls: Vec::new(),
                },
            ],
        )],
    );
    assert!(session.diagnostics.is_empty(), "{:?}", session.diagnostics);
    let rounds: Vec<_> = session.access().rounds().collect();
    let consumed: Vec<_> = rounds[1]
        .consumed_inputs()
        .filter(|input| input.role() == "tool_output")
        .collect();
    assert_eq!(consumed.len(), 2);
    let references: Vec<_> = consumed.iter().map(|input| input.reference()).collect();
    assert_eq!(references, [Some("call:call-a"), Some("call:call-b")]);
    for input in &consumed {
        assert_eq!(input.content().and_then(Value::as_str), Some("same output"));
    }
    let first_origin = consumed[0].origin_execution_id().unwrap();
    let second_origin = consumed[1].origin_execution_id().unwrap();
    assert_eq!(first_origin, tool_id_by_call(&session, "call-a"));
    assert_eq!(second_origin, tool_id_by_call(&session, "call-b"));
    assert_ne!(first_origin, second_origin);
}

#[test]
fn native_reused_call_id_with_new_content_is_consumed_again() {
    let system = json!({"role":"system","content":"system"});
    let first_user = json!({"role":"user","content":"first question"});
    let first_assistant = json!({"role":"assistant","content":"step 1"});
    let old_result = json!({
        "role":"tool",
        "tool_call_id":"call-reuse",
        "content":"old output",
    });
    let second_user = json!({"role":"user","content":"second question"});
    let second_assistant = json!({"role":"assistant","content":"step 2"});
    let new_result = json!({
        "role":"tool",
        "tool_call_id":"call-reuse",
        "content":"new output",
    });
    let session = gev_round_session(
        "native-reused-call-id",
        vec![
            (
                "first question",
                vec![
                    RoundSpec {
                        messages: vec![system.clone(), first_user.clone()],
                        calls: vec!["call-reuse".into()],
                    },
                    RoundSpec {
                        messages: vec![
                            system.clone(),
                            first_user.clone(),
                            first_assistant.clone(),
                            old_result.clone(),
                        ],
                        calls: Vec::new(),
                    },
                ],
            ),
            (
                "second question",
                vec![
                    RoundSpec {
                        messages: vec![
                            system.clone(),
                            first_user.clone(),
                            first_assistant.clone(),
                            old_result.clone(),
                            second_user.clone(),
                        ],
                        calls: vec!["call-reuse".into()],
                    },
                    RoundSpec {
                        messages: vec![
                            system,
                            first_user,
                            first_assistant,
                            old_result,
                            second_user,
                            second_assistant,
                            new_result,
                        ],
                        calls: Vec::new(),
                    },
                ],
            ),
        ],
    );
    assert!(session.diagnostics.is_empty(), "{:?}", session.diagnostics);
    let tools: Vec<_> = session
        .activities
        .iter()
        .filter(|activity| activity.kind == Kind::Tool)
        .collect();
    assert_eq!(tools.len(), 2, "one tool execution per turn");
    let rounds: Vec<_> = session.access().rounds().collect();
    assert_eq!(rounds.len(), 4);
    let consumed: Vec<_> = rounds[3]
        .consumed_inputs()
        .filter(|input| input.role() == "tool_output")
        .collect();
    assert_eq!(consumed.len(), 1);
    assert_eq!(consumed[0].reference(), Some("call:call-reuse"));
    assert_eq!(
        consumed[0].content().and_then(Value::as_str),
        Some("new output")
    );
    let origin = consumed[0].origin_execution_id().unwrap();
    let first_turn_tool = tool_id_by_call(&session, "call-reuse");
    assert_ne!(origin, first_turn_tool);
    assert!(session
        .activities
        .iter()
        .any(|activity| activity.id == origin && activity.turn.as_deref() == Some("2")));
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
