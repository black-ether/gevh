use super::*;
use crate::detail_settings::{DetailSettings, SectionKind, SectionState};
use serde_json::json;
use std::path::Path;

fn load(adapter: &str, file: &str) -> Session {
    import(adapter, &Path::new("tests/fixtures").join(file)).unwrap()
}

fn codex_rows(rows: &[Value]) -> Session {
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let mut bytes = String::new();
    for row in rows {
        bytes.push_str(&row.to_string());
        bytes.push('\n');
    }
    reader.push(bytes.as_bytes());
    reader.finish()
}

fn user(seq: u64, text: &str) -> Value {
    json!({
        "type": "response_item",
        "metadata": {"history_sequence": seq},
        "payload": {"type": "message", "role": "user", "content": text}
    })
}

fn assistant(seq: u64, sampled: u64, response: &str, text: &str) -> Value {
    json!({
        "type": "response_item",
        "metadata": {"history_sequence": seq, "sampled_through_sequence": sampled},
        "payload": {
            "type": "message", "role": "assistant", "phase": "final_answer",
            "response_id": response, "content": text
        }
    })
}

fn commentary(seq: u64, sampled: u64, response: &str, text: &str) -> Value {
    json!({
        "type": "response_item",
        "metadata": {"history_sequence": seq, "sampled_through_sequence": sampled},
        "payload": {
            "type": "message", "role": "assistant", "phase": "commentary",
            "response_id": response, "content": text
        }
    })
}

fn usage(response: &str, input: u64, output: u64) -> Value {
    json!({
        "type": "token_usage_record",
        "payload": {
            "response_id": response,
            "usage": {
                "input_tokens": input,
                "cached_input_tokens": 0,
                "cache_write_input_tokens": 0,
                "output_tokens": output,
                "reasoning_output_tokens": 0,
                "total_tokens": input + output
            }
        }
    })
}

#[test]
fn codex_and_gev_transcripts_include_headers_rounds_and_no_metadata() {
    let codex = load("codex", "codex.jsonl");
    let transcript = codex.markdown().transcript();
    for expected in [
        "# Session",
        "- Title: Unavailable",
        "- Session ID: `id1`",
        "- Harness: Codex",
        "- Started: ",
        "- Duration: ",
        "- Working directory: ",
        "- Model: ",
        "- Harness version: `0.177.3`",
        "- Tokens: ",
        "## Turn 01 · Completed",
        "### Round 01 · Model inference",
        "### Round 42 · Model inference",
        "## Supplementary activities",
        "sample output 24",
        "example 302",
    ] {
        assert!(
            transcript.contains(expected),
            "missing {expected:?}\n{transcript}"
        );
    }
    assert!(!transcript.contains("\n## Metadata"));
    assert!(!transcript.contains("\n### Metadata"));
    assert!(!transcript.contains("- Source: "));
    assert!(transcript.contains("Progress 1"));
    assert!(transcript.contains("Progress 2"));
    let first_progress = transcript.find("Progress 1").unwrap();
    let second_progress = transcript.find("Progress 2").unwrap();
    assert!(first_progress < second_progress);

    let gev = load("gev", "gev/need/events.jsonl");
    let transcript = gev.markdown().transcript();
    for expected in [
        "- Harness: gev",
        "- Model: `fixture`",
        "- Harness version: `0.1.0`",
        "## Turn 01 · Completed · 2 rounds",
        "### Round 01 · Model inference",
        "### Round 02 · Model inference",
        "NEED: lines 2-2",
        "fixture answer",
        "fixture data",
    ] {
        assert!(
            transcript.contains(expected),
            "gev missing {expected:?}\n{transcript}"
        );
    }
    assert!(!transcript.contains("\n## Metadata"));
}

