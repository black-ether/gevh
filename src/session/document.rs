//! Presentation-independent formatting of semantic content.
//!
//! This layer interprets one [`SemanticActivity`] into neutral blocks shared by
//! the terminal Detail renderer and the Markdown serializer. It never reads
//! rendered cells, viewport state or raw native records.

use super::access::{ActivityResource, ConsumedInput, ContextOccurrence, RoundResource};
use super::group::{ActionGroup, GroupMember, InferenceGroup, MemberRelation};
use super::hierarchy::{
    ExecutionResource, FinalAnswer, RoundChild, TurnMessage, TurnResource, TurnState, UsageSummary,
};
use super::operations::{
    ApprovalOperation, ApprovalState, CommandOperation, ExecutionOperation, GenericOperation,
    OperationResult, PollKind, QuestionOperation, QuestionState,
};
use super::semantic::{
    self, is_config_text, is_injected_text, message_category, message_text, Category, Command,
    Content, Data, Generic, Message, Model, Operation, Part, Role, SemanticActivity, Tool,
};
use super::{ConsumptionAttribution, Evidence, Kind, Link, Occurrence, Session, SessionTitle};
use crate::detail_settings::{DetailSettings, SectionKind, SectionState};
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

/// Semantic section identity shared with Detail presentation settings.
fn section_kind_for(category: Category, role: Role) -> SectionKind {
    match category {
        Category::UserInput => SectionKind::UserInput,
        Category::HarnessInput => match role {
            Role::BaseInstructions => SectionKind::InstructionsBase,
            Role::System => SectionKind::InstructionsSystem,
            Role::Developer => SectionKind::InstructionsDeveloper,
            Role::User => SectionKind::InstructionsInjected,
            _ => SectionKind::HarnessInput,
        },
        Category::Thinking => SectionKind::Thinking,
        Category::Action => SectionKind::Action,
        Category::ToolResult => SectionKind::ToolResult,
        Category::AgentFeedback if role == Role::FinalAnswer => SectionKind::FinalAnswer,
        Category::AgentFeedback => SectionKind::Progress,
    }
}

