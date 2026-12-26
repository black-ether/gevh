//! Read-only semantic views of session evidence. See docs/SEMANTIC-ACTIVITY.md.
use super::{Activity, Evidence, Kind, Link, Observation, Occurrence, Session};
use serde::Serialize;
use serde_json::Value;
use std::time::Duration;

mod response;
pub use response::*;
mod tools;
pub(crate) use tools::command_script;
pub use tools::*;
#[cfg(test)]
mod tests;

#[derive(Debug, Serialize)]
pub struct SemanticActivity<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub status: Status,
    pub timing: Timing<'a>,
    pub content: Content<'a>,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum DurationSource {
    Recorded,
    Timestamps,
    InferredWrapper,
}

impl SemanticActivity<'_> {
    /// Duration of this activity only. Never promote nested commands or observation gaps.
    pub fn duration(&self) -> Option<(Duration, DurationSource)> {
        if let Some(d) = self.timing.duration {
            return Some((d, DurationSource::Recorded));
        }
        if let (Some(start), Some(end)) = (self.timing.started_at_ms, self.timing.completed_at_ms) {
            if let Some(ms) = end.checked_sub(start) {
                return Some((Duration::from_millis(ms), DurationSource::Timestamps));
            }
        }
        if let Content::Tool(tool) = &self.content {
            if let [result] = tool.results.as_slice() {
                return Some((
                    result.wrapper.as_ref()?.duration,
                    DurationSource::InferredWrapper,
                ));
            }
        }
        None
    }
}

/// The discriminant is the category. No UI types or native event names are required.
#[derive(Debug, Serialize)]
#[serde(tag = "category", content = "body")]
pub enum Content<'a> {
    Message(Message<'a>),
    Model(Model<'a>),
    Tool(Tool<'a>),
    Shell(Shell<'a>),
    Files(Files<'a>),
    Generic(Generic<'a>),
}

/// The six primary presentation categories shared by every harness.
///
/// Categories are presentation vocabulary only; native roles, record types,
/// identities and evidence remain available through the structured resources.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Category {
    Thinking,
    Action,
    ToolResult,
    HarnessInput,
    UserInput,
    AgentFeedback,
}

impl Category {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Thinking => "Thinking",
            Self::Action => "Action",
            Self::ToolResult => "Tool Result",
            Self::HarnessInput => "Harness Input",
            Self::UserInput => "User Input",
            Self::AgentFeedback => "Agent Feedback",
        }
    }
}

/// Recorded message text, if any. Unavailable content yields an empty string.
pub(crate) fn message_text<'a>(message: &'a Message<'a>) -> std::borrow::Cow<'a, str> {
    match &message.body.parts {
        Some(parts) => std::borrow::Cow::Owned(parts.join("\n")),
        None => std::borrow::Cow::Borrowed(""),
    }
}

/// Text markers recorded by harnesses for injected instructions or context.
/// This is evidence from the recording, never an assumption about a native role.
pub(crate) fn is_injected_text(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with("# AGENTS.md instructions for")
        || text.contains("<INSTRUCTIONS>")
        || [
            "<skills_instructions>",
            "<environment_context>",
            "<user_instructions>",
            "<permissions instructions>",
            "<tools>",
        ]
        .iter()
        .any(|marker| text.starts_with(marker))
}

pub(crate) fn is_config_text(text: &str) -> bool {
    let text = text.trim_start();
    [
        "<skills_instructions>",
        "<multi_agent_role>",
        "<multi_agent_mode>",
        "<environment_context>",
        "<configuration",
        "<permissions instructions>",
        "<tools>",
        "<collaboration_mode",
    ]
    .iter()
    .any(|marker| text.starts_with(marker))
}

pub(crate) fn message_category(role: Role, text: &str) -> Category {
    match role {
        Role::BaseInstructions | Role::System | Role::Developer => Category::HarnessInput,
        Role::User if is_injected_text(text) => Category::HarnessInput,
        Role::User => Category::UserInput,
        Role::Commentary | Role::FinalAnswer | Role::Assistant | Role::Other => {
            Category::AgentFeedback
        }
    }
}

impl SemanticActivity<'_> {
    /// The primary category of this activity for presentation labels.
    pub fn category(&self) -> Category {
        match &self.content {
            Content::Message(message) => message_category(message.role, &message_text(message)),
            Content::Model(model) => {
                if !model.outputs.is_empty() {
                    Category::AgentFeedback
                } else if !model.reasoning.is_empty() {
                    Category::Thinking
                } else {
                    Category::AgentFeedback
                }
            }
            Content::Tool(tool) => {
                if tool.calls.is_empty() && !tool.results.is_empty() {
                    Category::ToolResult
                } else {
                    Category::Action
                }
            }
            Content::Shell(shell) => {
                if shell.command.is_none() && shell.output.is_some() {
                    Category::ToolResult
                } else {
                    Category::Action
                }
            }
            Content::Files(files) => {
                if files.changes.is_none() && (files.stdout.is_some() || files.stderr.is_some()) {
                    Category::ToolResult
                } else {
                    Category::Action
                }
            }
            Content::Generic(Generic::Retrieval {
                query: None,
                result: Some(_),
            }) => Category::ToolResult,
            Content::Generic(Generic::Retrieval { .. } | Generic::Child { .. }) => Category::Action,
            Content::Generic(Generic::Compaction { .. }) => Category::HarnessInput,
        }
    }

    /// Presentation label for Detail headers and Markdown headings.
    pub fn presentation_label(&self) -> &'static str {
        match &self.content {
            Content::Model(_) => "Model inference",
            _ => self.category().label(),
        }
    }
}

