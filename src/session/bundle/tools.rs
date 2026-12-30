use super::super::semantic::{Command, Content, Status};
use super::{
    codex, gev, inline_code, line_count, link_with_label, seconds, source_ids, write_fenced,
    Export, FidelityNote, Observation, Payloads, SavedSession, Session, SourceIds, Unavailable,
    COMMAND_CHARS, RESULT_CHARS, RESULT_LINES,
};
use crate::session::{id, ExecutionResource};
use serde::Serialize;
use serde_json::Value;
use std::borrow::Cow;
use std::fmt::Write as _;

#[derive(Serialize)]
pub(super) struct CallIndex {
    address: String,
    round: Option<String>,
    tool_call_id: Option<String>,
    source_ids: SourceIds,
    call_path: Option<String>,
    result_path: Option<String>,
    call_inline: bool,
    result_inline: bool,
    exit_code: Option<i64>,
    duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    fidelity_notes: Vec<FidelityNote>,
}

pub(super) enum CallEvidence<'a> {
    Execution(ExecutionResource<'a>),
    Anonymous {
        event: &'a Observation,
        call: &'a Value,
    },
}

impl CallEvidence<'_> {
    pub fn failed(&self) -> bool {
        match self {
            Self::Execution(execution) => {
                execution.status() == Status::Failed
                    || execution
                        .commands()
                        .any(|command| command.status() == Status::Failed)
            }
            Self::Anonymous { call, .. } => super::slice::is_error(call),
        }
    }

    pub fn failed_for(&self, session: &Session) -> bool {
        if super::is_codex_session(session) {
            match self {
                Self::Execution(execution) => codex::execution_failed(*execution),
                Self::Anonymous { .. } => self.failed(),
            }
        } else {
            self.failed()
        }
    }
}

pub(super) struct CallDetails<'a> {
    pub call: Option<String>,
    pub label: &'a str,
    pub result: Option<Vec<u8>>,
    pub tool_call_id: Option<String>,
    pub source_ids: SourceIds,
    pub result_source_ids: SourceIds,
    pub exit_code: Option<i64>,
    pub duration_ms: Option<u64>,
    pub fidelity_notes: Vec<FidelityNote>,
}

