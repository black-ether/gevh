//! Read-only wall projection. Keep source evidence on its own activity.
use crate::appearance::Palette;
use crate::data::{Answer, Io, Kind as Brick, Status};
use crate::session::{Activity, Evidence, Kind, Link, Occurrence, Session};
use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};
use serde_json::Value;

pub(crate) fn label(a: &Activity) -> &str {
    match a.kind {
        Kind::Instruction => a
            .details
            .first()
            .map_or("Instructions", |o| match o.role.as_str() {
                "system" => "System instructions",
                "developer" => "Developer instructions",
                _ => "Base instructions",
            }),
        Kind::User => "User message",
        Kind::Assistant => match a.details.first().and_then(|o| o.phase.as_deref()) {
            Some("final_answer") => "Final answer",
            Some("commentary") => "Commentary",
            _ => "Assistant message",
        },
        Kind::Model => "Model inference",
        Kind::Tool => a
            .records
            .iter()
            .find_map(|r| r.native.get("name")?.as_str())
            .unwrap_or("Tool"),
        Kind::Command => "Shell command",
        Kind::FileChange => "File change",
        Kind::Retrieval => "Retrieval",
        Kind::Compaction => "Context compaction",
        Kind::Child => "Child activity",
    }
}

pub(crate) fn clean(line: &str) -> String {
    line.replace('\t', "    ")
        .chars()
        .map(|c| if c.is_control() { '�' } else { c })
        .collect()
}

pub(crate) fn category(a: &Activity) -> (Brick, Io) {
    match a.kind {
        Kind::Instruction => (Brick::Context, Io::Read),
        Kind::User => (Brick::Question, Io::Read),
        Kind::Assistant if label(a) == "Final answer" => (Brick::Answer, Io::Write),
        Kind::Assistant => (Brick::Think, Io::Write),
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

fn content<'a>(s: &'a Session, o: &Occurrence) -> &'a Value {
    o.content_id
        .as_ref()
        .and_then(|id| s.content.get(id))
        .unwrap_or(&Value::Null)
}

fn text(lines: &mut Vec<String>, value: &str) {
    lines.extend(
        value
            .split('\n')
            .map(|line| line.trim_end_matches('\r').to_owned()),
    );
}

fn decoded(v: &Value) -> Option<Value> {
    let input = v.as_str()?.trim();
    if !input.starts_with(['{', '[']) {
        return None;
    }
    serde_json::from_str(input).ok()
}

struct Body<'a> {
    lines: Vec<Line<'static>>,
    palette: &'a Palette,
}

