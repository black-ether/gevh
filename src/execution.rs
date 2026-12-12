//! Read-only wall projection. Keep source evidence on its own activity.
use crate::data::{Io, Kind as Brick, Status};
use crate::session::{Activity, Evidence, Kind, Link, Occurrence, Session};

pub(crate) fn category(a: &Activity) -> (Brick, Io) {
    match a.kind {
        Kind::Model => (Brick::Think, Io::Both),
        Kind::Tool => (Brick::Exec, Io::Both),
        Kind::Command => (Brick::Shell, Io::Both),
        Kind::Retrieval => (Brick::ReadFile, Io::Read),
        Kind::FileChange => (Brick::WriteFile, Io::Write),
        Kind::Compaction => (Brick::Context, Io::Read),
        Kind::Child => (Brick::Spawn, Io::Both),
    }
}

pub(crate) fn status(a: &Activity) -> Status {
    use Status::*;
    let missing = a.gaps.iter().any(|g| g == "missing result")
        || a.round.as_ref().is_some_and(|r| {
            r.gaps.iter().any(|g| {
                matches!(
                    g.as_str(),
                    "missing request_end" | "unconfirmed response boundary"
                )
            })
        });
    for record in a.records.iter().rev() {
        let n = &record.native;
        for key in ["outcome", "status"] {
            let Some(value) = n.get(key) else { continue };
            match value.as_str() {
                Some("cancelled" | "canceled" | "aborted" | "interrupted") => return Cancelled,
                Some("failed" | "error" | "timeout" | "timed_out") => return Failed,
                Some("incomplete" | "in_progress" | "running") => return Incomplete,
                _ => {}
            }
            if value.as_u64().is_some_and(|code| code >= 400) {
                return Failed;
            }
        }
        if a.kind == Kind::Command
            && n.get("exit_code")
                .and_then(|v| v.as_i64())
                .is_some_and(|c| c != 0)
        {
            return Failed;
        }
        if n.get("partial").and_then(|v| v.as_bool()) == Some(true) {
            return Incomplete;
        }
        if ["status", "outcome"].iter().any(|key| {
            n.get(*key).is_some_and(|v| {
                matches!(v.as_str(), Some("completed" | "success" | "succeeded"))
                    || v.as_u64().is_some_and(|c| (200..300).contains(&c))
            })
        }) {
            return if missing { Incomplete } else { Completed };
        }
    }
    if missing {
        Incomplete
    } else {
        Unknown
    }
}

fn parent(link: &Link) -> Option<(&str, Evidence)> {
    match link {
        Link::Parent { parent, evidence } => Some((parent, *evidence)),
        Link::RequestedBy(id) => Some((id, Evidence::Recorded)),
        _ => None,
    }
}

fn occurrence(lines: &mut Vec<String>, s: &Session, label: &str, o: &Occurrence) {
    lines.push(format!(
        "{label} · {} · {:?} · line {}",
        o.role, o.evidence, o.line
    ));
    if let Some(v) = o.content_id.as_ref().and_then(|id| s.content.get(id)) {
        if let Some(text) = v.as_str() {
            lines.extend(text.split('\n').map(str::to_owned));
        } else {
            lines.extend(
                serde_json::to_string_pretty(v)
                    .unwrap()
                    .lines()
                    .map(str::to_owned),
            );
        }
    } else {
        lines.push("Content unavailable".into())
    }
}

fn timestamp(raw: &str) -> String {
    let Some(t) = raw.parse::<i64>().ok().and_then(|ms| {
        time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).ok()
    }) else {
        return raw.to_owned();
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} UTC",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second(),
        t.millisecond()
    )
}

fn elapsed(ms: u128) -> String {
    match ms {
        0..=999 => format!("{ms} ms"),
        1000..=59999 => format!("{}.{:03} s", ms / 1000, ms % 1000),
        _ => format!("{} min {}.{:03} s", ms / 60000, ms / 1000 % 60, ms % 1000),
    }
}

