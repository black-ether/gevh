//! Presentation-independent formatting of semantic content.
//!
//! This layer interprets one [`SemanticActivity`] into neutral blocks shared by
//! the terminal Detail renderer and the Markdown serializer. It never reads
//! rendered cells, viewport state or raw native records.

use super::group::{ActionGroup, GroupMember, InferenceGroup, MemberRelation};
use super::semantic::{
    self, is_config_text, is_injected_text, message_category, message_text, Category, Command,
    Content, Data, Generic, Message, Model, Operation, Part, Role, SemanticActivity, Tool,
};
use super::{Evidence, Kind, Occurrence, Session};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HarnessPolicy {
    Codex,
    Gev,
    Other,
}

/// Small shared presentation policy. Classification stays in the semantic
/// model; this only chooses default disclosure from recorded content length.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DisplayPolicy {
    harness: HarnessPolicy,
}

impl DisplayPolicy {
    pub(crate) fn for_session(session: &Session) -> Self {
        let harness = if session.source.starts_with("codex:") {
            HarnessPolicy::Codex
        } else if session.source.starts_with("gev:") {
            HarnessPolicy::Gev
        } else {
            HarnessPolicy::Other
        };
        Self { harness }
    }

    pub(crate) fn collapse(self, category: Category, lines: usize, chars: usize) -> bool {
        match (self.harness, category) {
            (_, Category::UserInput | Category::AgentFeedback) => false,
            (HarnessPolicy::Codex, Category::HarnessInput) => true,
            (HarnessPolicy::Codex, Category::Action) => false,
            (HarnessPolicy::Codex, Category::ToolResult) => lines > 4 || chars > 240,
            (HarnessPolicy::Codex, Category::Thinking) => lines > 4 || chars > 240,
            (_, Category::HarnessInput) => lines > 12 || chars > 1000,
            (_, Category::Thinking) => lines > 8 || chars > 640,
            (_, Category::ToolResult) => lines > 12 || chars > 1000,
            (_, Category::Action) => false,
        }
    }

    pub(crate) fn previous_context_collapsed(self) -> bool {
        true
    }
}

fn text_stats(text: &str) -> (usize, usize) {
    (text.lines().count().max(1), text.chars().count())
}