fn message_section_kind(session: &Session, message: &Message<'_>) -> SectionKind {
    let text = message_text(message);
    let category = message_category_for(session, message.role, message.body.line, &text);
    if category == Category::HarnessInput
        && message.role == Role::Developer
        && is_config_text(&text)
    {
        SectionKind::InstructionsConfiguration
    } else {
        section_kind_for(category, message.role)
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SummaryField {
    Identity,
    Duration,
    TokenUsage,
    ResponseStatus,
    /// Exceptional response states stay visible even when routine response
    /// status display is disabled.
    ResponseStatusExceptional,
    SessionTitle,
    SessionRule,
    SessionBadge,
    SessionStarted,
    SessionDuration,
    SessionModel,
    SessionTokens,
}

#[derive(Clone)]
pub(crate) struct SummaryPart {
    pub field: SummaryField,
    pub text: String,
}

/// One structured fixed header line, preserving the semantic field of each
/// `SummaryPart` for presentation.
#[derive(Clone)]
pub(crate) struct SummaryHeaderLine {
    pub(crate) parts: Vec<SummaryPart>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExecutionField {
    Status,
    ExitCode,
    Duration,
    YieldedSession,
    NativeProcess,
    ResultStatus,
}

#[derive(Clone)]
pub(crate) struct ExecutionPart {
    pub field: ExecutionField,
    pub text: String,
}

#[derive(Clone)]
pub(crate) enum BlockKind {
    Section(String),
    Summary(Vec<SummaryPart>),
    ExecutionOutcome(Vec<ExecutionPart>),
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

#[derive(Clone)]
pub(crate) struct Block {
    pub kind: BlockKind,
    pub reveal: Option<RevealSpec>,
    pub gate: Option<RevealGate>,
    pub collapsed: bool,
    pub section_key: String,
    pub section_kind: Option<SectionKind>,
    pub section_depth: u8,
    pub exec_tag: Option<ExecutionField>,
    progress_record: Option<usize>,
    /// Original position in the unfiltered document block stream.
    pub(crate) origin: usize,
}

#[derive(Clone)]
pub(crate) struct Document {
    pub blocks: Vec<Block>,
}

impl Document {
    fn new() -> Self {
        Self { blocks: Vec::new() }
    }

    pub(crate) fn push_metadata_section(
        &mut self,
        title: &str,
        key: String,
        collapsed: bool,
        lines: &[String],
    ) {
        self.blocks.push(Block {
            kind: BlockKind::Section(title.to_owned()),
            reveal: None,
            gate: None,
            collapsed,
            section_key: key,
            section_kind: Some(SectionKind::Metadata),
            section_depth: 1,
            exec_tag: None,
            progress_record: None,
            origin: usize::MAX,
        });
        if !collapsed {
            for line in lines {
                self.push(BlockKind::Text(line.clone()), None);
            }
        }
    }

    pub(crate) fn namespace_section_keys(&mut self, prefix: &str) {
        for block in &mut self.blocks {
            if !block.section_key.is_empty() {
                block.section_key = format!("{prefix}\x1e{}", block.section_key);
            }
        }
    }

    fn push(&mut self, kind: BlockKind, reveal: Option<RevealSpec>) {
        self.blocks.push(Block {
            kind,
            reveal,
            gate: None,
            collapsed: false,
            section_key: String::new(),
            section_kind: None,
            section_depth: 1,
            exec_tag: None,
            progress_record: None,
            origin: usize::MAX,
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
            section_kind: None,
            section_depth: 1,
            exec_tag: None,
            progress_record: None,
            origin: usize::MAX,
        });
    }

    fn push_section_kind(
        &mut self,
        title: &str,
        kind: Option<SectionKind>,
        depth: u8,
        collapsed: bool,
        reveal: Option<RevealSpec>,
    ) {
        self.blocks.push(Block {
            kind: BlockKind::Section(title.to_owned()),
            reveal,
            gate: None,
            collapsed,
            section_key: String::new(),
            section_kind: kind,
            section_depth: depth,
            exec_tag: None,
            progress_record: None,
            origin: usize::MAX,
        });
    }

    fn push_subsection(
        &mut self,
        title: &str,
        kind: Option<SectionKind>,
        collapsed: bool,
        reveal: Option<RevealSpec>,
    ) {
        self.push_section_kind(title, kind, 2, collapsed, reveal);
    }

    fn exec_metric(&mut self, tag: ExecutionField, text: String, reveal: Option<RevealSpec>) {
        let before = self.blocks.len();
        self.metrics(text, reveal);
        self.blocks[before].exec_tag = Some(tag);
    }

    fn exec_outcome(
        &mut self,
        parts: Vec<ExecutionPart>,
        gate: Option<OutputGate>,
        reveal: Option<RevealSpec>,
    ) {
        if parts.is_empty() {
            return;
        }
        if let Some(gate) = gate {
            self.push_gated(
                BlockKind::ExecutionOutcome(parts),
                gate.line,
                RevealUnit::Output,
                gate.units,
            );
        } else {
            self.push(BlockKind::ExecutionOutcome(parts), reveal);
        }
    }

    fn tag_last(&mut self, tag: ExecutionField) {
        if let Some(block) = self.blocks.last_mut() {
            block.exec_tag = Some(tag);
        }
    }

    fn result_status(&mut self) {
        self.tag_last(ExecutionField::ResultStatus);
    }

    fn tag_last_progress_record(&mut self, line: usize) {
        if let Some(block) = self.blocks.last_mut() {
            block.progress_record = Some(line);
        }
    }

    fn number_progress(&mut self, session: &Session) {
        let projection = session.semantic_projection();
        for block in &mut self.blocks {
            if block.section_kind != Some(SectionKind::Progress) {
                continue;
            }
            let Some(number) = block
                .progress_record
                .and_then(|line| projection.progress_number(line))
            else {
                continue;
            };
            if let BlockKind::Section(title) = &mut block.kind {
                *title = format!("{title} {number}");
            }
        }
    }

    fn append(&mut self, document: Document) {
        for block in document.blocks {
            self.blocks.push(Block {
                kind: block.kind,
                reveal: block.reveal,
                gate: block.gate,
                collapsed: block.collapsed,
                section_key: block.section_key,
                section_kind: block.section_kind,
                section_depth: block.section_depth,
                exec_tag: block.exec_tag,
                progress_record: block.progress_record,
                origin: block.origin,
            });
        }
    }

    fn append_nested(&mut self, mut document: Document, depth_offset: u8) {
        for block in &mut document.blocks {
            block.section_depth = block.section_depth.saturating_add(depth_offset);
        }
        self.append(document);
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
                    section_kind: None,
                    section_depth: 1,
                    exec_tag: block.exec_tag,
                    progress_record: None,
                    origin: block.origin,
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

    fn enabled_execution_field(settings: &DetailSettings, field: ExecutionField) -> bool {
        match field {
            ExecutionField::Status => settings.execution_status,
            ExecutionField::ExitCode => settings.execution_exit_code,
            ExecutionField::Duration => settings.execution_duration,
            ExecutionField::YieldedSession => settings.execution_yielded_session,
            ExecutionField::NativeProcess => settings.execution_native_process,
            ExecutionField::ResultStatus => settings.tool_result_status,
        }
    }

    /// Apply persisted Detail presentation settings and temporary per-view
    /// disclosure overrides to the semantic block stream.
    pub(crate) fn apply_detail_settings(
        &mut self,
        settings: &DetailSettings,
        expansion: &BTreeMap<String, bool>,
    ) {
        self.apply_detail_settings_with_reveals(settings, expansion, &BTreeSet::new());
    }

    /// Apply settings with temporary per-section reveals that also expose
    /// sections globally configured hidden (used for search result landing).
    pub(crate) fn apply_detail_settings_with_reveals(
        &mut self,
        settings: &DetailSettings,
        expansion: &BTreeMap<String, bool>,
        reveals: &BTreeSet<String>,
    ) {
        self.apply_detail_settings_mode(settings, expansion, reveals, false, None);
    }

    /// Apply settings while temporarily revealing the current section and
    /// its ancestors, even when its kind is configured Fold or Hide. Used
    /// by live Detail so the newest text is visible as it arrives; nothing
    /// is stored, so turning live off restores the configured presentation
    /// exactly. A section the user folded manually (explicit expansion
    /// override) is respected and blocks the auto-reveal for its chain.
    ///
    /// `frontier_record` is `None` for a genuinely live session (current =
    /// last non-Metadata section) and `Some(line)` during recorded
    /// playback (current = last section whose content the reveal frontier
    /// has reached, by 1-based record line).
    pub(crate) fn apply_detail_settings_with_auto_reveal(
        &mut self,
        settings: &DetailSettings,
        expansion: &BTreeMap<String, bool>,
        reveals: &BTreeSet<String>,
        frontier_record: Option<usize>,
    ) {
        self.apply_detail_settings_mode(
            settings,
            expansion,
            reveals,
            false,
            Some(frontier_record),
        );
    }

    /// Apply settings while retaining folded subtrees in the block stream.
    /// Transcript serialization preserves this content inside HTML details.
    pub(crate) fn apply_detail_settings_preserving_fold(
        &mut self,
        settings: &DetailSettings,
        expansion: &BTreeMap<String, bool>,
    ) {
        self.apply_detail_settings_mode(settings, expansion, &BTreeSet::new(), true, None);
    }

    fn apply_detail_settings_mode(
        &mut self,
        settings: &DetailSettings,
        expansion: &BTreeMap<String, bool>,
        reveals: &BTreeSet<String>,
        preserve_fold: bool,
        auto_reveal: Option<Option<usize>>,
    ) {
        let old = std::mem::take(&mut self.blocks);
        let mut filtered = Vec::with_capacity(old.len());
        for (origin, mut block) in old.into_iter().enumerate() {
            if block.origin == usize::MAX {
                block.origin = origin;
            }
            match &mut block.kind {
                BlockKind::Summary(parts) => {
                    parts.retain(|part| match part.field {
                        SummaryField::Identity => settings.summary_identity,
                        SummaryField::Duration => settings.summary_duration,
                        SummaryField::TokenUsage => settings.summary_tokens,
                        SummaryField::ResponseStatus => settings.summary_response_status,
                        SummaryField::ResponseStatusExceptional => true,
                        SummaryField::SessionTitle
                        | SummaryField::SessionRule
                        | SummaryField::SessionBadge
                        | SummaryField::SessionStarted
                        | SummaryField::SessionDuration
                        | SummaryField::SessionModel
                        | SummaryField::SessionTokens => true,
                    });
                    if parts.is_empty() {
                        continue;
                    }
                }
                BlockKind::ExecutionOutcome(parts) => {
                    parts.retain(|part| Self::enabled_execution_field(settings, part.field));
                    if parts.is_empty() {
                        continue;
                    }
                }
                _ => {}
            }
            if block
                .exec_tag
                .is_some_and(|tag| !Self::enabled_execution_field(settings, tag))
            {
                continue;
            }
            filtered.push(block);
        }

        let merged_reveals;
        let reveals = if let Some(frontier) = auto_reveal {
            let mut chain: Vec<String> = Vec::new();
            match frontier {
                None => {
                    let mut depth = u8::MAX;
                    for block in filtered.iter().rev() {
                        if !matches!(block.kind, BlockKind::Section(_))
                            || block.section_key.is_empty()
                            || block.section_kind == Some(SectionKind::Metadata)
                            || block.section_depth >= depth
                        {
                            continue;
                        }
                        depth = block.section_depth;
                        chain.push(block.section_key.clone());
                        if depth <= 1 {
                            break;
                        }
                    }
                }
                Some(frontier) => {
                    let mut stack: Vec<(u8, String)> = Vec::new();
                    for block in &filtered {
                        if matches!(block.kind, BlockKind::Section(_)) {
                            if block.section_kind == Some(SectionKind::Metadata) {
                                stack.clear();
                                continue;
                            }
                            while stack
                                .last()
                                .is_some_and(|(depth, _)| *depth >= block.section_depth)
                            {
                                stack.pop();
                            }
                            if !block.section_key.is_empty() {
                                stack.push((block.section_depth, block.section_key.clone()));
                            }
                        }
                        let reached = block
                            .reveal
                            .is_some_and(|spec| spec.record <= frontier)
                            || block.gate.is_some_and(|gate| gate.record <= frontier);
                        if reached && !stack.is_empty() {
                            chain = stack.iter().map(|(_, key)| key.clone()).collect();
                        }
                    }
                }
            }
            if chain.iter().any(|key| expansion.get(key) == Some(&false)) {
                chain.clear();
            }
            merged_reveals = {
                let mut merged = reveals.clone();
                merged.extend(chain);
                merged
            };
            &merged_reveals
        } else {
            reveals
        };

        let mut result = Vec::with_capacity(filtered.len());
        let mut skip_depth: Option<u8> = None;
        for mut block in filtered {
            let is_section = matches!(block.kind, BlockKind::Section(_));
            if let Some(depth) = skip_depth {
                if !is_section || block.section_depth > depth {
                    continue;
                } else {
                    skip_depth = None;
                }
            }
            let keep = if is_section {
                let explicit = block
                    .section_kind
                    .and_then(|kind| settings.explicit_state_including_parent(kind));
                let state = if reveals.contains(&block.section_key) {
                    SectionState::Open
                } else if explicit == Some(SectionState::Hide) {
                    SectionState::Hide
                } else if let Some(expanded) = expansion.get(&block.section_key) {
                    if *expanded {
                        SectionState::Open
                    } else {
                        SectionState::Fold
                    }
                } else if let Some(state) = explicit {
                    state
                } else if block.collapsed {
                    SectionState::Fold
                } else {
                    SectionState::Open
                };
                match state {
                    SectionState::Hide => {
                        skip_depth = Some(block.section_depth);
                        false
                    }
                    SectionState::Fold => {
                        block.collapsed = true;
                        if !preserve_fold {
                            skip_depth = Some(block.section_depth);
                        }
                        true
                    }
                    SectionState::Open => {
                        block.collapsed = false;
                        true
                    }
                }
            } else {
                true
            };
            if keep {
                result.push(block);
            }
        }
        self.blocks = result;
    }
}

/// Text representation of a block used for search matching and highlight offsets.
pub(crate) fn block_text(kind: &BlockKind) -> Option<String> {
    let text = match kind {
        BlockKind::Section(title) => title.clone(),
        BlockKind::Summary(parts) => parts
            .iter()
            .map(|part| part.text.as_str())
            .collect::<Vec<_>>()
            .join(" · "),
        BlockKind::ExecutionOutcome(parts) => parts
            .iter()
            .map(|part| part.text.as_str())
            .collect::<Vec<_>>()
            .join(" · "),
        BlockKind::Metrics(text) | BlockKind::Text(text) => text.clone(),
        BlockKind::Field { key, value, .. } => {
            if value.contains('\n') {
                format!("{key}\n{value}")
            } else {
                format!("{key}  {value}")
            }
        }
        BlockKind::Message { parts, .. } => parts.join("\n"),
        BlockKind::Command { script, .. } => script.clone(),
        BlockKind::Code { text, .. } => text.clone(),
        BlockKind::Diff(diff) => diff.clone(),
    };
    (!text.is_empty()).then_some(text)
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
            .raw_record_value(line)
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
        .resolved(view.id)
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
    document.number_progress(session);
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
        kind: SectionKind,
        category: Category,
        stats: (usize, usize),
        policy: DisplayPolicy,
        reveal: Option<RevealSpec>,
    ) {
        let collapsed = policy.collapse(category, stats.0, stats.1);
        self.push_section_kind(title, Some(kind), 1, collapsed, reveal);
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
            let turn = &session.resolved(id).unwrap().turn;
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
                    message_section_kind(session, message),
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
        let projection = session.semantic_projection();
        for message in &model.outputs {
            let (title, _) = output_heading(message);
            if let Some(child) = session.execution().find(|activity| {
                activity.details.iter().any(|occurrence| {
                    occurrence.line == message.body.line
                        && occurrence.content_id.as_deref() == message.body.content_id
                })
            }) {
                let index = projection
                    .execution_order
                    .iter()
                    .position(|&index| session.activities[index].id == child.id)
                    .unwrap();
                self.metrics(format!("{title} · #{}", index + 1), None);
            } else {
                let (title, _) = output_heading(message);
                let collapsed = false;
                push_message_block(
                    self,
                    message,
                    &title,
                    message_section_kind(session, message),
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
        self.section_policy(
            "Thinking",
            SectionKind::Thinking,
            Category::Thinking,
            stats,
            policy,
            None,
        );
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
            self.section_policy(
                "Action",
                SectionKind::Action,
                Category::Action,
                stats,
                policy,
                None,
            );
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
            self.section_policy(
                "Tool Result",
                SectionKind::ToolResult,
                Category::ToolResult,
                stats,
                policy,
                None,
            );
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
            self.section_policy(
                &title,
                SectionKind::Action,
                Category::Action,
                stats,
                policy,
                None,
            );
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
            self.section_policy(
                "Tool Result",
                SectionKind::ToolResult,
                Category::ToolResult,
                stats,
                policy,
                None,
            );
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
        self.push_section_kind(
            "Action · original invocation",
            Some(SectionKind::OriginalInvocation),
            1,
            true,
            None,
        );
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
                    SectionKind::FileChange,
                    Category::Action,
                    stats,
                    policy,
                    None,
                );
                self.field("Path", change.path, None);
                if let Some(destination) = change.destination {
                    self.field("Destination", destination, None);
                }
                if change.binary == Some(true) {
                    self.metrics("Binary file".into(), None);
                } else if change.added_lines.is_some() || change.removed_lines.is_some() {
                    let added = change.added_lines.unwrap_or(0);
                    let removed = change.removed_lines.unwrap_or(0);
                    self.metrics(format!("Lines · +{added} -{removed}"), None);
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
                self.section_policy(
                    title,
                    SectionKind::ToolResult,
                    Category::ToolResult,
                    stats,
                    policy,
                    None,
                );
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
                    self.section_policy(
                        "Action",
                        SectionKind::Action,
                        Category::Action,
                        stats,
                        policy,
                        None,
                    );
                    self.text(query, None);
                }
                if let Some(result) = result {
                    let stats = result
                        .parts
                        .as_ref()
                        .map(|parts| text_stats(&parts.join("\n")))
                        .unwrap_or((1, 0));
                    self.section_policy(
                        "Tool Result",
                        SectionKind::ToolResult,
                        Category::ToolResult,
                        stats,
                        policy,
                        None,
                    );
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

fn compact_output_heading(message: &Message<'_>) -> (String, Category) {
    let title = match message.role {
        Role::Commentary => "Progress",
        Role::FinalAnswer => "Final Answer",
        Role::Assistant => "Response",
        Role::User => "User",
        Role::Developer | Role::System | Role::BaseInstructions => "Instructions",
        _ => "Agent Feedback",
    };
    (title.into(), Category::AgentFeedback)
}

fn compact_input_heading(
    session: &Session,
    message: &Message<'_>,
    raw_role: &str,
) -> (String, Category) {
    let text = message_text(message);
    let category = message_category_for(session, message.role, message.body.line, &text);
    let title = match category {
        Category::HarnessInput => match message.role {
            Role::BaseInstructions => "Instructions · base",
            Role::System => "Instructions · system",
            Role::Developer if is_config_text(&text) => "Instructions · configuration",
            Role::Developer => "Instructions · developer",
            Role::User => "Instructions · injected",
            _ => return (format!("Instructions · {raw_role}"), category),
        }
        .to_owned(),
        Category::UserInput => "User".into(),
        Category::AgentFeedback => compact_output_heading(message).0,
        Category::Thinking => "Thinking".into(),
        Category::Action => "Action".into(),
        Category::ToolResult => "Result".into(),
    };
    (title, category)
}

fn push_message_block_compact(
    document: &mut Document,
    message: &Message<'_>,
    title: &str,
    kind: SectionKind,
    collapsed: bool,
) {
    document.push_section_kind(title, Some(kind), 1, collapsed, None);
    if kind == SectionKind::Progress {
        document.tag_last_progress_record(message.body.line);
    }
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

#[allow(clippy::too_many_arguments)]
fn push_message_block(
    document: &mut Document,
    message: &Message<'_>,
    title: &str,
    kind: SectionKind,
    collapsed: bool,
    evidence: Evidence,
    line: usize,
    raw_role: &str,
) {
    document.push_section_kind(title, Some(kind), 1, collapsed, None);
    if kind == SectionKind::Progress {
        document.tag_last_progress_record(message.body.line);
    }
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
    let Some(activity) = session.resolved(&member.id) else {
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
        let (title, _category, collapsed) = match member.relation {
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
        push_message_block(
            document,
            message,
            &title,
            message_section_kind(session, message),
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
    tool_result_retained_across_intervening_round(session, model_id, occurrence)
}

/// A tool result linked to an earlier round's execution can be missing from the
/// recorded sampled inputs when an intervening usage-only round has no output
/// carrying a sampled cutoff. Keep it in retained context when that
/// intervening round's recorded accounting follows the result, rather than
/// presenting it as a fresh input of a later round. This uses the recorded
/// tool-to-round relationship and accounting evidence, not line adjacency
/// alone; any ambiguous producer or unsampled boundary stays fresh.
fn tool_result_retained_across_intervening_round(
    session: &Session,
    model_id: &str,
    occurrence: &Occurrence,
) -> bool {
    if !occurrence.role.ends_with("_output") {
        return false;
    }
    let mut matches = 0usize;
    let mut producers = BTreeSet::new();
    for activity in &session.activities {
        if activity.kind != Kind::Tool
            || !activity
                .details
                .iter()
                .any(|detail| same_input_membership(detail, occurrence))
        {
            continue;
        }
        matches += 1;
        for link in &activity.links {
            if let Link::Parent { parent, .. } = link {
                if session.resolved(parent).is_some_and(|round| {
                    round.round.is_some()
                        && !super::group::turn_conflict(
                            activity.turn.as_deref(),
                            round.turn.as_deref(),
                        )
                }) {
                    producers.insert(parent.as_str());
                }
            }
        }
    }
    if matches != 1 || producers.len() != 1 {
        return false;
    }
    let producer = *producers.iter().next().expect("one producer");
    let rounds: Vec<&super::Activity> = session
        .activities
        .iter()
        .map(|activity| activity.as_ref())
        .filter(|activity| activity.round.is_some())
        .collect();
    let Some(producer_index) = rounds.iter().position(|activity| activity.id == producer) else {
        return false;
    };
    let Some(current_index) = rounds.iter().position(|activity| activity.id == model_id) else {
        return false;
    };
    if producer_index + 1 >= current_index {
        return false;
    }
    rounds[producer_index + 1..current_index]
        .iter()
        .any(|intervening| {
            let Some(round) = &intervening.round else {
                return false;
            };
            round.inputs.is_empty()
                && round.outputs.is_empty()
                && intervening.records.iter().any(|record| {
                    record.event == "token_usage_record" && record.line > occurrence.line
                })
        })
}

fn unavailable_category(role: &str) -> Category {
    match role {
        "user" => Category::UserInput,
        "assistant" | "reasoning" => Category::AgentFeedback,
        "function_call" | "custom_tool_call" | "tool_call" => Category::Action,
        "function_call_output" | "custom_tool_call_output" | "tool_output" => Category::ToolResult,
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
        document.push_section_kind(
            &format!("{} · unavailable", category.label()),
            Some(section_kind_for(category, Role::Other)),
            1,
            true,
            None,
        );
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
            message_section_kind(session, message),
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
    let Some(activity) = session.resolved(&member.id) else {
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
        .resolved(&group.command)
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
    document.number_progress(session);
    document.assign_section_keys();
    document
}

/// Compose the grouped semantic document for one inference round.
pub(crate) fn inference<'a>(session: &'a Session, group: &'a InferenceGroup) -> Document {
    let model_activity = session.resolved(&group.model);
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
            .resolved(&member.id)
            .and_then(|a| a.records.first().map(|r| r.line))
            .map_or(member.line, |first| first.min(member.line));
        let retained = session
            .resolved(&member.id)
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
                .filter_map(|member| session.resolved(&member.id))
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
                    message_section_kind(session, message),
                    collapsed,
                    message.body.evidence,
                    message.body.line,
                    raw_role,
                );
            }
        }
    }

    if !retained_items.is_empty() {
        document.push_section_kind(
            "Previous Context",
            Some(SectionKind::PreviousContext),
            1,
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
            .filter_map(|m| session.resolved(&m.id))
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
            message_section_kind(session, message),
            false,
            message.body.evidence,
            message.body.line,
            raw_role,
        );
    }

    if !group.related.is_empty() {
        document.push_section_kind(
            "Action · related",
            Some(SectionKind::Action),
            1,
            false,
            None,
        );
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

    document.number_progress(session);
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
        occurrence
            .content_id
            .as_deref()
            .unwrap_or_default()
            .to_owned(),
        occurrence
            .reference
            .as_deref()
            .unwrap_or_default()
            .to_owned(),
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
    document.result_status();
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
                let exit = chunk
                    .exit_code
                    .map_or_else(String::new, |code| format!("exit {code} · "));
                let duration = chunk
                    .duration()
                    .map_or_else(String::new, |duration| format!("{} · ", elapsed(duration)));
                let evidence = format!("{:?}", chunk.evidence);
                document.metrics(format!("Output chunk · {exit}{duration}{evidence}"), reveal);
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
    result_policy: Option<DisplayPolicy>,
) -> Option<OutputGate> {
    let invocation_line = operation.source_line();
    let text_reveal = reveal_text(invocation_line);
    let recovered_native = operation
        .command()
        .is_some_and(|command| command.is_recovered_native());
    let title = if recovered_native {
        "Recovered native command"
    } else {
        match operation.kind() {
            super::operations::OperationKind::Command => "Command",
            super::operations::OperationKind::Poll => "Poll",
            super::operations::OperationKind::Question => "Question",
            super::operations::OperationKind::Approval => "Approval",
            super::operations::OperationKind::Sleep => "Sleep",
            super::operations::OperationKind::Write => "Write",
            super::operations::OperationKind::Generic => "Generic tool",
            super::operations::OperationKind::Unsupported => "Codex expression",
        }
    };
    let section_kind = if recovered_native {
        SectionKind::RecoveredCommand
    } else {
        match operation.kind() {
            super::operations::OperationKind::Command => SectionKind::Command,
            super::operations::OperationKind::Poll => {
                match operation.poll().map(|poll| poll.kind()) {
                    Some(PollKind::WriteStdin) => SectionKind::PollWriteStdin,
                    Some(PollKind::Wait) => SectionKind::PollWait,
                    None => SectionKind::PollWriteStdin,
                }
            }
            super::operations::OperationKind::Question => SectionKind::Question,
            super::operations::OperationKind::Approval => SectionKind::Approval,
            super::operations::OperationKind::Sleep => SectionKind::Sleep,
            super::operations::OperationKind::Write => SectionKind::Write,
            super::operations::OperationKind::Generic => SectionKind::Tool,
            super::operations::OperationKind::Unsupported => SectionKind::NativeExpression,
        }
    };
    document.push_subsection(title, Some(section_kind), false, None);
    if operation.is_parsed_only()
        && operation.kind() != super::operations::OperationKind::Approval
        && operation.kind() != super::operations::OperationKind::Unsupported
    {
        document.metrics("Parsed only · no execution evidence".into(), None);
    }
    let gate = if let Some(command) = operation.command() {
        render_command(document, session, command, invocation_line, result_policy)
    } else if let Some(poll) = operation.poll() {
        render_poll(document, poll, invocation_line, result_policy)
    } else if let Some(question) = operation.question() {
        render_question(document, question, invocation_line, result_policy)
    } else if let Some(approval) = operation.approval() {
        render_approval(document, approval, text_reveal);
        None
    } else if let Some(sleep) = operation.sleep() {
        render_sleep(document, sleep, invocation_line, result_policy)
    } else if let Some(write) = operation.write() {
        render_write(document, write, invocation_line, result_policy)
    } else if let Some(generic) = operation.generic() {
        render_generic(document, generic, invocation_line, result_policy)
    } else if let Some(unsupported) = operation.unsupported() {
        document.code("text", unsupported.raw(), text_reveal);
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
    document.push_subsection(
        "Unsupported arguments",
        Some(SectionKind::UnsupportedArguments),
        false,
        None,
    );
    for (key, raw) in unsupported {
        document.code_field(key, raw, "text", reveal);
    }
}

fn render_command(
    document: &mut Document,
    _session: &Session,
    command: &CommandOperation<'_>,
    invocation_line: Option<usize>,
    result_policy: Option<DisplayPolicy>,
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
        document.tag_last(ExecutionField::YieldedSession);
    }
    if let Some(process) = command.process_id() {
        let line = command
            .native()
            .and_then(|native| native.records().iter().map(|record| record.line).max())
            .or_else(|| command.result().and_then(OperationResult::source_line));
        merge_gate(&mut gate, line, 0);
        document.gated_field("Process", &process, gate, line);
        document.tag_last(ExecutionField::NativeProcess);
    }
    // Result chunks from the original tool invocation.
    if let Some(result) = command.result() {
        let line = result.source_line();
        merge_gate(&mut gate, line, output_units(&result_display_text(result)));
        render_result_for_policy(document, result, result_policy, "Result");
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
            if let Some(parts) = &shell.output {
                let text = part_display_text(parts);
                let result_text = command.result().map(result_display_text);
                let distinct_native = result_policy.is_some()
                    && result_text
                        .as_deref()
                        .is_some_and(|result| result != text && !text.trim().is_empty());
                if command.result().is_none() || distinct_native {
                    rendered_output = true;
                    merge_gate(&mut gate, native_line, output_units(&text));
                    let title = if command.result().is_none() {
                        "Result"
                    } else {
                        "Native output"
                    };
                    if let Some(policy) = result_policy {
                        let stats = text_stats(&text);
                        let collapsed = policy.collapse(Category::ToolResult, stats.0, stats.1);
                        document.push_section_kind(
                            title,
                            Some(SectionKind::ToolResult),
                            3,
                            collapsed,
                            reveal_output(native_line),
                        );
                    }
                    render_parts(document, parts, reveal_output(native_line));
                }
            }
            if command.result().is_some() {
                rendered_output = true;
            }
        }
    }
    if command.result().is_some() {
        rendered_output = true;
    }
    if !rendered_output && !command.is_parsed_only() {
        document.metrics("Result · unavailable in this snapshot".into(), None);
        document.result_status();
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
        document.tag_last(ExecutionField::ExitCode);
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
    document.tag_last(ExecutionField::Status);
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
        document.tag_last(ExecutionField::Duration);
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
        document.tag_last(ExecutionField::Duration);
    }
    gate
}

fn render_poll(
    document: &mut Document,
    poll: &super::operations::PollOperation<'_>,
    invocation_line: Option<usize>,
    result_policy: Option<DisplayPolicy>,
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
        render_result_for_policy(document, result, result_policy, "Result");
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
    result_policy: Option<DisplayPolicy>,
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
        render_result_for_policy(document, result, result_policy, "Result");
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
    result_policy: Option<DisplayPolicy>,
) -> Option<OutputGate> {
    let text_reveal = reveal_text(invocation_line);
    if let Some(duration) = sleep.duration_ms() {
        document.field("Requested duration", &format!("{duration} ms"), text_reveal);
    }
    let mut gate = None;
    if let Some(result) = sleep.result() {
        let line = result.source_line();
        merge_gate(&mut gate, line, output_units(&result_display_text(result)));
        render_result_for_policy(document, result, result_policy, "Result");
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
    result_policy: Option<DisplayPolicy>,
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
        render_result_for_policy(document, result, result_policy, "Result");
    }
    gate
}

fn render_generic(
    document: &mut Document,
    generic: &GenericOperation<'_>,
    invocation_line: Option<usize>,
    result_policy: Option<DisplayPolicy>,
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
        document.result_status();
    }
    let mut gate = None;
    let multiple = generic.results().len() > 1;
    for (index, result) in generic.results().iter().enumerate() {
        merge_gate(
            &mut gate,
            result.source_line(),
            output_units(&result_display_text(result)),
        );
        let title = if multiple {
            format!("Result {}", index + 1)
        } else {
            "Result".to_owned()
        };
        render_result_for_policy(document, result, result_policy, &title);
    }
    gate
}

fn render_result_for_policy(
    document: &mut Document,
    result: &OperationResult<'_>,
    policy: Option<DisplayPolicy>,
    title: &str,
) {
    if let Some(policy) = policy {
        let text = result_display_text(result);
        let stats = text_stats(&text);
        let collapsed = policy.collapse(Category::ToolResult, stats.0, stats.1);
        document.push_section_kind(
            title,
            Some(SectionKind::ToolResult),
            3,
            collapsed,
            reveal_output(result.source_line()),
        );
    }
    render_result(document, result);
}

fn response_status_text(view: &SemanticActivity<'_>) -> Option<&'static str> {
    use semantic::Status::*;
    match view.status {
        Failed => Some("Failed"),
        Running => Some("Running"),
        Incomplete => Some("Incomplete"),
        Cancelled => Some("Cancelled"),
        Completed => Some("Completed"),
        Unknown => None,
    }
}

fn compact_response_status(
    round: &RoundResource<'_>,
    view: &SemanticActivity<'_>,
) -> Option<&'static str> {
    if let Some(status) = response_status_text(view) {
        return Some(status);
    }
    let model = match &view.content {
        Content::Model(model) => Some(model),
        _ => None,
    };
    if !round.has_outputs() || model.is_some_and(|model| model.missing_outputs) {
        return Some("Response unavailable");
    }
    model
        .is_some_and(|model| model.response_recorded)
        .then_some("Response recorded")
}

fn compact_primary_duration(round: &RoundResource<'_>, view: &SemanticActivity<'_>) -> String {
    let (duration, inferred) = if let Some((duration, source)) = round.duration() {
        let inferred = matches!(
            source,
            semantic::DurationSource::Timestamps | semantic::DurationSource::InferredWrapper
        );
        (duration, inferred)
    } else if let Content::Model(model) = &view.content {
        let Some(timing) = &model.response_timing else {
            return "Unavailable".into();
        };
        if !timing.heatmap_eligible() {
            return "Unavailable".into();
        }
        match timing.accounting.elapsed {
            Ok(duration) => (duration, true),
            Err(_) => return "Unavailable".into(),
        }
    } else {
        return "Unavailable".into();
    };
    format!("{}{}", if inferred { "≈" } else { "" }, elapsed(duration))
}

fn compact_usage(round: &RoundResource<'_>) -> String {
    let Some(usage) = round.usage() else {
        return "Unavailable".into();
    };
    let parts: Vec<_> = [
        ("input", usage.input),
        ("cached input", usage.cached_input),
        ("output", usage.output),
    ]
    .into_iter()
    .filter_map(|(label, count)| count.map(|count| format!("{count} {label}")))
    .collect();
    if parts.is_empty() {
        return "Unavailable".into();
    }
    let mut text = parts.join(" · ");
    if round.usage_summary().partial {
        text.push_str(" · partial");
    }
    text
}

fn approval_state_text(approval: &ApprovalOperation) -> &'static str {
    match approval.state() {
        ApprovalState::Requested => "Requested · grant not recorded",
        ApprovalState::Granted => "Granted",
        ApprovalState::Denied => "Denied",
    }
}

fn render_approval_compact(
    document: &mut Document,
    approval: &ApprovalOperation,
    reveal: Option<RevealSpec>,
    inline: bool,
) {
    let state = approval_state_text(approval);
    if inline {
        document.metrics(format!("Approval · {state}"), reveal);
    } else {
        document.metrics(state.to_owned(), reveal);
    }
    if let Some(permissions) = approval.permissions() {
        document.field("Permissions", permissions, reveal);
    }
    if let Some(justification) = approval.justification() {
        document.field("Justification", justification, reveal);
    }
}

fn same_approval(a: &ApprovalOperation, b: &ApprovalOperation) -> bool {
    a.state() == b.state()
        && a.permissions() == b.permissions()
        && a.justification() == b.justification()
        && a.evidence() == b.evidence()
        && a.decision_evidence() == b.decision_evidence()
}

fn approval_matches_command(
    operations: &[ExecutionOperation<'_>],
    approval: &ApprovalOperation,
) -> bool {
    operations
        .iter()
        .filter_map(ExecutionOperation::command)
        .filter_map(|command| command.approval())
        .any(|command_approval| same_approval(command_approval, approval))
}

fn compact_status_name(status: semantic::Status) -> &'static str {
    match status {
        semantic::Status::Unknown => "Unresolved",
        semantic::Status::Running => "Running",
        semantic::Status::Incomplete => "Incomplete",
        semantic::Status::Completed => "Completed",
        semantic::Status::Failed => "Failed",
        semantic::Status::Cancelled => "Cancelled",
    }
}

fn render_command_compact(
    document: &mut Document,
    command: &CommandOperation<'_>,
    invocation_line: Option<usize>,
    _policy: DisplayPolicy,
) -> Option<OutputGate> {
    let text_reveal = reveal_text(invocation_line);
    if let Some(approval) = command.approval() {
        render_approval_compact(document, approval, text_reveal, true);
    }
    if let Some(script) = command.script() {
        document.command("bash", script, text_reveal);
    } else if let Some(raw) = command.arguments().raw() {
        document.code("text", raw, text_reveal);
    } else {
        document.text("Command script unavailable", None);
    }
    if command.is_parsed_only() {
        document.metrics("Parsed only · no execution evidence".into(), None);
    }
    if command.is_recovered_native() {
        if let Some(process) = command.process_id() {
            document.exec_metric(
                ExecutionField::NativeProcess,
                format!("Process · {process}"),
                text_reveal,
            );
        }
    }
    if let Some(session_id) = command.yielded_session_id() {
        document.exec_metric(
            ExecutionField::YieldedSession,
            format!("Yielded · session {session_id}"),
            text_reveal,
        );
    }

    let native = command.native();
    let mut gate: Option<OutputGate> = None;
    let mut rendered_output = false;
    if let Some(result) = command.result() {
        rendered_output = true;
        let text = result_display_text(result);
        if let Some(line) = result.source_line() {
            merge_gate(&mut gate, Some(line), output_units(&text));
        }
    } else if let Some(native) = &native {
        if let Content::Shell(shell) = &native.semantic().content {
            if let Some(parts) = &shell.output {
                rendered_output = true;
                let text = part_display_text(parts);
                let line = native
                    .records()
                    .iter()
                    .map(|record| record.line)
                    .chain(native.details().iter().map(|occurrence| occurrence.line))
                    .max();
                merge_gate(&mut gate, line, output_units(&text));
            }
        }
    }
    let status_line = native.as_ref().and_then(|native| {
        native
            .records()
            .iter()
            .map(|record| record.line)
            .chain(native.details().iter().map(|occurrence| occurrence.line))
            .max()
    });
    merge_gate(&mut gate, status_line, 0);
    if !rendered_output && !command.is_parsed_only() {
        document.exec_outcome(
            vec![ExecutionPart {
                field: ExecutionField::Status,
                text: "unresolved · result unavailable in this snapshot".into(),
            }],
            None,
            None,
        );
        document.result_status();
    }
    let status = command.status();
    let mut parts = Vec::new();
    if let Some(exit) = command.exit_code() {
        parts.push(ExecutionPart {
            field: ExecutionField::ExitCode,
            text: format!("Exit {exit}"),
        });
    }
    if !(command.is_parsed_only()
        && status == semantic::Status::Unknown
        && parts.is_empty()
        && command.duration().is_none())
    {
        parts.push(ExecutionPart {
            field: ExecutionField::Status,
            text: compact_status_name(status).to_owned(),
        });
        if let Some((duration, source)) = command.duration() {
            let inferred = matches!(
                source,
                semantic::DurationSource::Timestamps | semantic::DurationSource::InferredWrapper
            );
            parts.push(ExecutionPart {
                field: ExecutionField::Duration,
                text: format!("{}{}", if inferred { "≈" } else { "" }, elapsed(duration)),
            });
        }
        if !(command.is_parsed_only()
            && parts.len() == 1
            && parts[0].field == ExecutionField::Status
            && parts[0].text == "Unresolved")
        {
            document.exec_outcome(parts, gate, text_reveal);
        }
    }
    gate
}

fn render_poll_compact(
    document: &mut Document,
    poll: &super::operations::PollOperation<'_>,
    invocation_line: Option<usize>,
    _policy: DisplayPolicy,
) -> Option<OutputGate> {
    let text_reveal = reveal_text(invocation_line);
    let kind = match poll.kind() {
        PollKind::WriteStdin => "Write stdin",
        PollKind::Wait => "Wait",
    };
    let section_kind = match poll.kind() {
        PollKind::WriteStdin => SectionKind::PollWriteStdin,
        PollKind::Wait => SectionKind::PollWait,
    };
    document.push_subsection(&format!("Poll · {kind}"), Some(section_kind), false, None);
    let mut parts = Vec::new();
    if let Some(session_id) = poll.session_id() {
        parts.push(format!("session {session_id}"));
    } else if let Some(process) = poll.referenced_process_id() {
        parts.push(format!("process {process}"));
    }
    if let Some(chars) = poll.chars().filter(|chars| !chars.is_empty()) {
        parts.push(format!("chars {}", one_line(chars)));
    }
    if let Some(terminate) = poll.terminate() {
        parts.push(format!("terminate {terminate}"));
    }
    if poll.reference_ambiguous() {
        parts.push("origin ambiguous".into());
    } else if poll.referenced_execution_id().is_none() {
        parts.push("origin unresolved".into());
    }
    if !parts.is_empty() {
        document.metrics(parts.join(" · "), text_reveal);
    }

    let mut gate = None;
    if let Some(result) = poll.result() {
        let text = result_display_text(result);
        merge_gate(&mut gate, result.source_line(), output_units(&text));
    }
    let status = format!("Poll status · {}", compact_status_name(poll.status()));
    if gate.is_some() {
        document.gated_metrics(status, gate, None);
    } else {
        document.metrics(status, text_reveal);
    }
    document.tag_last(ExecutionField::Status);
    gate
}

fn render_question_compact(
    document: &mut Document,
    question: &QuestionOperation<'_>,
    invocation_line: Option<usize>,
) -> Option<OutputGate> {
    let text_reveal = reveal_text(invocation_line);
    document.push_subsection("Question", Some(SectionKind::Question), false, None);
    let multiple = question.questions().len() > 1;
    for (index, item) in question.questions().iter().enumerate() {
        let key = if multiple {
            format!("Question {}", index + 1)
        } else {
            "Question".into()
        };
        document.field(&key, &item.title, text_reveal);
        for option in &item.options {
            let value = match &option.description {
                Some(description) => format!("{} · {}", option.label, description),
                None => option.label.clone(),
            };
            document.field("Option", &value, text_reveal);
        }
    }
    let mut gate = None;
    if let Some(result) = question.result() {
        merge_gate(
            &mut gate,
            result.source_line(),
            output_units(&result_display_text(result)),
        );
    }
    let state = match question.state() {
        QuestionState::Asked => "Asked",
        QuestionState::Accepted => "Accepted",
        QuestionState::Answered => "Answered",
    };
    let mut parts = vec![format!("Question · {state}")];
    if let Some(accepted) = question.accepted() {
        parts.push(format!("accepted {accepted}"));
    }
    parts.push(format!(
        "answered {}",
        if question.answered() { "yes" } else { "no" }
    ));
    let state_text = parts.join(" · ");
    if question.result().is_some() {
        document.gated_metrics(state_text, gate, None);
    } else {
        document.metrics(state_text, text_reveal);
    }
    gate
}

fn render_sleep_compact(
    document: &mut Document,
    sleep: &super::operations::SleepOperation<'_>,
    invocation_line: Option<usize>,
) -> Option<OutputGate> {
    let text_reveal = reveal_text(invocation_line);
    document.push_subsection("Sleep", Some(SectionKind::Sleep), false, None);
    if let Some(duration_ms) = sleep.duration_ms() {
        document.metrics(
            format!(
                "Requested · {}",
                elapsed(Duration::from_millis(duration_ms))
            ),
            text_reveal,
        );
    }
    let mut gate = None;
    if let Some(result) = sleep.result() {
        merge_gate(
            &mut gate,
            result.source_line(),
            output_units(&result_display_text(result)),
        );
    } else {
        document.text("Result not recorded", None);
    }
    let completed = match sleep.completed() {
        Some(true) => "Completed",
        Some(false) => "Not completed",
        None => "Completion not recorded",
    };
    let mut parts = vec![completed.to_owned()];
    if let Some(duration) = sleep.elapsed() {
        parts.push(elapsed(duration));
    }
    let text = parts.join(" · ");
    if sleep.result().is_some() {
        document.gated_metrics(text, gate, None);
    } else {
        document.metrics(text, text_reveal);
    }
    gate
}

fn render_write_compact(
    document: &mut Document,
    write: &super::operations::WriteOperation<'_>,
    invocation_line: Option<usize>,
    _policy: DisplayPolicy,
) -> Option<OutputGate> {
    let text_reveal = reveal_text(invocation_line);
    let title = write
        .path()
        .map_or_else(|| "Write".to_owned(), |path| format!("Write · {path}"));
    document.push_subsection(&title, Some(SectionKind::Write), false, None);
    if write.body().is_empty() {
        document.text("(empty)", text_reveal);
    } else {
        document.code("text", write.body(), text_reveal);
    }
    let mut gate = None;
    if let Some(result) = write.result() {
        let text = result_display_text(result);
        merge_gate(&mut gate, result.source_line(), output_units(&text));
        document.gated_metrics("Result · recorded".into(), gate, None);
        document.result_status();
    }
    gate
}

fn render_generic_compact(
    document: &mut Document,
    generic: &GenericOperation<'_>,
    invocation_line: Option<usize>,
    _policy: DisplayPolicy,
) -> Option<OutputGate> {
    let text_reveal = reveal_text(invocation_line);
    let title = generic
        .name()
        .map_or_else(|| "Tool".to_owned(), |name| format!("Tool · {name}"));
    document.push_subsection(&title, Some(SectionKind::Tool), false, None);
    if let Some(value) = generic.arguments().value() {
        document.data(&Data::from(value), text_reveal);
    } else if let Some(raw) = generic.raw_arguments() {
        document.code("text", raw, text_reveal);
    } else {
        document.text("Arguments not recorded", None);
    }
    if generic.results().is_empty() {
        document.text("Result not recorded", None);
        document.result_status();
    }
    let mut gate = None;
    for result in generic.results() {
        let text = result_display_text(result);
        merge_gate(&mut gate, result.source_line(), output_units(&text));
    }
    if !generic.results().is_empty() {
        let summary = if generic.results().len() == 1 {
            "Result · recorded".to_owned()
        } else {
            format!("Results · {} recorded", generic.results().len())
        };
        if gate.is_some() {
            document.gated_metrics(summary, gate, None);
        } else {
            document.metrics(summary, text_reveal);
        }
        document.result_status();
    }
    gate
}

fn render_execution(
    document: &mut Document,
    _session: &Session,
    execution: &super::hierarchy::ExecutionResource<'_>,
    policy: DisplayPolicy,
) {
    let label = execution.semantic().label.to_owned();
    let title = if label.is_empty() {
        "Execution".to_owned()
    } else {
        format!("Execution · {label}")
    };
    document.push_section_kind(&title, Some(SectionKind::Execution), 1, false, None);
    let mut execution_gate: Option<OutputGate> = None;
    let operations: Vec<_> = execution.operations().collect();
    if let Some(wrapper) = execution.wrapper() {
        if let Some(status) = wrapper.status() {
            if status != semantic::Status::Completed {
                let line = wrapper.source_line();
                let text = wrapper.text().unwrap_or_default();
                let wrapper_gate = line.map(|line| OutputGate {
                    line,
                    units: output_units(text),
                });
                merge_gate(&mut execution_gate, line, output_units(text));
                document.gated_metrics(
                    format!("Wrapper · {}", compact_status_name(status)),
                    wrapper_gate,
                    line,
                );
                document.tag_last(ExecutionField::Status);
                if let Some(duration) = wrapper.duration() {
                    document.gated_metrics(
                        format!("Wrapper duration · {}", elapsed(duration)),
                        wrapper_gate,
                        line,
                    );
                    document.tag_last(ExecutionField::Duration);
                }
            }
        }
    }
    if operations.is_empty() {
        document.text(
            "No parsed operations; see original invocation evidence",
            None,
        );
    }
    let parsed_operations: Vec<_> = operations
        .iter()
        .filter(|operation| {
            !operation
                .command()
                .is_some_and(|command| command.is_recovered_native())
        })
        .collect();
    let recovered_commands: Vec<_> = operations
        .iter()
        .filter_map(|operation| {
            operation
                .command()
                .filter(|command| command.is_recovered_native())
                .map(|command| (operation.source_line(), command))
        })
        .collect();
    let command_count = parsed_operations
        .iter()
        .filter(|operation| operation.kind() == super::operations::OperationKind::Command)
        .count();
    let mut command_index = 0usize;
    for operation in parsed_operations {
        let text_reveal = reveal_text(operation.source_line());
        let gate = match operation.kind() {
            super::operations::OperationKind::Approval => {
                if let Some(approval) = operation.approval() {
                    if !approval_matches_command(&operations, approval) {
                        document.push_subsection(
                            "Approval",
                            Some(SectionKind::Approval),
                            false,
                            None,
                        );
                        render_approval_compact(document, approval, text_reveal, false);
                    }
                }
                None
            }
            super::operations::OperationKind::Command => {
                if let Some(command) = operation.command() {
                    command_index += 1;
                    if command_count > 1 {
                        document.push_subsection(
                            &format!("Command {command_index}"),
                            Some(SectionKind::Command),
                            false,
                            None,
                        );
                    }
                    render_command_compact(document, command, operation.source_line(), policy)
                } else {
                    None
                }
            }
            super::operations::OperationKind::Poll => {
                if let Some(poll) = operation.poll() {
                    render_poll_compact(document, poll, operation.source_line(), policy)
                } else {
                    None
                }
            }
            super::operations::OperationKind::Question => {
                if let Some(question) = operation.question() {
                    render_question_compact(document, question, operation.source_line())
                } else {
                    None
                }
            }
            super::operations::OperationKind::Sleep => {
                if let Some(sleep) = operation.sleep() {
                    render_sleep_compact(document, sleep, operation.source_line())
                } else {
                    None
                }
            }
            super::operations::OperationKind::Write => {
                if let Some(write) = operation.write() {
                    render_write_compact(document, write, operation.source_line(), policy)
                } else {
                    None
                }
            }
            super::operations::OperationKind::Generic => {
                if let Some(generic) = operation.generic() {
                    render_generic_compact(document, generic, operation.source_line(), policy)
                } else {
                    None
                }
            }
            super::operations::OperationKind::Unsupported => {
                if let Some(unsupported) = operation.unsupported() {
                    let stats = text_stats(unsupported.raw());
                    let collapsed = policy.collapse(Category::ToolResult, stats.0, stats.1);
                    document.push_subsection(
                        "Codex expression",
                        Some(SectionKind::NativeExpression),
                        collapsed,
                        None,
                    );
                    document.code("text", unsupported.raw(), text_reveal);
                }
                None
            }
        };
        if let Some(gate) = gate {
            merge_gate(&mut execution_gate, Some(gate.line), gate.units);
        }
        render_unsupported_arguments(document, operation, text_reveal);
    }
    for (index, (source_line, command)) in recovered_commands.iter().enumerate() {
        let title = if recovered_commands.len() > 1 {
            format!("Recovered native command {}", index + 1)
        } else {
            "Recovered native command".to_owned()
        };
        document.push_subsection(&title, Some(SectionKind::RecoveredCommand), false, None);
        if let Some(gate) = render_command_compact(document, command, *source_line, policy) {
            merge_gate(&mut execution_gate, Some(gate.line), gate.units);
        }
    }
    if operations.is_empty() {
        document.gated_metrics(
            format!(
                "Execution status · {}",
                compact_status_name(execution.status())
            ),
            execution_gate,
            None,
        );
        document.tag_last(ExecutionField::Status);
    }
    if execution.result_consumption_ambiguous() {
        let line = execution
            .details()
            .iter()
            .rev()
            .find(|occurrence| occurrence.role.ends_with("_output"))
            .map(|occurrence| occurrence.line);
        merge_gate(&mut execution_gate, line, 0);
        document.gated_metrics(
            "Result · consumption ambiguous · see Metadata".into(),
            execution_gate,
            None,
        );
        document.result_status();
    }
}

fn render_execution_titled(
    document: &mut Document,
    session: &Session,
    execution: &super::hierarchy::ExecutionResource<'_>,
    title: String,
) {
    let status = execution.status();
    document.push_section_kind(&title, Some(SectionKind::Execution), 1, false, None);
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
        document.tag_last(ExecutionField::Status);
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
            document.tag_last(ExecutionField::Duration);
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
        if let Some(gate) = render_operation(document, session, operation, None) {
            merge_gate(&mut execution_gate, Some(gate.line), gate.units);
        }
    }
    document.gated_metrics(
        format!("Execution status · {}", status_name(status)),
        execution_gate,
        None,
    );
    document.tag_last(ExecutionField::Status);
    // Original invocation and wrapper text stay collapsed by default.
    document.push_subsection(
        "Original invocation · raw",
        Some(SectionKind::OriginalInvocation),
        true,
        None,
    );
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

fn compact_category_label(category: Category) -> &'static str {
    match category {
        Category::Thinking => "Thinking",
        Category::Action => "Action",
        Category::ToolResult => "Result",
        Category::HarnessInput => "Instructions",
        Category::UserInput => "User",
        Category::AgentFeedback => "Agent Feedback",
    }
}

fn render_consumed_input(
    document: &mut Document,
    session: &Session,
    input: ConsumedInput<'_>,
    policy: DisplayPolicy,
    steering_keys: &BTreeSet<(usize, String, String)>,
) {
    if input.content_id().is_none() {
        let category = unavailable_category(input.role());
        if category == Category::HarnessInput {
            return;
        }
        document.metrics(
            format!("{} · unavailable", compact_category_label(category)),
            None,
        );
        return;
    }
    let view = input.semantic();
    if let Content::Message(message) = &view.content {
        let raw_role = input.role();
        let (mut title, category) = compact_input_heading(session, message, raw_role);
        if category == Category::HarnessInput && input.round_number() == 1 {
            // Initial instructions, configuration and injected harness setup
            // are routine session metadata; they stay in Context/Metadata.
            return;
        }
        let key = occurrence_key(input.occurrence());
        let steering = category == Category::UserInput && steering_keys.contains(&key);
        if steering {
            title = "Steering".into();
        }
        let stats = message_stats(message);
        let collapsed = policy.collapse(category, stats.0, stats.1);
        let kind = if steering {
            SectionKind::Steering
        } else {
            message_section_kind(session, message)
        };
        push_message_block_compact(document, message, &title, kind, collapsed);
    } else {
        let result_title = if input.attribution() == ConsumptionAttribution::Inferred {
            "Result · Inferred"
        } else {
            "Result"
        };
        render_compact_content_titled(document, session, &view, input.line(), policy, result_title);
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
        render_compact_content(document, session, &view, occurrence.line(), policy);
        return;
    };
    let Some(parts) = &message.body.parts else {
        return;
    };
    let text = parts.join("\n");
    let stats = text_stats(&text);
    document.push_section_kind(
        "Thinking",
        Some(SectionKind::Thinking),
        1,
        policy.collapse(Category::Thinking, stats.0, stats.1),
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
        if category == Category::HarnessInput {
            return;
        }
        document.push_section_kind(
            &format!("{} · unavailable", compact_category_label(category)),
            Some(section_kind_for(category, Role::Other)),
            1,
            true,
            None,
        );
        document.text("Content unavailable", None);
        return;
    }
    let view = occurrence.semantic();
    if let Content::Message(message) = &view.content {
        let (title, category) = compact_output_heading(message);
        let stats = message_stats(message);
        let collapsed = policy.collapse(category, stats.0, stats.1);
        push_message_block_compact(
            document,
            message,
            &title,
            message_section_kind(session, message),
            collapsed,
        );
    } else {
        render_compact_content(document, session, &view, occurrence.line(), policy);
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
        push_message_block_compact(
            document,
            message,
            "Final Answer",
            SectionKind::FinalAnswer,
            false,
        );
    } else if occurrence.content_id.is_none() {
        document.push_section_kind(
            "Final Answer · unavailable",
            Some(SectionKind::FinalAnswer),
            1,
            true,
            None,
        );
        document.text("Content unavailable", None);
    } else {
        render_compact_content(document, session, &semantic, answer.line(), _policy);
    }
}

fn render_tool_compact(
    document: &mut Document,
    tool: &Tool<'_>,
    policy: DisplayPolicy,
    result_title: &str,
) {
    let name = tool.name.filter(|name| !name.is_empty());
    if !tool.calls.is_empty() {
        let title = name.map_or_else(|| "Tool".to_owned(), |name| format!("Tool · {name}"));
        document.push_section_kind(&title, Some(SectionKind::Tool), 1, false, None);
        for call in &tool.calls {
            let reveal = Some(RevealSpec {
                record: call.line,
                unit: RevealUnit::Text,
            });
            if let Some(arguments) = &call.arguments {
                document.data(arguments, reveal);
            } else {
                document.text("Arguments not recorded", None);
            }
        }
    }
    for result in &tool.results {
        let parts_missing = result.parts.is_none();
        let text = result
            .parts
            .as_ref()
            .map(|parts| part_display_text(parts))
            .unwrap_or_default();
        let mut failed = result
            .wrapper
            .as_ref()
            .is_some_and(|wrapper| wrapper.status != semantic::Status::Completed);
        if let Some(parts) = &result.parts {
            for part in parts {
                if let Part::Command(chunk) = part {
                    if chunk.exit_code.is_some_and(|code| code != 0) {
                        failed = true;
                    }
                }
            }
        }
        if failed {
            let mut parts = vec!["Failed".to_owned()];
            if let Some(wrapper) = &result.wrapper {
                parts.push(elapsed(wrapper.duration));
            }
            document.metrics(
                format!("{result_title} · {}", parts.join(" · ")),
                reveal_output(Some(result.line)),
            );
            document.result_status();
        }
        if !text.is_empty() && text != "(empty)" {
            let stats = text_stats(&text);
            let collapsed = policy.collapse(Category::ToolResult, stats.0, stats.1);
            document.push_section_kind(
                result_title,
                Some(SectionKind::ToolResult),
                1,
                collapsed,
                None,
            );
            document.output_text(&text, reveal_output(Some(result.line)));
        } else if parts_missing {
            document.push_section_kind(result_title, Some(SectionKind::ToolResult), 1, false, None);
            document.text("Content unavailable", None);
        }
    }
    if tool.calls.is_empty() && tool.results.is_empty() {
        if let Some(name) = name {
            document.metrics(format!("Tool · {name}"), None);
        }
    }
}

fn render_shell_compact(
    document: &mut Document,
    shell: &semantic::Shell<'_>,
    record: usize,
    policy: DisplayPolicy,
) {
    if let Some(command) = shell.command.as_ref().map(|command| {
        let (language, text) = if let Some(script) = shell.script {
            (shell_language(shell.shell), script.to_owned())
        } else {
            match command {
                Command::Line(line) => (shell_language(shell.shell), (*line).to_owned()),
                Command::Argv(args) => (shell_language(shell.shell), argv(args)),
            }
        };
        (language, text)
    }) {
        document.command(command.0, &command.1, None);
    }
    if let Some(output) = &shell.output {
        let text = part_display_text(output);
        if !text.is_empty() && text != "(empty)" {
            let stats = text_stats(&text);
            let collapsed = policy.collapse(Category::ToolResult, stats.0, stats.1);
            document.push_section_kind("Result", Some(SectionKind::ToolResult), 1, collapsed, None);
            document.output_text(
                &text,
                Some(RevealSpec {
                    record,
                    unit: RevealUnit::Output,
                }),
            );
        }
    }
    if let Some(exit) = shell.exit_code {
        document.exec_metric(ExecutionField::ExitCode, format!("Exit {exit}"), None);
    }
}

fn render_files_compact(
    document: &mut Document,
    files: &semantic::Files<'_>,
    record: usize,
    policy: DisplayPolicy,
) {
    if let Some(changes) = &files.changes {
        if changes.is_empty() {
            document.text("No file changes", None);
        }
        for change in changes {
            let operation = match &change.operation {
                Some(Operation::Add) => "Add".to_owned(),
                Some(Operation::Update) => "Update".to_owned(),
                Some(Operation::Delete) => "Delete".to_owned(),
                Some(Operation::Move) => "Move".to_owned(),
                Some(Operation::Other(name)) => one_line(name),
                None => "Change".to_owned(),
            };
            document.push_section_kind(
                &format!("File · {operation}"),
                Some(SectionKind::FileChange),
                1,
                false,
                None,
            );
            document.field("Path", change.path, None);
            if let Some(destination) = change.destination {
                document.field("Destination", destination, None);
            }
            if change.binary == Some(true) {
                document.metrics("Binary file".into(), None);
            } else if change.added_lines.is_some() || change.removed_lines.is_some() {
                let added = change.added_lines.unwrap_or(0);
                let removed = change.removed_lines.unwrap_or(0);
                document.metrics(format!("Lines · +{added} -{removed}"), None);
            }
            let reveal = Some(RevealSpec {
                record,
                unit: RevealUnit::Lines,
            });
            if let Some(diff) = change.diff {
                document.diff(diff, reveal);
            }
            if let Some(content) = change.content {
                document.output_text(content, reveal);
            }
        }
    }
    for (title, value) in [("Output", files.stdout), ("Error output", files.stderr)] {
        if let Some(text) = value {
            if text.is_empty() {
                continue;
            }
            let stats = text_stats(text);
            let collapsed = policy.collapse(Category::ToolResult, stats.0, stats.1);
            document.push_section_kind(title, Some(SectionKind::ToolResult), 1, collapsed, None);
            document.output_text(
                text,
                Some(RevealSpec {
                    record,
                    unit: RevealUnit::Output,
                }),
            );
        }
    }
}

fn render_generic_round(document: &mut Document, generic: &Generic<'_>, policy: DisplayPolicy) {
    match generic {
        Generic::Retrieval { query, result } => {
            if let Some(query) = query {
                document.push_section_kind(
                    "Retrieval",
                    Some(SectionKind::Retrieval),
                    1,
                    false,
                    None,
                );
                document.text(query, None);
            }
            if let Some(result) = result {
                if let Some(parts) = &result.parts {
                    let text = parts.join("\n");
                    if !text.is_empty() {
                        let stats = text_stats(&text);
                        let collapsed = policy.collapse(Category::ToolResult, stats.0, stats.1);
                        document.push_section_kind(
                            "Result",
                            Some(SectionKind::ToolResult),
                            1,
                            collapsed,
                            None,
                        );
                        document.text(&text, reveal_output(Some(result.line)));
                    }
                } else {
                    document.push_section_kind(
                        "Result",
                        Some(SectionKind::ToolResult),
                        1,
                        false,
                        None,
                    );
                    document.text("Content unavailable", None);
                }
            }
        }
        Generic::Compaction {
            previous_window,
            window,
        } => {
            if let Some(previous) = previous_window {
                document.field("Previous window", previous, None);
            }
            if let Some(window) = window {
                document.field("Window", window, None);
            }
        }
        Generic::Child { thread } => {
            if let Some(thread) = thread {
                document.field("Thread", thread, None);
            }
        }
    }
}

fn render_compact_content(
    document: &mut Document,
    session: &Session,
    view: &SemanticActivity<'_>,
    record: usize,
    policy: DisplayPolicy,
) {
    render_compact_content_titled(document, session, view, record, policy, "Result");
}

fn render_compact_content_titled(
    document: &mut Document,
    session: &Session,
    view: &SemanticActivity<'_>,
    record: usize,
    policy: DisplayPolicy,
    result_title: &str,
) {
    match &view.content {
        Content::Message(message) => {
            if message.body.parts.is_none() {
                let category = presentation_category(session, view);
                if category == Category::HarnessInput {
                    return;
                }
                document.push_section_kind(
                    &format!("{} · unavailable", compact_category_label(category)),
                    Some(section_kind_for(category, Role::Other)),
                    1,
                    true,
                    None,
                );
                document.text("Content unavailable", None);
                return;
            }
            let raw_role = role_name(message.role);
            let (title, category) = compact_input_heading(session, message, raw_role);
            let stats = message_stats(message);
            let collapsed = policy.collapse(category, stats.0, stats.1);
            push_message_block_compact(
                document,
                message,
                &title,
                message_section_kind(session, message),
                collapsed,
            );
        }
        Content::Tool(tool) => render_tool_compact(document, tool, policy, result_title),
        Content::Shell(shell) => render_shell_compact(document, shell, record, policy),
        Content::Files(files) => render_files_compact(document, files, record, policy),
        Content::Generic(generic) => render_generic_round(document, generic, policy),
        Content::Model(_) => document.append(content(session, view)),
    }
}

fn render_standalone_activity(
    document: &mut Document,
    session: &Session,
    activity: &ActivityResource<'_>,
    policy: DisplayPolicy,
) {
    let view = activity.semantic();
    let record = activity
        .details()
        .iter()
        .map(|occurrence| occurrence.line)
        .min()
        .or_else(|| activity.records().first().map(|record| record.line))
        .unwrap_or(0);
    if let Content::Message(message) = &view.content {
        if message.body.parts.is_none() {
            let category = presentation_category(session, &view);
            if category == Category::HarnessInput {
                return;
            }
            document.push_section_kind(
                &format!("{} · unavailable", compact_category_label(category)),
                Some(section_kind_for(category, Role::Other)),
                1,
                true,
                None,
            );
            document.text("Content unavailable", None);
            return;
        }
        let raw_role = activity
            .details()
            .last()
            .map(|occurrence| occurrence.role.as_str())
            .unwrap_or_else(|| role_name(message.role));
        let (title, category) = compact_input_heading(session, message, raw_role);
        let stats = message_stats(message);
        let collapsed = policy.collapse(category, stats.0, stats.1);
        push_message_block_compact(
            document,
            message,
            &title,
            message_section_kind(session, message),
            collapsed,
        );
    } else {
        render_compact_content(document, session, &view, record, policy);
    }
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
) {
    let view = activity.semantic();
    let label = presentation_label(session, &view);
    if let Some(execution) = session.access().execution(activity.id()) {
        render_execution_titled(
            document,
            session,
            &execution,
            format!("{category} · Execution · {label}"),
        );
    } else {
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
        document.push_section_kind(&format!("{category} · {label}"), None, 1, false, None);
        document.metrics(
            format!(
                "Activity {} · line {line} · Evidence {:?}",
                activity.id(),
                evidence
            ),
            None,
        );
        document.append(content(session, &view));
    }
}

/// Neutral session-level document shown at the start of continuous Detail and
/// when no round is selected. Supplementary evidence stays available through a
/// configurable folded section; ownership and the supplementary collection are
/// unchanged.
fn session_title_text(session: &Session) -> Option<String> {
    let info = session.access().info();
    let resolved = info
        .metadata
        .title
        .resolved(session.title_fallback.as_deref());
    match resolved {
        SessionTitle::Established(title) if !title.trim().is_empty() => {
            Some(title.trim().to_owned())
        }
        _ => None,
    }
}

fn session_model_names(session: &Session) -> Vec<String> {
    let access = session.access();
    let mut models = Vec::new();
    for activity in access.activities() {
        let Some(name) = activity.model_name() else {
            continue;
        };
        let name = name.trim();
        if !name.is_empty() && !models.iter().any(|model| model == name) {
            models.push(name.to_owned());
        }
    }
    models
}

pub(crate) fn session_overview(session: &Session) -> Document {
    let access = session.access();
    let info = access.info();
    let mut document = Document::new();
    if let Some(title) = session_title_text(session) {
        document.push(
            BlockKind::Summary(vec![SummaryPart {
                field: SummaryField::SessionTitle,
                text: title,
            }]),
            None,
        );
    }
    document.push(
        BlockKind::Summary(vec![SummaryPart {
            field: SummaryField::SessionRule,
            text: "─".repeat(64),
        }]),
        None,
    );
    let harness = info
        .source
        .split_once(':')
        .map_or(info.source, |(adapter, _)| adapter);
    if !harness.is_empty() {
        let id = info.session_id.or(info.thread_id);
        let badge = id.map_or_else(
            || format!("{harness} · Session"),
            |id| format!("{harness} · Session {id}"),
        );
        document.push(
            BlockKind::Summary(vec![SummaryPart {
                field: SummaryField::SessionBadge,
                text: badge,
            }]),
            None,
        );
    }
    if let Some(span) = session.recorded_span() {
        let mut parts = vec![SummaryPart {
            field: SummaryField::SessionStarted,
            text: format!("Started {}", crate::session::recorded_start_label(span.start)),
        }];
        if let Some(duration) = crate::session::recorded_duration_label(span) {
            parts.push(SummaryPart {
                field: SummaryField::SessionDuration,
                text: format!("Duration {duration}"),
            });
        }
        document.push(BlockKind::Summary(parts), None);
    }
    let models = session_model_names(session);
    if !models.is_empty() {
        document.push(
            BlockKind::Summary(vec![SummaryPart {
                field: SummaryField::SessionModel,
                text: models.join(" · "),
            }]),
            None,
        );
    }
    fn counted(count: usize, singular: &str, plural: &str) -> String {
        format!("{count} {}", if count == 1 { singular } else { plural })
    }
    let overview = if info.round_count == 0 {
        format!(
            "Session · {}",
            counted(info.activity_count, "activity", "activities")
        )
    } else {
        format!(
            "Session · {} · {}",
            counted(info.round_count, "round", "rounds"),
            counted(info.turn_count, "turn", "turns")
        )
    };
    document.metrics(overview, None);
    let usage = access.usage_summary();
    if usage.is_available() {
        document.push(
            BlockKind::Summary(vec![SummaryPart {
                field: SummaryField::SessionTokens,
                text: format!("Tokens · {}", turn_usage_text(&usage)),
            }]),
            None,
        );
    }
    document.push_section_kind(
        "Supplementary activities",
        Some(SectionKind::Supplementary),
        1,
        true,
        None,
    );
    let rows = supplementary_activities(session);
    if rows.is_empty() {
        document.metrics("No supplementary activities".into(), None);
    } else {
        document.metrics(format!("{} activities", rows.len()), None);
        for (category, activity) in rows {
            let mut entry = Document::new();
            render_supplementary_activity(&mut entry, session, category, &activity);
            document.append_nested(entry, 1);
        }
    }
    document.assign_section_keys();
    document
}

/// Session-level document, retaining the historical `supplementary` name for
/// callers that serialize the overview and its supplementary section.
pub(crate) fn supplementary(session: &Session) -> Document {
    session_overview(session)
}

fn push_round_header(document: &mut Document, round: &RoundResource<'_>) {
    let model_view = round.model().semantic();
    let identity = if let Some(turn) = round.parent_turn() {
        format!(
            "#{} Turn {:02} · Round {:02}",
            round.number(),
            turn.number(),
            round.number()
        )
    } else if let Some(turn) = round.turn_id() {
        format!(
            "#{} Turn {turn} · Round {:02}",
            round.number(),
            round.number()
        )
    } else {
        format!("#{} Round {:02}", round.number(), round.number())
    };
    let mut first = vec![
        SummaryPart {
            field: SummaryField::Identity,
            text: identity,
        },
        SummaryPart {
            field: SummaryField::Duration,
            text: compact_primary_duration(round, &model_view),
        },
    ];
    if let Some(status) = compact_response_status(round, &model_view) {
        let exceptional = matches!(
            status,
            "Failed" | "Running" | "Incomplete" | "Cancelled" | "Response unavailable"
        );
        first.push(SummaryPart {
            field: if exceptional {
                SummaryField::ResponseStatusExceptional
            } else {
                SummaryField::ResponseStatus
            },
            text: status.to_owned(),
        });
    }
    document.push(BlockKind::Summary(first), None);
    document.push(
        BlockKind::Summary(vec![SummaryPart {
            field: SummaryField::TokenUsage,
            text: compact_usage(round),
        }]),
        None,
    );
}

fn turn_state_name(state: TurnState) -> &'static str {
    match state {
        TurnState::Completed => "Completed",
        TurnState::Failed => "Failed",
        TurnState::Interrupted => "Interrupted",
        TurnState::Open => "Open",
    }
}

fn turn_timestamp(ms: u64) -> String {
    let Some(stamp) =
        time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).ok()
    else {
        return "Unavailable".into();
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} UTC",
        stamp.year(),
        u8::from(stamp.month()),
        stamp.day(),
        stamp.hour(),
        stamp.minute(),
        stamp.second(),
        stamp.millisecond()
    )
}

fn turn_duration_source_label(source: semantic::DurationSource) -> &'static str {
    match source {
        semantic::DurationSource::Recorded => "Recorded",
        semantic::DurationSource::Timestamps => "From timestamps",
        semantic::DurationSource::InferredWrapper => "Inferred wrapper",
    }
}

fn turn_duration_text(turn: &TurnResource<'_>) -> String {
    let Some((duration, source)) = turn.duration() else {
        return "Unavailable".into();
    };
    let inferred = matches!(
        source,
        semantic::DurationSource::Timestamps | semantic::DurationSource::InferredWrapper
    );
    format!("{}{}", if inferred { "≈" } else { "" }, elapsed(duration))
}

fn turn_usage_text(summary: &UsageSummary) -> String {
    if !summary.is_available() {
        return "Unavailable".into();
    }
    let parts: Vec<_> = [
        ("input", summary.input),
        ("output", summary.output),
        ("cached input", summary.cached_input),
        ("cache write", summary.cache_write),
        ("reasoning", summary.reasoning),
        ("total", summary.total),
    ]
    .into_iter()
    .filter_map(|(label, count)| count.map(|count| format!("{count} {label}")))
    .collect();
    if parts.is_empty() {
        return "Unavailable".into();
    }
    let mut text = parts.join(" · ");
    if summary.partial {
        text.push_str(" · partial");
    }
    text
}

fn render_turn_message(
    document: &mut Document,
    session: &Session,
    message: TurnMessage<'_>,
    title: &str,
    kind: SectionKind,
    policy: DisplayPolicy,
) {
    let view = message.semantic();
    let unavailable = message.content_id().is_none()
        || matches!(&view.content, Content::Message(data) if data.body.parts.is_none());
    if unavailable {
        document.push_section_kind(
            &format!("{title} · unavailable"),
            Some(kind),
            1,
            false,
            None,
        );
        document.text("Content unavailable", None);
        return;
    }
    if let Content::Message(data) = &view.content {
        let stats = message_stats(data);
        let category = presentation_category(session, &view);
        let collapsed = policy.collapse(category, stats.0, stats.1);
        push_message_block_compact(document, data, title, kind, collapsed);
    } else {
        document.push_section_kind(title, Some(kind), 1, false, None);
        render_compact_content(document, session, &view, message.line(), policy);
    }
}

/// Compose one execution-oriented Detail document from the shared execution
/// resource. Operations, commands, polls, results and recovered native
/// commands appear once; large tool results stay folded by the existing
/// presentation policy. Raw invocation/wrapper evidence stays collapsed.
pub(crate) fn execution(session: &Session, execution: &ExecutionResource<'_>) -> Document {
    let policy = DisplayPolicy::for_session(session);
    let view = execution.semantic();
    let status = execution.status();
    let tool_label = match &view.content {
        Content::Tool(tool) => tool
            .name
            .filter(|name| !name.is_empty())
            .unwrap_or(view.label),
        _ => view.label,
    };
    let label = tool_label;
    let mut document = Document::new();
    let status_field =
        if status == semantic::Status::Completed || status == semantic::Status::Unknown {
            SummaryField::ResponseStatus
        } else {
            SummaryField::ResponseStatusExceptional
        };
    let duration = match execution.duration() {
        Some((value, source)) => format!("{} · {}", elapsed(value), duration_label(source)),
        None => "Unavailable".into(),
    };
    document.push(
        BlockKind::Summary(vec![
            SummaryPart {
                field: SummaryField::Identity,
                text: format!("Execution · {label}"),
            },
            SummaryPart {
                field: SummaryField::Duration,
                text: duration.clone(),
            },
            SummaryPart {
                field: status_field,
                text: status_name(status).to_owned(),
            },
        ]),
        None,
    );
    document.metrics(format!("Execution ID {}", execution.id()), None);
    if let Some(round) = execution.round() {
        if let Some(turn) = round.parent_turn() {
            document.metrics(format!("Turn {:02} · {}", turn.number(), turn.id()), None);
        } else if let Some(turn) = round.turn_id() {
            document.metrics(format!("Turn {turn}"), None);
        } else {
            document.metrics("Turn · unavailable".into(), None);
        }
        document.metrics(
            format!("Round {:02} · {}", round.number(), round.id()),
            None,
        );
    } else if let Some(turn_id) = execution.turn() {
        if let Some(turn) = session.access().turn(turn_id) {
            document.metrics(format!("Turn {:02} · {}", turn.number(), turn.id()), None);
        } else {
            document.metrics(format!("Turn {turn_id}"), None);
        }
        document.metrics("Round · unavailable".into(), None);
    } else {
        document.metrics("Turn · unavailable · Round · unavailable".into(), None);
    }
    let invocation = execution
        .invocation_id()
        .or_else(|| execution.call_id())
        .or_else(|| execution.retrieval_id())
        .unwrap_or_else(|| "Unavailable".into());
    document.metrics(format!("Tool {tool_label} · Invocation {invocation}"), None);
    let timing = execution.timing();
    let mut timing_parts = vec![format!("State {}", status_name(status))];
    if timing.started_at_ms.is_some() || timing.completed_at_ms.is_some() {
        let started = timing
            .started_at_ms
            .map(turn_timestamp)
            .unwrap_or_else(|| "Unavailable".into());
        let completed = timing
            .completed_at_ms
            .map(turn_timestamp)
            .unwrap_or_else(|| "Unavailable".into());
        timing_parts.push(format!("Started {started}"));
        timing_parts.push(format!("Completed {completed}"));
    }
    timing_parts.push(format!("Duration {duration}"));
    document.metrics(timing_parts.join(" · "), None);
    let result_evidence = execution
        .result_evidence()
        .map(|evidence| format!("{evidence:?}"))
        .unwrap_or_else(|| "Unavailable".into());
    document.metrics(
        format!(
            "Evidence · association {:?} · invocation {:?} · result {result_evidence}",
            execution.association_evidence(),
            execution.invocation_evidence(),
        ),
        None,
    );
    if let Some(provenance) = session
        .semantic_projection()
        .recovered_provenance
        .get(execution.id())
    {
        for line in provenance {
            document.metrics(line.clone(), None);
        }
    }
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
        document.tag_last(ExecutionField::Status);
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
            document.tag_last(ExecutionField::Duration);
        }
    }
    let operations: Vec<_> = execution.operations().collect();
    if operations.is_empty() {
        let fallback = content(session, &view);
        document.append(fallback);
    } else {
        for operation in &operations {
            if let Some(gate) = render_operation(&mut document, session, operation, Some(policy)) {
                merge_gate(&mut execution_gate, Some(gate.line), gate.units);
            }
        }
    }
    document.gated_metrics(
        format!("Execution status · {}", status_name(status)),
        execution_gate,
        None,
    );
    document.tag_last(ExecutionField::Status);
    if execution.result_consumption_ambiguous() {
        let line = execution
            .details()
            .iter()
            .rev()
            .find(|occurrence| occurrence.role.ends_with("_output"))
            .map(|occurrence| occurrence.line);
        merge_gate(&mut execution_gate, line, 0);
        document.gated_metrics(
            "Result · consumption ambiguous · see Metadata".into(),
            execution_gate,
            None,
        );
        document.result_status();
    }
    let unresolved = execution.unresolved_results();
    for (index, result) in unresolved.iter().enumerate() {
        let title = if unresolved.len() > 1 {
            format!("Unresolved result {}", index + 1)
        } else {
            "Unresolved result".to_owned()
        };
        render_result_for_policy(&mut document, result, Some(policy), &title);
    }
    if !operations.is_empty() {
        document.push_subsection(
            "Original invocation · raw",
            Some(SectionKind::OriginalInvocation),
            true,
            None,
        );
        let invocation_line = execution
            .details()
            .iter()
            .find(|occurrence| occurrence.role.ends_with("_call"))
            .map(|occurrence| occurrence.line)
            .or_else(|| execution.records().first().map(|record| record.line));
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
    document.assign_section_keys();
    document
}

/// Compose one concise, turn-oriented Detail document from the shared turn
/// projection. Child rounds are referenced by stable identity only; their
/// documents are never eagerly materialized or concatenated here.
pub(crate) fn turn(session: &Session, turn: &TurnResource<'_>) -> Document {
    let policy = DisplayPolicy::for_session(session);
    let mut document = Document::new();
    let state = turn.state();
    let state_field = if state == TurnState::Completed {
        SummaryField::ResponseStatus
    } else {
        SummaryField::ResponseStatusExceptional
    };
    document.push(
        BlockKind::Summary(vec![
            SummaryPart {
                field: SummaryField::Identity,
                text: format!("Turn {:02} · {}", turn.number(), turn.id()),
            },
            SummaryPart {
                field: SummaryField::Duration,
                text: turn_duration_text(turn),
            },
            SummaryPart {
                field: state_field,
                text: turn_state_name(state).to_owned(),
            },
        ]),
        None,
    );
    document.push(
        BlockKind::Summary(vec![SummaryPart {
            field: SummaryField::TokenUsage,
            text: format!("Tokens · {}", turn_usage_text(&turn.usage_summary())),
        }]),
        None,
    );
    let started = turn
        .started_at_ms()
        .map(turn_timestamp)
        .unwrap_or_else(|| "Unavailable".into());
    let duration = match turn.duration() {
        Some((value, source)) => format!(
            "{} · {}",
            elapsed(value),
            turn_duration_source_label(source)
        ),
        None => "Unavailable".into(),
    };
    document.metrics(
        format!(
            "State {} · Started {started} · Duration {duration}",
            turn_state_name(state)
        ),
        None,
    );
    let counts = turn.counts();
    document.metrics(
        format!(
            "Rounds {} · Executions {} · Commands {}",
            counts.rounds, counts.executions, counts.commands
        ),
        None,
    );

    match turn.initial_request() {
        Some(message) => render_turn_message(
            &mut document,
            session,
            message,
            "User request",
            SectionKind::UserInput,
            policy,
        ),
        None => {
            document.push_section_kind(
                "User request · unavailable",
                Some(SectionKind::UserInput),
                1,
                false,
                None,
            );
            document.text("Request unavailable", None);
        }
    }
    for message in turn.steering() {
        render_turn_message(
            &mut document,
            session,
            message,
            "Steering",
            SectionKind::Steering,
            policy,
        );
    }

    document.push_section_kind("Child rounds", None, 1, false, None);
    let mut child_rounds = 0usize;
    for round in turn.rounds() {
        child_rounds += 1;
        document.metrics(
            format!("Round {:02} · {}", round.number(), round.id()),
            None,
        );
    }
    if child_rounds == 0 {
        document.metrics("No child rounds recorded".into(), None);
    }

    match turn.final_answer() {
        Some(answer) => {
            let semantic = answer.semantic();
            let unavailable = answer.content_id().is_none()
                || matches!(&semantic.content, Content::Message(data) if data.body.parts.is_none());
            if unavailable {
                document.push_section_kind(
                    "Final answer · unavailable",
                    Some(SectionKind::FinalAnswer),
                    1,
                    false,
                    None,
                );
                document.text("Content unavailable", None);
            } else {
                render_final_answer(&mut document, session, &answer, policy);
            }
        }
        None => {
            document.push_section_kind(
                "Final answer · unavailable",
                Some(SectionKind::FinalAnswer),
                1,
                false,
                None,
            );
            document.text("No final answer recorded", None);
        }
    }
    document.assign_section_keys();
    document
}

impl Document {
    /// Compact structured header lines after presentation settings are applied.
    pub(crate) fn summary_header_lines(&self) -> Vec<SummaryHeaderLine> {
        self.blocks
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::Summary(parts) if !parts.is_empty() => Some(SummaryHeaderLine {
                    parts: parts.clone(),
                }),
                _ => None,
            })
            .collect()
    }
}