fn duration(record: &crate::session::Observation) -> Option<String> {
    if let Some(ms) = record.duration_ms {
        return Some(elapsed(ms.into()));
    }
    let d = record.native.get("duration")?;
    let secs = u128::from(d["secs"].as_u64()?);
    let nanos = d["nanos"].as_u64()?;
    if nanos >= 1_000_000_000 {
        return None;
    }
    if secs == 0 && (1..1_000_000).contains(&nanos) {
        return Some("<1 ms".into());
    }
    Some(elapsed(secs * 1000 + u128::from(nanos / 1_000_000)))
}

pub(crate) fn detail(s: &Session, a: &Activity) -> Vec<String> {
    let mut lines = Vec::new();
    for o in &a.details {
        let label = if o.role.ends_with("_output") || o.role == "result" {
            "Output"
        } else {
            "Input"
        };
        occurrence(&mut lines, s, label, o);
    }
    if let Some(round) = &a.round {
        for o in &round.outputs {
            occurrence(&mut lines, s, "Output", o)
        }
    }
    for r in &a.records {
        if let Some(code) = r.native.get("exit_code").filter(|v| !v.is_null()) {
            lines.push(format!("Exit code {code}"))
        }
        let time = r
            .observed_at
            .as_deref()
            .map(timestamp)
            .unwrap_or_else(|| "unknown".into());
        let duration = duration(r).unwrap_or_else(|| "unknown".into());
        lines.push(format!("{} · {time} · duration {duration}", r.event));
        for key in ["started_at_ms", "completed_at_ms"] {
            if let Some(ms) = r.native.get(key).and_then(|v| v.as_i64()) {
                lines.push(format!(
                    "{} {}",
                    if key == "started_at_ms" {
                        "Started"
                    } else {
                        "Completed"
                    },
                    timestamp(&ms.to_string())
                ));
            }
        }
    }
    let usage = a.round.as_ref().and_then(|r| r.usage.as_ref());
    lines.push(usage.map_or_else(
        || "Tokens: unknown for this activity".into(),
        |v| format!("Round tokens: {v}"),
    ));
    for gap in a.gaps.iter().chain(a.round.iter().flat_map(|r| &r.gaps)) {
        lines.push(format!("Gap: {gap}"));
    }
    if let Some(round) = &a.round {
        for o in &round.inputs {
            occurrence(&mut lines, s, "Input", o)
        }
    }
    lines.push("Metadata".into());
    lines.push(format!("Activity ID {}", a.id));
    if let Some(turn) = &a.turn {
        lines.push(format!("Turn {turn}"))
    }
    let mut related = Some(a);
    // Commands can be nested under a tool under a model. Never infer from adjacency.
    for _ in 0..3 {
        let Some(item) = related else { break };
        if let Some(round) = &item.round {
            let number = s
                .execution()
                .take_while(|x| x.id != item.id)
                .filter(|x| x.round.is_some())
                .count()
                + 1;
            if item.id == a.id {
                lines.push(format!("Model round {number}"));
            } else {
                lines.push(format!("Model round {number} · {}", item.id));
            }
            if let Some(response) = &round.response_id {
                lines.push(format!("Response {response}"))
            }
            break;
        }
        related = item
            .links
            .iter()
            .find_map(parent)
            .and_then(|(id, _)| s.resolve(id));
    }
    for r in &a.records {
        lines.push(format!("Recorded · line {} · {}", r.line, r.event));
        if let Some(raw) = &r.observed_at {
            lines.push(format!("  observed_at = {raw}"))
        }
        if let Some(ms) = r.duration_ms {
            lines.push(format!("  duration_ms = {ms}"))
        }
        for (key, value) in &r.native {
            if !value.is_null() {
                lines.push(format!("  {key} = {value}"))
            }
        }
    }
    for link in &a.links {
        if let Some((id, evidence)) = parent(link) {
            lines.push(format!("Parent · {evidence:?} · {id}"));
        } else {
            lines.push(serde_json::to_string(link).unwrap())
        }
    }
    for child in s.execution() {
        for (id, evidence) in child.links.iter().filter_map(parent) {
            if id == a.id {
                lines.push(format!(
                    "Child {:?} · {evidence:?} · {}",
                    child.kind, child.id
                ))
            }
        }
    }
    for (line, msg) in &s.diagnostics {
        lines.push(format!("Session diagnostic · line {line}: {msg}"))
    }
    for line in &mut lines {
        *line = line
            .chars()
            .map(|c| if c.is_control() { '�' } else { c })
            .collect();
    }
    lines
}