fn part_stats_text(parts: &[Part<'_>]) -> (usize, usize) {
    let mut lines = 0usize;
    let mut chars = 0usize;
    for part in parts {
        let (l, c) = match part {
            Part::Text(text) => text_stats(text),
            Part::Other(data) => {
                let text = serde_json::to_string_pretty(data).unwrap_or_default();
                text_stats(&text)
            }
            Part::Command(chunk) => text_stats(&chunk.output),
        };
        lines += l;
        chars += c;
    }
    (lines.max(1), chars)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RevealUnit {
    Text,
    Output,
    Lines,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct RevealSpec {
    pub record: usize,
    pub unit: RevealUnit,
}

pub(crate) enum BlockKind {
    Section(String),
    Metrics(String),
    Field {
        key: String,
        value: String,
        code: Option<&'static str>,
    },
    Text(String),
    Message {
        role: Role,
        parts: Vec<String>,
    },
    Command {
        language: &'static str,
        script: String,
    },
    Code {
        language: &'static str,
        text: String,
    },
    Diff(String),
}

pub(crate) struct Block {
    pub kind: BlockKind,
    pub reveal: Option<RevealSpec>,
    pub collapsed: bool,
    pub section_key: String,
}

pub(crate) struct Document {
    pub blocks: Vec<Block>,
}

impl Document {
    fn new() -> Self {
        Self { blocks: Vec::new() }
    }

    fn push(&mut self, kind: BlockKind, reveal: Option<RevealSpec>) {
        self.blocks.push(Block {
            kind,
            reveal,
            collapsed: false,
            section_key: String::new(),
        });
    }

    fn push_section(&mut self, title: &str, collapsed: bool, reveal: Option<RevealSpec>) {
        self.blocks.push(Block {
            kind: BlockKind::Section(title.to_owned()),
            reveal,
            collapsed,
            section_key: String::new(),
        });
    }

    fn append(&mut self, document: Document) {
        for block in document.blocks {
            self.blocks.push(Block {
                kind: block.kind,
                reveal: block.reveal,
                collapsed: block.collapsed,
                section_key: block.section_key,
            });
        }
    }

    fn append_flat(&mut self, document: Document) {
        for block in document.blocks {
            match block.kind {
                BlockKind::Section(title) => {
                    self.metrics(format!("· {title}"), None);
                }
                kind => self.blocks.push(Block {
                    kind,
                    reveal: block.reveal,
                    collapsed: false,
                    section_key: String::new(),
                }),
            }
        }
    }

    fn assign_section_keys(&mut self) {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for block in &mut self.blocks {
            if let BlockKind::Section(title) = &block.kind {
                let count = counts.entry(title.clone()).or_default();
                *count += 1;
                block.section_key = format!("{title}\u{1f}{count}");
            }
        }
    }

    pub(crate) fn apply_section_expansion(&mut self, expansion: &BTreeMap<String, bool>) {
        for block in &mut self.blocks {
            if matches!(block.kind, BlockKind::Section(_)) {
                let expanded = expansion
                    .get(&block.section_key)
                    .copied()
                    .unwrap_or(!block.collapsed);
                block.collapsed = !expanded;
            }
        }
    }
}

/// Presentation label for a semantic activity using recording evidence.
pub(crate) fn presentation_label(session: &Session, view: &SemanticActivity<'_>) -> String {
    match &view.content {
        Content::Model(_) => "Model inference".into(),
        Content::Message(message) => message_category_for(
            session,
            message.role,
            message.body.line,
            &message_text(message),
        )
        .label()
        .into(),
        _ => view.presentation_label().into(),
    }
}

/// Category for a semantic activity using source evidence for injected messages.
pub(crate) fn presentation_category(session: &Session, view: &SemanticActivity<'_>) -> Category {
    match &view.content {
        Content::Message(message) => message_category_for(
            session,
            message.role,
            message.body.line,
            &message_text(message),
        ),
        _ => view.category(),
    }
}

fn provenance_injected(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(key, value)| match key.as_str() {
            "provenance" => value["type"].as_str().is_some_and(|kind| {
                matches!(kind, "agents_md" | "harness" | "system" | "developer")
            }),
            "content_item_kinds" => value.as_array().is_some_and(|kinds| {
                kinds.iter().any(|kind| {
                    kind.as_str().is_some_and(|kind| {
                        kind.contains("agents_md")
                            || kind.contains("instructions")
                            || kind.contains("environment")
                    })
                })
            }),
            _ => provenance_injected(value),
        }),
        Value::Array(values) => values.iter().any(provenance_injected),
        _ => false,
    }
}

pub(crate) fn message_injected(session: &Session, line: usize, text: &str) -> bool {
    is_injected_text(text)
        || session
            .raw_records
            .get(&line)
            .is_some_and(provenance_injected)
}

fn message_category_for(session: &Session, role: Role, line: usize, text: &str) -> Category {
    match role {
        Role::BaseInstructions | Role::System | Role::Developer => Category::HarnessInput,
        Role::User if message_injected(session, line, text) => Category::HarnessInput,
        _ => message_category(role, text),
    }
}

/// Format the human-readable content of one semantic activity.
pub(crate) fn content(session: &Session, view: &SemanticActivity<'_>) -> Document {
    let record = session
        .resolve(view.id)
        .and_then(|activity| activity.records.last())
        .map_or(0, |record| record.line);
    let policy = DisplayPolicy::for_session(session);
    let mut document = Document::new();
    match &view.content {
        Content::Message(message) => {
            let reveal = matches!(
                message.role,
                Role::Commentary | Role::FinalAnswer | Role::Assistant
            )
            .then_some(RevealSpec {
                record: message.body.line,
                unit: RevealUnit::Text,
            });
            document.message(message, reveal);
        }
        Content::Model(model) => document.model(session, view.id, model, policy),
        Content::Tool(tool) => document.tool(tool, policy),
        Content::Shell(shell) => document.shell(shell, record, policy),
        Content::Files(files) => document.files(files, record, policy),
        Content::Generic(generic) => document.generic(generic, policy),
    }
    if document.blocks.is_empty() {
        document.push(BlockKind::Text("No content recorded".into()), None);
    }
    document.assign_section_keys();
    document
}

impl Document {
    fn metrics(&mut self, text: String, reveal: Option<RevealSpec>) {
        self.push(BlockKind::Metrics(text), reveal);
    }

    fn field(&mut self, key: &str, value: &str, reveal: Option<RevealSpec>) {
        self.push(
            BlockKind::Field {
                key: key.to_owned(),
                value: value.to_owned(),
                code: None,
            },
            reveal,
        );
    }

    fn code_field(
        &mut self,
        key: &str,
        value: &str,
        language: &'static str,
        reveal: Option<RevealSpec>,
    ) {
        self.push(
            BlockKind::Field {
                key: key.to_owned(),
                value: value.to_owned(),
                code: Some(language),
            },
            reveal,
        );
    }

    fn text(&mut self, text: &str, reveal: Option<RevealSpec>) {
        self.push(BlockKind::Text(text.to_owned()), reveal);
    }

    fn output_text(&mut self, text: &str, reveal: Option<RevealSpec>) {
        let text = if text.is_empty() { "(empty)" } else { text };
        self.push(
            BlockKind::Code {
                language: "text",
                text: text.to_owned(),
            },
            reveal,
        );
    }

    fn code(&mut self, language: &'static str, text: &str, reveal: Option<RevealSpec>) {
        self.push(
            BlockKind::Code {
                language,
                text: text.to_owned(),
            },
            reveal,
        );
    }

    fn command(&mut self, language: &'static str, script: &str, reveal: Option<RevealSpec>) {
        self.push(
            BlockKind::Command {
                language,
                script: script.to_owned(),
            },
            reveal,
        );
    }

    fn diff(&mut self, diff: &str, reveal: Option<RevealSpec>) {
        self.push(BlockKind::Diff(diff.to_owned()), reveal);
    }

    fn message(&mut self, message: &Message<'_>, reveal: Option<RevealSpec>) {
        let Some(parts) = &message.body.parts else {
            self.text("Content unavailable", reveal);
            return;
        };
        if parts.iter().all(|part| part.is_empty()) {
            self.text("(empty)", reveal);
            return;
        }
        self.push(
            BlockKind::Message {
                role: message.role,
                parts: parts.iter().map(|part| (*part).to_owned()).collect(),
            },
            reveal,
        );
    }

    fn section_policy(
        &mut self,
        title: &str,
        category: Category,
        stats: (usize, usize),
        policy: DisplayPolicy,
        reveal: Option<RevealSpec>,
    ) {
        let collapsed = policy.collapse(category, stats.0, stats.1);
        self.push_section(title, collapsed, reveal);
    }

    fn model(&mut self, session: &Session, id: &str, model: &Model<'_>, policy: DisplayPolicy) {
        if let Some(name) = model.name {
            self.field("Model", name, None);
        }
        self.metrics(usage(model.usage.as_ref()), None);
        if model.missing_outputs {
            self.metrics("Coverage · response items unavailable".into(), None);
        }
        if !model.inputs.is_empty() {
            let turn = &session.resolve(id).unwrap().turn;
            for message in &model.inputs {
                let role = match message.role {
                    Role::System => "system",
                    Role::Developer => "developer",
                    Role::User => "user",
                    _ => continue,
                };
                if message.body.content_id.is_some()
                    && session
                        .execution()
                        .take_while(|prior| prior.id != id)
                        .filter(|prior| &prior.turn == turn)
                        .filter_map(|prior| prior.round.as_ref())
                        .flat_map(|round| &round.inputs)
                        .any(|occurrence| {
                            occurrence.role == role
                                && occurrence.content_id.as_deref() == message.body.content_id
                        })
                {
                    continue;
                }
                let (title, category) = input_heading(session, message, role);
                let collapsed =
                    policy.collapse(category, message_stats(message).0, message_stats(message).1);
                push_message_block(
                    self,
                    message,
                    &title,
                    collapsed,
                    message.body.evidence,
                    message.body.line,
                    role,
                );
            }
        }
        for reasoning in &model.reasoning {
            self.reasoning(reasoning, policy);
        }
        let order = session.execution_order();
        for message in &model.outputs {
            let (title, _) = output_heading(message);
            if let Some(child) = session.execution().find(|activity| {
                activity.details.iter().any(|occurrence| {
                    occurrence.line == message.body.line
                        && occurrence.content_id.as_deref() == message.body.content_id
                })
            }) {
                let index = order
                    .iter()
                    .position(|activity| activity.id == child.id)
                    .unwrap();
                self.metrics(format!("{title} · #{}", index + 1), None);
            } else {
                let (title, _) = output_heading(message);
                let collapsed = false;
                push_message_block(
                    self,
                    message,
                    &title,
                    collapsed,
                    message.body.evidence,
                    message.body.line,
                    role_name(message.role),
                );
            }
        }
    }

    fn reasoning(&mut self, reasoning: &semantic::Text<'_>, policy: DisplayPolicy) {
        let Some(parts) = &reasoning.parts else {
            self.metrics(
                format!(
                    "Thinking · unavailable · Evidence · {:?} · line {}",
                    reasoning.evidence, reasoning.line
                ),
                None,
            );
            return;
        };
        let text = parts.join("\n");
        let stats = text_stats(&text);
        self.section_policy("Thinking", Category::Thinking, stats, policy, None);
        self.metrics(
            format!(
                "Evidence · {:?} · line {}",
                reasoning.evidence, reasoning.line
            ),
            None,
        );
        let reveal = Some(RevealSpec {
            record: reasoning.line,
            unit: RevealUnit::Text,
        });
        if parts.iter().all(|part| part.is_empty()) {
            self.text("(empty)", reveal);
        } else {
            for part in parts {
                if !part.is_empty() {
                    self.text(part, reveal);
                }
            }
        }
    }

    fn shell(&mut self, shell: &semantic::Shell<'_>, record: usize, policy: DisplayPolicy) {
        self.shell_action(shell, record, policy);
        self.shell_output(shell, record, policy);
    }

    fn shell_action(&mut self, shell: &semantic::Shell<'_>, record: usize, policy: DisplayPolicy) {
        let command = shell.command.as_ref().map(|command| {
            let (language, text) = if let Some(script) = shell.script {
                (shell_language(shell.shell), script.to_owned())
            } else {
                match command {
                    Command::Line(line) => (shell_language(shell.shell), (*line).to_owned()),
                    Command::Argv(args) => (shell_language(shell.shell), argv(args)),
                }
            };
            (language, text)
        });
        let has_action = command.is_some()
            || shell.shell.is_some()
            || shell.cwd.is_some()
            || !shell.paths.is_empty()
            || shell.exit_code.is_some();
        if has_action {
            let stats = command
                .as_ref()
                .map(|(_, text)| text_stats(text))
                .unwrap_or((1, 0));
            self.section_policy("Action", Category::Action, stats, policy, None);
            if let Some((language, text)) = command {
                self.command(
                    language,
                    &text,
                    Some(RevealSpec {
                        record,
                        unit: RevealUnit::Text,
                    }),
                );
            }
            if let Some(name) = shell.shell {
                self.field("Shell", name, None);
            }
            if let Some(cwd) = shell.cwd {
                self.field("Working directory", cwd, None);
            }
            for path in &shell.paths {
                self.field("Path", path, None);
            }
            if let Some(exit) = shell.exit_code {
                self.metrics(format!("Exit code · {exit}"), None);
            }
        }
    }

    fn shell_output(&mut self, shell: &semantic::Shell<'_>, record: usize, policy: DisplayPolicy) {
        if let Some(output) = &shell.output {
            let stats = part_stats_text(output);
            self.section_policy("Tool Result", Category::ToolResult, stats, policy, None);
            let reveal = Some(RevealSpec {
                record,
                unit: RevealUnit::Output,
            });
            self.parts_flat(output, reveal);
        }
    }

    fn tool(&mut self, tool: &Tool<'_>, policy: DisplayPolicy) {
        let name = tool.name.filter(|name| !name.is_empty());
        for (index, call) in tool.calls.iter().enumerate() {
            let title = match name {
                Some(name) if tool.calls.len() > 1 => format!("Action {} · {name}", index + 1),
                Some(name) => format!("Action · {name}"),
                None if tool.calls.len() > 1 => format!("Action {}", index + 1),
                None => "Action".into(),
            };
            let stats = call.arguments.as_ref().map(data_stats).unwrap_or((1, 0));
            self.section_policy(&title, Category::Action, stats, policy, None);
            if let Some(status) = call.status {
                self.metrics(format!("Call item · {status}"), None);
            }
            let Some(arguments) = &call.arguments else {
                self.text("Arguments not recorded", None);
                continue;
            };
            let reveal = Some(RevealSpec {
                record: call.line,
                unit: RevealUnit::Text,
            });
            self.data(arguments, reveal);
        }
        self.tool_results(tool, policy);
        if tool.calls.is_empty() && tool.results.is_empty() {
            if let Some(name) = name {
                self.field("Tool", name, None);
            }
        }
    }

    fn tool_results(&mut self, tool: &Tool<'_>, policy: DisplayPolicy) {
        for result in &tool.results {
            let stats = result
                .parts
                .as_ref()
                .map(|parts| part_stats_text(parts))
                .unwrap_or((1, 0));
            self.section_policy("Tool Result", Category::ToolResult, stats, policy, None);
            if let Some(wrapper) = &result.wrapper {
                let outcome = if wrapper.status == semantic::Status::Completed {
                    "completed"
                } else {
                    "failed"
                };
                self.metrics(
                    format!(
                        "Script {outcome} · {} · {:?}",
                        elapsed(wrapper.duration),
                        wrapper.evidence
                    ),
                    None,
                );
            }
            if let Some(parts) = &result.parts {
                let reveal = Some(RevealSpec {
                    record: result.line,
                    unit: RevealUnit::Output,
                });
                self.parts_flat(parts, reveal);
            } else {
                self.text("Content unavailable", None);
            }
        }
    }

    fn original_invocation(&mut self, tool: &Tool<'_>) {
        let name = tool.name.filter(|name| !name.is_empty());
        self.push_section("Action · original invocation", true, None);
        if let Some(name) = name {
            self.field("Tool", name, None);
        }
        for call in &tool.calls {
            if let Some(status) = call.status {
                self.metrics(format!("Call item · {status}"), None);
            }
            if let Some(arguments) = &call.arguments {
                let reveal = Some(RevealSpec {
                    record: call.line,
                    unit: RevealUnit::Text,
                });
                self.data(arguments, reveal);
            } else {
                self.text("Arguments not recorded", None);
            }
        }
        if tool.calls.is_empty() {
            self.text("Invocation unavailable", None);
        }
    }

    fn parts_flat(&mut self, parts: &[Part<'_>], reveal: Option<RevealSpec>) {
        if parts.is_empty() {
            self.text("(empty)", reveal);
            return;
        }
        let mut number = 0usize;
        for part in parts {
            match part {
                Part::Text(text) => self.output_text(text, reveal),
                Part::Other(data) => self.json(data, reveal),
                Part::Command(chunk) => {
                    number += 1;
                    let mut metrics = vec![format!("Execution {number}")];
                    if let Some(code) = chunk.exit_code {
                        metrics.push(format!("exit {code}"));
                    }
                    if let Some(duration) = chunk.duration() {
                        metrics.push(elapsed(duration));
                    }
                    if let Some(tokens) = chunk.original_token_count {
                        metrics.push(format!("{tokens} original tokens"));
                    }
                    metrics.push(format!("{:?}", chunk.evidence));
                    self.metrics(metrics.join(" · "), reveal);
                    if let Some(id) = &chunk.chunk_id {
                        self.field("Chunk", id, reveal);
                    }
                    if let Some(id) = chunk.session_id {
                        self.field("Session", &id.to_string(), reveal);
                    }
                    self.output_text(&chunk.output, reveal);
                }
            }
        }
    }

    fn files(&mut self, files: &semantic::Files<'_>, record: usize, policy: DisplayPolicy) {
        if let Some(changes) = &files.changes {
            if changes.is_empty() {
                self.text("No file changes", None);
            }
            for change in changes {
                let operation = match &change.operation {
                    Some(Operation::Add) => "Add".into(),
                    Some(Operation::Update) => "Update".into(),
                    Some(Operation::Delete) => "Delete".into(),
                    Some(Operation::Move) => "Move".into(),
                    Some(Operation::Other(name)) => one_line(name),
                    None => "File change".into(),
                };
                let body = change.diff.or(change.content).unwrap_or_default();
                let stats = text_stats(body);
                self.section_policy(
                    &format!("Action · {operation}"),
                    Category::Action,
                    stats,
                    policy,
                    None,
                );
                self.field("Path", change.path, None);
                if let Some(destination) = change.destination {
                    self.field("Destination", destination, None);
                }
                let reveal = Some(RevealSpec {
                    record,
                    unit: RevealUnit::Lines,
                });
                if let Some(diff) = change.diff {
                    self.diff(diff, reveal);
                }
                if let Some(content) = change.content {
                    self.output_text(content, reveal);
                }
            }
        }
        for (title, value) in [
            ("Tool Result · output", files.stdout),
            ("Tool Result · error output", files.stderr),
        ] {
            if let Some(text) = value {
                let stats = text_stats(text);
                self.section_policy(title, Category::ToolResult, stats, policy, None);
                let reveal = Some(RevealSpec {
                    record,
                    unit: RevealUnit::Output,
                });
                self.output_text(text, reveal);
            }
        }
    }

    fn generic(&mut self, generic: &Generic<'_>, policy: DisplayPolicy) {
        match generic {
            Generic::Retrieval { query, result } => {
                if let Some(query) = query {
                    let stats = text_stats(query);
                    self.section_policy("Action", Category::Action, stats, policy, None);
                    self.text(query, None);
                }
                if let Some(result) = result {
                    let stats = result
                        .parts
                        .as_ref()
                        .map(|parts| text_stats(&parts.join("\n")))
                        .unwrap_or((1, 0));
                    self.section_policy("Tool Result", Category::ToolResult, stats, policy, None);
                    let reveal = Some(RevealSpec {
                        record: result.line,
                        unit: RevealUnit::Output,
                    });
                    match &result.parts {
                        Some(parts) if parts.iter().all(|part| part.is_empty()) => {
                            self.text("(empty)", reveal)
                        }
                        Some(parts) => {
                            for part in parts {
                                self.text(part, reveal);
                            }
                        }
                        None => self.text("Content unavailable", None),
                    }
                }
            }
            Generic::Compaction {
                previous_window,
                window,
            } => {
                if let Some(previous) = previous_window {
                    self.field("Previous window", previous, None);
                }
                if let Some(window) = window {
                    self.field("Window", window, None);
                }
            }
            Generic::Child { thread } => {
                if let Some(thread) = thread {
                    self.field("Thread", thread, None);
                }
            }
        }
    }

    fn data(&mut self, data: &Data<'_>, reveal: Option<RevealSpec>) {
        match data {
            Data::Text(text) => {
                if text.is_empty() {
                    self.text("(empty)", reveal);
                } else {
                    self.code("text", text, reveal);
                }
            }
            Data::Object(fields) if fields.is_empty() => self.text("(empty)", reveal),
            Data::Object(fields) => {
                for (key, value) in fields {
                    self.data_field(key, value, reveal);
                }
            }
            other => self.json(other, reveal),
        }
    }

    fn data_field(&mut self, key: &str, value: &Data<'_>, reveal: Option<RevealSpec>) {
        match value {
            Data::Text(text) => {
                if text.contains('\n') || command_key(key) {
                    self.code_field(key, text, field_language(key), reveal);
                } else {
                    self.field(key, text, reveal);
                }
            }
            Data::Bool(value) => self.field(key, &value.to_string(), reveal),
            Data::Number(value) => self.field(key, &value.to_string(), reveal),
            Data::Null => self.field(key, "null", reveal),
            other => {
                let json = serde_json::to_string_pretty(other).unwrap_or_default();
                self.code_field(key, &json, "json", reveal);
            }
        }
    }

    fn json(&mut self, data: &Data<'_>, reveal: Option<RevealSpec>) {
        let json = serde_json::to_string_pretty(data).unwrap_or_default();
        self.code("json", &json, reveal);
    }
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::BaseInstructions => "base instructions",
        Role::System => "system",
        Role::Developer => "developer",
        Role::User => "user",
        Role::Commentary => "assistant",
        Role::FinalAnswer => "assistant",
        Role::Assistant => "assistant",
        Role::Other => "other",
    }
}

fn message_stats(message: &Message<'_>) -> (usize, usize) {
    text_stats(&message_text(message))
}

fn data_stats(data: &Data<'_>) -> (usize, usize) {
    fn collect(data: &Data<'_>, text: &mut String) {
        match data {
            Data::Null => text.push_str("null"),
            Data::Bool(value) => text.push_str(if *value { "true" } else { "false" }),
            Data::Number(value) => text.push_str(&value.to_string()),
            Data::Text(value) => {
                text.push_str(value);
                text.push('\n');
            }
            Data::List(values) => {
                for value in values {
                    collect(value, text);
                }
            }
            Data::Object(fields) => {
                for (key, value) in fields {
                    text.push_str(key);
                    text.push('\n');
                    collect(value, text);
                }
            }
        }
    }
    let mut text = String::new();
    collect(data, &mut text);
    text_stats(&text)
}

fn input_heading(session: &Session, message: &Message<'_>, raw_role: &str) -> (String, Category) {
    let text = message_text(message);
    let category = message_category_for(session, message.role, message.body.line, &text);
    let title = match category {
        Category::HarnessInput => match message.role {
            Role::BaseInstructions => "Harness Input · base instructions".into(),
            Role::System => "Harness Input · system instructions".into(),
            Role::Developer => {
                if is_config_text(&text) {
                    "Harness Input · configuration".into()
                } else {
                    "Harness Input · developer instructions".into()
                }
            }
            Role::User => "Harness Input · injected instructions".into(),
            _ => format!("Harness Input · {raw_role}"),
        },
        Category::UserInput => "User Input".into(),
        Category::AgentFeedback => output_heading(message).0,
        Category::Thinking => "Thinking".into(),
        Category::Action => "Action".into(),
        Category::ToolResult => "Tool Result".into(),
    };
    (title, category)
}

fn output_heading(message: &Message<'_>) -> (String, Category) {
    let title = match message.role {
        Role::Commentary => "Agent Feedback · progress".into(),
        Role::FinalAnswer => "Agent Feedback · final answer".into(),
        Role::Assistant => "Agent Feedback · assistant response".into(),
        _ => "Agent Feedback".into(),
    };
    (title, Category::AgentFeedback)
}

fn push_message_block(
    document: &mut Document,
    message: &Message<'_>,
    title: &str,
    collapsed: bool,
    evidence: Evidence,
    line: usize,
    raw_role: &str,
) {
    document.push_section(title, collapsed, None);
    document.metrics(
        format!("Native role · {raw_role} · Evidence · {evidence:?} · line {line}"),
        None,
    );
    let reveal = matches!(
        message.role,
        Role::Commentary | Role::FinalAnswer | Role::Assistant
    )
    .then_some(RevealSpec {
        record: message.body.line,
        unit: RevealUnit::Text,
    });
    let mut extra = Document::new();
    extra.message(message, reveal);
    document.append(extra);
}

fn push_flat_message(
    document: &mut Document,
    session: &Session,
    message: &Message<'_>,
    title: &str,
    raw_role: &str,
    evidence: Evidence,
    line: usize,
) {
    document.metrics(
        format!("{title} · {raw_role} · Evidence · {evidence:?} · line {line}"),
        None,
    );
    let reveal = matches!(
        message.role,
        Role::Commentary | Role::FinalAnswer | Role::Assistant
    )
    .then_some(RevealSpec {
        record: message.body.line,
        unit: RevealUnit::Text,
    });
    let mut extra = Document::new();
    extra.message(message, reveal);
    document.append_flat(extra);
    let _ = session;
}

fn push_member(
    document: &mut Document,
    session: &Session,
    member: &GroupMember,
    policy: DisplayPolicy,
) {
    let Some(activity) = session.resolve(&member.id) else {
        return;
    };
    let Some(view) = session.semantic_activity(&member.id) else {
        return;
    };
    if let Content::Message(message) = &view.content {
        let raw_role = activity
            .details
            .last()
            .map(|o| o.role.as_str())
            .unwrap_or_else(|| role_name(message.role));
        let (title, category, collapsed) = match member.relation {
            MemberRelation::Output => {
                let (title, category) = output_heading(message);
                let collapsed = false;
                (title, category, collapsed)
            }
            MemberRelation::Input => {
                let (title, category) = input_heading(session, message, raw_role);
                let stats = message_stats(message);
                let collapsed = policy.collapse(category, stats.0, stats.1);
                (title, category, collapsed)
            }
        };
        let _ = category;
        push_message_block(
            document,
            message,
            &title,
            collapsed,
            member.evidence,
            member.line,
            raw_role,
        );
    } else {
        document.metrics(
            format!(
                "{} · {:?} · Evidence · {:?} · line {}",
                semantic_label(&activity.kind),
                activity.kind,
                member.evidence,
                member.line
            ),
            None,
        );
        document.append(content(session, &view));
    }
}

fn semantic_label(kind: &Kind) -> &'static str {
    match kind {
        Kind::Instruction => "Harness Input",
        Kind::User => "User Input",
        Kind::Assistant => "Agent Feedback",
        Kind::Model => "Model inference",
        Kind::Tool => "Action",
        Kind::Retrieval => "Action",
        Kind::Command => "Action",
        Kind::FileChange => "Action",
        Kind::Compaction => "Harness Input",
        Kind::Child => "Action",
    }
}

