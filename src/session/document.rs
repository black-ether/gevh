//! Presentation-independent formatting of semantic content.
//!
//! This layer interprets one [`SemanticActivity`] into neutral blocks shared by
//! the terminal Detail renderer and the Markdown serializer. It never reads
//! rendered cells, viewport state or raw native records.

use super::group::{GroupMember, InferenceGroup, MemberRelation};
use super::semantic::{
    self, Command, Content, Data, Generic, Message, Model, Operation, Part, Role, SemanticActivity,
    Tool,
};
use super::{Evidence, Kind, Occurrence, Session};
use std::collections::BTreeMap;
use std::time::Duration;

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
                collapsed: false,
                section_key: block.section_key,
            });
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

/// Format the human-readable content of one semantic activity.
pub(crate) fn content(session: &Session, view: &SemanticActivity<'_>) -> Document {
    let record = session
        .resolve(view.id)
        .and_then(|activity| activity.records.last())
        .map_or(0, |record| record.line);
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
        Content::Model(model) => document.model(session, view.id, model),
        Content::Tool(tool) => document.tool(tool),
        Content::Shell(shell) => document.shell(shell, record),
        Content::Files(files) => document.files(files, record),
        Content::Generic(generic) => document.generic(generic),
    }
    if document.blocks.is_empty() {
        document.push(BlockKind::Text("No content recorded".into()), None);
    }
    document.assign_section_keys();
    document
}

impl Document {
    fn section(&mut self, title: &str, reveal: Option<RevealSpec>) {
        self.push_section(title, false, reveal);
    }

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

    fn message_section(&mut self, message: &Message<'_>, title: &str, reveal: Option<RevealSpec>) {
        self.section(title, None);
        self.message(message, reveal);
    }

