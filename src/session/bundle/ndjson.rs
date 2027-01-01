use super::slice::{Errors, RecordedError};
use super::tools::{hex, round_calls, CallEvidence};
use super::{
    codex, group_rounds, is_codex_session, line_source_ids, recorded_round_duration, round_text,
    saved_answer_round, source_ids, with_turn_id, Only, Passage, Payloads, RoundEvidence,
    SavedSession, Session, Slice,
};
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::io;

pub(super) fn render(
    session: &Session,
    saved: &SavedSession,
    payloads: &Payloads,
    slice: &Slice,
) -> io::Result<String> {
    let codex = is_codex_session(session);
    let (turn_count, turns) = group_rounds(session);
    let narration_blocks =
        super::narration::Narration::read(session, &turns, payloads, slice.selects_narration());
    let picks = slice.resolve(&turns, turn_count, &narration_blocks)?;
    let answer_round = saved_answer_round(&turns, saved, payloads);
    let errors = if slice.whole_round() {
        Errors::read(session, &turns)
    } else {
        Errors::default()
    };
    let mut out = String::new();
    let start = session.records.iter().find(|record| {
        record.event
            == if codex {
                "session_meta"
            } else {
                "session_start"
            }
    });
    let row = start
        .and_then(|record| session.raw_record_value(record.line))
        .unwrap_or(&Value::Null);
    let id = session.native_id().or(saved.id.as_deref());
    let mut ids = source_ids(session, session.records.iter());
    if let Some(id) = id {
        ids.get_or_insert_with(Default::default)
            .insert("session_id", vec![json!(id)]);
    }
    let codex_title = codex.then(|| codex::title(session)).flatten();
    let resolved_title = session.resolved_title();
    let title = if codex {
        codex_title.as_deref()
    } else {
        session
            .metadata
            .title
            .text()
            .or(saved.title.as_deref())
            .or(resolved_title.text())
    };
    let provider = if codex {
        json!(codex::provider(session))
    } else {
        row["provider"].clone()
    };
    let model = if codex {
        json!(codex::model(session))
    } else {
        row["model"].clone()
    };
    let harness = if codex { "codex" } else { "gev" };
    let encrypted_reasoning = codex
        && turns.values().flatten().any(|&round| {
            codex::round_reasoning(session, round)
                .unavailable
                .iter()
                .any(|reason| matches!(reason, super::capture::Unavailable::Encrypted))
        });
    let mut session_row = json!({
        "type": "session", "address": "session", "source_ids": ids, "harness": harness,
        "session": id, "title": title, "started_at": start.and_then(|record| record.observed_at.as_deref()),
        "provider": provider, "model": model,
    });
    if encrypted_reasoning {
        session_row["fidelity_notes"] = json!([{"item": "Thinking", "reason": "encrypted"}]);
    }
    push(&mut out, session_row);

    for (&turn, rounds) in &turns {
        for (index, &round) in rounds.iter().enumerate() {
            let number = index + 1;
            let whole = slice.includes(turn, number);
            let blocks = picks.blocks(turn, number);
            let answer = picks.answer(turn, number);
            if !whole
                && (!slice.narration()
                    || slice.only == Some(Only::Failures)
                    || (blocks.is_empty() && !answer))
            {
                continue;
            }
            let mut evidence = if codex {
                RoundEvidence::read_codex()
            } else {
                RoundEvidence::read(round, payloads)
            };
            let calls = if whole && slice.tools() {
                round_calls(
                    session,
                    evidence.end,
                    evidence.response,
                    round.executions().collect(),
                )
            } else {
                Vec::new()
            };
            let round_errors = errors.get(turn, number);
            if slice.only == Some(Only::Failures)
                && round_errors.is_empty()
                && !calls.iter().any(|call| call.failed_for(session))
            {
                continue;
            }
            let address = format!("t{turn}-r{number}");
            let text = (whole && slice.narration()).then(|| {
                round_text(
                    session,
                    round,
                    index,
                    number == rounds.len(),
                    answer_round,
                    saved,
                    &mut evidence,
                )
            });
            let round_ids = if codex {
                with_turn_id(source_ids(session, round.model().records()), round.turn())
            } else {
                source_ids(session, round.model().records())
            };
            let mut record = json!({
                "type": "round", "address": address, "source_ids": round_ids,
                "turn": turn, "round": number,
            });
            let ordered = round.round().narration.is_some();
            if (ordered || !whole) && slice.whole_round() {
                record["duration_ms"] = json!(recorded_round_duration(session, round));
                record["usage"] = json!(round.usage_value());
            }
            if slice.whole_round() && !evidence.fidelity_notes.is_empty() {
                record["fidelity_notes"] = json!(evidence.fidelity_notes);
            }
            push(&mut out, record);
            if let Some(text) = &text {
                if let Some(passage) = &text.user {
                    narration(&mut out, session, &address, "user", passage, None);
                }
                for passage in &text.agent {
                    narration(&mut out, session, &address, "agent", passage, None);
                }
                if let Some(passage) = &text.thinking {
                    narration(&mut out, session, &address, "thinking", passage, None);
                }
            }
            let mut calls = Some(calls);
            let data = narration_blocks
                .rounds
                .get(&(turn, number))
                .filter(|_| slice.narration() && (!whole || ordered));
            if let Some(data) = data {
                for (index, block) in data.blocks.iter().enumerate() {
                    if (whole && ordered) || blocks.contains(&(index + 1)) {
                        let block_address = format!("{address}-b{}", index + 1);
                        push(
                            &mut out,
                            block.ndjson(session, &block_address, &address, false),
                        );
                        if whole && ordered && block.has_boundary() {
                            if let Some(calls) = calls.take() {
                                tool_rows(
                                    &mut out,
                                    session,
                                    saved,
                                    payloads,
                                    Some(&address),
                                    calls,
                                );
                            }
                        }
                    }
                }
            }
            if let Some(calls) = calls {
                tool_rows(&mut out, session, saved, payloads, Some(&address), calls);
            }
            if let Some(text) = &text {
                for passage in &text.answers {
                    narration(
                        &mut out,
                        session,
                        &address,
                        "answer",
                        passage,
                        text.answer_source,
                    );
                }
            }
            if let Some(data) = data.filter(|_| (whole && ordered) || answer) {
                for answer in &data.answers {
                    push(
                        &mut out,
                        answer.ndjson(session, &format!("t{turn}-answer"), &address, true),
                    );
                }
            }
            if slice.whole_round() {
                if let Some(usage) = round.usage_value() {
                    push(
                        &mut out,
                        json!({
                            "type":"usage", "address":address,
                            "source_ids":source_ids(session, round.model().records().iter().filter(|record| {
                                session.raw_record_value(record.line).is_some_and(|row| {
                                    row["usage"].is_object()
                                        || (codex && row["payload"]["usage"].is_object())
                                })
                            })),
                            "usage":usage,
                        }),
                    );
                }
                for error in round_errors {
                    error_row(&mut out, session, &address, error);
                }
            }
        }
    }
    if slice.tools() && slice.unassociated() {
        let calls = session
            .access()
            .executions()
            .filter(|call| call.round_id().is_none())
            .map(CallEvidence::Execution)
            .collect();
        tool_rows(&mut out, session, saved, payloads, None, calls);
    }
    if slice.whole_round() && slice.unassociated() {
        for error in &errors.unassociated {
            error_row(&mut out, session, "session", error);
        }
    }
    Ok(out)
}