#[test]
fn transcript_uses_authoritative_turn_order_steering_and_turn_usage() {
    let rows = [
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:00.000Z","payload":{"type":"task_started","turn_id":"turn-a"}}),
        user(1, "first request"),
        commentary(2, 1, "r1", "progress before steering"),
        user(3, "steer this"),
        assistant(4, 3, "r2", "first done"),
        usage("r2", 10, 2),
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:02.000Z","payload":{"type":"turn_aborted","turn_id":"turn-a"}}),
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:03.000Z","payload":{"type":"task_started","turn_id":"turn-b"}}),
        user(5, "second request"),
        assistant(6, 5, "r3", "second answer"),
        usage("r3", 20, 3),
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:04.000Z","payload":{"type":"task_complete","turn_id":"turn-b","duration_ms":500}}),
    ];
    let session = codex_rows(&rows);
    let transcript = session.markdown().transcript();
    let turn1 = transcript.find("## Turn 01 · Interrupted").unwrap();
    let round1 = transcript.find("### Round 01").unwrap();
    let round2 = transcript.find("### Round 02").unwrap();
    let steering = transcript.find("steer this").unwrap();
    let turn2 = transcript.find("## Turn 02 · Completed").unwrap();
    let round3 = transcript.find("### Round 03").unwrap();
    assert!(turn1 < round1 && round1 < round2 && round2 < steering);
    assert!(steering < turn2 && turn2 < round3);
    assert!(transcript.contains("## Turn 01 · Interrupted · 2 rounds"));
    assert!(transcript.contains(
        "- Tokens: 10 input · 2 output · 0 cached input · 0 cache write · 0 reasoning · 12 total · partial"
    ));
    assert!(transcript.contains("## Turn 02 · Completed · 1 round"));
    assert!(transcript.contains(
        "- Tokens: 20 input · 3 output · 0 cached input · 0 cache write · 0 reasoning · 23 total"
    ));
    assert!(
        transcript.contains(
            "- Tokens: 30 input · 5 output · 0 cached input · 0 cache write · 0 reasoning · 35 total · partial"
        ),
        "{transcript}"
    );
    assert!(transcript.contains("Progress 1"));
}

#[test]
fn transcript_preserves_command_language_and_poll_status() {
    let rows = [
        user(1, "run long task"),
        json!({
            "timestamp": "2026-01-01T00:00:01.000Z",
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call",
                "turn_id": "t1",
                "name": "exec",
                "call_id": "call-a",
                "input": "text(await tools.exec_command({cmd:\"echo one\",yield_time_ms:1000})); text(await tools.write_stdin({session_id:42,chars:\"\",max_output_tokens:100}));"
            }
        }),
        json!({
            "timestamp": "2026-01-01T00:00:02.000Z",
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call_output",
                "turn_id": "t1",
                "call_id": "call-a",
                "output": [
                    {"type":"input_text","text":"Script completed\nWall time 1.250 seconds\nOutput:\n"},
                    {"type":"input_text","text":json!({"chunk_id":"c1","wall_time_seconds":1.0,"session_id":42,"output":"partial"}).to_string()},
                    {"type":"input_text","text":json!({"chunk_id":"p1","wall_time_seconds":0.2,"exit_code":0,"output":"poll done"}).to_string()}
                ]
            }
        }),
    ];
    let session = codex_rows(&rows);
    let transcript = session.markdown().transcript();
    for expected in [
        "```bash",
        "echo one",
        "Poll · Write stdin",
        "Poll status · Completed",
        "Outcome ·",
        "Exit 0",
    ] {
        assert!(
            transcript.contains(expected),
            "missing {expected:?}\n{transcript}"
        );
    }
    assert!(
        transcript.contains("```bash\necho one\n```"),
        "{transcript}"
    );
}