fn same_input_membership(a: &Occurrence, b: &Occurrence) -> bool {
    if a.reference.is_some() || b.reference.is_some() {
        a.reference == b.reference && a.line == b.line && a.role == b.role
    } else {
        a.line == b.line
            && a.role == b.role
            && a.content_id.is_some()
            && a.content_id == b.content_id
    }
}

/// Whether this occurrence was already present in an earlier round's inputs or
/// outputs. Identity is established by round membership and source evidence,
/// never by comparing display text.
fn retained_from_earlier_round(session: &Session, model_id: &str, occurrence: &Occurrence) -> bool {
    for activity in &session.activities {
        if activity.id == model_id {
            break;
        }
        let Some(round) = &activity.round else {
            continue;
        };
        if round
            .inputs
            .iter()
            .chain(&round.outputs)
            .any(|earlier| same_input_membership(earlier, occurrence))
        {
            return true;
        }
    }
    false
}

fn unavailable_category(role: &str) -> Category {
    match role {
        "user" => Category::UserInput,
        "assistant" | "reasoning" => Category::AgentFeedback,
        "function_call" | "custom_tool_call" => Category::Action,
        "function_call_output" | "custom_tool_call_output" => Category::ToolResult,
        _ => Category::HarnessInput,
    }
}

fn push_occurrence_input(
    document: &mut Document,
    session: &Session,
    model_activity: &super::Activity,
    occurrence: &Occurrence,
    policy: DisplayPolicy,
) {
    if occurrence.content_id.is_none() {
        let category = unavailable_category(&occurrence.role);
        document.push_section(&format!("{} · unavailable", category.label()), true, None);
        document.metrics(
            format!(
                "Native role · {} · Evidence · {:?} · line {} · Content unavailable",
                occurrence.role, occurrence.evidence, occurrence.line
            ),
            None,
        );
        return;
    }
    let view = session.semantic_input(model_activity, occurrence);
    if let Content::Message(message) = &view.content {
        let (title, category) = input_heading(session, message, occurrence.role.as_str());
        let stats = message_stats(message);
        let collapsed = policy.collapse(category, stats.0, stats.1);
        push_message_block(
            document,
            message,
            &title,
            collapsed,
            occurrence.evidence,
            occurrence.line,
            occurrence.role.as_str(),
        );
    } else {
        document.metrics(
            format!(
                "Native role · {} · Evidence · {:?} · line {}",
                occurrence.role, occurrence.evidence, occurrence.line
            ),
            None,
        );
        document.append(content(session, &view));
    }
}