impl Body<'_> {
    fn section(&mut self, title: &str) {
        if !self.lines.is_empty() {
            self.lines.push(Line::default());
        }
        self.lines.push(Line::styled(
            format!("──── {} ────", clean(title)),
            Style::new().fg(self.palette.accent).bold(),
        ));
    }
    fn plain(&mut self, t: &str) {
        self.lines.extend(
            t.lines()
                .map(|l| Line::styled(clean(l), Style::new().fg(Color::Rgb(198, 204, 218)))),
        );
    }
    fn field(&mut self, key: &str, v: &Value) {
        if v.is_null() || v.as_str() == Some("") {
            return;
        }
        let label = Span::styled(
            format!("{}  ", clean(key).replace('_', " ")),
            Style::new().fg(self.palette.muted),
        );
        if !v.is_array() && !v.is_object() && !v.as_str().is_some_and(|t| t.contains('\n')) {
            self.lines.push(Line::from(vec![
                label,
                Span::raw(v.as_str().map(clean).unwrap_or_else(|| v.to_string())),
            ]));
        } else {
            self.lines.push(Line::from(label));
            self.value(v);
        }
    }
    fn value(&mut self, v: &Value) {
        match v {
            Value::String(t) => self.plain(t),
            Value::Array(items) => {
                for item in items {
                    if let Some(t) = item["text"].as_str().filter(|_| {
                        matches!(
                            item["type"].as_str(),
                            Some(
                                "input_text"
                                    | "output_text"
                                    | "text"
                                    | "summary_text"
                                    | "reasoning_text"
                            )
                        )
                    }) {
                        self.plain(t)
                    } else {
                        self.value(item)
                    }
                }
            }
            Value::Object(fields) => {
                for (key, v) in fields {
                    self.field(key, v);
                }
            }
            Value::Null => self.plain("Content unavailable"),
            _ => self.plain(&v.to_string()),
        }
    }
    fn answer(&mut self, v: &Value) {
        let start = self.lines.len();
        self.value(v);
        let md = self
            .lines
            .drain(start..)
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        self.lines
            .extend(crate::answer::render(&Answer::Markdown(md)));
    }
    fn command(&mut self, v: &Value) {
        let args = v["command"].as_array().map(Vec::as_slice);
        // A shell wrapper is useful context, but the script is what the user ran.
        let script = match args {
            Some([shell, flag, script])
                if flag.as_str().is_some_and(|f| {
                    matches!(
                        f.to_ascii_lowercase().as_str(),
                        "-command" | "-c" | "-lc" | "/c"
                    )
                }) =>
            {
                self.field("Shell", shell);
                script.as_str()
            }
            _ => None,
        };
        let cmd = if let Some(script) = script {
            script.to_owned()
        } else {
            match args {
                Some(args) => args
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|arg| {
                        if arg.is_empty() || arg.contains(char::is_whitespace) {
                            format!("\"{arg}\"")
                        } else {
                            arg.into()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" "),
                None => v["command"]
                    .as_str()
                    .unwrap_or("Command unavailable")
                    .to_owned(),
            }
        };
        self.section("Command");
        for (i, line) in cmd.lines().enumerate() {
            self.lines.push(Line::from(vec![
                Span::styled(
                    if i == 0 { "$ " } else { "  " },
                    Style::new().fg(self.palette.accent),
                ),
                Span::styled(clean(line), Style::new().bold()),
            ]));
        }
        self.field("Working directory", &v["cwd"]);
        for cmd in v["parsed_cmd"].as_array().into_iter().flatten() {
            self.field("Path", &cmd["path"]);
        }
        self.section("Output");
        match v["output"].as_str() {
            Some("") => self.plain("(empty)"),
            _ => self.value(&v["output"]),
        }
    }
    fn changes(&mut self, v: &Value) {
        if let Some(files) = v["changes"].as_object() {
            for (path, change) in files {
                self.section(change["type"].as_str().unwrap_or("File change"));
                self.plain(path);
                if let Some(fields) = change.as_object() {
                    for (key, val) in fields {
                        match key.as_str() {
                            "type" => {}
                            "unified_diff" | "diff" if val.is_string() => {
                                for line in val.as_str().unwrap().lines() {
                                    let color = match line.chars().next() {
                                        Some('+') => Color::Rgb(125, 219, 155),
                                        Some('-') => Color::Rgb(255, 145, 145),
                                        Some('@') => self.palette.accent,
                                        _ => Color::Rgb(198, 204, 218),
                                    };
                                    self.lines
                                        .push(Line::styled(clean(line), Style::new().fg(color)));
                                }
                            }
                            _ => self.field(key, val),
                        }
                    }
                } else {
                    self.value(change)
                }
            }
        } else {
            self.field("Changes", &v["changes"])
        }
        self.field("Output", &v["stdout"]);
        self.field("Error output", &v["stderr"]);
    }
}

pub(crate) fn file(s: &Session, a: &Activity) -> Option<std::path::PathBuf> {
    for o in &a.details {
        let v = content(s, o);
        let args;
        let (path, cwd) = match o.role.as_str() {
            "file change" => {
                return v["changes"]
                    .as_object()?
                    .keys()
                    .find_map(|p| workspace_file(p, None))
            }
            "command" => (
                v["parsed_cmd"]
                    .as_array()?
                    .iter()
                    .find_map(|c| c["path"].as_str())?,
                v["cwd"].as_str(),
            ),
            "function_call" | "custom_tool_call" => {
                let input = if v["arguments"].is_null() {
                    &v["input"]
                } else {
                    &v["arguments"]
                };
                args = decoded(input);
                let m = args.as_ref().unwrap_or(input);
                (
                    m["path"].as_str().or_else(|| m["file_path"].as_str())?,
                    m["cwd"].as_str().or_else(|| m["workdir"].as_str()),
                )
            }
            _ => continue,
        };
        return workspace_file(path, cwd);
    }
    None
}