#[test]
fn transcript_settings_open_fold_hide_and_nested_details() {
    let session = load("codex", "codex.jsonl");
    let mut settings = DetailSettings::default();

    settings.set_section(SectionKind::Progress, SectionState::Hide);
    let hidden = super::transcript_with_settings(&session, &settings);
    assert!(!hidden.contains("Progress 1"), "{hidden}");
    assert!(
        !hidden.contains("<summary>Progress 1</summary>"),
        "{hidden}"
    );

    settings.set_section(SectionKind::Progress, SectionState::Fold);
    let folded = super::transcript_with_settings(&session, &settings);
    assert!(folded.contains("<summary>Progress 1</summary>"), "{folded}");
    assert!(folded.contains("</details>"), "{folded}");

    settings.set_section(SectionKind::Progress, SectionState::Open);
    let open = super::transcript_with_settings(&session, &settings);
    assert!(!open.contains("<summary>Progress 1</summary>"), "{open}");
    assert!(open.contains("Progress 1"));

    // Execution and Poll child sections both fold: the child must stay inside
    // its folded parent instead of escaping to top level.
    let rows = [
        user(1, "run long task"),
        json!({
            "timestamp": "2026-01-01T00:00:01.000Z",
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call",
                "turn_id": "t1",
                "name": "exec",
                "call_id": "call-a",
                "input": "text(await tools.exec_command({cmd:\"echo one\",yield_time_ms:1000})); text(await tools.write_stdin({session_id:42,chars:\"\"}));"
            }
        }),
        json!({
            "timestamp": "2026-01-01T00:00:02.000Z",
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call_output",
                "turn_id": "t1",
                "call_id": "call-a",
                "output": [
                    {"type":"input_text","text":"Script completed\nWall time 1.250 seconds\nOutput:\n"},
                    {"type":"input_text","text":json!({"chunk_id":"c1","wall_time_seconds":1.0,"session_id":42,"output":"partial"}).to_string()},
                    {"type":"input_text","text":json!({"chunk_id":"p1","wall_time_seconds":0.2,"exit_code":0,"output":"poll done"}).to_string()}
                ]
            }
        }),
    ];
    let nested_session = codex_rows(&rows);
    let mut settings = DetailSettings::default();
    settings.set_section(SectionKind::Execution, SectionState::Fold);
    let transcript = super::transcript_with_settings(&nested_session, &settings);
    let execution_summary = transcript
        .find("<summary>Execution · exec</summary>")
        .unwrap_or_else(|| panic!("missing execution summary\n{transcript}"));
    let poll_summary = transcript
        .find("<summary>Poll · Write stdin</summary>")
        .unwrap_or_else(|| panic!("missing poll summary\n{transcript}"));
    assert!(
        execution_summary < poll_summary,
        "child escaped folded parent\n{transcript}"
    );
    let mut depth = 0i32;
    let mut poll_depth = None;
    let mut cursor = 0usize;
    while cursor < transcript.len() {
        let open = transcript[cursor..].find("<details>").map(|i| cursor + i);
        let close = transcript[cursor..].find("</details>").map(|i| cursor + i);
        match (open, close) {
            (Some(open), Some(close)) if open < close => {
                depth += 1;
                if open < poll_summary {
                    poll_depth = Some(depth);
                }
                cursor = open + "<details>".len();
            }
            (_, Some(close)) => {
                depth -= 1;
                assert!(depth >= 0, "unbalanced nested details\n{transcript}");
                cursor = close + "</details>".len();
            }
            (Some(open), None) => {
                depth += 1;
                if open < poll_summary {
                    poll_depth = Some(depth);
                }
                cursor = open + "<details>".len();
            }
            (None, None) => break,
        }
        if cursor > poll_summary && poll_depth.is_some() {
            // Keep scanning to verify final balance.
        }
    }
    assert_eq!(depth, 0, "unbalanced nested details\n{transcript}");
    assert!(
        poll_depth.unwrap_or(0) >= 2,
        "poll section not nested inside execution details (depth {poll_depth:?})\n{transcript}"
    );
}