fn push(out: &mut String, record: Value) {
    writeln!(out, "{record}").unwrap();
}

fn narration(
    out: &mut String,
    session: &Session,
    address: &str,
    role: &str,
    passage: &Passage,
    source: Option<&str>,
) {
    push(
        out,
        json!({
            "type": "narration", "address": address, "source_ids": line_source_ids(session, passage.lines.iter().copied()),
            "role": role, "text": passage.text, "source": source,
        }),
    );
}

fn tool_rows(
    out: &mut String,
    session: &Session,
    saved: &SavedSession,
    payloads: &Payloads,
    round: Option<&str>,
    calls: Vec<CallEvidence<'_>>,
) {
    for (index, evidence) in calls.into_iter().enumerate() {
        let address = format!("{}-call{}", round.unwrap_or("unassociated"), index + 1);
        let failed = evidence.failed();
        let detail = evidence.details(session, saved, payloads);
        push(
            out,
            json!({
                "type": "tool_call", "address": address, "source_ids": detail.source_ids,
                "round": round, "tool_call_id": detail.tool_call_id,
                "name": detail.label, "text": detail.call, "failed": failed,
            }),
        );
        let (text, encoding) = match detail.result {
            Some(bytes) => match String::from_utf8(bytes) {
                Ok(text) => (Some(text), Some("utf8")),
                Err(error) => (Some(hex(error.as_bytes())), Some("hex")),
            },
            None => (None, None),
        };
        push(
            out,
            json!({
                "type": "tool_result", "address": address, "source_ids": detail.result_source_ids,
                "round": round, "tool_call_id": detail.tool_call_id, "text": text, "encoding": encoding,
                "exit_code": detail.exit_code, "duration_ms": detail.duration_ms, "fidelity_notes": detail.fidelity_notes,
            }),
        );
    }
}

fn error_row(out: &mut String, session: &Session, address: &str, error: &RecordedError<'_>) {
    let row = error.row;
    let payload = &row["payload"];
    let item = &payload["item"];
    let kind = if row["kind"].is_null() {
        json!(row["type"]
            .as_str()
            .or_else(|| payload["type"].as_str())
            .or_else(|| item["type"].as_str()))
    } else {
        row["kind"].clone()
    };
    let status = if row["status"].is_null() {
        json!(payload["status"]
            .as_str()
            .or_else(|| item["status"].as_str()))
    } else {
        row["status"].clone()
    };
    let outcome = if row["outcome"].is_null() {
        json!(payload["outcome"]
            .as_str()
            .or_else(|| item["outcome"].as_str()))
    } else {
        row["outcome"].clone()
    };
    let exit_code = if row["exit_code"].is_null() {
        json!(payload["exit_code"]
            .as_i64()
            .or_else(|| item["exit_code"].as_i64()))
    } else {
        row["exit_code"].clone()
    };
    push(
        out,
        json!({
            "type":"error", "address":address, "source_ids":line_source_ids(session, [error.line]),
            "kind":kind, "status":status, "outcome":outcome,
            "exit_code":exit_code, "message":error.message(),
        }),
    );
}