fn push_retained_occurrence(
    document: &mut Document,
    session: &Session,
    model_activity: &super::Activity,
    occurrence: &Occurrence,
) {
    if occurrence.content_id.is_none() {
        let category = unavailable_category(&occurrence.role);
        document.metrics(
            format!(
                "{} · {} · {:?} · line {} · Content unavailable",
                category.label(),
                occurrence.role,
                occurrence.evidence,
                occurrence.line
            ),
            None,
        );
        return;
    }
    let view = session.semantic_input(model_activity, occurrence);
    if let Content::Message(message) = &view.content {
        let (title, _) = input_heading(session, message, occurrence.role.as_str());
        push_flat_message(
            document,
            session,
            message,
            &title,
            occurrence.role.as_str(),
            occurrence.evidence,
            occurrence.line,
        );
    } else {
        let category = presentation_category(session, &view);
        document.metrics(
            format!(
                "{} · {} · {:?} · line {}",
                category.label(),
                occurrence.role,
                occurrence.evidence,
                occurrence.line
            ),
            None,
        );
        document.append_flat(content(session, &view));
    }
}

fn push_retained_member(document: &mut Document, session: &Session, member: &GroupMember) {
    let Some(activity) = session.resolve(&member.id) else {
        return;
    };
    let Some(view) = session.semantic_activity(&member.id) else {
        return;
    };
    if let Content::Message(message) = &view.content {
        let raw_role = activity
            .details
            .last()
            .map(|o| o.role.as_str())
            .unwrap_or_else(|| role_name(message.role));
        let (title, _) = input_heading(session, message, raw_role);
        push_flat_message(
            document,
            session,
            message,
            &title,
            raw_role,
            member.evidence,
            member.line,
        );
    } else {
        let category = presentation_category(session, &view);
        document.metrics(
            format!(
                "{} · {} · {:?} · line {}",
                category.label(),
                occurrence_role(activity),
                member.evidence,
                member.line
            ),
            None,
        );
        document.append_flat(content(session, &view));
    }
}