#[test]
fn supplementary_content_appears_once_and_no_round_session_has_content() {
    let standalone = json!({"type":"response_item","payload":{"type":"message","role":"user","content":"genuine standalone user activity"}});
    let orphan = json!({"type":"event_msg","payload":{"type":"item_completed","item":{"id":"orphan-file","type":"FileChange","status":"completed","stdout":"orphan-evidence","changes":{"src/orphan.rs":{"type":"update","unified_diff":"+orphan"}}}}});
    let with_rounds = codex_rows(&[
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        user(1, "request"),
        assistant(2, 1, "r1", "answer"),
        orphan.clone(),
    ]);
    assert!(with_rounds.access().rounds().next().is_some());
    let transcript = with_rounds.markdown().transcript();
    assert_eq!(transcript.matches("## Supplementary activities").count(), 1);
    assert_eq!(
        transcript.matches("src/orphan.rs").count(),
        1,
        "{transcript}"
    );
    assert_eq!(
        transcript.matches("orphan-evidence").count(),
        1,
        "{transcript}"
    );

    let no_rounds = codex_rows(&[orphan, standalone]);
    assert_eq!(no_rounds.access().rounds().count(), 0);
    let transcript = no_rounds.markdown().transcript();
    assert!(
        transcript.contains("## Supplementary activities"),
        "{transcript}"
    );
    assert!(
        transcript.contains("genuine standalone user activity"),
        "{transcript}"
    );
    assert!(transcript.contains("src/orphan.rs"), "{transcript}");
    assert!(!transcript.contains("### Round "), "{transcript}");
    assert_eq!(
        transcript
            .matches("genuine standalone user activity")
            .count(),
        1,
        "{transcript}"
    );
    assert_eq!(
        transcript.matches("src/orphan.rs").count(),
        1,
        "{transcript}"
    );
    assert!(transcript.contains("<summary>Supplementary activities</summary>"));
}

#[test]
fn transcript_reports_recorded_model_effort_version_and_working_directory() {
    let session = codex_rows(&[
        json!({
            "type": "session_meta",
            "timestamp": "2026-01-01T00:00:00.000Z",
            "payload": {
                "id": "sess-1",
                "session_id": "sess-1",
                "cwd": "C:/repo",
                "cli_version": "0.179.0"
            }
        }),
        json!({
            "type": "turn_context",
            "timestamp": "2026-01-01T00:00:01.000Z",
            "payload": {
                "turn_id": "t1",
                "cwd": "C:/repo/sub",
                "model": "gpt-test",
                "effort": "high"
            }
        }),
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:02.000Z","payload":{"type":"task_started","turn_id":"t1"}}),
        user(1, "hi"),
        assistant(2, 1, "r1", "hello"),
    ]);
    let transcript = session.markdown().transcript();
    for expected in [
        "- Session ID: `sess-1`",
        "- Thread ID: `sess-1`",
        "- Started: 2026-01-01 00:00:00.000 UTC",
        "- Duration: 0.0 min",
        "- Working directory: `C:/repo/sub`",
        "- Model: `gpt-test`",
        "- Reasoning effort: `high`",
        "- Harness version: `0.179.0`",
    ] {
        assert!(
            transcript.contains(expected),
            "missing {expected:?}\n{transcript}"
        );
    }
}

#[test]
fn transcript_missing_metadata_is_reported_without_fabrication() {
    let transcript = Session::default().markdown().transcript();
    for expected in [
        "# Session",
        "- Title: Unavailable",
        "- Session ID: Unavailable",
        "- Harness: Unavailable",
        "- Started: Unavailable",
        "- Duration: Unavailable",
        "- Working directory: Unavailable",
        "- Model: Unavailable",
        "- Tokens: Unavailable",
    ] {
        assert!(
            transcript.contains(expected),
            "missing {expected:?}\n{transcript}"
        );
    }
    assert!(!transcript.contains("Reasoning effort:"));
    assert!(!transcript.contains("Harness version:"));
    assert!(!transcript.contains("### Round "));
}