#[derive(Debug, Serialize, PartialEq, Eq, Clone, Copy)]
pub enum Status {
    Unknown,
    Running,
    Incomplete,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Serialize, Default)]
pub struct Timing<'a> {
    pub first_observed: Option<&'a str>,
    pub last_observed: Option<&'a str>,
    pub started_at_ms: Option<u64>,
    pub completed_at_ms: Option<u64>,
    pub duration: Option<Duration>,
    pub first_token: Option<Duration>,
}

#[derive(Clone, Copy, Debug, Serialize, Default, PartialEq, Eq)]
pub struct Tokens {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cached_input: Option<u64>,
    pub cache_write: Option<u64>,
    pub reasoning: Option<u64>,
    pub total: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct Model<'a> {
    /// Sampled-history timing is independent of the request's own duration.
    pub response_timing: Option<Box<ResponseTiming<'a>>>,
    /// Boundary evidence is independent of request status and capture gaps.
    pub response_recorded: bool,
    pub missing_outputs: bool,
    pub name: Option<&'a str>,
    pub usage: Option<Tokens>,
    /// Messages recorded in the request itself, excluding inferred context.
    pub inputs: Vec<Message<'a>>,
    pub outputs: Vec<Message<'a>>,
    pub reasoning: Vec<Text<'a>>,
}

#[derive(Debug, Serialize)]
pub struct Message<'a> {
    pub role: Role,
    pub body: Text<'a>,
}

#[derive(Debug, Serialize, PartialEq, Eq, Clone, Copy)]
pub enum Role {
    BaseInstructions,
    System,
    Developer,
    User,
    Commentary,
    FinalAnswer,
    Assistant,
    Other,
}

/// One occurrence, including unavailable text and inferred round membership.
#[derive(Debug, Serialize)]
pub struct Text<'a> {
    pub line: usize,
    pub content_id: Option<&'a str>,
    pub evidence: Evidence,
    pub parts: Option<Vec<&'a str>>,
}

#[derive(Debug, Serialize)]
pub enum Generic<'a> {
    Retrieval {
        query: Option<&'a str>,
        result: Option<Text<'a>>,
    },
    Compaction {
        previous_window: Option<&'a str>,
        window: Option<&'a str>,
    },
    Child {
        thread: Option<&'a str>,
    },
}