fn occurrence_role(activity: &super::Activity) -> &str {
    activity
        .details
        .last()
        .map(|occurrence| occurrence.role.as_str())
        .unwrap_or("unknown")
}

/// Compose one reliable tool invocation and shell execution as one Action brick.
///
/// The observed shell command is shown once. The original invocation stays in
/// a collapsed section and in the underlying structured activities.
pub(crate) fn action(session: &Session, group: &ActionGroup) -> Document {
    let policy = DisplayPolicy::for_session(session);
    let mut document = Document::new();
    let tool_view = session.semantic_activity(&group.tool);
    let command_view = session.semantic_activity(&group.command);
    let record = session
        .resolve(&group.command)
        .and_then(|activity| activity.records.last())
        .map_or(0, |record| record.line);
    let mut combined = false;
    if let (Some(tool_view), Some(command_view)) = (&tool_view, &command_view) {
        if let (Content::Tool(tool), Content::Shell(shell)) =
            (&tool_view.content, &command_view.content)
        {
            let has_shell_action = shell.command.is_some()
                || shell.shell.is_some()
                || shell.cwd.is_some()
                || !shell.paths.is_empty()
                || shell.exit_code.is_some();
            if has_shell_action {
                document.shell_action(shell, record, policy);
                if shell.output.is_some() {
                    document.shell_output(shell, record, policy);
                } else {
                    document.tool_results(tool, policy);
                }
                document.original_invocation(tool);
                combined = true;
            } else {
                document.tool(tool, policy);
                combined = true;
            }
        }
    }
    if !combined {
        if let Some(view) = tool_view.as_ref().or(command_view.as_ref()) {
            match &view.content {
                Content::Tool(tool) => document.tool(tool, policy),
                Content::Shell(shell) => document.shell(shell, record, policy),
                _ => (),
            }
        }
    }
    if document.blocks.is_empty() {
        document.push(BlockKind::Text("No content recorded".into()), None);
    }
    document.assign_section_keys();
    document
}