impl<'a> CallEvidence<'a> {
    pub fn details(
        self,
        session: &Session,
        saved: &SavedSession,
        payloads: &Payloads,
    ) -> CallDetails<'a> {
        let codex = super::is_codex_session(session);
        let (execution, call, label, records) = match self {
            Self::Execution(execution) => (
                Some(execution),
                call_text(execution),
                execution
                    .invocation()
                    .and_then(|call| call["name"].as_str())
                    .unwrap_or("Tool"),
                execution.records(),
            ),
            Self::Anonymous { event, call } => (
                None,
                recorded_call_text(call),
                call["name"].as_str().unwrap_or("Tool"),
                std::slice::from_ref(event),
            ),
        };
        let commands: Vec<_> = execution
            .into_iter()
            .flat_map(|execution| execution.commands())
            .collect();
        let source_records = || {
            records
                .iter()
                .chain(commands.iter().flat_map(|command| command.records()))
        };
        let invocation_id =
            source_records().find_map(|record| id(record.native.get("invocation_id")?));
        let tool_call_id = if codex {
            execution.and_then(codex::execution_call_id)
        } else {
            execution.and_then(|execution| execution.call_id())
        };
        let mut fidelity_notes = Vec::new();
        let end = commands
            .iter()
            .flat_map(|command| command.records())
            .filter(|record| record.event == "execution_end")
            .last();
        let exit_code = if codex {
            source_records()
                .filter_map(|record| record.native.get("exit_code")?.as_i64())
                .last()
        } else {
            end.and_then(|record| record.native.get("exit_code")?.as_i64())
        };
        let duration_ms = if codex {
            let command_total: Vec<u64> = commands
                .iter()
                .flat_map(|command| command.records())
                .filter_map(|record| record.duration_ms)
                .collect();
            execution
                .and_then(|execution| {
                    execution
                        .records()
                        .iter()
                        .rev()
                        .find_map(|record| record.duration_ms)
                })
                .or_else(|| {
                    (!command_total.is_empty()).then(|| {
                        command_total
                            .iter()
                            .fold(0u64, |sum, value| sum.saturating_add(*value))
                    })
                })
                .or_else(|| {
                    execution
                        .and_then(|execution| execution.duration())
                        .map(|(duration, _)| {
                            u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
                        })
                })
        } else {
            end.and_then(|record| record.duration_ms).or_else(|| {
                execution?
                    .records()
                    .iter()
                    .rev()
                    .find_map(|record| record.duration_ms)
            })
        };
        if call.is_none() {
            let reason = records
                .iter()
                .filter(|record| record.event == "request_end")
                .find_map(|record| payloads.unavailable.get(&record.line))
                .copied()
                .unwrap_or(Unavailable::Missing);
            fidelity_notes.push(FidelityNote::new("Tool call", reason));
        }
        let artifact = end.and_then(|record| record.native.get("artifact"));
        let state_path = saved.artifact(invocation_id.as_deref(), tool_call_id.as_deref());
        let artifact_bytes = saved.artifact_bytes(
            state_path,
            artifact.and_then(|value| value["path"].as_str()),
        );
        let missing_artifact =
            (state_path.is_some() || artifact.is_some()) && artifact_bytes.is_none();
        if missing_artifact {
            fidelity_notes.push(FidelityNote::new("Overflow artifact", Unavailable::Missing));
        }
        let retrieval_issue = records
            .iter()
            .find(|record| record.event == "retrieval")
            .and_then(|record| payloads.unavailable.get(&record.line))
            .copied();
        let result = if codex {
            artifact_bytes.or_else(|| {
                execution?
                    .result()
                    .and_then(codex::result_text)
                    .map(String::into_bytes)
            })
        } else {
            artifact_bytes
                .or_else(|| {
                    let row = session.raw_record_value(end?.line)?;
                    row["observation"]
                        .as_str()
                        .map(|text| text.as_bytes().to_vec())
                })
                .or_else(|| {
                    execution?
                        .result()
                        .map(|value| value_text(value).into_owned().into_bytes())
                })
        };
        if let Some(reason) = retrieval_issue {
            fidelity_notes.push(FidelityNote::new("Retrieval payload", reason));
        } else if result.is_none() && !missing_artifact {
            fidelity_notes.push(FidelityNote::new("Tool result", Unavailable::Missing));
        }
        let mut call_source_ids = source_ids(session, source_records());
        let mut result_ids = source_ids(
            session,
            source_records().filter(|record| {
                if codex {
                    record.event.ends_with("_output")
                        || matches!(
                            record.event.as_str(),
                            "execution_end" | "native_result" | "retrieval" | "CommandExecution"
                        )
                } else {
                    matches!(
                        record.event.as_str(),
                        "execution_end" | "native_result" | "retrieval"
                    )
                }
            }),
        );
        if codex {
            let turn = execution.and_then(|execution| execution.turn());
            call_source_ids = super::with_turn_id(call_source_ids, turn);
            result_ids = super::with_turn_id(result_ids, turn);
        }
        CallDetails {
            call,
            label,
            result,
            tool_call_id,
            exit_code,
            duration_ms,
            fidelity_notes,
            source_ids: call_source_ids,
            result_source_ids: result_ids,
        }
    }
}