fn workspace_file(path: &str, cwd: Option<&str>) -> Option<std::path::PathBuf> {
    use std::path::{Component, Path};
    let root = std::env::current_dir().ok()?;
    let path = Path::new(path);
    let candidate = if path.is_absolute() {
        path.to_owned()
    } else {
        if path.has_root() || matches!(path.components().next(), Some(Component::Prefix(_))) {
            return None;
        }
        root.join(cwd.unwrap_or("")).join(path)
    };
    // Reject foreign roots and traversal before touching a source-supplied location.
    let relative = candidate.strip_prefix(&root).ok()?;
    if !relative
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
    {
        return None;
    }
    if candidate.to_str()?.chars().any(char::is_control) || relative.to_str()?.contains(':') {
        return None;
    }
    #[cfg(unix)]
    if candidate.to_str()?.contains('\\') {
        return None;
    }
    // Do not follow a symlink or junction into a different workspace or a share.
    let mut local = root.clone();
    for component in relative.components() {
        local.push(component);
        let meta = local.symlink_metadata().ok()?;
        if meta.is_symlink() {
            return None;
        }
        #[cfg(windows)]
        if std::os::windows::fs::MetadataExt::file_attributes(&meta) & 0x400 != 0 {
            return None;
        }
    }
    if !local.is_file() || local.canonicalize().ok()? != root.canonicalize().ok()?.join(relative) {
        return None;
    }
    Some(candidate)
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

fn usage(usage: Option<&Value>) -> String {
    let fields = [
        ("input", ["input_tokens", "prompt_tokens"]),
        ("output", ["output_tokens", "completion_tokens"]),
        ("cached input", ["cached_input_tokens", "cached_tokens"]),
        (
            "cache write",
            ["cache_write_input_tokens", "cache_write_input_tokens"],
        ),
        ("reasoning", ["reasoning_output_tokens", "reasoning_tokens"]),
        ("total", ["total_tokens", "total_tokens"]),
    ];
    let parts: Vec<_> = fields
        .iter()
        .filter_map(|(label, keys)| {
            let n = keys.iter().find_map(|key| usage?.get(*key)?.as_u64())?;
            Some(format!("{n} {label}"))
        })
        .collect();
    if parts.is_empty() {
        "Tokens unknown".into()
    } else {
        format!("Tokens · {}", parts.join(" · "))
    }
}

fn occurrence_metadata(lines: &mut Vec<String>, o: &Occurrence) {
    lines.push(format!("{} · {:?} · line {}", o.role, o.evidence, o.line));
    for (label, field) in [
        ("Content ID", &o.content_id),
        ("Phase", &o.phase),
        ("Status", &o.status),
        ("Reference", &o.reference),
    ] {
        if let Some(entry) = field {
            lines.push(format!("  {label} {entry}"));
        }
    }
}

pub(crate) fn timing(a: &Activity) -> String {
    let mut parts = vec![];
    if let Some(code) = a
        .records
        .iter()
        .rev()
        .find_map(|r| r.native.get("exit_code")?.as_i64())
    {
        parts.push(format!("exit {code}"));
    }
    if let Some(d) = a.records.iter().rev().find_map(duration) {
        parts.push(d)
    }
    if let Some(ms) = a
        .records
        .iter()
        .find_map(|r| r.native.get("time_to_first_token_ms")?.as_u64())
    {
        parts.push(format!("first token {}", elapsed(ms.into())));
    }
    parts.join("  ")
}

pub(crate) fn detail(s: &Session, a: &Activity, palette: &Palette) -> Vec<Line<'static>> {
    let mut body = Body {
        lines: vec![],
        palette,
    };
    for o in &a.details {
        let v = content(s, o);
        match o.role.as_str() {
            "function_call" | "custom_tool_call" => {
                if !v.is_object() {
                    body.value(v)
                }
                for (key, title) in [("arguments", "Arguments"), ("input", "Input")] {
                    if !v[key].is_null() {
                        body.section(title);
                        body.value(decoded(&v[key]).as_ref().unwrap_or(&v[key]));
                    }
                }
            }
            "function_call_output" | "custom_tool_call_output" | "result" => {
                body.section(if a.kind == Kind::Retrieval {
                    "Retrieval result"
                } else {
                    "Result"
                });
                body.value(decoded(v).as_ref().unwrap_or(v));
            }
            "command" => body.command(v),
            "file change" => body.changes(v),
            "assistant" if o.phase.as_deref() == Some("final_answer") => body.answer(v),
            _ => body.value(v),
        }
    }
    if let Some(round) = &a.round {
        body.lines.push(Line::styled(
            usage(round.usage.as_ref()),
            Style::new().fg(palette.muted),
        ));
        if s.source.starts_with("gev:") {
            for o in &round.inputs {
                if matches!(o.role.as_str(), "system" | "developer" | "user")
                    && !s
                        .execution()
                        .take_while(|prior| prior.id != a.id)
                        .filter(|prior| prior.turn == a.turn)
                        .filter_map(|prior| prior.round.as_ref())
                        .flat_map(|prior| &prior.inputs)
                        .any(|prior| prior.role == o.role && prior.content_id == o.content_id)
                {
                    body.section(&format!("Recorded {} message", o.role));
                    body.value(content(s, o));
                }
            }
        }
        for o in &round.outputs {
            match o.role.as_str() {
                "reasoning" if content(s, o).is_null() => {
                    body.plain("Reasoning text unavailable from the source")
                }
                "reasoning" => {
                    body.section("Visible reasoning");
                    body.value(content(s, o));
                }
                "assistant" if o.phase.as_deref() == Some("commentary") => {
                    body.section("Commentary");
                    body.value(content(s, o));
                }
                "assistant" if s.source.starts_with("gev:") => {
                    body.section("Assistant response");
                    body.answer(content(s, o));
                }
                "assistant" | "function_call" | "custom_tool_call" => {}
                _ => body.value(content(s, o)),
            }
        }
    }
    if body.lines.is_empty() {
        body.plain("No content recorded")
    }
    body.lines
}