    fn model(&mut self, session: &Session, id: &str, model: &Model<'_>) {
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
                self.message_section(message, &format!("Recorded {role} message"), None);
            }
        }
        for reasoning in &model.reasoning {
            if let Some(parts) = &reasoning.parts {
                self.section("Visible reasoning", None);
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
            } else {
                self.text("Reasoning text unavailable from the source", None);
            }
        }
        let order = session.execution_order();
        for message in &model.outputs {
            let title = match message.role {
                Role::Commentary => "Progress",
                Role::FinalAnswer => "Final answer",
                _ => "Assistant response",
            };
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
                let reveal = matches!(
                    message.role,
                    Role::Commentary | Role::FinalAnswer | Role::Assistant
                )
                .then_some(RevealSpec {
                    record: message.body.line,
                    unit: RevealUnit::Text,
                });
                self.message_section(message, title, reveal);
            }
        }
    }

    fn shell(&mut self, shell: &semantic::Shell<'_>, record: usize) {
        if let Some(command) = &shell.command {
            self.section("Command", None);
            let (language, text) = if let Some(script) = shell.script {
                (shell_language(shell.shell), script.to_owned())
            } else {
                match command {
                    Command::Line(line) => (shell_language(shell.shell), (*line).to_owned()),
                    Command::Argv(args) => (shell_language(shell.shell), argv(args)),
                }
            };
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
        if let Some(output) = &shell.output {
            self.section("Output", None);
            let reveal = Some(RevealSpec {
                record,
                unit: RevealUnit::Output,
            });
            self.parts(output, reveal);
        }
    }

    fn tool(&mut self, tool: &Tool<'_>) {
        for call in &tool.calls {
            if let Some(status) = call.status {
                self.metrics(format!("Call item · {status}"), None);
            }
            let Some(arguments) = &call.arguments else {
                self.section("Input", None);
                self.text("Arguments not recorded", None);
                continue;
            };
            self.section("Input", None);
            let reveal = Some(RevealSpec {
                record: call.line,
                unit: RevealUnit::Text,
            });
            self.data(arguments, reveal);
        }
        for result in &tool.results {
            self.section("Result", None);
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
                self.parts(parts, reveal);
            } else {
                self.text("Content unavailable", None);
            }
        }
    }

    fn parts(&mut self, parts: &[Part<'_>], reveal: Option<RevealSpec>) {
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
                    self.section("Output", reveal);
                    self.output_text(&chunk.output, reveal);
                }
            }
        }
    }

    fn files(&mut self, files: &semantic::Files<'_>, record: usize) {
        if let Some(changes) = &files.changes {
            if changes.is_empty() {
                self.text("No file changes", None);
            }
            for change in changes {
                let title = match &change.operation {
                    Some(Operation::Add) => "Add".into(),
                    Some(Operation::Update) => "Update".into(),
                    Some(Operation::Delete) => "Delete".into(),
                    Some(Operation::Move) => "Move".into(),
                    Some(Operation::Other(name)) => one_line(name),
                    None => "File change".into(),
                };
                self.section(&title, None);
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
        for (title, value) in [("Output", files.stdout), ("Error output", files.stderr)] {
            if let Some(text) = value {
                self.section(title, None);
                let reveal = Some(RevealSpec {
                    record,
                    unit: RevealUnit::Output,
                });
                self.output_text(text, reveal);
            }
        }
    }

    fn generic(&mut self, generic: &Generic<'_>) {
        match generic {
            Generic::Retrieval { query, result } => {
                if let Some(query) = query {
                    self.section("Query", None);
                    self.text(query, None);
                }
                if let Some(result) = result {
                    self.section("Result", None);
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

fn message_text(message: &Message<'_>) -> String {
    message
        .body
        .parts
        .as_ref()
        .map(|parts| parts.join("\n"))
        .unwrap_or_default()
}

fn is_config_text(text: &str) -> bool {
    let text = text.trim_start();
    [
        "<skills_instructions>",
        "<multi_agent_role>",
        "<multi_agent_mode>",
        "<environment_context>",
        "<configuration",
    ]
    .iter()
    .any(|marker| text.starts_with(marker))
}

fn is_injected_text(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with("# AGENTS.md instructions for")
        || text.contains("<INSTRUCTIONS>")
        || [
            "<skills_instructions>",
            "<environment_context>",
            "<user_instructions>",
        ]
        .iter()
        .any(|marker| text.starts_with(marker))
}

fn input_heading(role: Role, raw_role: &str, text: &str) -> (String, bool) {
    match role {
        Role::BaseInstructions => ("Base instructions".into(), true),
        Role::System => ("System instructions".into(), true),
        Role::Developer => {
            if is_config_text(text) {
                (format!("Harness configuration · {raw_role}"), true)
            } else {
                ("Developer instructions".into(), true)
            }
        }
        Role::User => {
            if is_injected_text(text) {
                (format!("Injected instructions · {raw_role}"), true)
            } else {
                ("User message".into(), false)
            }
        }
        Role::Commentary => ("Progress".into(), false),
        Role::FinalAnswer => ("Final answer".into(), false),
        Role::Assistant => ("Assistant response".into(), false),
        Role::Other => (format!("Message · {raw_role}"), false),
    }
}

fn output_heading(role: Role) -> &'static str {
    match role {
        Role::Commentary => "Progress",
        Role::FinalAnswer => "Final answer",
        _ => "Assistant response",
    }
}

fn push_message_block(
    document: &mut Document,
    message: &Message<'_>,
    title: &str,
    collapsed: bool,
    evidence: Evidence,
    line: usize,
) {
    document.push_section(title, collapsed, None);
    document.metrics(format!("Evidence · {evidence:?} · line {line}"), None);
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

fn push_member(document: &mut Document, session: &Session, member: &GroupMember) {
    let Some(activity) = session.resolve(&member.id) else {
        return;
    };
    let Some(view) = session.semantic_activity(&member.id) else {
        return;
    };
    if let Content::Message(message) = &view.content {
        match member.relation {
            MemberRelation::Output => push_message_block(
                document,
                message,
                output_heading(message.role),
                false,
                member.evidence,
                member.line,
            ),
            MemberRelation::Input => {
                let raw_role = activity
                    .details
                    .last()
                    .map(|o| o.role.as_str())
                    .unwrap_or_else(|| role_name(message.role));
                let (title, collapsed) =
                    input_heading(message.role, raw_role, &message_text(message));
                push_message_block(
                    document,
                    message,
                    &title,
                    collapsed,
                    member.evidence,
                    member.line,
                );
            }
        }
    } else {
        document.push_section(simple_label(&activity.kind), false, None);
        document.append(content(session, &view));
    }
}

fn simple_label(kind: &Kind) -> &'static str {
    match kind {
        Kind::Instruction => "Instructions",
        Kind::User => "User message",
        Kind::Assistant => "Assistant response",
        Kind::Model => "Model inference",
        Kind::Tool => "Tool",
        Kind::Retrieval => "Retrieval",
        Kind::Command => "Shell command",
        Kind::FileChange => "File change",
        Kind::Compaction => "Context compaction",
        Kind::Child => "Child activity",
    }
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

    let mut inputs: Vec<(usize, InputItem<'_>)> = Vec::new();
    for member in group
        .members
        .iter()
        .filter(|m| m.relation == MemberRelation::Input)
    {
        let line = session
            .resolve(&member.id)
            .and_then(|a| a.records.first().map(|r| r.line))
            .map_or(member.line, |first| first.min(member.line));
        inputs.push((line, InputItem::Member(member)));
    }

    for (index, message) in model.inputs.iter().enumerate() {
        inputs.push((message.body.line, InputItem::ModelInput(index)));
    }

    if let (Some(activity), Some(round)) = (
        model_activity,
        model_activity.and_then(|a| a.round.as_ref()),
    ) {
        let direct = |occurrence: &Occurrence| {
            model.inputs.iter().any(|message| {
                message.body.line == occurrence.line
                    && role_name(message.role) == occurrence.role
                    && message.body.content_id == occurrence.content_id.as_deref()
            })
        };
        for occurrence in &round.inputs {
            let covered = group
                .members
                .iter()
                .filter(|member| member.relation == MemberRelation::Input)
                .filter_map(|member| session.resolve(&member.id))
                .any(|activity| super::group::owns_input(activity, occurrence));
            if covered || direct(occurrence) {
                continue;
            }
            inputs.push((occurrence.line, InputItem::Occurrence(occurrence)));
        }
        let _ = activity;
    }
    inputs.sort_by_key(|(line, _)| *line);

    for (_, item) in inputs {
        match item {
            InputItem::Member(member) => push_member(&mut document, session, member),
            InputItem::ModelInput(index) => {
                let message = &model.inputs[index];
                let raw_role = role_name(message.role);
                let (title, collapsed) = if matches!(
                    message.role,
                    Role::Assistant | Role::Commentary | Role::FinalAnswer
                ) {
                    (format!("Retained input · {raw_role}"), true)
                } else {
                    input_heading(message.role, raw_role, &message_text(message))
                };
                push_message_block(
                    &mut document,
                    message,
                    &title,
                    collapsed,
                    message.body.evidence,
                    message.body.line,
                );
            }
            InputItem::Occurrence(occurrence) => {
                if occurrence.content_id.is_none() {
                    let title = match occurrence.role.as_str() {
                        "developer" | "additional_tools" | "configuration_update" | "system" => {
                            "Harness configuration".to_owned()
                        }
                        role => format!("Unavailable input · {role}"),
                    };
                    document.push_section(&title, true, None);
                    document.metrics(
                        format!(
                            "{} · {:?} · line {} · Content unavailable",
                            occurrence.role, occurrence.evidence, occurrence.line
                        ),
                        None,
                    );
                } else if let Some(activity) = model_activity {
                    let view = session.semantic_input(activity, occurrence);
                    if let Content::Message(message) = &view.content {
                        let raw_role = occurrence.role.as_str();
                        let (title, collapsed) = if matches!(
                            message.role,
                            Role::Assistant | Role::Commentary | Role::FinalAnswer
                        ) {
                            (format!("Retained input · {raw_role}"), true)
                        } else {
                            input_heading(message.role, raw_role, &message_text(message))
                        };
                        push_message_block(
                            &mut document,
                            message,
                            &title,
                            collapsed,
                            occurrence.evidence,
                            occurrence.line,
                        );
                    } else {
                        document.push_section(&format!("Input · {}", occurrence.role), true, None);
                        document.metrics(
                            format!(
                                "{} · {:?} · line {}",
                                occurrence.role, occurrence.evidence, occurrence.line
                            ),
                            None,
                        );
                        document.append(content(session, &view));
                    }
                }
            }
        }
    }

    for reasoning in &model.reasoning {
        document.push_section("Visible reasoning", false, None);
        document.metrics(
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
        if let Some(parts) = &reasoning.parts {
            if parts.iter().all(|part| part.is_empty()) {
                document.text("(empty)", reveal);
            } else {
                for part in parts {
                    if !part.is_empty() {
                        document.text(part, reveal);
                    }
                }
            }
        } else {
            document.text("Reasoning text unavailable from the source", None);
        }
    }

    for member in group
        .members
        .iter()
        .filter(|m| m.relation == MemberRelation::Output)
    {
        push_member(&mut document, session, member);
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
        push_message_block(
            &mut document,
            message,
            output_heading(message.role),
            false,
            message.body.evidence,
            message.body.line,
        );
    }

    if !group.related.is_empty() {
        let all_tools = group.related.iter().all(|r| r.kind == Kind::Tool);
        document.section(
            if all_tools {
                "Tool calls"
            } else {
                "Related activities"
            },
            None,
        );
        for related in &group.related {
            let label = match related.kind {
                Kind::Tool => "Tool call",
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