impl Export {
    pub(super) fn tools(
        &mut self,
        body: &mut String,
        session: &Session,
        saved: &SavedSession,
        payloads: &Payloads,
        round: Option<&str>,
        calls: Vec<CallEvidence<'_>>,
    ) {
        if calls.is_empty() {
            return;
        }
        let mut summary = Vec::new();
        let mut links = Vec::new();
        let mut inline_results = Vec::new();
        let mut unavailable = String::new();
        for (index, evidence) in calls.into_iter().enumerate() {
            let number = index + 1;
            let address = format!("{}-call{number}", round.unwrap_or("unassociated"));
            let letter = call_letter(index);
            let CallDetails {
                call,
                label,
                result,
                tool_call_id,
                source_ids,
                exit_code,
                duration_ms,
                fidelity_notes,
                ..
            } = evidence.details(session, saved, payloads);
            let call_inline = index == 0 && call.as_deref().is_some_and(command_fits);
            let wait_name = call
                .as_deref()
                .and_then(|raw| wait_display_name(label, raw));
            let call_path = match call {
                Some(call) if call_inline => {
                    summary.push(inline_code(wait_name.unwrap_or(call.as_str())));
                    None
                }
                Some(call) => {
                    if index == 0 {
                        if let Some(name) = wait_name {
                            summary.push(inline_code(name));
                        } else {
                            summary.push(inline_code(&command_preview(&call)));
                        }
                    }
                    if !self.bundled {
                        inline_results.push((format!("{address}-call"), call));
                        None
                    } else {
                        let path = format!("tools/{address}-call.md");
                        links.push(link_with_label(&path, &format!("{letter}0")));
                        self.spill(
                            path.clone(),
                            "call",
                            call.into_bytes(),
                            exit_code,
                            duration_ms,
                        );
                        Some(path)
                    }
                }
                None => {
                    if index == 0 {
                        summary.push(label.to_owned());
                    }
                    None
                }
            };
            let call_segment = match (exit_code, duration_ms) {
                (None, None) => format!("call{number}"),
                (exit, duration) => {
                    let exit = exit.map_or_else(|| "?".into(), |code| code.to_string());
                    let duration = duration.map_or_else(|| "?".into(), |ms| seconds(ms.into()));
                    format!("call{number} exit {exit} / {duration}")
                }
            };
            summary.push(call_segment);

            let mut result_inline = false;
            let result_path = result.and_then(|bytes| {
                if let Some(text) = inline_result(&bytes) {
                    inline_results.push((format!("{address}-result"), text.to_owned()));
                    result_inline = true;
                    return None;
                }
                if !self.bundled {
                    let text = String::from_utf8(bytes).unwrap_or_else(|error| {
                        format!("Non-UTF-8 evidence (hex): {}", hex(error.as_bytes()))
                    });
                    inline_results.push((format!("{address}-result"), text));
                    result_inline = true;
                    return None;
                }
                let path = format!("tools/{address}-result.md");
                links.push(link_with_label(&path, &format!("{letter}1")));
                self.spill(path.clone(), "result", bytes, exit_code, duration_ms);
                Some(path)
            });
            for note in &fidelity_notes {
                note.write(&mut unavailable, &format!("{address} · "));
            }
            self.calls.push(CallIndex {
                address,
                round: round.map(str::to_owned),
                tool_call_id,
                source_ids,
                call_path,
                result_path,
                call_inline,
                result_inline,
                exit_code,
                duration_ms,
                fidelity_notes,
            });
        }
        writeln!(body, "**Tools:** {}", summary.join(" · ")).unwrap();
        if !links.is_empty() {
            writeln!(body, "\n{}", links.join(" · ")).unwrap();
        }
        body.push('\n');
        body.push_str(&unavailable);
        for (address, result) in inline_results {
            writeln!(body, "{address}\n").unwrap();
            write_fenced(body, &result, "text");
        }
    }
}

pub(super) fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len().saturating_mul(2));
    for byte in bytes {
        write!(text, "{byte:02x}").unwrap();
    }
    text
}

fn value_text(value: &Value) -> Cow<'_, str> {
    value
        .as_str()
        .map_or_else(|| Cow::Owned(value.to_string()), Cow::Borrowed)
}

fn recorded_call_text(call: &Value) -> Option<String> {
    let arguments = call.get("arguments").filter(|value| !value.is_null())?;
    let decoded = arguments
        .as_str()
        .and_then(|text| serde_json::from_str::<Value>(text).ok());
    let fields = decoded.as_ref().unwrap_or(arguments);
    let value = fields
        .get("command")
        .or_else(|| fields.get("cmd"))
        .unwrap_or(arguments);
    Some(value_text(value).into_owned())
}

pub(super) fn round_calls<'a>(
    session: &'a Session,
    end: Option<&'a Observation>,
    response: Option<&'a Value>,
    executions: Vec<ExecutionResource<'a>>,
) -> Vec<CallEvidence<'a>> {
    let Some((end, row)) = end.and_then(|end| Some((end, session.raw_record_value(end.line)?)))
    else {
        return executions
            .into_iter()
            .map(CallEvidence::Execution)
            .collect();
    };
    let calls = gev::response_calls(row, response.unwrap_or(&Value::Null));
    let provider_id = |call: &Value| {
        call["provider_call_id"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
    };
    let count = calls.iter().filter(|call| !provider_id(call)).count();
    if count < 2 {
        return executions
            .into_iter()
            .map(CallEvidence::Execution)
            .collect();
    }

    // The shared projection groups ID-less declarations from one response on
    // its event line. Keep every declaration for the bundle using that event's
    // ordered call list. Only the last declaration owns the projected details.
    let mut projected: Vec<_> = executions.into_iter().map(Some).collect();
    let mut evidence = Vec::new();
    let last_anonymous = calls.iter().rposition(|call| !provider_id(call));
    for (index, call) in calls.iter().enumerate() {
        let id = call["provider_call_id"]
            .as_str()
            .filter(|id| !id.is_empty());
        if id.is_none() && Some(index) != last_anonymous {
            evidence.push(CallEvidence::Anonymous { event: end, call });
            continue;
        }
        if let Some(execution) = projected
            .iter_mut()
            .find(|entry| {
                entry.is_some_and(|execution| {
                    execution.call_id().as_deref() == id
                        && execution
                            .records()
                            .iter()
                            .any(|record| record.line == end.line)
                })
            })
            .and_then(Option::take)
        {
            evidence.push(CallEvidence::Execution(execution));
        }
    }
    evidence.extend(projected.into_iter().flatten().map(CallEvidence::Execution));
    evidence
}