#[cfg(test)]
mod tests {
    #[test]
    fn content_and_readable_times_precede_raw_metadata() {
        let mut s = import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        let tool = s
            .activities
            .iter_mut()
            .find(|a| a.kind == Kind::Tool)
            .unwrap();
        tool.records[0].observed_at = Some("1797076103295".into());
        tool.records[0].duration_ms = Some(62340);
        let a = s.execution().find(|a| a.kind == Kind::Tool).unwrap();
        let text = detail(&s, a).join("\n");
        assert!(text.find("sample output 24").unwrap() < text.find(&a.id).unwrap());
        assert!(
            text.contains("1 min 2.340 s")
                && text.contains("2026-12-12 11:48:23.295 UTC")
                && text.contains("1797076103295"),
            "{text}"
        );
        let command = s.execution().find(|a| a.kind == Kind::Command).unwrap();
        let text = detail(&s, command).join("\n");
        assert!(text.contains("2.052 s") && text.contains("1797076103295"));
    }

    use super::*;
    use crate::session::import;
    use std::path::Path;
    #[test]
    fn fixture_outcomes_and_evidence() {
        let s = import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        assert_eq!(s.execution().count(), 147);
        let failed: Vec<_> = s
            .execution()
            .filter(|a| status(a) == Status::Failed)
            .collect();
        assert_eq!(failed.len(), 2);
        for command in failed {
            assert_eq!(category(command).0, Brick::Shell);
            let text = detail(&s, command).join("\n");
            assert!(
                text.contains("exit_code = 1")
                    && text.contains("Parent · Inferred")
                    && text.contains("Model round")
            );
            let tool = s
                .resolve(command.links.iter().find_map(parent).unwrap().0)
                .unwrap();
            assert_eq!(status(tool), Status::Completed);
            let text = detail(&s, tool).join("\n");
            assert!(
                text.contains("Child Command")
                    && text.contains("Input ·")
                    && text.contains("Output ·")
            );
        }
    }
    #[test]
    fn open_tool_and_inert_content() {
        let mut s = import("codex", Path::new("tests/fixtures/window.jsonl")).unwrap();
        let tool = s
            .execution()
            .find(|a| a.gaps.iter().any(|gap| gap == "missing result"))
            .unwrap();
        assert_eq!(status(tool), Status::Incomplete);
        let id = tool.details[0].content_id.clone().unwrap();
        let key = tool.id.clone();
        s.content
            .insert(id, "\x1b]52;c;AAAA\x07https://invalid.example/".into());
        let text = detail(&s, s.resolve(&key).unwrap()).join(" ");
        assert!(!text.chars().any(char::is_control));
        assert!(text.contains("https://invalid.example/"));
    }

    #[test]
    fn missing_evidence_and_recorded_zero() {
        let mut s = import("gev", Path::new("tests/fixtures/broken.jsonl")).unwrap();
        assert_eq!(s.activities.len(), 3);
        assert_eq!(status(&s.activities[0]), Status::Incomplete);
        let text = detail(&s, &s.activities[0]).join("\n");
        assert!(
            text.contains("duration unknown")
                && text.contains("Tokens: unknown")
                && text.contains("missing request_end")
                && text.contains("Session diagnostic")
        );
        let a = &mut s.activities[0];
        a.records[0].duration_ms = Some(0);
        a.records[0]
            .native
            .insert("outcome".into(), "cancelled".into());
        a.round.as_mut().unwrap().usage = Some(serde_json::json!({"input_tokens":0}));
        assert_eq!(status(a), Status::Cancelled);
        let text = detail(&s, &s.activities[0]).join("\n");
        assert!(text.contains("duration 0 ms") && text.contains(r#""input_tokens":0"#));
    }
}