impl Session {
    pub fn semantic(&self) -> impl Iterator<Item = SemanticActivity<'_>> {
        self.execution().map(|a| self.project(a))
    }

    pub fn semantic_activity(&self, id: &str) -> Option<SemanticActivity<'_>> {
        self.resolve(id).map(|a| self.project(a))
    }

    pub(crate) fn project_activity<'a>(&'a self, activity: &'a Activity) -> SemanticActivity<'a> {
        self.project(activity)
    }

    fn value<'a>(&'a self, o: &Occurrence) -> Option<&'a Value> {
        self.content_value(o.content_id.as_deref()?)
    }

    fn text<'a>(&'a self, o: &'a Occurrence) -> Text<'a> {
        let parts = self.value(o).and_then(|v| {
            let parts: Vec<_> = items(v).filter_map(text_part).collect();
            (!parts.is_empty()).then_some(parts)
        });
        Text {
            line: o.line,
            content_id: o.content_id.as_deref(),
            evidence: o.evidence,
            parts,
        }
    }

    pub(crate) fn role(o: &Occurrence) -> Role {
        match o.role.as_str() {
            "base instructions" => Role::BaseInstructions,
            "system" => Role::System,
            "developer" => Role::Developer,
            "user" => Role::User,
            "assistant" => match o.phase.as_deref() {
                Some("commentary") => Role::Commentary,
                Some("final_answer") => Role::FinalAnswer,
                _ => Role::Assistant,
            },
            _ => Role::Other,
        }
    }

    fn message<'a>(&'a self, o: &'a Occurrence) -> Message<'a> {
        Message {
            role: Self::role(o),
            body: self.text(o),
        }
    }

    fn model<'a>(&'a self, a: &'a Activity) -> Model<'a> {
        // The reducer creates a round for every model activity.
        let round = a.round.as_ref().expect("model round");
        let mut model = Model {
            response_timing: response::project(self, a, round).map(Box::new),
            response_recorded: round.response_id.is_some()
                || round.usage.is_some()
                || a.records.iter().any(|r| r.event == "request_end"),
            missing_outputs: round.gaps.iter().any(|g| g == "response items unavailable"),
            name: a
                .records
                .iter()
                .rev()
                .find_map(|r| r.native.get("model")?.as_str()),
            usage: round.usage.as_ref().map(tokens),
            inputs: Vec::new(),
            outputs: Vec::new(),
            reasoning: Vec::new(),
        };
        if a.records.iter().any(|r| r.event == "request_start") {
            model
                .inputs
                .extend(round.inputs.iter().map(|o| self.message(o)));
        }
        for o in &round.outputs {
            match o.role.as_str() {
                "reasoning" => model.reasoning.push(self.text(o)),
                "assistant" => model.outputs.push(self.message(o)),
                // Calls are separate tool activities, linked to this round.
                _ => {}
            }
        }
        model
    }

    fn message_label(role: Role) -> &'static str {
        match role {
            Role::BaseInstructions => "Base instructions",
            Role::System => "System instructions",
            Role::Developer => "Developer instructions",
            Role::User => "User message",
            Role::Commentary => "Commentary",
            Role::FinalAnswer => "Final answer",
            Role::Assistant => "Assistant message",
            Role::Other => "Message",
        }
    }

    // Project just the selected occurrence. In particular, a call must never
    // expose a result that was absent at this sampling boundary.
    pub(crate) fn semantic_input<'a>(
        &'a self,
        model: &'a Activity,
        item: &'a Occurrence,
    ) -> SemanticActivity<'a> {
        let (label, content) = match item.role.as_str() {
            "function_call"
            | "custom_tool_call"
            | "function_call_output"
            | "custom_tool_call_output"
            | "tool_call"
            | "tool_output" => {
                let tool = self.input_tool(item);
                let label = if tool.results.is_empty() {
                    tool.name.unwrap_or("Tool call")
                } else {
                    "Tool result"
                };
                (label, Content::Tool(tool))
            }
            _ => {
                let message = self.message(item);
                (Self::message_label(message.role), Content::Message(message))
            }
        };
        SemanticActivity {
            id: &model.id,
            label,
            content,
            timing: Timing::default(),
            status: Status::Unknown,
        }
    }

    fn project<'a>(&'a self, a: &'a Activity) -> SemanticActivity<'a> {
        let detail = a.details.last();
        let value = detail.and_then(|o| self.value(o)).unwrap_or(&Value::Null);
        let (label, content) = match a.kind {
            Kind::Instruction | Kind::User | Kind::Assistant => {
                let m = self.message(detail.expect("message occurrence"));
                let label = Self::message_label(m.role);
                (label, Content::Message(m))
            }
            Kind::Model => ("Model inference", Content::Model(self.model(a))),
            Kind::Tool => {
                let tool = self.tool(a);
                (tool.name.unwrap_or("Tool"), Content::Tool(tool))
            }
            Kind::Command => ("Shell command", Content::Shell(shell(a, value))),
            Kind::FileChange => ("File change", Content::Files(files(value))),
            Kind::Retrieval => (
                "Retrieval",
                Content::Generic(Generic::Retrieval {
                    query: a
                        .records
                        .iter()
                        .rev()
                        .find_map(|r| r.native.get("need")?["raw"].as_str()),
                    result: detail.map(|o| self.text(o)),
                }),
            ),
            Kind::Compaction => (
                "Context compaction",
                Content::Generic(Generic::Compaction {
                    previous_window: a.links.iter().rev().find_map(|link| match link {
                        Link::ReplacesWindow(id) => Some(id.as_str()),
                        _ => None,
                    }),
                    window: a
                        .records
                        .iter()
                        .rev()
                        .find_map(|r| r.native.get("window_id")?.as_str()),
                }),
            ),
            Kind::Child => (
                "Child activity",
                Content::Generic(Generic::Child {
                    thread: a.links.iter().rev().find_map(|link| match link {
                        Link::UnresolvedThread(id) => Some(id.as_str()),
                        _ => None,
                    }),
                }),
            ),
        };
        SemanticActivity {
            id: &a.id,
            label,
            status: status(a),
            timing: timing(a),
            content,
        }
    }
}