pub(super) fn retrieval_query(execution: ExecutionResource<'_>) -> Option<&str> {
    execution
        .records()
        .iter()
        .find_map(|record| record.native.get("need")?["raw"].as_str())
}

fn call_text(execution: ExecutionResource<'_>) -> Option<String> {
    if let Content::Tool(tool) = execution.content() {
        if let Some(call) = tool.calls.first() {
            match call.command() {
                Some(Command::Line(text)) => return Some(text.to_owned()),
                Some(Command::Argv(args)) => {
                    return Some(serde_json::to_string(&args).expect("JSON command"))
                }
                None => {}
            }
        }
        if let Some(value) = execution.arguments() {
            return Some(value_text(value).into_owned());
        }
    }
    if let Some(command) = execution.commands().find_map(|command| {
        let Content::Shell(shell) = command.content() else {
            return None;
        };
        shell
            .script
            .map(str::to_owned)
            .or_else(|| match shell.command? {
                Command::Line(text) => Some(text.to_owned()),
                Command::Argv(args) => Some(serde_json::to_string(&args).expect("JSON command")),
            })
    }) {
        return Some(command);
    }
    retrieval_query(execution).map(str::to_owned)
}

fn call_letter(index: usize) -> String {
    let mut number = index + 1;
    let mut letters = Vec::new();
    while number > 0 {
        let remainder = (number - 1) % 26;
        letters.push((b'a' + remainder as u8) as char);
        number = (number - 1) / 26;
    }
    letters.into_iter().rev().collect()
}

fn command_fits(text: &str) -> bool {
    !text.is_empty() && !text.contains(['\r', '\n', '\0']) && text.chars().count() <= COMMAND_CHARS
}

fn inline_result(bytes: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(bytes).ok()?;
    (line_count(bytes) <= RESULT_LINES
        && text.chars().count() <= RESULT_CHARS
        && !text.contains('\0'))
    .then_some(text)
}

fn wait_display_name<'a>(label: &'a str, raw: &str) -> Option<&'a str> {
    let name = label.trim();
    if !name.eq_ignore_ascii_case("wait") && !name.eq_ignore_ascii_case("poll") {
        return None;
    }
    let Value::Object(map) = serde_json::from_str::<Value>(raw).ok()? else {
        return None;
    };
    (map.contains_key("cell_id") || map.contains_key("session_id")).then_some(name)
}

fn command_preview(text: &str) -> String {
    let chars: Vec<_> = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let edge = (chars.len().saturating_sub(1).min(COMMAND_CHARS - 1)) / 2;
    let start: String = chars[..edge].iter().collect();
    let end: String = chars[chars.len() - edge..].iter().collect();
    format!("{start}…{end}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_limits_count_characters_and_lines_independently() {
        assert!(inline_result("é".repeat(600).as_bytes()).is_some());
        assert!(inline_result("é".repeat(601).as_bytes()).is_none());
        assert!(inline_result(b"1\r\n2\r\n3\r\n").is_some());
        assert!(inline_result(b"1\r2\r3\r4\r").is_none());
    }

    #[test]
    fn call_letters_extend_spreadsheet_style_past_z() {
        assert_eq!(call_letter(0), "a");
        assert_eq!(call_letter(1), "b");
        assert_eq!(call_letter(25), "z");
        assert_eq!(call_letter(26), "aa");
        assert_eq!(call_letter(27), "ab");
        assert_eq!(call_letter(51), "az");
        assert_eq!(call_letter(52), "ba");
    }
}