/// Compose the grouped semantic document for one inference round.
pub(crate) fn inference<'a>(session: &'a Session, group: &'a InferenceGroup) -> Document {
    let model_activity = session.resolve(&group.model);
    let Some(model_view) = session.semantic_activity(&group.model) else {
        let mut document = Document::new();
        document.text("No content recorded", None);
        return document;
    };
    let mut document = Document::new();
    let Content::Model(model) = &model_view.content else {
        document.text("No content recorded", None);
        return document;
    };
    let policy = DisplayPolicy::for_session(session);

    if let Some(name) = model.name {
        document.field("Model", name, None);
    }
    document.metrics(usage(model.usage.as_ref()), None);
    if model.missing_outputs {
        document.metrics("Coverage · response items unavailable".into(), None);
    }
    if let Some(activity) = model_activity {
        for gap in activity.gaps.iter() {
            document.metrics(format!("Coverage · {}", one_line(gap)), None);
        }
        if let Some(round) = &activity.round {
            for gap in &round.gaps {
                if gap != "response items unavailable" {
                    document.metrics(format!("Coverage · {}", one_line(gap)), None);
                }
            }
        }
    }

    enum InputItem<'a> {
        Member(&'a GroupMember),
        ModelInput(usize),
        Occurrence(&'a Occurrence),
    }

    let mut inputs: Vec<(usize, bool, InputItem<'_>)> = Vec::new();
    let input_members: Vec<&GroupMember> = group
        .members
        .iter()
        .filter(|member| member.relation == MemberRelation::Input)
        .collect();
    for member in &input_members {
        let line = session
            .resolve(&member.id)
            .and_then(|a| a.records.first().map(|r| r.line))
            .map_or(member.line, |first| first.min(member.line));
        let retained = session
            .resolve(&member.id)
            .and_then(|a| a.details.last())
            .is_some_and(|occurrence| {
                retained_from_earlier_round(session, &group.model, occurrence)
            });
        inputs.push((line, retained, InputItem::Member(member)));
    }

    let round = model_activity.and_then(|activity| activity.round.as_ref());
    if let Some(round) = round {
        for occurrence in &round.inputs {
            let covered = input_members
                .iter()
                .filter_map(|member| session.resolve(&member.id))
                .any(|activity| super::group::owns_input(activity, occurrence));
            if covered {
                continue;
            }
            let retained = retained_from_earlier_round(session, &group.model, occurrence);
            inputs.push((occurrence.line, retained, InputItem::Occurrence(occurrence)));
        }
    } else {
        for (index, message) in model.inputs.iter().enumerate() {
            inputs.push((message.body.line, false, InputItem::ModelInput(index)));
        }
    }
    inputs.sort_by_key(|(line, ..)| *line);

    let mut retained_items = Vec::new();
    for (_, retained, item) in inputs {
        if retained {
            retained_items.push(item);
            continue;
        }
        match item {
            InputItem::Member(member) => push_member(&mut document, session, member, policy),
            InputItem::Occurrence(occurrence) => {
                if let Some(activity) = model_activity {
                    push_occurrence_input(&mut document, session, activity, occurrence, policy);
                }
            }
            InputItem::ModelInput(index) => {
                let message = &model.inputs[index];
                let raw_role = role_name(message.role);
                let (title, category) = input_heading(session, message, raw_role);
                let stats = message_stats(message);
                let collapsed = policy.collapse(category, stats.0, stats.1);
                push_message_block(
                    &mut document,
                    message,
                    &title,
                    collapsed,
                    message.body.evidence,
                    message.body.line,
                    raw_role,
                );
            }
        }
    }

    if !retained_items.is_empty() {
        document.push_section(
            "Previous Context",
            policy.previous_context_collapsed(),
            None,
        );
        for item in retained_items {
            match item {
                InputItem::Member(member) => push_retained_member(&mut document, session, member),
                InputItem::Occurrence(occurrence) => {
                    if let Some(activity) = model_activity {
                        push_retained_occurrence(&mut document, session, activity, occurrence);
                    }
                }
                InputItem::ModelInput(index) => {
                    let message = &model.inputs[index];
                    let raw_role = role_name(message.role);
                    let (title, _) = input_heading(session, message, raw_role);
                    push_flat_message(
                        &mut document,
                        session,
                        message,
                        &title,
                        raw_role,
                        message.body.evidence,
                        message.body.line,
                    );
                }
            }
        }
    }

    for reasoning in &model.reasoning {
        document.reasoning(reasoning, policy);
    }

    for member in group
        .members
        .iter()
        .filter(|m| m.relation == MemberRelation::Output)
    {
        push_member(&mut document, session, member, policy);
    }

    for message in &model.outputs {
        let absorbed = group
            .members
            .iter()
            .filter(|m| m.relation == MemberRelation::Output)
            .filter_map(|m| session.resolve(&m.id))
            .filter_map(|a| a.details.last())
            .any(|occurrence| {
                occurrence.line == message.body.line
                    && (message.body.content_id.is_none()
                        || occurrence.content_id.as_deref() == message.body.content_id)
            });
        if absorbed {
            continue;
        }
        let (title, _) = output_heading(message);
        let raw_role = role_name(message.role);
        push_message_block(
            &mut document,
            message,
            &title,
            false,
            message.body.evidence,
            message.body.line,
            raw_role,
        );
    }

    if !group.related.is_empty() {
        document.push_section("Action · related", false, None);
        for related in &group.related {
            let label = match related.kind {
                Kind::Tool => "Action",
                Kind::Retrieval => "Retrieval",
                _ => "Related activity",
            };
            document.field(
                label,
                &format!(
                    "{} · {:?} · #{}",
                    related.label,
                    related.status,
                    related.slot + 1
                ),
                None,
            );
        }
    }

    document.assign_section_keys();
    document
}

fn command_key(key: &str) -> bool {
    matches!(key, "cmd" | "command" | "script" | "code")
}

fn field_language(key: &str) -> &'static str {
    if command_key(key) {
        "bash"
    } else {
        "text"
    }
}