fn items(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array()
        .map_or_else(|| std::slice::from_ref(v), Vec::as_slice)
        .iter()
}

fn text_part(v: &Value) -> Option<&str> {
    match v["type"].as_str() {
        Some("input_text" | "output_text" | "text" | "summary_text" | "reasoning_text") => {
            v["text"].as_str()
        }
        None => v.as_str().or_else(|| v["text"].as_str()),
        _ => None,
    }
}

pub(crate) fn tokens(v: &Value) -> Tokens {
    let count = |a: &str, b: &str| v[a].as_u64().or_else(|| v[b].as_u64());
    Tokens {
        input: count("input_tokens", "prompt_tokens"),
        output: count("output_tokens", "completion_tokens"),
        cached_input: count("cached_input_tokens", "cached_tokens")
            .or_else(|| v["prompt_tokens_details"]["cached_tokens"].as_u64()),
        cache_write: v["cache_write_input_tokens"].as_u64(),
        reasoning: count("reasoning_output_tokens", "reasoning_tokens")
            .or_else(|| v["completion_tokens_details"]["reasoning_tokens"].as_u64()),
        total: v["total_tokens"].as_u64(),
    }
}

// Model observations also include constituent messages and calls. Their status
// and timing belong to those activities, never to the enclosing model request.
fn own(a: &Activity) -> impl DoubleEndedIterator<Item = &Observation> {
    a.records.iter().filter(|r| {
        a.kind != Kind::Model
            || matches!(
                r.event.as_str(),
                "request_start" | "request_end" | "token_usage_record"
            )
    })
}

fn duration(r: &Observation) -> Option<Duration> {
    if let Some(ms) = r.duration_ms {
        return Some(Duration::from_millis(ms));
    }
    let d = r.native.get("duration")?;
    let ns = d["nanos"].as_u64()?;
    if ns >= 1_000_000_000 {
        return None;
    }
    Some(Duration::new(d["secs"].as_u64()?, ns as u32))
}