/// Compact structured header lines after presentation settings are applied.
pub(crate) fn round_summary_lines(
    round: &RoundResource<'_>,
    settings: &DetailSettings,
) -> Vec<SummaryHeaderLine> {
    let mut document = Document::new();
    push_round_header(&mut document, round);
    document.apply_detail_settings(settings, &BTreeMap::new());
    document.summary_header_lines()
}

/// Compact header used when a valid round has no context occurrences to list.
pub(crate) fn round_header(round: &RoundResource<'_>) -> Document {
    let mut document = Document::new();
    push_round_header(&mut document, round);
    if !round.has_outputs() {
        document.metrics("Response content unavailable".into(), None);
    }
    document.assign_section_keys();
    document
}

/// Compose one inference-oriented Round Detail document.
///
/// Newly consumed inputs appear first, then recorded model outputs in order.
/// Retained historical context stays in Context mode; original invocation and
/// raw execution evidence stay in Metadata/evidence disclosure.
pub(crate) fn round(session: &Session, round: &RoundResource<'_>) -> Document {
    let policy = DisplayPolicy::for_session(session);
    let mut document = Document::new();
    push_round_header(&mut document, round);

    let final_answers: Vec<FinalAnswer<'_>> = round.final_answers().collect();
    let final_keys: BTreeSet<_> = final_answers
        .iter()
        .map(|answer| occurrence_key(answer.occurrence()))
        .collect();
    let steering_keys: BTreeSet<_> = round.parent_turn().map_or_else(BTreeSet::new, |turn| {
        turn.steering()
            .map(|message| occurrence_key(message.occurrence()))
            .collect()
    });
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

    for input in round.consumed_inputs() {
        render_consumed_input(&mut document, session, input, policy, &steering_keys);
    }

    let narration = round.round().narration.as_ref();
    let mut rendered_executions = false;
    if let Some(capture) = narration {
        if capture.partial || capture.malformed {
            document.metrics("Narration capture incomplete".into(), None);
        }
        if capture
            .segments
            .windows(2)
            .any(|pair| pair[0].frame == pair[1].frame)
        {
            document.metrics(
                "Ordering within a recorded frame is unspecified".into(),
                None,
            );
        }
        let mut segments = capture.segments.iter().peekable();
        while let Some(segment) = segments.next() {
            if segment.role == "tool_batch" {
                if !rendered_executions {
                    for execution in round.executions() {
                        render_execution(&mut document, session, &execution, policy);
                    }
                }
                rendered_executions = true;
            } else {
                let final_answer = segment.role == "assistant" && round.gev_answer_end().is_some();
                let (title, kind, category) = if final_answer {
                    (
                        "Final Answer",
                        SectionKind::FinalAnswer,
                        Category::AgentFeedback,
                    )
                } else if segment.role == "thinking" {
                    ("Thinking", SectionKind::Thinking, Category::Thinking)
                } else {
                    (
                        segment.label(),
                        SectionKind::Progress,
                        Category::AgentFeedback,
                    )
                };
                let text = if let Some(text) = &segment.text {
                    let mut text = text.clone();
                    while segments
                        .peek()
                        .is_some_and(|next| next.role == segment.role && next.text.is_some())
                    {
                        text.push_str(segments.next().unwrap().text.as_deref().unwrap());
                    }
                    text
                } else {
                    segment.unavailable()
                };
                let stats = text_stats(&text);
                document.push_section_kind(
                    title,
                    Some(kind),
                    1,
                    !final_answer && policy.collapse(category, stats.0, stats.1),
                    None,
                );
                document.text(
                    &text,
                    Some(RevealSpec {
                        record: capture.line,
                        unit: RevealUnit::Text,
                    }),
                );
            }
        }
    }

    for child in round.children() {
        match child {
            RoundChild::Input(_) => continue,
            RoundChild::Output(occurrence) => {
                if narration.is_some() && matches!(occurrence.role(), "reasoning" | "assistant") {
                    continue;
                }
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
                if !rendered_executions {
                    render_execution(&mut document, session, &execution, policy);
                }
            }
        }
    }
    for answer in final_answers.iter().filter(|_| narration.is_none()) {
        let key = occurrence_key(answer.occurrence());
        if rendered_final.insert(key) {
            render_final_answer(&mut document, session, answer, policy);
        }
    }
    if !round.has_outputs() {
        document.metrics("Response content unavailable".into(), None);
    }
    document.number_progress(session);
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
