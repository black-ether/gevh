//! Presentation-independent formatting of semantic content.
//!
//! This layer interprets one [`SemanticActivity`] into neutral blocks shared by
//! the terminal Detail renderer and the Markdown serializer. It never reads
//! rendered cells, viewport state or raw native records.

use super::access::{ActivityResource, ContextOccurrence, RoundResource};
use super::group::{ActionGroup, GroupMember, InferenceGroup, MemberRelation};
use super::hierarchy::{FinalAnswer, RoundChild};
use super::operations::{
    ApprovalOperation, ApprovalState, CommandOperation, ExecutionOperation, GenericOperation,
    OperationResult, PollKind, QuestionOperation, QuestionState,
};
use super::semantic::{
    self, is_config_text, is_injected_text, message_category, message_text, Category, Command,
    Content, Data, Generic, Message, Model, Operation, Part, Role, SemanticActivity, Tool,
};
use super::{Evidence, Kind, Occurrence, Session};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;
use unicode_segmentation::UnicodeSegmentation;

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

/// Visibility gate for derived status or metadata that must not appear until
/// the content it accompanies has finished revealing. `units` is the rendered
/// content unit count (`Text` graphemes, `Output` graphemes, `Lines` lines).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct RevealGate {
    pub record: usize,
    pub unit: RevealUnit,
    pub units: usize,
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
    pub gate: Option<RevealGate>,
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
            gate: None,
            collapsed: false,
            section_key: String::new(),
        });
    }

    fn push_gated(&mut self, kind: BlockKind, record: usize, unit: RevealUnit, units: usize) {
        self.blocks.push(Block {
            kind,
            reveal: None,
            gate: Some(RevealGate {
                record,
                unit,
                units,
            }),
            collapsed: false,
            section_key: String::new(),
        });
    }

    fn push_section(&mut self, title: &str, collapsed: bool, reveal: Option<RevealSpec>) {
        self.blocks.push(Block {
            kind: BlockKind::Section(title.to_owned()),
            reveal,
            gate: None,
            collapsed,
            section_key: String::new(),
        });
    }

    fn append(&mut self, document: Document) {
        for block in document.blocks {
            self.blocks.push(Block {
                kind: block.kind,
                reveal: block.reveal,
                gate: block.gate,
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
                    gate: block.gate,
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

#[derive(Clone, Copy)]
struct OutputGate {
    line: usize,
    units: usize,
}

fn merge_gate(gate: &mut Option<OutputGate>, line: Option<usize>, units: usize) {
    let Some(line) = line else {
        return;
    };
    *gate = Some(match *gate {
        None => OutputGate { line, units },
        Some(current) if line > current.line => OutputGate { line, units },
        Some(current) if line == current.line => OutputGate {
            line,
            units: current.units.saturating_add(units),
        },
        Some(current) => current,
    });
}

fn output_units(text: &str) -> usize {
    let text = if text.is_empty() { "(empty)" } else { text };
    text.lines().map(|line| line.graphemes(true).count()).sum()
}

fn reveal_text(line: Option<usize>) -> Option<RevealSpec> {
    line.map(|record| RevealSpec {
        record,
        unit: RevealUnit::Text,
    })
}

fn reveal_output(line: Option<usize>) -> Option<RevealSpec> {
    line.map(|record| RevealSpec {
        record,
        unit: RevealUnit::Output,
    })
}

impl Document {
    fn gated_metrics(&mut self, text: String, gate: Option<OutputGate>, line: Option<usize>) {
        if let Some(gate) = gate {
            self.push_gated(
                BlockKind::Metrics(text),
                gate.line,
                RevealUnit::Output,
                gate.units,
            );
        } else if let Some(line) = line {
            self.metrics(text, reveal_output(Some(line)));
        } else {
            self.metrics(text, None);
        }
    }

    fn gated_field(
        &mut self,
        key: &str,
        value: &str,
        gate: Option<OutputGate>,
        line: Option<usize>,
    ) {
        let kind = BlockKind::Field {
            key: key.to_owned(),
            value: value.to_owned(),
            code: None,
        };
        if let Some(gate) = gate {
            self.push_gated(kind, gate.line, RevealUnit::Output, gate.units);
        } else if let Some(line) = line {
            self.push(kind, reveal_output(Some(line)));
        } else {
            self.push(kind, None);
        }
    }
}

fn duration_label(source: semantic::DurationSource) -> &'static str {
    match source {
        semantic::DurationSource::Recorded => "Recorded",
        semantic::DurationSource::Timestamps => "From timestamps",
        semantic::DurationSource::InferredWrapper => "Inferred wrapper",
    }
}

fn occurrence_key(occurrence: &Occurrence) -> (usize, String, String) {
    (
        occurrence.line,
        occurrence.content_id.clone().unwrap_or_default(),
        occurrence.reference.clone().unwrap_or_default(),
    )
}

fn part_display_text(parts: &[Part<'_>]) -> String {
    let mut out = String::new();
    for part in parts {
        if !out.is_empty() {
            out.push('\n');
        }
        match part {
            Part::Text(text) => out.push_str(text),
            Part::Command(chunk) => out.push_str(&chunk.output),
            Part::Other(data) => {
                out.push_str(&serde_json::to_string_pretty(data).unwrap_or_default())
            }
        }
    }
    out
}

fn result_display_text(result: &OperationResult<'_>) -> String {
    if let Some(value) = result.value() {
        if let Some(output) = value.get("output").and_then(Value::as_str) {
            return output.to_owned();
        }
        if value.is_string() {
            if let Some(text) = result.text() {
                return text.to_owned();
            }
        }
    }
    if let Some(text) = result.text() {
        return text.to_owned();
    }
    if let Some(value) = result.value() {
        return serde_json::to_string_pretty(value).unwrap_or_default();
    }
    "(empty)".into()
}

fn result_gate(result: &OperationResult<'_>) -> Option<OutputGate> {
    let line = result.source_line()?;
    Some(OutputGate {
        line,
        units: output_units(&result_display_text(result)),
    })
}

fn render_result(document: &mut Document, result: &OperationResult<'_>) {
    let line = result.source_line();
    let reveal = reveal_output(line);
    let gate = result_gate(result);
    document.metrics(
        format!(
            "Result · {:?}{}",
            result.evidence(),
            line.map_or_else(String::new, |line| format!(" · line {line}"))
        ),
        reveal,
    );
    if let Some(value) = result.value() {
        if let Some(object) = value.as_object() {
            for (key, label) in [
                ("chunk_id", "Chunk"),
                ("session_id", "Session"),
                ("wall_time_seconds", "Wall time"),
                ("original_token_count", "Original tokens"),
            ] {
                if let Some(entry) = object.get(key).filter(|value| !value.is_null()) {
                    document.field(label, &entry.to_string(), reveal);
                }
            }
            if let Some(exit) = result.exit_code() {
                document.gated_field("Exit code", &exit.to_string(), gate, line);
            }
            let mut extra = object.clone();
            for key in [
                "output",
                "chunk_id",
                "session_id",
                "wall_time_seconds",
                "original_token_count",
                "exit_code",
            ] {
                extra.remove(key);
            }
            if !extra.is_empty() {
                let json = serde_json::to_string_pretty(&Value::Object(extra)).unwrap_or_default();
                document.code("json", &json, reveal);
            }
        }
    }
    if let Some(output) = result
        .value()
        .and_then(|value| value.get("output"))
        .and_then(Value::as_str)
    {
        document.output_text(output, reveal);
    } else if let Some(text) = result.text() {
        if let Some(value) = result.value().filter(|value| !value.is_string()) {
            if value.get("output").is_none() {
                document.json(&Data::from(value), reveal);
            } else {
                document.output_text(text, reveal);
            }
        } else {
            document.output_text(text, reveal);
        }
    } else if let Some(value) = result.value().filter(|value| value.is_string()) {
        document.output_text(value.as_str().unwrap_or(""), reveal);
    } else if let Some(value) = result.value() {
        document.json(&Data::from(value), reveal);
    } else {
        document.text("Content unavailable", None);
    }
}

fn render_parts(document: &mut Document, parts: &[Part<'_>], reveal: Option<RevealSpec>) {
    if parts.is_empty() {
        document.text("(empty)", reveal);
        return;
    }
    for part in parts {
        match part {
            Part::Text(text) => document.output_text(text, reveal),
            Part::Other(data) => {
                let json = serde_json::to_string_pretty(data).unwrap_or_default();
                document.code("json", &json, reveal);
            }
            Part::Command(chunk) => {
                document.metrics(
                    format!(
                        "Output chunk · {}{}{}",
                        chunk
                            .exit_code
                            .map_or_else(String::new, |code| format!("exit {code} · ")),
                        chunk
                            .duration()
                            .map_or_else(String::new, |duration| format!(
                                "{} · ",
                                elapsed(duration)
                            )),
                        format!("{:?}", chunk.evidence)
                    ),
                    reveal,
                );
                if let Some(id) = &chunk.chunk_id {
                    document.field("Chunk", id, reveal);
                }
                if let Some(id) = chunk.session_id {
                    document.field("Session", &id.to_string(), reveal);
                }
                document.output_text(&chunk.output, reveal);
            }
        }
    }
}

fn render_approval(
    document: &mut Document,
    approval: &ApprovalOperation,
    reveal: Option<RevealSpec>,
) {
    let state = match approval.state() {
        ApprovalState::Requested => "Requested · grant not recorded",
        ApprovalState::Granted => "Granted",
        ApprovalState::Denied => "Denied",
    };
    document.metrics(format!("Approval · {state}"), reveal);
    if let Some(permissions) = approval.permissions() {
        document.field("Permissions", permissions, reveal);
    }
    if let Some(justification) = approval.justification() {
        document.field("Justification", justification, reveal);
    }
    document.metrics(
        format!("Approval evidence · {:?}", approval.evidence()),
        reveal,
    );
    if let Some(decision) = approval.decision_evidence() {
        document.metrics(format!("Decision evidence · {decision:?}"), reveal);
    }
}

fn render_operation(
    document: &mut Document,
    session: &Session,
    operation: &ExecutionOperation<'_>,
) -> Option<OutputGate> {
    let invocation_line = operation.source_line();
    let text_reveal = reveal_text(invocation_line);
    let title = match operation.kind() {
        super::operations::OperationKind::Command => "Command",
        super::operations::OperationKind::Poll => "Poll",
        super::operations::OperationKind::Question => "Question",
        super::operations::OperationKind::Approval => "Approval",
        super::operations::OperationKind::Sleep => "Sleep",
        super::operations::OperationKind::Write => "Write",
        super::operations::OperationKind::Generic => "Generic tool",
        super::operations::OperationKind::Unsupported => "Unsupported expression",
    };
    document.push_section(
        &format!("Operation {} · {title}", operation.index() + 1),
        false,
        None,
    );
    document.metrics(
        format!(
            "Evidence · {:?} · invocation {}",
            operation.invocation_evidence(),
            operation.invocation_id()
        ),
        None,
    );
    if operation.is_parsed_only()
        && operation.kind() != super::operations::OperationKind::Approval
        && operation.kind() != super::operations::OperationKind::Unsupported
    {
        document.metrics("Parsed only · no execution evidence".into(), None);
    }
    let gate = if let Some(command) = operation.command() {
        render_command(document, session, command, invocation_line)
    } else if let Some(poll) = operation.poll() {
        render_poll(document, poll, invocation_line)
    } else if let Some(question) = operation.question() {
        render_question(document, question, invocation_line)
    } else if let Some(approval) = operation.approval() {
        render_approval(document, approval, text_reveal);
        None
    } else if let Some(sleep) = operation.sleep() {
        render_sleep(document, sleep, invocation_line)
    } else if let Some(write) = operation.write() {
        render_write(document, write, invocation_line)
    } else if let Some(generic) = operation.generic() {
        render_generic(document, generic, invocation_line)
    } else if let Some(unsupported) = operation.unsupported() {
        document.metrics(format!("Unsupported · {}", unsupported.reason()), None);
        document.code("text", unsupported.raw(), text_reveal);
        document.metrics(
            format!(
                "Unsupported evidence · {:?} · no result assigned",
                unsupported.invocation_evidence()
            ),
            None,
        );
        None
    } else {
        None
    };
    render_unsupported_arguments(document, operation, text_reveal);
    gate
}

fn render_unsupported_arguments(
    document: &mut Document,
    operation: &ExecutionOperation<'_>,
    reveal: Option<RevealSpec>,
) {
    let arguments = match operation.detail() {
        super::operations::OperationDetail::Command(command) => Some(command.arguments()),
        super::operations::OperationDetail::Poll(poll) => Some(poll.arguments()),
        super::operations::OperationDetail::Question(question) => Some(question.arguments()),
        super::operations::OperationDetail::Sleep(sleep) => Some(sleep.arguments()),
        super::operations::OperationDetail::Write(write) => Some(write.arguments()),
        super::operations::OperationDetail::Generic(generic) => Some(generic.arguments()),
        super::operations::OperationDetail::Approval(_)
        | super::operations::OperationDetail::Unsupported(_) => None,
    };
    let Some(arguments) = arguments else {
        return;
    };
    let unsupported: Vec<_> = arguments.unsupported_fields().collect();
    if unsupported.is_empty() {
        return;
    }
    document.push_section("Unsupported arguments", false, None);
    for (key, raw) in unsupported {
        document.code_field(key, raw, "text", reveal);
    }
}

fn render_command(
    document: &mut Document,
    _session: &Session,
    command: &CommandOperation<'_>,
    invocation_line: Option<usize>,
) -> Option<OutputGate> {
    let text_reveal = reveal_text(invocation_line);
    let mut gate: Option<OutputGate> = None;
    if let Some(approval) = command.approval() {
        render_approval(document, approval, text_reveal);
    }
    if let Some(script) = command.script() {
        document.command("bash", script, text_reveal);
    } else if let Some(raw) = command.arguments().raw() {
        document.code("text", raw, text_reveal);
    } else {
        document.text("Command script unavailable", None);
    }
    if let Some(cwd) = command.cwd() {
        document.field("Working directory", cwd, text_reveal);
    }
    if let Some(permissions) = command.sandbox_permissions() {
        if command.approval().is_none() && !command.arguments().contains("sandbox_permissions") {
            document.field("Sandbox permissions", permissions, text_reveal);
        }
    }
    if let Some(session_id) = command.yielded_session_id() {
        let display = format!("Session {session_id} · yielded");
        let line = command.result().and_then(OperationResult::source_line);
        merge_gate(&mut gate, line, 0);
        document.gated_field("Yielded", &display, gate, line);
    }
    if let Some(process) = command.process_id() {
        let line = command
            .native()
            .and_then(|native| native.records().iter().map(|record| record.line).max())
            .or_else(|| command.result().and_then(OperationResult::source_line));
        merge_gate(&mut gate, line, 0);
        document.gated_field("Process", &process, gate, line);
    }
    // Result chunks from the original tool invocation.
    if let Some(result) = command.result() {
        let line = result.source_line();
        merge_gate(&mut gate, line, output_units(&result_display_text(result)));
        render_result(document, result);
    }
    // Native command details provide authoritative cwd/exit/duration and the
    // observed shell output when no invocation result already carries it.
    let native = command.native();
    let mut rendered_output = false;
    if let Some(native) = &native {
        let native_semantic = native.semantic();
        let shell = match &native_semantic.content {
            Content::Shell(shell) => Some(shell),
            _ => None,
        };
        if let Some(shell) = shell {
            if command.cwd().is_none() {
                if let Some(cwd) = shell.cwd {
                    document.field("Working directory", cwd, text_reveal);
                }
            }
            let native_line = native
                .records()
                .iter()
                .map(|record| record.line)
                .chain(native.details().iter().map(|occurrence| occurrence.line))
                .max();
            if command.result().is_none() {
                if let Some(parts) = &shell.output {
                    rendered_output = true;
                    let text = part_display_text(parts);
                    merge_gate(&mut gate, native_line, output_units(&text));
                    render_parts(document, parts, reveal_output(native_line));
                }
            } else {
                rendered_output = true;
            }
        }
    }
    if command.result().is_some() {
        rendered_output = true;
    }
    if !rendered_output && !command.is_parsed_only() {
        document.metrics("Result · unavailable in this snapshot".into(), None);
    }
    // Authoritative native status and timing, gated behind result reveal.
    let status = command.status();
    let exit = command.exit_code();
    let native = native.as_ref();
    let status_line =
        native.and_then(|native| native.records().iter().map(|record| record.line).max());
    if let Some(exit) = exit {
        merge_gate(&mut gate, status_line, 0);
        document.gated_field("Exit code", &exit.to_string(), gate, status_line);
    }
    let status_label = match status {
        semantic::Status::Unknown => "Unknown",
        semantic::Status::Running => "Running",
        semantic::Status::Incomplete => "Incomplete",
        semantic::Status::Completed => "Completed",
        semantic::Status::Failed => "Failed",
        semantic::Status::Cancelled => "Cancelled",
    };
    document.gated_metrics(
        format!("Command status · {status_label}"),
        gate,
        status_line,
    );
    if let Some((duration, source)) = command.duration() {
        document.gated_metrics(
            format!(
                "Command duration · {} · {}",
                elapsed(duration),
                duration_label(source)
            ),
            gate,
            status_line,
        );
    }
    if let Some((duration, source)) = command.native_duration() {
        let line =
            native.and_then(|native| native.records().iter().map(|record| record.line).max());
        let mut native_gate = gate;
        merge_gate(&mut native_gate, line, 0);
        document.gated_metrics(
            format!(
                "Native duration · {} · {}",
                elapsed(duration),
                duration_label(source)
            ),
            native_gate,
            line,
        );
    }
    gate
}

fn render_poll(
    document: &mut Document,
    poll: &super::operations::PollOperation<'_>,
    invocation_line: Option<usize>,
) -> Option<OutputGate> {
    let text_reveal = reveal_text(invocation_line);
    let kind = match poll.kind() {
        PollKind::WriteStdin => "Write stdin",
        PollKind::Wait => "Wait",
    };
    document.field("Poll kind", kind, text_reveal);
    if let Some(session_id) = poll.session_id() {
        document.field("Session", &session_id.to_string(), text_reveal);
    }
    if let Some(cell) = poll.cell_id() {
        document.field("Cell", cell, text_reveal);
    }
    if let Some(chars) = poll.chars() {
        document.field("Chars", chars, text_reveal);
    }
    if let Some(terminate) = poll.terminate() {
        document.field("Terminate", &terminate.to_string(), text_reveal);
    }
    if poll.reference_ambiguous() {
        document.metrics("Origin · ambiguous".into(), text_reveal);
    } else if let Some(execution) = poll.referenced_execution_id() {
        document.field("Originating execution", &execution, text_reveal);
    } else {
        document.metrics("Origin · unresolved".into(), text_reveal);
    }
    if let Some(process) = poll.referenced_process_id() {
        document.field("Process", &process, text_reveal);
    }
    let mut gate = None;
    if let Some(result) = poll.result() {
        let line = result.source_line();
        merge_gate(&mut gate, line, output_units(&result_display_text(result)));
        render_result(document, result);
    }
    let status = match poll.status() {
        semantic::Status::Unknown => "Unknown",
        semantic::Status::Running => "Running",
        semantic::Status::Incomplete => "Incomplete",
        semantic::Status::Completed => "Completed",
        semantic::Status::Failed => "Failed",
        semantic::Status::Cancelled => "Cancelled",
    };
    document.gated_metrics(
        format!("Poll status · {status}"),
        gate,
        poll.result().and_then(OperationResult::source_line),
    );
    gate
}

fn render_question(
    document: &mut Document,
    question: &QuestionOperation<'_>,
    invocation_line: Option<usize>,
) -> Option<OutputGate> {
    let text_reveal = reveal_text(invocation_line);
    for (index, item) in question.questions().iter().enumerate() {
        document.field(&format!("Question {}", index + 1), &item.title, text_reveal);
        for (option_index, option) in item.options.iter().enumerate() {
            let value = match &option.description {
                Some(description) => format!("{} · {}", option.label, description),
                None => option.label.clone(),
            };
            document.field(&format!("Option {}", option_index + 1), &value, text_reveal);
        }
    }
    let mut gate = None;
    if let Some(result) = question.result() {
        let line = result.source_line();
        merge_gate(&mut gate, line, output_units(&result_display_text(result)));
        render_result(document, result);
    }
    let line = question.result().and_then(OperationResult::source_line);
    let state = match question.state() {
        QuestionState::Asked => "Asked",
        QuestionState::Accepted => "Accepted",
        QuestionState::Answered => "Answered",
    };
    document.gated_metrics(format!("Question state · {state}"), gate, line);
    if let Some(accepted) = question.accepted() {
        document.gated_metrics(format!("Accepted · {accepted}"), gate, line);
    }
    document.gated_metrics(
        format!(
            "Answered · {}",
            if question.answered() { "yes" } else { "no" }
        ),
        gate,
        line,
    );
    if let Some(answer) = question.answer() {
        let text = serde_json::to_string_pretty(answer).unwrap_or_default();
        document.gated_field("Answer", &text, gate, line);
    }
    gate
}

fn render_sleep(
    document: &mut Document,
    sleep: &super::operations::SleepOperation<'_>,
    invocation_line: Option<usize>,
) -> Option<OutputGate> {
    let text_reveal = reveal_text(invocation_line);
    if let Some(duration) = sleep.duration_ms() {
        document.field("Requested duration", &format!("{duration} ms"), text_reveal);
    }
    let mut gate = None;
    if let Some(result) = sleep.result() {
        let line = result.source_line();
        merge_gate(&mut gate, line, output_units(&result_display_text(result)));
        render_result(document, result);
    }
    let line = sleep.result().and_then(OperationResult::source_line);
    let completed = match sleep.completed() {
        Some(true) => "Completed · yes",
        Some(false) => "Completed · no",
        None => "Completion · not recorded",
    };
    document.gated_metrics(format!("Sleep · {completed}"), gate, line);
    if let Some(duration) = sleep.elapsed() {
        document.gated_metrics(format!("Elapsed · {}", elapsed(duration)), gate, line);
    }
    gate
}

fn render_write(
    document: &mut Document,
    write: &super::operations::WriteOperation<'_>,
    invocation_line: Option<usize>,
) -> Option<OutputGate> {
    let text_reveal = reveal_text(invocation_line);
    if let Some(path) = write.path() {
        document.field("Path", path, text_reveal);
    }
    if !write.body().is_empty() {
        document.code("text", write.body(), text_reveal);
    } else {
        document.text("(empty)", text_reveal);
    }
    let mut gate = None;
    if let Some(result) = write.result() {
        merge_gate(
            &mut gate,
            result.source_line(),
            output_units(&result_display_text(result)),
        );
        render_result(document, result);
    }
    gate
}

fn render_generic(
    document: &mut Document,
    generic: &GenericOperation<'_>,
    invocation_line: Option<usize>,
) -> Option<OutputGate> {
    let text_reveal = reveal_text(invocation_line);
    if let Some(name) = generic.name() {
        document.field("Tool", name, text_reveal);
    }
    if let Some(value) = generic.arguments().value() {
        let json = serde_json::to_string_pretty(value).unwrap_or_default();
        document.code("json", &json, text_reveal);
    } else if let Some(raw) = generic.raw_arguments() {
        document.code("text", raw, text_reveal);
    } else {
        document.text("Arguments not recorded", None);
    }
    if generic.results().is_empty() {
        document.text("Result not recorded", None);
    }
    let mut gate = None;
    for result in generic.results() {
        merge_gate(
            &mut gate,
            result.source_line(),
            output_units(&result_display_text(result)),
        );
        render_result(document, result);
    }
    gate
}

fn render_execution(
    document: &mut Document,
    session: &Session,
    execution: &super::hierarchy::ExecutionResource<'_>,
) {
    let label = execution.semantic().label.to_owned();
    render_execution_titled(document, session, execution, format!("Execution · {label}"));
}

fn render_execution_titled(
    document: &mut Document,
    session: &Session,
    execution: &super::hierarchy::ExecutionResource<'_>,
    title: String,
) {
    let status = execution.status();
    document.push_section(&title, false, None);
    let invocation_line = execution
        .details()
        .iter()
        .find(|occurrence| occurrence.role.ends_with("_call"))
        .map(|occurrence| occurrence.line)
        .or_else(|| execution.records().first().map(|record| record.line));
    document.metrics(
        format!(
            "Invocation {} · round association {:?}",
            execution.id(),
            execution.association_evidence()
        ),
        None,
    );
    let mut execution_gate: Option<OutputGate> = None;
    if let Some(wrapper) = execution.wrapper() {
        let line = wrapper.source_line();
        let text = wrapper.text().unwrap_or_default();
        let wrapper_gate = line.map(|line| OutputGate {
            line,
            units: output_units(text),
        });
        merge_gate(&mut execution_gate, line, output_units(text));
        let status_label = wrapper.status().map_or("Unknown", status_name);
        document.gated_metrics(format!("Wrapper · {status_label}"), wrapper_gate, line);
        if let Some(duration) = wrapper.duration() {
            document.gated_metrics(
                format!(
                    "Wrapper duration · {} · {:?}",
                    elapsed(duration),
                    wrapper.evidence()
                ),
                wrapper_gate,
                line,
            );
        }
    }
    let operations: Vec<_> = execution.operations().collect();
    if operations.is_empty() {
        document.text(
            "No parsed operations; see original invocation evidence",
            None,
        );
    }
    for operation in &operations {
        if let Some(gate) = render_operation(document, session, operation) {
            merge_gate(&mut execution_gate, Some(gate.line), gate.units);
        }
    }
    for result in execution.unresolved_results() {
        document.push_section("Unresolved Result", false, None);
        document.metrics("Not assigned to any parsed operation".into(), None);
        render_result(document, &result);
        merge_gate(
            &mut execution_gate,
            result.source_line(),
            output_units(&result_display_text(&result)),
        );
    }
    document.gated_metrics(
        format!("Execution status · {}", status_name(status)),
        execution_gate,
        None,
    );
    // Original invocation and wrapper text stay collapsed by default.
    document.push_section("Original invocation · raw", true, None);
    if let Some(invocation) = execution.invocation() {
        let json = serde_json::to_string_pretty(invocation).unwrap_or_default();
        document.code("json", &json, reveal_text(invocation_line));
    } else {
        document.text("Invocation content unavailable", None);
    }
    if let Some(wrapper) = execution.wrapper() {
        if let Some(text) = wrapper.text() {
            document.output_text(text, reveal_output(wrapper.source_line()));
        }
    }
}

fn status_name(status: semantic::Status) -> &'static str {
    match status {
        semantic::Status::Unknown => "Unknown",
        semantic::Status::Running => "Running",
        semantic::Status::Incomplete => "Incomplete",
        semantic::Status::Completed => "Completed",
        semantic::Status::Failed => "Failed",
        semantic::Status::Cancelled => "Cancelled",
    }
}

fn render_input_occurrence(
    document: &mut Document,
    session: &Session,
    occurrence: &ContextOccurrence<'_>,
    policy: DisplayPolicy,
    request_keys: &BTreeSet<(usize, String, String)>,
    steering_keys: &BTreeSet<(usize, String, String)>,
) {
    if occurrence.content_id().is_none() {
        let category = unavailable_category(occurrence.role());
        document.metrics(
            format!(
                "{} · {} · unavailable · Evidence {:?} · line {}",
                category.label(),
                occurrence.role(),
                occurrence.evidence(),
                occurrence.line()
            ),
            None,
        );
        return;
    }
    let view = occurrence.semantic();
    if let Content::Message(message) = &view.content {
        let raw_role = occurrence.role();
        let (mut title, category) = input_heading(session, message, raw_role);
        let key = occurrence_key(occurrence.occurrence());
        if category == Category::UserInput && steering_keys.contains(&key) {
            title = "User Input · steering".into();
        } else if category == Category::UserInput && request_keys.contains(&key) {
            title = "User Input · request".into();
        }
        let stats = message_stats(message);
        let collapsed = policy.collapse(category, stats.0, stats.1);
        push_message_block(
            document,
            message,
            &title,
            collapsed,
            occurrence.evidence(),
            occurrence.line(),
            raw_role,
        );
    } else {
        document.metrics(
            format!(
                "Native role · {} · Evidence · {:?} · line {}",
                occurrence.role(),
                occurrence.evidence(),
                occurrence.line()
            ),
            None,
        );
        document.append(content(session, &view));
    }
}

fn render_retained_input_occurrence(
    document: &mut Document,
    session: &Session,
    occurrence: &ContextOccurrence<'_>,
) {
    if occurrence.content_id().is_none() {
        let category = unavailable_category(occurrence.role());
        document.metrics(
            format!(
                "{} · {} · unavailable · Evidence {:?} · line {}",
                category.label(),
                occurrence.role(),
                occurrence.evidence(),
                occurrence.line()
            ),
            None,
        );
        return;
    }
    let view = occurrence.semantic();
    if let Content::Message(message) = &view.content {
        let raw_role = occurrence.role();
        let (title, _) = input_heading(session, message, raw_role);
        push_flat_message(
            document,
            session,
            message,
            &title,
            raw_role,
            occurrence.evidence(),
            occurrence.line(),
        );
    } else {
        document.metrics(
            format!(
                "Native role · {} · Evidence · {:?} · line {}",
                occurrence.role(),
                occurrence.evidence(),
                occurrence.line()
            ),
            None,
        );
        document.append_flat(content(session, &view));
    }
}

fn render_reasoning_occurrence(
    document: &mut Document,
    session: &Session,
    occurrence: &ContextOccurrence<'_>,
    policy: DisplayPolicy,
) {
    let view = occurrence.semantic();
    let Content::Message(message) = &view.content else {
        document.append(content(session, &view));
        return;
    };
    let Some(parts) = &message.body.parts else {
        document.push_section("Reasoning · unavailable", true, None);
        document.metrics(
            format!(
                "Evidence · {:?} · line {} · Content unavailable",
                occurrence.evidence(),
                occurrence.line()
            ),
            None,
        );
        return;
    };
    let text = parts.join("\n");
    let stats = text_stats(&text);
    document.push_section(
        "Reasoning",
        policy.collapse(Category::Thinking, stats.0, stats.1),
        None,
    );
    document.metrics(
        format!(
            "Evidence · {:?} · line {}",
            occurrence.evidence(),
            occurrence.line()
        ),
        None,
    );
    let reveal = Some(RevealSpec {
        record: occurrence.line(),
        unit: RevealUnit::Text,
    });
    if parts.iter().all(|part| part.is_empty()) {
        document.text("(empty)", reveal);
    } else {
        for part in parts {
            if !part.is_empty() {
                document.text(part, reveal);
            }
        }
    }
}

fn render_output_occurrence(
    document: &mut Document,
    session: &Session,
    occurrence: &ContextOccurrence<'_>,
    policy: DisplayPolicy,
) {
    if occurrence.content_id().is_none() {
        let category = unavailable_category(occurrence.role());
        document.push_section(&format!("{} · unavailable", category.label()), true, None);
        document.metrics(
            format!(
                "Native role · {} · Evidence · {:?} · line {} · Content unavailable",
                occurrence.role(),
                occurrence.evidence(),
                occurrence.line()
            ),
            None,
        );
        return;
    }
    let view = occurrence.semantic();
    if let Content::Message(message) = &view.content {
        let raw_role = occurrence.role();
        let (title, category) = output_heading(message);
        let stats = message_stats(message);
        let collapsed = policy.collapse(category, stats.0, stats.1);
        push_message_block(
            document,
            message,
            &title,
            collapsed,
            occurrence.evidence(),
            occurrence.line(),
            raw_role,
        );
    } else {
        document.metrics(
            format!(
                "Native role · {} · Evidence · {:?} · line {}",
                occurrence.role(),
                occurrence.evidence(),
                occurrence.line()
            ),
            None,
        );
        document.append(content(session, &view));
    }
}

fn render_final_answer(
    document: &mut Document,
    session: &Session,
    answer: &FinalAnswer<'_>,
    _policy: DisplayPolicy,
) {
    let occurrence = answer.occurrence();
    let semantic = if let Some(activity) = answer.activity() {
        activity.semantic()
    } else {
        answer.semantic()
    };
    if let Content::Message(message) = &semantic.content {
        push_message_block(
            document,
            message,
            "Final Answer",
            false,
            answer.evidence(),
            answer.line(),
            &occurrence.role,
        );
    } else if occurrence.content_id.is_none() {
        document.push_section("Final Answer · unavailable", true, None);
        document.metrics(
            format!(
                "Evidence · {:?} · line {} · Content unavailable",
                answer.evidence(),
                answer.line()
            ),
            None,
        );
    } else {
        document.metrics(
            format!(
                "Final Answer · Evidence · {:?} · line {}",
                answer.evidence(),
                answer.line()
            ),
            None,
        );
        document.append(content(session, &semantic));
    }
}

fn render_standalone_activity(
    document: &mut Document,
    session: &Session,
    activity: &ActivityResource<'_>,
    _policy: DisplayPolicy,
) {
    let view = activity.semantic();
    document.push_section(
        &format!(
            "Standalone · {} · {:?}",
            semantic_label(activity.kind()),
            activity.kind()
        ),
        false,
        None,
    );
    document.metrics(
        format!(
            "Activity {} · status {:?} · line {}",
            activity.id(),
            activity.status(),
            activity
                .details()
                .iter()
                .map(|occurrence| occurrence.line)
                .min()
                .or_else(|| activity.records().first().map(|record| record.line))
                .unwrap_or(0)
        ),
        None,
    );
    document.append(content(session, &view));
}

pub(crate) fn supplementary_activities<'a>(
    session: &'a Session,
) -> Vec<(&'static str, ActivityResource<'a>)> {
    let access = session.access();
    let command_ids: BTreeSet<String> = access
        .executions()
        .flat_map(|execution| {
            execution
                .commands()
                .map(|command| command.id().to_owned())
                .collect::<Vec<_>>()
        })
        .collect();
    let mut rows: Vec<(&'static str, ActivityResource<'a>)> = Vec::new();
    let mut seen = BTreeSet::new();
    for turn in access.turns() {
        for activity in turn.standalone_activities() {
            if activity.owner_round_id().is_none()
                && !command_ids.contains(activity.id())
                && seen.insert(activity.id().to_owned())
            {
                rows.push(("Turn-owned standalone", activity));
            }
        }
    }
    for activity in access.unassociated_activities() {
        if !command_ids.contains(activity.id()) && seen.insert(activity.id().to_owned()) {
            rows.push(("Unassociated", activity));
        }
    }
    for activity in access.ambiguous_activities() {
        if !command_ids.contains(activity.id()) && seen.insert(activity.id().to_owned()) {
            rows.push(("Ambiguous", activity));
        }
    }
    rows
}

fn render_supplementary_activity(
    document: &mut Document,
    session: &Session,
    category: &str,
    activity: &ActivityResource<'_>,
    flat: bool,
) {
    if let Some(execution) = session.access().execution(activity.id()) {
        let label = activity.semantic().label.to_owned();
        render_execution_titled(
            document,
            session,
            &execution,
            format!("Supplementary · {category} · Execution · {label}"),
        );
    } else {
        let view = activity.semantic();
        let body = content(session, &view);
        if flat {
            document.append_flat(body);
        } else {
            document.append(body);
        }
    }
}

/// Explicit supplementary collection for evidence with no round ownership.
pub(crate) fn supplementary(session: &Session) -> Document {
    let mut document = Document::new();
    let rows = supplementary_activities(session);
    if rows.is_empty() {
        document.text("No supplementary activities", None);
    } else {
        document.metrics(
            format!(
                "Supplementary evidence · {} activities outside rounds",
                rows.len()
            ),
            None,
        );
        for (category, activity) in rows {
            let view = activity.semantic();
            let label = presentation_label(session, &view);
            let line = activity
                .details()
                .iter()
                .map(|occurrence| occurrence.line)
                .min()
                .or_else(|| activity.records().first().map(|record| record.line))
                .unwrap_or(0);
            let evidence = activity
                .details()
                .iter()
                .map(|occurrence| occurrence.evidence)
                .next()
                .unwrap_or(Evidence::Unavailable);
            if session.access().execution(activity.id()).is_none() {
                document.push_section(
                    &format!("Supplementary · {category} · {} · {label}", activity.id()),
                    false,
                    None,
                );
                let duration = activity
                    .duration()
                    .map(|(duration, source)| {
                        format!("{} · {}", elapsed(duration), duration_label(source))
                    })
                    .unwrap_or_else(|| "Unavailable".into());
                document.metrics(
                    format!(
                        "Activity {} · {:?} · status {:?} · Duration · {duration} · line {line} · Evidence {:?}",
                        activity.id(),
                        activity.kind(),
                        activity.status(),
                        evidence
                    ),
                    None,
                );
            }
            render_supplementary_activity(&mut document, session, category, &activity, false);
        }
    }
    document.assign_section_keys();
    document
}

fn render_supplementary(document: &mut Document, session: &Session) {
    let rows = supplementary_activities(session);
    if rows.is_empty() {
        return;
    }
    document.push_section(
        &format!(
            "Supplementary evidence · {} activities outside rounds",
            rows.len()
        ),
        false,
        None,
    );
    for (category, activity) in rows {
        let view = activity.semantic();
        let label = presentation_label(session, &view);
        let line = activity
            .details()
            .iter()
            .map(|occurrence| occurrence.line)
            .min()
            .or_else(|| activity.records().first().map(|record| record.line))
            .unwrap_or(0);
        let evidence = activity
            .details()
            .iter()
            .map(|occurrence| occurrence.evidence)
            .next()
            .unwrap_or(Evidence::Unavailable);
        if session.access().execution(activity.id()).is_some() {
            render_supplementary_activity(document, session, category, &activity, false);
            continue;
        }
        document.push_section(
            &format!("Supplementary · {category} · {} · {label}", activity.id()),
            true,
            None,
        );
        let duration = activity
            .duration()
            .map(|(duration, source)| format!("{} · {}", elapsed(duration), duration_label(source)))
            .unwrap_or_else(|| "Unavailable".into());
        document.metrics(
            format!(
                "Activity {} · {label} · {:?} · status {:?} · Duration · {duration} · line {line} · Evidence {:?}",
                activity.id(),
                activity.kind(),
                activity.status(),
                evidence
            ),
            None,
        );
        render_supplementary_activity(document, session, category, &activity, true);
    }
}

/// Compose one Round Detail document from the shared hierarchy and execution
/// resources. Round-owned standalone activities and executions stay in
/// chronological child order; final answers are rendered once per evidence.
pub(crate) fn round(session: &Session, round: &RoundResource<'_>) -> Document {
    let policy = DisplayPolicy::for_session(session);
    let mut document = Document::new();
    if let Some(turn) = round.parent_turn() {
        document.metrics(
            format!(
                "Turn {:02} · {} · {}",
                turn.number(),
                turn.id(),
                turn.state().as_str()
            ),
            None,
        );
    } else if let Some(turn) = round.turn_id() {
        document.metrics(format!("Turn {turn} · unavailable"), None);
    } else {
        document.metrics("Turn · unassociated".into(), None);
    }
    document.metrics(
        format!("Round {:02} · {}", round.number(), round.id()),
        None,
    );
    if let Some(response) = round.response_id() {
        document.field("Response", response, None);
    }
    if let Some(window) = round.window() {
        document.field("Window", window, None);
    }
    if let Some(sampled) = round.sampled_through() {
        document.metrics(format!("Sampled through history sequence {sampled}"), None);
    }
    if let Some((duration, source)) = round.duration() {
        document.metrics(
            format!(
                "Duration · {} · {}",
                elapsed(duration),
                duration_label(source)
            ),
            None,
        );
    } else {
        document.metrics("Duration · Unavailable".into(), None);
    }
    let timing = round.timing();
    if let Some(first) = timing.first_observed {
        if let Some(last) = timing.last_observed.filter(|last| *last != first) {
            document.metrics(format!("Observed · {first} – {last}"), None);
        } else {
            document.metrics(format!("Observed · {first}"), None);
        }
    }
    let usage_summary = round.usage_summary();
    if usage_summary.is_available() {
        document.metrics(usage(round.usage().as_ref()), None);
        if usage_summary.partial {
            let detail = if usage_summary.rounds_missing_usage > 0 {
                format!(
                    "{} of {} rounds recorded",
                    usage_summary.rounds_with_usage, usage_summary.rounds_total
                )
            } else {
                "some fields missing".into()
            };
            document.metrics(format!("Usage · partial · {detail}"), None);
        }
    } else {
        document.metrics("Usage · Unavailable".into(), None);
    }
    if let Some(name) = round.model().model_name() {
        document.field("Model", name, None);
    }
    let model_view = round.model().semantic();
    if let Content::Model(model) = &model_view.content {
        if model.missing_outputs {
            document.metrics("Coverage · response items unavailable".into(), None);
        }
    }
    for gap in round.gaps() {
        if gap != "response items unavailable" {
            document.metrics(format!("Coverage · {}", one_line(gap)), None);
        }
    }
    for gap in round.model().gaps() {
        document.metrics(format!("Coverage · {}", one_line(gap)), None);
    }
    if !round.has_outputs() {
        document.metrics("Response content · unavailable".into(), None);
    }

    let final_answers: Vec<FinalAnswer<'_>> = round.final_answers().collect();
    let final_keys: BTreeSet<_> = final_answers
        .iter()
        .map(|answer| occurrence_key(answer.occurrence()))
        .collect();
    let (request_keys, steering_keys) = round.parent_turn().map_or_else(
        || (BTreeSet::new(), BTreeSet::new()),
        |turn| {
            let request = turn
                .initial_request()
                .map(|message| occurrence_key(message.occurrence()))
                .into_iter()
                .collect();
            let steering = turn
                .steering()
                .map(|message| occurrence_key(message.occurrence()))
                .collect();
            (request, steering)
        },
    );
    let mut rendered_final: BTreeSet<(usize, String, String)> = BTreeSet::new();
    let command_ids: BTreeSet<String> = round
        .executions()
        .flat_map(|execution| {
            execution
                .commands()
                .map(|command| command.id().to_owned())
                .collect::<Vec<_>>()
        })
        .collect();
    let mut retained_inputs = Vec::new();
    for child in round.children() {
        match child {
            RoundChild::Input(occurrence) => {
                if retained_from_earlier_round(session, round.id(), occurrence.occurrence()) {
                    retained_inputs.push(occurrence);
                } else {
                    render_input_occurrence(
                        &mut document,
                        session,
                        &occurrence,
                        policy,
                        &request_keys,
                        &steering_keys,
                    );
                }
            }
            RoundChild::Output(occurrence) => {
                if occurrence.role().ends_with("_call") {
                    // Tool invocations are rendered once as structured
                    // executions from the shared hierarchy.
                    continue;
                }
                let key = occurrence_key(occurrence.occurrence());
                if final_keys.contains(&key) {
                    if rendered_final.insert(key.clone()) {
                        if let Some(answer) = final_answers
                            .iter()
                            .find(|answer| occurrence_key(answer.occurrence()) == key)
                        {
                            render_final_answer(&mut document, session, answer, policy);
                        }
                    }
                } else if occurrence.role() == "reasoning" {
                    render_reasoning_occurrence(&mut document, session, &occurrence, policy);
                } else {
                    render_output_occurrence(&mut document, session, &occurrence, policy);
                }
            }
            RoundChild::Activity(activity) => {
                if command_ids.contains(activity.id()) {
                    // Native commands are presented once as structured
                    // operations inside their owning execution.
                    continue;
                }
                let final_key = activity
                    .details()
                    .iter()
                    .map(occurrence_key)
                    .find(|key| final_keys.contains(key));
                if let Some(key) = final_key {
                    if rendered_final.insert(key.clone()) {
                        if let Some(answer) = final_answers
                            .iter()
                            .find(|answer| occurrence_key(answer.occurrence()) == key)
                        {
                            render_final_answer(&mut document, session, answer, policy);
                        }
                    }
                } else {
                    render_standalone_activity(&mut document, session, &activity, policy);
                }
            }
            RoundChild::Execution(execution) => {
                render_execution(&mut document, session, &execution);
            }
        }
    }
    for answer in &final_answers {
        let key = occurrence_key(answer.occurrence());
        if rendered_final.insert(key) {
            render_final_answer(&mut document, session, answer, policy);
        }
    }
    if !retained_inputs.is_empty() {
        document.push_section(
            &format!(
                "Previous Context · {} retained inputs",
                retained_inputs.len()
            ),
            true,
            None,
        );
        for occurrence in retained_inputs {
            render_retained_input_occurrence(&mut document, session, &occurrence);
        }
    }
    render_supplementary(&mut document, session);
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