pub(crate) fn timing(a: &Activity) -> Timing<'_> {
    let completion = a.message_completion.as_deref();
    let evidence = || completion.into_iter().chain(own(a).rev());
    let ms = |key: &str| evidence().find_map(|r| r.native.get(key)?.as_u64());
    let mut bounds = (ms("started_at_ms"), ms("completed_at_ms"));
    // Only a named request pair in this same request activity establishes
    // boundaries from record timestamps. Never subtract generic observations.
    if bounds == (None, None) && a.kind == Kind::Model {
        if let [start, end] = a.records.as_slice() {
            if start.event == "request_start" && end.event == "request_end" {
                let epoch_ms = |r: &Observation| {
                    let ts = time::OffsetDateTime::parse(
                        r.observed_at.as_deref()?,
                        &time::format_description::well_known::Rfc3339,
                    )
                    .ok()?;
                    u64::try_from(ts.unix_timestamp_nanos() / 1_000_000).ok()
                };
                bounds = (epoch_ms(start), epoch_ms(end));
            }
        }
    }
    Timing {
        first_observed: a.records.first().and_then(|r| r.observed_at.as_deref()),
        last_observed: a.records.last().and_then(|r| r.observed_at.as_deref()),
        started_at_ms: bounds.0,
        completed_at_ms: bounds.1,
        duration: own(a).rev().chain(completion).find_map(duration),
        first_token: ms("time_to_first_token_ms").map(Duration::from_millis),
    }
}

fn outcome(v: &Value) -> Option<Status> {
    use Status::*;
    match v.as_str() {
        Some("cancelled" | "canceled" | "aborted" | "interrupted") => Some(Cancelled),
        Some("failed" | "error" | "timeout" | "timed_out" | "spawn_failed") => Some(Failed),
        Some("running" | "in_progress") => Some(Running),
        Some("partial" | "incomplete" | "uncertain") => Some(Incomplete),
        Some("completed" | "success" | "succeeded") => Some(Completed),
        _ => match v.as_u64()? {
            200..=299 => Some(Completed),
            400..=599 => Some(Failed),
            _ => None,
        },
    }
}

pub(crate) fn status(a: &Activity) -> Status {
    use Status::*;
    let missing = a.gaps.iter().any(|g| {
        matches!(
            g.as_str(),
            "missing result" | "missing call" | "missing execution_end"
        )
    }) || a.round.as_ref().is_some_and(|r| {
        r.gaps.iter().any(|g| {
            matches!(
                g.as_str(),
                "missing request_end" | "unconfirmed response boundary"
            )
        })
    });
    // A call item's completion does not establish a tool result outcome.
    for r in own(a).rev().filter(|r| {
        a.kind != Kind::Tool || r.event.ends_with("_output") || r.event == "native_result"
    }) {
        if a.kind == Kind::Command && r.event == "execution_attempt" {
            return Failed;
        }
        let get = |k: &str| r.native.get(k).and_then(outcome);
        let states = [get("outcome"), get("status")];
        if let Some(failure) = states
            .into_iter()
            .flatten()
            .find(|s| matches!(s, Failed | Cancelled))
        {
            return failure;
        }
        let code = r.native.get("exit_code").and_then(Value::as_i64);
        if a.kind == Kind::Command && code.is_some_and(|c| c != 0) {
            return Failed;
        }
        if r.native.get("partial").and_then(Value::as_bool) == Some(true) {
            return Incomplete;
        }
        if let Some(status) = states.into_iter().flatten().next() {
            return status;
        }
        if a.kind == Kind::Command && code == Some(0) {
            return Completed;
        }
    }
    if missing {
        Incomplete
    } else if a.kind == Kind::Command
        && a.records.iter().any(|r| r.event == "execution_start")
        && !a
            .records
            .iter()
            .any(|r| matches!(r.event.as_str(), "execution_end" | "execution_attempt"))
    {
        Running
    } else if a.kind == Kind::FileChange && a.records.iter().any(|r| r.event == "file_changes") {
        Completed
    } else {
        Unknown
    }
}