pub(crate) fn metadata(s: &Session, a: &Activity) -> Vec<Line<'static>> {
    let mut lines = vec!["Metadata".into()];
    for r in &a.records {
        if let Some(code) = r.native.get("exit_code").filter(|v| !v.is_null()) {
            lines.push(format!("Exit code {code}"))
        }
        if let Some(time) = &r.observed_at {
            lines.push(format!("Observed {}", timestamp(time)));
        }
        if let Some(elapsed) = duration(r) {
            lines.push(format!("Duration {elapsed}"));
        }
        if let Some(ms) = r
            .native
            .get("time_to_first_token_ms")
            .and_then(Value::as_u64)
        {
            lines.push(format!("First token after {}", elapsed(ms.into())));
        }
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
    for gap in a.gaps.iter().chain(a.round.iter().flat_map(|r| &r.gaps)) {
        lines.push(format!("Gap: {gap}"));
    }
    lines.push(format!("Source {}", s.source));
    lines.push(format!("Activity ID {}", a.id));
    if let Some(turn) = &a.turn {
        lines.push(format!("Turn {turn}"))
    }
    if s.source.starts_with("codex:") && a.round.is_some() {
        lines.push("Round membership can be inferred from rollout ordering. The outbound request is unavailable.".into());
    }
    for o in a
        .details
        .iter()
        .chain(a.round.iter().flat_map(|r| &r.outputs))
    {
        occurrence_metadata(&mut lines, o);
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
    for r in &a.records {
        if let Some(raw) = s.raw_records.get(&r.line) {
            lines.push(format!("Raw record · line {}", r.line));
            text(&mut lines, &serde_json::to_string_pretty(raw).unwrap());
        }
    }
    lines
        .into_iter()
        .map(|line| Line::raw(clean(&line)))
        .collect()
}

#[cfg(test)]
mod tests {
    fn detail(s: &Session, a: &Activity) -> Vec<String> {
        super::detail(s, a, &crate::appearance::Theme::default().palette())
            .into_iter()
            .chain(super::metadata(s, a))
            .map(|line| line.to_string())
            .collect()
    }
    #[test]
    fn imported_targets_must_be_local_regular_files() {
        let root = std::env::current_dir().unwrap();
        let expected = root.join("src").join("ui.rs");
        assert_eq!(workspace_file("ui.rs", Some("src")), Some(expected.clone()));
        assert_eq!(
            workspace_file(expected.to_str().unwrap(), None),
            Some(expected)
        );
        for path in [
            "src",
            "missing-file",
            "../gevh/src/ui.rs",
            "src/../Cargo.toml",
            "https://example.com",
            "src/ui.rs:stream",
            "src/ui.rs\x1b",
        ] {
            assert!(workspace_file(path, None).is_none(), "{path}");
        }
        assert!(workspace_file("Cargo.toml", Some("..")).is_none());
    }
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
    use crate::session::{import, Ingestor};
    use serde_json::json;
    use std::path::Path;

    #[test]
    fn conversation_is_recorded_once_and_round_detail_stays_bounded() {
        let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        for row in [
            json!({"type":"session_meta","payload":{"base_instructions":{"text":"Initial instructions"}}}),
            json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"Initial instructions"}]}}),
            json!({"type":"response_item","metadata":{"history_sequence":2},"payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"A user question"}]}}),
            json!({"type":"response_item","metadata":{"sampled_through_sequence":2},"payload":{"type":"reasoning","summary":[{"type":"summary_text","text":"Visible summary"}]}}),
            json!({"type":"response_item","metadata":{"sampled_through_sequence":2},"payload":{"type":"reasoning","summary":[],"encrypted_content":"opaque"}}),
            json!({"type":"response_item","metadata":{"sampled_through_sequence":2},"payload":{"type":"message","role":"assistant","phase":"commentary","content":"A progress update"}}),
            json!({"type":"response_item","metadata":{"sampled_through_sequence":2},"payload":{"type":"message","role":"assistant","phase":"final_answer","content":"**An answer**"}}),
        ] {
            reader.push(format!("{row}\n").as_bytes());
        }
        let s = reader.finish();
        let base = &s.activities[0];
        assert_eq!(base.kind, Kind::Instruction);
        assert_eq!(base.records.len(), 2);
        let prompt = s.execution().find(|a| a.kind == Kind::User).unwrap();
        assert_eq!(category(prompt).0, Brick::Question);
        assert_eq!(prompt.details[0].evidence, Evidence::Recorded);
        let model = s.execution().find(|a| a.kind == Kind::Model).unwrap();
        assert_eq!(
            model.round.as_ref().unwrap().inputs[1].evidence,
            Evidence::Inferred
        );
        let model_text = detail(&s, model).join("\n");
        let primary = model_text.split("\nMetadata\n").next().unwrap();
        assert!(primary.contains("Visible summary") && primary.contains("A progress update"));
        assert!(primary.contains("Reasoning text unavailable from the source"));
        for hidden in ["A user question", "Initial instructions", "opaque"] {
            assert!(!primary.contains(hidden));
        }
        let answer = s
            .execution()
            .find(|a| category(a).0 == Brick::Answer)
            .unwrap();
        assert_eq!(answer.details[0].evidence, Evidence::Recorded);
        assert!(matches!(
            &answer.links[0],
            Link::Parent {
                evidence: Evidence::Inferred,
                ..
            }
        ));
        assert!(detail(&s, answer).iter().any(|line| line == "An answer"));
    }

    #[test]
    fn structured_tool_and_file_change_content_precedes_source_records() {
        let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        for row in [
            json!({"type":"response_item","payload":{"type":"function_call","call_id":"x","name":"shell","arguments":"{\"cmd\":\"echo one\\necho two\"}"}}),
            json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"x","output":[{"type":"text","text":"one\ntwo"}]}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","item":{"id":"file","type":"FileChange","changes":{"src/example.rs":{"type":"update","unified_diff":"+line"}}}}}),
        ] {
            reader.push(format!("{row}\n").as_bytes());
        }
        let s = reader.finish();
        let tool = &s.activities[0];
        assert_eq!(label(tool), "shell");
        let full = detail(&s, tool).join("\n");
        let (primary, metadata) = full.split_once("\nMetadata\n").unwrap();
        assert!(primary.contains("Arguments") && primary.contains("echo one\necho two"));
        assert!(primary.contains("Result") && primary.contains("one\ntwo"));
        assert!(!primary.contains("call_id"));
        assert!(metadata.contains("Raw record · line 1"));
        let file = s.execution().find(|a| a.kind == Kind::FileChange).unwrap();
        let full = detail(&s, file).join("\n");
        let primary = full.split_once("\nMetadata\n").unwrap().0;
        assert!(primary.contains("src/example.rs") && primary.contains("+line"));
        let lines = super::detail(&s, file, &crate::appearance::Theme::default().palette());
        assert_eq!(
            lines
                .iter()
                .find(|l| l.to_string() == "+line")
                .unwrap()
                .style
                .fg,
            Some(Color::Rgb(125, 219, 155))
        );
    }
    #[test]
    fn fixture_outcomes_and_evidence() {
        let s = import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        assert_eq!(s.execution().count(), 169);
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
                    && text.contains("──── Input ────")
                    && text.contains("──── Result ────")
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
            !text.contains("Duration ")
                && text.contains("Tokens unknown")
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
        assert!(text.contains("Duration 0 ms") && text.contains("Tokens · 0 input"));
    }
}