fn shell_language(shell: Option<&str>) -> &'static str {
    let Some(name) = shell else {
        return "bash";
    };
    match name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .to_ascii_lowercase()
        .trim_end_matches(".exe")
    {
        "pwsh" | "powershell" => "powershell",
        "cmd" => "cmd",
        _ => "bash",
    }
}

fn usage(usage: Option<&semantic::Tokens>) -> String {
    let Some(usage) = usage else {
        return "Tokens unknown".into();
    };
    let parts: Vec<_> = [
        ("input", usage.input),
        ("output", usage.output),
        ("cached input", usage.cached_input),
        ("cache write", usage.cache_write),
        ("reasoning", usage.reasoning),
        ("total", usage.total),
    ]
    .into_iter()
    .filter_map(|(label, count)| count.map(|n| format!("{n} {label}")))
    .collect();
    if parts.is_empty() {
        "Tokens unknown".into()
    } else {
        format!("Tokens · {}", parts.join(" · "))
    }
}

fn argv(args: &[&str]) -> String {
    args.iter()
        .map(|arg| {
            if arg.is_empty() || arg.contains(char::is_whitespace) || arg.contains('"') {
                format!("{arg:?}")
            } else {
                (*arg).to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn elapsed(d: Duration) -> String {
    let ms = d.as_millis();
    if ms == 0 && !d.is_zero() {
        return "<1 ms".into();
    }
    match ms {
        0..=999 => format!("{ms} ms"),
        1000..=59999 => format!("{}.{:03} s", ms / 1000, ms % 1000),
        _ => format!("{} min {}.{:03} s", ms / 60000, ms / 1000 % 60, ms % 1000),
    }
}

fn one_line(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
}
