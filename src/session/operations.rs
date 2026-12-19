//! Structured, ordered operation details for model-issued executions.
//!
//! These views are derived on demand from the installed session snapshot. They
//! never execute recorded scripts: Code Mode literals and recognized helper
//! patterns are decoded conservatively, while unsupported expressions remain
//! visible as evidence instead of being guessed.

use super::access::ActivityResource;
use super::semantic::{DurationSource, Status};
use super::{Activity, Evidence, Kind, Session};
use crate::session::codex::decode_js_string;
use serde_json::{Map, Number, Value};
use std::collections::BTreeMap;
use std::time::Duration;

/// The kind of one ordered operation inside an execution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationKind {
    Command,
    Poll,
    Question,
    Approval,
    Sleep,
    Write,
    Generic,
    Unsupported,
}

/// Parsed invocation arguments plus the original raw argument expression.
#[derive(Clone, Debug, Default)]
pub struct OperationArguments {
    raw: Option<String>,
    value: Option<Value>,
}

impl OperationArguments {
    pub fn raw(&self) -> Option<&str> {
        self.raw.as_deref()
    }
    pub fn value(&self) -> Option<&Value> {
        self.value.as_ref()
    }
    pub fn field(&self, key: &str) -> Option<&Value> {
        self.value.as_ref()?.get(key)
    }
    pub fn string(&self, key: &str) -> Option<&str> {
        self.field(key).and_then(Value::as_str)
    }
    pub fn u64(&self, key: &str) -> Option<u64> {
        self.field(key).and_then(Value::as_u64)
    }
    pub fn bool(&self, key: &str) -> Option<bool> {
        self.field(key).and_then(Value::as_bool)
    }
}

/// One recorded result or result chunk returned for an operation.
#[derive(Clone, Debug)]
pub struct OperationResult<'a> {
    text: Option<&'a str>,
    raw_value: Option<&'a Value>,
    parsed: Option<Value>,
    evidence: Evidence,
}

impl<'a> OperationResult<'a> {
    pub fn text(&self) -> Option<&str> {
        self.text
    }
    pub fn value(&self) -> Option<&Value> {
        self.parsed.as_ref().or(self.raw_value)
    }
    pub fn parsed(&self) -> Option<&Value> {
        self.parsed.as_ref()
    }
    pub fn evidence(&self) -> Evidence {
        self.evidence
    }
    pub fn chunk_id(&self) -> Option<&str> {
        self.value()?.get("chunk_id")?.as_str()
    }
    pub fn exit_code(&self) -> Option<i64> {
        self.value()?.get("exit_code")?.as_i64()
    }
    pub fn session_id(&self) -> Option<u64> {
        let value = self.value()?.get("session_id")?;
        id_u64(value)
    }
    pub fn wall_time_seconds(&self) -> Option<f64> {
        if let Some(value) = self
            .value()
            .and_then(|value| value.get("wall_time_seconds"))
        {
            return value
                .as_f64()
                .or_else(|| value.as_str().and_then(|text| text.parse().ok()));
        }
        self.text.and_then(parse_wall_time_seconds)
    }
    pub fn original_token_count(&self) -> Option<u64> {
        self.value()?.get("original_token_count")?.as_u64()
    }
    pub fn output(&self) -> Option<&str> {
        if let Some(output) = self
            .value()
            .and_then(|v| v.get("output"))
            .and_then(Value::as_str)
        {
            return Some(output);
        }
        self.text
    }
    pub fn is_chunk(&self) -> bool {
        let Some(value) = self.value() else {
            return false;
        };
        value.get("chunk_id").is_some()
            || value.get("exit_code").is_some()
            || value.get("session_id").is_some()
            || value.get("wall_time_seconds").is_some()
    }
    fn from_text(text: &'a str, evidence: Evidence) -> Self {
        let trimmed = text.trim();
        let parsed = (trimmed.starts_with('{') || trimmed.starts_with('['))
            .then(|| serde_json::from_str::<Value>(trimmed).ok())
            .flatten();
        Self {
            text: Some(text),
            raw_value: None,
            parsed,
            evidence,
        }
    }
    fn from_borrowed(value: &'a Value, evidence: Evidence) -> Self {
        Self {
            text: value.as_str(),
            raw_value: Some(value),
            parsed: None,
            evidence,
        }
    }
}

/// Tool wrapper completion/timing, kept separate from subprocess completion.
#[derive(Clone, Debug)]
pub struct ExecutionWrapper<'a> {
    status: Option<Status>,
    duration: Option<Duration>,
    text: Option<&'a str>,
    evidence: Evidence,
}

impl<'a> ExecutionWrapper<'a> {
    pub fn status(&self) -> Option<Status> {
        self.status
    }
    pub fn duration(&self) -> Option<Duration> {
        self.duration
    }
    pub fn text(&self) -> Option<&str> {
        self.text
    }
    pub fn evidence(&self) -> Evidence {
        self.evidence
    }
}

/// State of an approval request. Request metadata alone never grants approval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalState {
    Requested,
    Granted,
    Denied,
}

#[derive(Clone, Debug)]
pub struct ApprovalOperation {
    permissions: Option<String>,
    justification: Option<String>,
    state: ApprovalState,
    requested: bool,
    evidence: Evidence,
    decision_evidence: Option<Evidence>,
}

impl ApprovalOperation {
    pub fn permissions(&self) -> Option<&str> {
        self.permissions.as_deref()
    }
    pub fn justification(&self) -> Option<&str> {
        self.justification.as_deref()
    }
    pub fn state(&self) -> ApprovalState {
        self.state
    }
    pub fn requested(&self) -> bool {
        self.requested
    }
    pub fn granted(&self) -> Option<bool> {
        match self.state {
            ApprovalState::Granted => Some(true),
            ApprovalState::Denied => Some(false),
            ApprovalState::Requested => None,
        }
    }
    pub fn evidence(&self) -> Evidence {
        self.evidence
    }
    pub fn decision_evidence(&self) -> Option<Evidence> {
        self.decision_evidence
    }
}

#[derive(Clone)]
pub struct CommandOperation<'a> {
    session: &'a Session,
    invocation: &'a Activity,
    native: Option<&'a Activity>,
    recorded_script: Option<String>,
    parsed_script: Option<String>,
    cwd: Option<String>,
    arguments: OperationArguments,
    approval: Option<ApprovalOperation>,
    result: Option<OperationResult<'a>>,
    yielded_session_id: Option<u64>,
    invocation_evidence: Evidence,
}

impl<'a> CommandOperation<'a> {
    pub fn invocation(&self) -> ActivityResource<'a> {
        ActivityResource {
            session: self.session,
            activity: self.invocation,
        }
    }
    pub fn native(&self) -> Option<ActivityResource<'a>> {
        self.native.map(|activity| ActivityResource {
            session: self.session,
            activity,
        })
    }
    pub fn command(&self) -> Option<ActivityResource<'a>> {
        self.native()
    }
    pub fn id(&self) -> Option<&str> {
        self.native.map(|activity| activity.id.as_str())
    }
    pub fn native_id(&self) -> Option<&str> {
        self.native
            .and_then(|activity| native_value(activity, "id"))
            .and_then(Value::as_str)
    }
    pub fn script(&self) -> Option<&str> {
        self.recorded_script
            .as_deref()
            .or(self.parsed_script.as_deref())
    }
    pub fn parsed_script(&self) -> Option<&str> {
        self.parsed_script.as_deref()
    }
    pub fn recorded_script(&self) -> Option<&str> {
        self.recorded_script.as_deref()
    }
    pub fn cwd(&self) -> Option<&str> {
        self.cwd.as_deref()
    }
    pub fn arguments(&self) -> &OperationArguments {
        &self.arguments
    }
    pub fn max_output_tokens(&self) -> Option<u64> {
        self.arguments.u64("max_output_tokens")
    }
    pub fn yield_time_ms(&self) -> Option<u64> {
        self.arguments.u64("yield_time_ms")
    }
    pub fn approval(&self) -> Option<&ApprovalOperation> {
        self.approval.as_ref()
    }
    pub fn justification(&self) -> Option<&str> {
        self.approval.as_ref()?.justification()
    }
    pub fn sandbox_permissions(&self) -> Option<&str> {
        self.approval
            .as_ref()
            .and_then(ApprovalOperation::permissions)
            .or_else(|| self.arguments.string("sandbox_permissions"))
    }
    pub fn result(&self) -> Option<&OperationResult<'a>> {
        self.result.as_ref()
    }
    pub fn yielded(&self) -> bool {
        self.yielded_session_id.is_some()
    }
    pub fn session_id(&self) -> Option<u64> {
        self.yielded_session_id.or_else(|| {
            self.native_process_id()
                .and_then(|pid| pid.parse::<u64>().ok())
        })
    }
    pub fn yielded_session_id(&self) -> Option<u64> {
        self.session_id()
    }
    pub fn process_id(&self) -> Option<String> {
        self.native_process_id()
            .or_else(|| self.yielded_session_id.map(|id| id.to_string()))
    }
    pub fn status(&self) -> Status {
        command_status(self.session, self.native, self.result.as_ref())
    }
    pub fn exit_code(&self) -> Option<i64> {
        self.native_exit_code()
            .or_else(|| self.result.as_ref().and_then(OperationResult::exit_code))
            .or_else(|| {
                self.yielded_session_id
                    .and_then(|session_id| poll_completion_for_session(self.session, session_id))
            })
    }
    pub fn native_exit_code(&self) -> Option<i64> {
        self.native
            .and_then(|activity| native_value(activity, "exit_code"))
            .and_then(Value::as_i64)
    }
    pub fn duration(&self) -> Option<(Duration, DurationSource)> {
        if let Some(native) = self.native {
            let activity = ActivityResource {
                session: self.session,
                activity: native,
            };
            if let Some(timing) = activity.duration() {
                return Some(timing);
            }
        }
        self.result
            .as_ref()
            .and_then(OperationResult::wall_time_seconds)
            .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
            .map(|duration| (duration, DurationSource::InferredWrapper))
    }
    pub fn native_duration(&self) -> Option<(Duration, DurationSource)> {
        let native = self.native?;
        ActivityResource {
            session: self.session,
            activity: native,
        }
        .duration()
    }
    pub fn result_evidence(&self) -> Option<Evidence> {
        self.result.as_ref().map(OperationResult::evidence)
    }
    pub fn invocation_evidence(&self) -> Evidence {
        self.invocation_evidence
    }
    pub fn evidence(&self) -> Evidence {
        self.result
            .as_ref()
            .map(OperationResult::evidence)
            .unwrap_or(self.invocation_evidence)
    }
    fn native_process_id(&self) -> Option<String> {
        self.native
            .and_then(|activity| native_value(activity, "process_id"))
            .and_then(id_string)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PollKind {
    WriteStdin,
    Wait,
}

#[derive(Clone)]
pub struct PollOperation<'a> {
    session: &'a Session,
    invocation: &'a Activity,
    kind: PollKind,
    session_id: Option<u64>,
    cell_id: Option<String>,
    chars: Option<String>,
    terminate: Option<bool>,
    arguments: OperationArguments,
    result: Option<OperationResult<'a>>,
    invocation_evidence: Evidence,
}

impl<'a> PollOperation<'a> {
    pub fn kind(&self) -> PollKind {
        self.kind
    }
    pub fn session_id(&self) -> Option<u64> {
        self.session_id
    }
    pub fn cell_id(&self) -> Option<&str> {
        self.cell_id.as_deref()
    }
    pub fn chars(&self) -> Option<&str> {
        self.chars.as_deref()
    }
    pub fn terminate(&self) -> Option<bool> {
        self.terminate
    }
    pub fn arguments(&self) -> &OperationArguments {
        &self.arguments
    }
    pub fn result(&self) -> Option<&OperationResult<'a>> {
        self.result.as_ref()
    }
    pub fn referenced_command(&self) -> Option<ActivityResource<'a>> {
        let session_id = self.session_id?;
        command_with_process_id(self.session, &session_id.to_string())
    }
    pub fn referenced_process_id(&self) -> Option<String> {
        self.referenced_command()
            .and_then(|command| {
                command
                    .activity
                    .records
                    .iter()
                    .rev()
                    .find_map(|r| r.native.get("process_id").and_then(id_string))
            })
            .or_else(|| self.session_id.map(|id| id.to_string()))
    }
    pub fn process_id(&self) -> Option<String> {
        self.referenced_process_id()
    }
    pub fn referenced_session_id(&self) -> Option<u64> {
        self.session_id
    }
    pub fn referenced_cell_id(&self) -> Option<&str> {
        self.cell_id.as_deref()
    }
    pub fn invocation_evidence(&self) -> Evidence {
        self.invocation_evidence
    }
    pub fn evidence(&self) -> Evidence {
        self.result
            .as_ref()
            .map(OperationResult::evidence)
            .unwrap_or(self.invocation_evidence)
    }
    pub fn invocation(&self) -> ActivityResource<'a> {
        ActivityResource {
            session: self.session,
            activity: self.invocation,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionOption {
    pub label: String,
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub title: String,
    pub options: Vec<QuestionOption>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestionState {
    Asked,
    Accepted,
    Answered,
}

#[derive(Clone, Debug)]
pub struct QuestionOperation<'a> {
    questions: Vec<Question>,
    state: QuestionState,
    accepted: Option<bool>,
    answer: Option<Value>,
    arguments: OperationArguments,
    result: Option<OperationResult<'a>>,
    invocation_evidence: Evidence,
}

impl<'a> QuestionOperation<'a> {
    pub fn questions(&self) -> &[Question] {
        &self.questions
    }
    pub fn state(&self) -> QuestionState {
        self.state
    }
    pub fn accepted(&self) -> Option<bool> {
        self.accepted
    }
    pub fn answered(&self) -> bool {
        self.state == QuestionState::Answered
    }
    pub fn answer(&self) -> Option<&Value> {
        self.answer.as_ref()
    }
    pub fn arguments(&self) -> &OperationArguments {
        &self.arguments
    }
    pub fn result(&self) -> Option<&OperationResult<'a>> {
        self.result.as_ref()
    }
    pub fn invocation_evidence(&self) -> Evidence {
        self.invocation_evidence
    }
    pub fn evidence(&self) -> Evidence {
        self.result
            .as_ref()
            .map(OperationResult::evidence)
            .unwrap_or(self.invocation_evidence)
    }
}

#[derive(Clone, Debug)]
pub struct SleepOperation<'a> {
    duration_ms: Option<u64>,
    elapsed: Option<Duration>,
    arguments: OperationArguments,
    result: Option<OperationResult<'a>>,
    completed: Option<bool>,
    invocation_evidence: Evidence,
}

impl<'a> SleepOperation<'a> {
    pub fn duration_ms(&self) -> Option<u64> {
        self.duration_ms
    }
    pub fn elapsed(&self) -> Option<Duration> {
        self.elapsed
    }
    pub fn wall_time_seconds(&self) -> Option<f64> {
        self.elapsed.map(|duration| duration.as_secs_f64())
    }
    pub fn arguments(&self) -> &OperationArguments {
        &self.arguments
    }
    pub fn result(&self) -> Option<&OperationResult<'a>> {
        self.result.as_ref()
    }
    pub fn completed(&self) -> Option<bool> {
        self.completed
    }
    pub fn invocation_evidence(&self) -> Evidence {
        self.invocation_evidence
    }
}

#[derive(Clone, Debug)]
pub struct WriteOperation<'a> {
    label: Option<String>,
    body: String,
    arguments: OperationArguments,
    result: Option<OperationResult<'a>>,
    invocation_evidence: Evidence,
}

impl<'a> WriteOperation<'a> {
    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    pub fn path(&self) -> Option<&str> {
        self.label.as_deref()
    }
    pub fn body(&self) -> &str {
        &self.body
    }
    pub fn arguments(&self) -> &OperationArguments {
        &self.arguments
    }
    pub fn result(&self) -> Option<&OperationResult<'a>> {
        self.result.as_ref()
    }
    pub fn invocation_evidence(&self) -> Evidence {
        self.invocation_evidence
    }
}

#[derive(Clone)]
pub struct GenericOperation<'a> {
    invocation: &'a Activity,
    name: Option<String>,
    arguments: OperationArguments,
    results: Vec<OperationResult<'a>>,
    invocation_evidence: Evidence,
}

impl<'a> GenericOperation<'a> {
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }
    pub fn arguments(&self) -> &OperationArguments {
        &self.arguments
    }
    pub fn raw_arguments(&self) -> Option<&str> {
        self.arguments.raw()
    }
    pub fn results(&self) -> &[OperationResult<'a>] {
        &self.results
    }
    pub fn result(&self) -> Option<&OperationResult<'a>> {
        self.results.last()
    }
    pub fn invocation(&self) -> &'a Activity {
        self.invocation
    }
    pub fn invocation_evidence(&self) -> Evidence {
        self.invocation_evidence
    }
    pub fn evidence(&self) -> Evidence {
        self.result()
            .map(OperationResult::evidence)
            .unwrap_or(self.invocation_evidence)
    }
}

#[derive(Clone, Debug)]
pub struct UnsupportedOperation<'a> {
    raw: &'a str,
    reason: &'static str,
    invocation_evidence: Evidence,
}

impl<'a> UnsupportedOperation<'a> {
    pub fn raw(&self) -> &str {
        self.raw
    }
    pub fn reason(&self) -> &'static str {
        self.reason
    }
    pub fn invocation_evidence(&self) -> Evidence {
        self.invocation_evidence
    }
}

#[derive(Clone)]
pub enum OperationDetail<'a> {
    Command(CommandOperation<'a>),
    Poll(PollOperation<'a>),
    Question(QuestionOperation<'a>),
    Approval(ApprovalOperation),
    Sleep(SleepOperation<'a>),
    Write(WriteOperation<'a>),
    Generic(GenericOperation<'a>),
    Unsupported(UnsupportedOperation<'a>),
}

/// One ordered operation within an execution.
#[derive(Clone)]
pub struct ExecutionOperation<'a> {
    index: usize,
    detail: OperationDetail<'a>,
}

impl<'a> ExecutionOperation<'a> {
    pub fn index(&self) -> usize {
        self.index
    }
    pub fn detail(&self) -> &OperationDetail<'a> {
        &self.detail
    }
    pub fn kind(&self) -> OperationKind {
        match &self.detail {
            OperationDetail::Command(_) => OperationKind::Command,
            OperationDetail::Poll(_) => OperationKind::Poll,
            OperationDetail::Question(_) => OperationKind::Question,
            OperationDetail::Approval(_) => OperationKind::Approval,
            OperationDetail::Sleep(_) => OperationKind::Sleep,
            OperationDetail::Write(_) => OperationKind::Write,
            OperationDetail::Generic(_) => OperationKind::Generic,
            OperationDetail::Unsupported(_) => OperationKind::Unsupported,
        }
    }
    pub fn command(&self) -> Option<&CommandOperation<'a>> {
        match &self.detail {
            OperationDetail::Command(command) => Some(command),
            _ => None,
        }
    }
    pub fn poll(&self) -> Option<&PollOperation<'a>> {
        match &self.detail {
            OperationDetail::Poll(poll) => Some(poll),
            _ => None,
        }
    }
    pub fn question(&self) -> Option<&QuestionOperation<'a>> {
        match &self.detail {
            OperationDetail::Question(question) => Some(question),
            _ => None,
        }
    }
    pub fn approval(&self) -> Option<&ApprovalOperation> {
        match &self.detail {
            OperationDetail::Approval(approval) => Some(approval),
            _ => None,
        }
    }
    pub fn sleep(&self) -> Option<&SleepOperation<'a>> {
        match &self.detail {
            OperationDetail::Sleep(sleep) => Some(sleep),
            _ => None,
        }
    }
    pub fn write(&self) -> Option<&WriteOperation<'a>> {
        match &self.detail {
            OperationDetail::Write(write) => Some(write),
            _ => None,
        }
    }
    pub fn generic(&self) -> Option<&GenericOperation<'a>> {
        match &self.detail {
            OperationDetail::Generic(generic) => Some(generic),
            _ => None,
        }
    }
    pub fn unsupported(&self) -> Option<&UnsupportedOperation<'a>> {
        match &self.detail {
            OperationDetail::Unsupported(unsupported) => Some(unsupported),
            _ => None,
        }
    }
    pub fn invocation_evidence(&self) -> Evidence {
        match &self.detail {
            OperationDetail::Command(op) => op.invocation_evidence(),
            OperationDetail::Poll(op) => op.invocation_evidence(),
            OperationDetail::Question(op) => op.invocation_evidence(),
            OperationDetail::Approval(op) => op.evidence(),
            OperationDetail::Sleep(op) => op.invocation_evidence(),
            OperationDetail::Write(op) => op.invocation_evidence(),
            OperationDetail::Generic(op) => op.invocation_evidence(),
            OperationDetail::Unsupported(op) => op.invocation_evidence(),
        }
    }
}

fn id_u64(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|v| u64::try_from(v).ok()))
        .or_else(|| value.as_str()?.parse().ok())
}

fn id_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn native_value<'a>(activity: &'a Activity, key: &str) -> Option<&'a Value> {
    activity
        .records
        .iter()
        .rev()
        .find_map(|record| record.native.get(key))
        .or_else(|| {
            activity
                .records
                .iter()
                .rev()
                .find_map(|record| record.native.get(key))
        })
}

fn command_with_process_id<'a>(
    session: &'a Session,
    process_id: &str,
) -> Option<ActivityResource<'a>> {
    session
        .execution_order()
        .into_iter()
        .filter(|activity| activity.kind == Kind::Command)
        .find_map(|activity| {
            let matches = activity.records.iter().rev().any(|record| {
                record
                    .native
                    .get("process_id")
                    .and_then(id_string)
                    .is_some_and(|pid| pid == process_id)
            });
            matches.then_some(ActivityResource { session, activity })
        })
}

fn poll_completion_for_session(session: &Session, session_id: u64) -> Option<i64> {
    let mut completion = None;
    for activity in session.execution_order() {
        if activity.kind != Kind::Tool {
            continue;
        }
        for operation in execution_operations(session, activity) {
            let Some(poll) = operation.poll() else {
                continue;
            };
            if poll.session_id() != Some(session_id) {
                continue;
            }
            if let Some(code) = poll.result().and_then(OperationResult::exit_code) {
                completion = Some(code);
            }
        }
    }
    completion
}

fn exit_status(code: i64) -> Status {
    if code == 0 {
        Status::Completed
    } else {
        Status::Failed
    }
}

fn command_status(
    session: &Session,
    native: Option<&Activity>,
    result: Option<&OperationResult<'_>>,
) -> Status {
    if let Some(native) = native {
        let status = super::semantic::status(native);
        if status != Status::Unknown {
            return status;
        }
    }
    if let Some(result) = result {
        if let Some(code) = result.exit_code() {
            return exit_status(code);
        }
        if let Some(session_id) = result.session_id() {
            if let Some(code) = poll_completion_for_session(session, session_id) {
                return exit_status(code);
            }
            return Status::Running;
        }
    }
    if native.is_some() || result.is_some() {
        Status::Unknown
    } else {
        Status::Running
    }
}

fn recorded_command_script<'a>(session: &'a Session, activity: &'a Activity) -> Option<&'a str> {
    activity.details.iter().rev().find_map(|occurrence| {
        let value = session.content.get(occurrence.content_id.as_deref()?)?;
        super::semantic::command_script(value)
    })
}

fn recorded_command_cwd<'a>(session: &'a Session, activity: &'a Activity) -> Option<&'a str> {
    activity.details.iter().rev().find_map(|occurrence| {
        let value = session.content.get(occurrence.content_id.as_deref()?)?;
        value.get("cwd").and_then(Value::as_str)
    })
}

fn output_content_values<'a>(
    session: &'a Session,
    activity: &'a Activity,
) -> Vec<(&'a Value, Evidence)> {
    activity
        .details
        .iter()
        .filter(|occurrence| {
            occurrence.role.ends_with("_output") || activity.kind == Kind::Retrieval
        })
        .filter_map(|occurrence| {
            let value = session.content.get(occurrence.content_id.as_deref()?)?;
            Some((value, occurrence.evidence))
        })
        .collect()
}

fn extract_text_parts<'a>(value: &'a Value, out: &mut Vec<(&'a str, Option<&'a Value>)>) {
    match value {
        Value::String(text) => out.push((text.as_str(), None)),
        Value::Array(items) => {
            for item in items {
                if let Some(text) = item.as_str() {
                    out.push((text, None));
                } else if let Some(text) = item.get("text").and_then(Value::as_str) {
                    out.push((text, Some(item)));
                } else if let Some(text) = item
                    .get("content")
                    .and_then(|content| content.get("text"))
                    .and_then(Value::as_str)
                {
                    out.push((text, Some(item)));
                }
            }
        }
        Value::Object(object) => {
            if let Some(text) = object.get("text").and_then(Value::as_str) {
                out.push((text, Some(value)));
            } else if let Some(text) = object.get("output").and_then(Value::as_str) {
                out.push((text, Some(value)));
            }
        }
        _ => (),
    }
}

fn parse_wall_time_seconds(text: &str) -> Option<f64> {
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("Wall time") else {
            continue;
        };
        let rest = rest.trim_start_matches(|ch: char| ch == ':' || ch.is_whitespace());
        let number: String = rest
            .chars()
            .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
            .collect();
        if let Ok(seconds) = number.parse::<f64>() {
            return Some(seconds);
        }
    }
    None
}

fn parse_wrapper<'a>(text: &'a str, evidence: Evidence) -> Option<ExecutionWrapper<'a>> {
    let first = text.lines().next()?.trim();
    let status = if first.starts_with("Script completed") {
        Some(Status::Completed)
    } else if first.starts_with("Script failed") {
        Some(Status::Failed)
    } else if first.starts_with("Script running") {
        Some(Status::Running)
    } else if first.starts_with("Script cancelled") || first.starts_with("Script canceled") {
        Some(Status::Cancelled)
    } else {
        None
    };
    let duration =
        parse_wall_time_seconds(text).and_then(|seconds| Duration::try_from_secs_f64(seconds).ok());
    let status = status?;
    Some(ExecutionWrapper {
        status: Some(status),
        duration,
        text: Some(text),
        evidence,
    })
}

fn is_chunk_value(value: &Value) -> bool {
    value.get("chunk_id").is_some()
        || value.get("exit_code").is_some()
        || value.get("session_id").is_some()
        || value.get("wall_time_seconds").is_some()
}

struct ParsedOutput<'a> {
    wrapper: Option<ExecutionWrapper<'a>>,
    chunks: Vec<OperationResult<'a>>,
    results: Vec<OperationResult<'a>>,
}

fn parse_output<'a>(
    session: &'a Session,
    activity: &'a Activity,
    exec_mode: bool,
) -> ParsedOutput<'a> {
    let mut wrapper = None;
    let mut chunks = Vec::new();
    let mut results = Vec::new();
    for (content, evidence) in output_content_values(session, activity) {
        let mut parts = Vec::new();
        extract_text_parts(content, &mut parts);
        if parts.is_empty() {
            if content.is_object() || content.is_array() {
                results.push(OperationResult::from_borrowed(content, evidence));
            }
            continue;
        }
        for (text, _) in parts {
            if exec_mode {
                if let Some(parsed_wrapper) = parse_wrapper(text, evidence) {
                    if wrapper.is_none() {
                        wrapper = Some(parsed_wrapper);
                    }
                    continue;
                }
                let trimmed = text.trim_start();
                if trimmed.starts_with('{') {
                    if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
                        if is_chunk_value(&parsed) {
                            let mut result = OperationResult::from_text(text, evidence);
                            result.parsed = Some(parsed);
                            chunks.push(result);
                            continue;
                        }
                    }
                }
                results.push(OperationResult::from_text(text, evidence));
            } else {
                results.push(OperationResult::from_text(text, evidence));
            }
        }
    }
    ParsedOutput {
        wrapper,
        chunks,
        results,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HelperKind {
    Command,
    Write,
    Unsupported,
}

struct Store {
    values: BTreeMap<String, String>,
    helpers: BTreeMap<String, HelperKind>,
}

impl Store {
    fn new() -> Self {
        let mut helpers = BTreeMap::new();
        helpers.insert(String::new(), HelperKind::Command);
        helpers.insert("write".into(), HelperKind::Write);
        Self {
            values: BTreeMap::new(),
            helpers,
        }
    }
    fn helper(&self, key: &str) -> HelperKind {
        self.helpers
            .get(key)
            .copied()
            .unwrap_or(HelperKind::Unsupported)
    }
    fn set_helper(&mut self, key: &str, helper: HelperKind) {
        self.helpers.insert(key.to_owned(), helper);
    }
}

#[derive(Clone, Debug)]
struct RawApproval {
    permissions: Option<String>,
    justification: Option<String>,
}

enum PendingOp<'a> {
    Command {
        parsed_script: String,
        cwd: Option<String>,
        arguments: OperationArguments,
        approval: Option<RawApproval>,
    },
    Poll {
        kind: PollKind,
        session_id: Option<u64>,
        cell_id: Option<String>,
        chars: Option<String>,
        terminate: Option<bool>,
        arguments: OperationArguments,
    },
    Question {
        questions: Vec<Question>,
        arguments: OperationArguments,
    },
    Approval(RawApproval),
    Sleep {
        duration_ms: Option<u64>,
        arguments: OperationArguments,
    },
    Write {
        label: Option<String>,
        body: String,
        arguments: OperationArguments,
    },
    Generic {
        name: Option<String>,
        arguments: OperationArguments,
    },
    Unsupported {
        raw: &'a str,
        reason: &'static str,
    },
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$')
}

fn skip_trivia(input: &str, mut pos: usize) -> usize {
    let bytes = input.as_bytes();
    loop {
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if input[pos..].starts_with("//") {
            pos = input[pos..]
                .find('\n')
                .map_or(input.len(), |offset| pos + offset + 1);
            continue;
        }
        if input[pos..].starts_with("/*") {
            pos = input[pos + 2..]
                .find("*/")
                .map_or(input.len(), |offset| pos + 2 + offset + 2);
            continue;
        }
        break;
    }
    pos
}

fn skip_statements(input: &str, mut pos: usize) -> usize {
    loop {
        pos = skip_trivia(input, pos);
        if input.as_bytes().get(pos) == Some(&b';') {
            pos += 1;
        } else {
            return pos;
        }
    }
}

fn keyword_at(input: &str, pos: usize, keyword: &str) -> bool {
    let Some(rest) = input.get(pos..) else {
        return false;
    };
    let Some(tail) = rest.strip_prefix(keyword) else {
        return false;
    };
    !tail
        .as_bytes()
        .first()
        .is_some_and(|byte| is_ident_byte(*byte))
}

fn scan_quoted(input: &str, start: usize) -> Option<(&str, usize, char)> {
    let bytes = input.as_bytes();
    let quote_byte = *bytes.get(start)?;
    if !matches!(quote_byte, b'\'' | b'"' | b'`') {
        return None;
    }
    let quote = quote_byte as char;
    let mut pos = start + 1;
    while pos < bytes.len() {
        match bytes[pos] {
            b'\\' => {
                pos += 1;
                if pos >= bytes.len() {
                    return None;
                }
                let ch = input[pos..].chars().next()?;
                pos += ch.len_utf8();
            }
            byte if byte == quote_byte => {
                return Some((&input[start + 1..pos], pos + 1, quote));
            }
            _ => pos += 1,
        }
    }
    None
}

fn scan_balanced(input: &str, start: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let open = *bytes.get(start)?;
    let close = match open {
        b'(' => b')',
        b'{' => b'}',
        b'[' => b']',
        _ => return None,
    };
    let mut stack = vec![close];
    let mut pos = start + 1;
    while pos < bytes.len() {
        let byte = bytes[pos];
        if matches!(byte, b'\'' | b'"' | b'`') {
            let (_, end, _) = scan_quoted(input, pos)?;
            pos = end;
            continue;
        }
        if byte == b'/' && bytes.get(pos + 1) == Some(&b'/') {
            pos = input[pos..]
                .find('\n')
                .map_or(input.len(), |offset| pos + offset + 1);
            continue;
        }
        if byte == b'/' && bytes.get(pos + 1) == Some(&b'*') {
            pos = input[pos + 2..]
                .find("*/")
                .map_or(input.len(), |offset| pos + 2 + offset + 2);
            continue;
        }
        match byte {
            b'(' => stack.push(b')'),
            b'{' => stack.push(b'}'),
            b'[' => stack.push(b']'),
            b')' | b'}' | b']' => {
                if stack.last().copied() != Some(byte) {
                    return None;
                }
                stack.pop();
                if stack.is_empty() {
                    return Some(pos + 1);
                }
            }
            _ => (),
        }
        pos += 1;
    }
    None
}

fn decode_js_escape_at(input: &str, start: usize) -> Option<(String, usize)> {
    let bytes = input.as_bytes();
    if bytes.get(start) != Some(&b'\\') {
        return None;
    }
    let next = input.get(start + 1..)?.chars().next()?;
    let mut end = start + 1 + next.len_utf8();
    match next {
        'x' => {
            end += 2;
        }
        'u' if bytes.get(end) == Some(&b'{') => {
            end += 1;
            while end < bytes.len() && bytes[end] != b'}' {
                end += 1;
            }
            if end >= bytes.len() {
                return None;
            }
            end += 1;
        }
        'u' => {
            end += 4;
            let digits = input.get(start + 2..end)?;
            if let Ok(value) = u32::from_str_radix(digits, 16) {
                if (0xD800..=0xDBFF).contains(&value)
                    && input.get(end..).is_some_and(|rest| rest.starts_with("\\u"))
                {
                    end += 6;
                }
            }
        }
        '\r' if bytes.get(end) == Some(&b'\n') => {
            end += 1;
        }
        _ => (),
    }
    if end > input.len() {
        return None;
    }
    let decoded = decode_js_string(input.get(start..end)?)?;
    Some((decoded.into_owned(), end))
}

fn resolve_load_expression(expr: &str, store: &Store) -> Option<String> {
    let expr = expr.trim();
    let rest = expr.strip_prefix("load")?;
    if rest
        .as_bytes()
        .first()
        .is_some_and(|byte| is_ident_byte(*byte))
    {
        return None;
    }
    let pos = skip_trivia(rest, 0);
    if rest.as_bytes().get(pos) != Some(&b'(') {
        return None;
    }
    let pos = skip_trivia(rest, pos + 1);
    let (inner, end, quote) = scan_quoted(rest, pos)?;
    if quote == '`' {
        return None;
    }
    let key = decode_js_string(inner)?.into_owned();
    let pos = skip_trivia(rest, end);
    if rest.as_bytes().get(pos) != Some(&b')') {
        return None;
    }
    let pos = skip_trivia(rest, pos + 1);
    if pos != rest.len() {
        return None;
    }
    store.values.get(&key).cloned()
}

fn resolve_template(inner: &str, store: &Store) -> Option<String> {
    let bytes = inner.as_bytes();
    let mut out = String::with_capacity(inner.len());
    let mut pos = 0;
    while pos < bytes.len() {
        if bytes[pos] == b'\\' {
            if bytes.get(pos + 1) == Some(&b'$') && bytes.get(pos + 2) == Some(&b'{') {
                out.push_str("${");
                pos += 3;
                continue;
            }
            let (decoded, end) = decode_js_escape_at(inner, pos)?;
            out.push_str(&decoded);
            pos = end;
            continue;
        }
        if bytes[pos] == b'$' && bytes.get(pos + 1) == Some(&b'{') {
            let start = pos + 2;
            let mut scan = start;
            let mut depth = 1usize;
            while scan < bytes.len() {
                match bytes[scan] {
                    b'\'' | b'"' | b'`' => {
                        let (_, end, _) = scan_quoted(inner, scan)?;
                        scan = end;
                    }
                    b'{' => {
                        depth += 1;
                        scan += 1;
                    }
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                        scan += 1;
                    }
                    _ => scan += 1,
                }
            }
            if scan >= bytes.len() || depth != 0 {
                return None;
            }
            let expr = &inner[start..scan];
            let value = resolve_load_expression(expr, store)?;
            out.push_str(&value);
            pos = scan + 1;
            continue;
        }
        let ch = inner[pos..].chars().next()?;
        out.push(ch);
        pos += ch.len_utf8();
    }
    Some(out)
}

fn parse_string_or_template(
    input: &str,
    pos: usize,
    store: &Store,
) -> Option<(String, usize, bool)> {
    let (inner, end, quote) = scan_quoted(input, pos)?;
    let value = if quote == '`' {
        resolve_template(inner, store)?
    } else {
        decode_js_string(inner)?.into_owned()
    };
    Some((value, end, quote == '`'))
}

enum JsValue {
    Supported(Value),
    Unsupported,
}

fn skip_unsupported_expression(input: &str, start: usize, stop: &[u8]) -> usize {
    let bytes = input.as_bytes();
    let mut pos = start;
    while pos < bytes.len() {
        let byte = bytes[pos];
        if matches!(byte, b'\'' | b'"' | b'`') {
            if let Some((_, end, _)) = scan_quoted(input, pos) {
                pos = end;
                continue;
            }
            return bytes.len();
        }
        if matches!(byte, b'(' | b'{' | b'[') {
            if let Some(end) = scan_balanced(input, pos) {
                pos = end;
                continue;
            }
            return bytes.len();
        }
        if stop.contains(&byte) {
            return pos;
        }
        pos += 1;
    }
    pos
}

fn parse_number(input: &str, start: usize) -> Option<(Value, usize)> {
    let bytes = input.as_bytes();
    let mut pos = start;
    if matches!(bytes.get(pos), Some(b'-') | Some(b'+')) {
        pos += 1;
    }
    let digit_start = pos;
    while pos < bytes.len() && bytes[pos].is_ascii_digit() {
        pos += 1;
    }
    let mut float = false;
    if bytes.get(pos) == Some(&b'.') {
        float = true;
        pos += 1;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
    }
    if matches!(bytes.get(pos), Some(b'e') | Some(b'E')) {
        float = true;
        pos += 1;
        if matches!(bytes.get(pos), Some(b'-') | Some(b'+')) {
            pos += 1;
        }
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
    }
    if pos == digit_start {
        return None;
    }
    let raw = &input[start..pos];
    if float {
        let parsed = raw.parse::<f64>().ok()?;
        Some((Value::Number(Number::from_f64(parsed)?), pos))
    } else {
        if let Ok(value) = raw.parse::<i64>() {
            Some((Value::Number(Number::from(value)), pos))
        } else if let Ok(value) = raw.parse::<u64>() {
            Some((Value::Number(Number::from(value)), pos))
        } else {
            let parsed = raw.parse::<f64>().ok()?;
            Some((Value::Number(Number::from_f64(parsed)?), pos))
        }
    }
}

fn parse_js_value(input: &str, start: usize, store: &Store) -> Option<(JsValue, usize)> {
    let pos = skip_trivia(input, start);
    let bytes = input.as_bytes();
    let byte = *bytes.get(pos)?;
    if matches!(byte, b'\'' | b'"' | b'`') {
        let (value, end, _) = parse_string_or_template(input, pos, store)?;
        return Some((JsValue::Supported(Value::String(value)), end));
    }
    if byte == b'{' {
        let (object, end) = parse_js_object(input, pos, store)?;
        return Some((JsValue::Supported(Value::Object(object)), end));
    }
    if byte == b'[' {
        let end = scan_balanced(input, pos)?;
        let inner = &input[pos + 1..end - 1];
        let mut items = Vec::new();
        let mut cursor = skip_trivia(inner, 0);
        while cursor < inner.len() {
            let (value, next) = parse_js_value(inner, cursor, store)?;
            let next = skip_trivia(inner, next);
            match value {
                JsValue::Supported(value) => items.push(value),
                JsValue::Unsupported => return Some((JsValue::Unsupported, end)),
            }
            if next >= inner.len() {
                break;
            }
            if inner.as_bytes().get(next) != Some(&b',') {
                return None;
            }
            cursor = skip_trivia(inner, next + 1);
            if cursor >= inner.len() {
                break;
            }
        }
        return Some((JsValue::Supported(Value::Array(items)), end));
    }
    if matches!(byte, b'-' | b'+' | b'0'..=b'9') {
        if let Some((value, end)) = parse_number(input, pos) {
            return Some((JsValue::Supported(value), end));
        }
    }
    for (literal, value) in [
        ("true", Value::Bool(true)),
        ("false", Value::Bool(false)),
        ("null", Value::Null),
    ] {
        if input[pos..].starts_with(literal)
            && !input
                .as_bytes()
                .get(pos + literal.len())
                .is_some_and(|byte| is_ident_byte(*byte))
        {
            return Some((JsValue::Supported(value), pos + literal.len()));
        }
    }
    let end = skip_unsupported_expression(input, pos, b",}]");
    Some((JsValue::Unsupported, end))
}

fn parse_js_object(
    input: &str,
    start: usize,
    store: &Store,
) -> Option<(Map<String, Value>, usize)> {
    let end = scan_balanced(input, start)?;
    let inner = &input[start + 1..end - 1];
    let mut map = Map::new();
    let mut pos = skip_trivia(inner, 0);
    while pos < inner.len() {
        let bytes = inner.as_bytes();
        let key = if matches!(bytes[pos], b'\'' | b'"' | b'`') {
            let (key, next, _) = parse_string_or_template(inner, pos, store)?;
            pos = skip_trivia(inner, next);
            key
        } else {
            let key_start = pos;
            while pos < bytes.len() && is_ident_byte(bytes[pos]) {
                pos += 1;
            }
            if pos == key_start {
                return None;
            }
            let key = inner[key_start..pos].to_owned();
            pos = skip_trivia(inner, pos);
            key
        };
        if inner.as_bytes().get(pos) != Some(&b':') {
            return None;
        }
        let (value, next) = parse_js_value(inner, pos + 1, store)?;
        if let JsValue::Supported(value) = value {
            map.insert(key, value);
        }
        pos = skip_trivia(inner, next);
        if pos >= inner.len() {
            break;
        }
        if inner.as_bytes().get(pos) != Some(&b',') {
            return None;
        }
        pos = skip_trivia(inner, pos + 1);
        if pos >= inner.len() {
            break;
        }
    }
    Some((map, end))
}

fn arguments_from_map(map: Map<String, Value>, raw: &str) -> OperationArguments {
    OperationArguments {
        raw: Some(raw.to_owned()),
        value: Some(Value::Object(map)),
    }
}

fn parse_literal_arguments(input: &str, start: usize, store: &Store) -> OperationArguments {
    let start = skip_trivia(input, start);
    let raw = input[start..].trim();
    let mut arguments = OperationArguments {
        raw: (!raw.is_empty()).then(|| raw.to_owned()),
        value: None,
    };
    if start >= input.len() {
        return arguments;
    }
    if let Some((value, end)) = parse_js_value(input, start, store) {
        if input[end..].trim().is_empty() {
            if let JsValue::Supported(value) = value {
                arguments.value = Some(value);
            }
        }
    }
    arguments
}

fn approval_from_arguments(arguments: &OperationArguments) -> Option<RawApproval> {
    let permissions = arguments.string("sandbox_permissions").map(str::to_owned);
    let justification = arguments.string("justification").map(str::to_owned);
    let escalated = permissions.as_deref() == Some("require_escalated");
    if escalated || justification.is_some() {
        Some(RawApproval {
            permissions,
            justification,
        })
    } else {
        None
    }
}

fn parse_questions_from_value(value: &Value) -> Vec<Question> {
    let array = value
        .get("questions")
        .and_then(Value::as_array)
        .or_else(|| value.as_array());
    let Some(array) = array else {
        return Vec::new();
    };
    array
        .iter()
        .map(|item| {
            let title = item
                .get("title")
                .or_else(|| item.get("question"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let options = item
                .get("options")
                .and_then(Value::as_array)
                .map(|options| {
                    options
                        .iter()
                        .filter_map(|option| {
                            if let Some(label) = option.as_str() {
                                return Some(QuestionOption {
                                    label: label.to_owned(),
                                    description: None,
                                });
                            }
                            let label = option
                                .get("label")
                                .or_else(|| option.get("title"))
                                .and_then(Value::as_str)?;
                            Some(QuestionOption {
                                label: label.to_owned(),
                                description: option
                                    .get("description")
                                    .and_then(Value::as_str)
                                    .map(str::to_owned),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            Question { title, options }
        })
        .collect()
}

fn parse_question_arguments(arguments: &OperationArguments) -> Vec<Question> {
    arguments
        .value()
        .map(parse_questions_from_value)
        .unwrap_or_default()
}

fn parse_load_key(input: &str) -> Option<String> {
    let input = input.trim();
    let rest = input.strip_prefix("load")?;
    if rest
        .as_bytes()
        .first()
        .is_some_and(|byte| is_ident_byte(*byte))
    {
        return None;
    }
    let pos = skip_trivia(rest, 0);
    if rest.as_bytes().get(pos) != Some(&b'(') {
        return None;
    }
    let pos = skip_trivia(rest, pos + 1);
    let (inner, end, quote) = scan_quoted(rest, pos)?;
    if quote == '`' {
        return None;
    }
    let key = decode_js_string(inner)?.into_owned();
    let pos = skip_trivia(rest, end);
    if rest.as_bytes().get(pos) != Some(&b')') {
        return None;
    }
    if skip_trivia(rest, pos + 1) != rest.len() {
        return None;
    }
    Some(key)
}

fn helper_from_definition(key: &str, value: &str) -> Option<HelperKind> {
    if value.contains("exec_command") {
        return Some(HelperKind::Command);
    }
    let function_like = value.contains("=>") || value.contains("function");
    if function_like && value.contains("write_stdin") {
        return Some(HelperKind::Unsupported);
    }
    if function_like && (value.contains("write") || value.contains("apply_patch")) {
        return Some(HelperKind::Write);
    }
    if key.is_empty() || key == "write" {
        return Some(HelperKind::Unsupported);
    }
    None
}

fn parse_store_call<'a>(
    input: &'a str,
    store_start: usize,
    store: &mut Store,
) -> (Vec<PendingOp<'a>>, usize) {
    let bytes = input.as_bytes();
    let mut pos = skip_trivia(input, store_start + "store".len());
    if bytes.get(pos) != Some(&b'(') {
        let end = skip_unsupported_expression(input, store_start, b";\n");
        return (
            vec![PendingOp::Unsupported {
                raw: &input[store_start..end],
                reason: "malformed store call",
            }],
            end,
        );
    }
    let Some(close) = scan_balanced(input, pos) else {
        return (
            vec![PendingOp::Unsupported {
                raw: &input[store_start..],
                reason: "unterminated store call",
            }],
            input.len(),
        );
    };
    let inner_start = pos + 1;
    let inner_end = close - 1;
    pos = skip_trivia(input, inner_start);
    let Some((key, key_end, _)) = parse_string_or_template(input, pos, store) else {
        return (
            vec![PendingOp::Unsupported {
                raw: &input[store_start..close],
                reason: "malformed store key",
            }],
            close,
        );
    };
    pos = skip_trivia(input, key_end);
    if bytes.get(pos) != Some(&b',') {
        return (
            vec![PendingOp::Unsupported {
                raw: &input[store_start..close],
                reason: "malformed store arguments",
            }],
            close,
        );
    }
    let value_start = skip_trivia(input, pos + 1);
    let parsed = if value_start < inner_end {
        parse_js_value(input, value_start, store)
    } else {
        None
    };
    let supported = parsed.and_then(|(value, end)| {
        let end = skip_trivia(input, end);
        (end == inner_end).then_some(value)
    });
    match supported {
        Some(JsValue::Supported(Value::String(value))) => {
            if let Some(helper) = helper_from_definition(&key, &value) {
                store.values.remove(&key);
                store.set_helper(&key, helper);
            } else {
                store.values.insert(key, value);
            }
            (Vec::new(), close)
        }
        _ => {
            if key.is_empty() || key == "write" {
                store.set_helper(&key, HelperKind::Unsupported);
            } else {
                store.values.remove(&key);
            }
            (
                vec![PendingOp::Unsupported {
                    raw: &input[store_start..close],
                    reason: "unsupported store expression",
                }],
                close,
            )
        }
    }
}

fn parse_eval_helper<'a>(
    input: &'a str,
    eval_start: usize,
    store: &Store,
) -> (Vec<PendingOp<'a>>, usize) {
    let bytes = input.as_bytes();
    let mut pos = skip_trivia(input, eval_start + "eval".len());
    if bytes.get(pos) != Some(&b'(') {
        let end = skip_unsupported_expression(input, eval_start, b";\n");
        return (
            vec![PendingOp::Unsupported {
                raw: &input[eval_start..end],
                reason: "malformed eval call",
            }],
            end,
        );
    }
    let Some(load_close) = scan_balanced(input, pos) else {
        return (
            vec![PendingOp::Unsupported {
                raw: &input[eval_start..],
                reason: "unterminated eval call",
            }],
            input.len(),
        );
    };
    let load_expr = &input[pos + 1..load_close - 1];
    let Some(key) = parse_load_key(load_expr) else {
        let end = skip_trivia(input, load_close);
        let end = if bytes.get(end) == Some(&b'(') {
            scan_balanced(input, end).unwrap_or(load_close)
        } else {
            load_close
        };
        return (
            vec![PendingOp::Unsupported {
                raw: &input[eval_start..end],
                reason: "unsupported eval expression",
            }],
            end,
        );
    };
    pos = skip_trivia(input, load_close);
    if bytes.get(pos) != Some(&b'(') {
        return (
            vec![PendingOp::Unsupported {
                raw: &input[eval_start..load_close],
                reason: "eval helper was not invoked",
            }],
            load_close,
        );
    }
    let Some(close) = scan_balanced(input, pos) else {
        return (
            vec![PendingOp::Unsupported {
                raw: &input[eval_start..],
                reason: "unterminated helper invocation",
            }],
            input.len(),
        );
    };
    let inner_start = pos + 1;
    let inner_end = close - 1;
    let helper = store.helper(&key);
    let raw = &input[eval_start..close];
    match helper {
        HelperKind::Unsupported => (
            vec![PendingOp::Unsupported {
                raw,
                reason: "redefined helper is not a recognized literal pattern",
            }],
            close,
        ),
        HelperKind::Write => {
            let mut cursor = skip_trivia(input, inner_start);
            let Some((label, label_end, _)) = parse_string_or_template(input, cursor, store) else {
                return (
                    vec![PendingOp::Unsupported {
                        raw,
                        reason: "malformed write helper label",
                    }],
                    close,
                );
            };
            cursor = skip_trivia(input, label_end);
            if bytes.get(cursor) != Some(&b',') {
                return (
                    vec![PendingOp::Unsupported {
                        raw,
                        reason: "malformed write helper arguments",
                    }],
                    close,
                );
            }
            cursor = skip_trivia(input, cursor + 1);
            let Some((body, body_end, _)) = parse_string_or_template(input, cursor, store) else {
                return (
                    vec![PendingOp::Unsupported {
                        raw,
                        reason: "malformed write helper body",
                    }],
                    close,
                );
            };
            if skip_trivia(input, body_end) != inner_end {
                return (
                    vec![PendingOp::Unsupported {
                        raw,
                        reason: "unsupported write helper arguments",
                    }],
                    close,
                );
            }
            let arguments = OperationArguments {
                raw: Some(input[inner_start..inner_end].trim().to_owned()),
                value: None,
            };
            (
                vec![PendingOp::Write {
                    label: Some(label),
                    body,
                    arguments,
                }],
                close,
            )
        }
        HelperKind::Command => {
            let mut cursor = skip_trivia(input, inner_start);
            let Some((script, script_end, _)) = parse_string_or_template(input, cursor, store)
            else {
                return (
                    vec![PendingOp::Unsupported {
                        raw,
                        reason: "malformed command helper body",
                    }],
                    close,
                );
            };
            cursor = skip_trivia(input, script_end);
            let arguments = if cursor < inner_end {
                if bytes.get(cursor) != Some(&b',') {
                    return (
                        vec![PendingOp::Unsupported {
                            raw,
                            reason: "unsupported helper arguments",
                        }],
                        close,
                    );
                }
                let raw_extra = input[cursor + 1..inner_end].trim();
                let extra = parse_literal_arguments(input, cursor + 1, store);
                if extra.raw().is_none() || raw_extra.is_empty() {
                    OperationArguments::default()
                } else {
                    extra
                }
            } else {
                OperationArguments::default()
            };
            let cwd = arguments
                .string("workdir")
                .or_else(|| arguments.string("cwd"))
                .map(str::to_owned);
            let approval = approval_from_arguments(&arguments);
            let mut ops = Vec::new();
            if let Some(approval) = approval.clone() {
                ops.push(PendingOp::Approval(approval));
            }
            ops.push(PendingOp::Command {
                parsed_script: script,
                cwd,
                arguments,
                approval,
            });
            (ops, close)
        }
    }
}

fn parse_tools_call<'a>(
    input: &'a str,
    tools_start: usize,
    store: &Store,
) -> (Vec<PendingOp<'a>>, usize) {
    let bytes = input.as_bytes();
    let name_start = skip_trivia(input, tools_start + "tools".len());
    if bytes.get(name_start) != Some(&b'.') {
        let end = skip_unsupported_expression(input, tools_start, b";\n");
        return (
            vec![PendingOp::Unsupported {
                raw: &input[tools_start..end],
                reason: "malformed tools call",
            }],
            end,
        );
    }
    let mut pos = skip_trivia(input, name_start + 1);
    let tool_start = pos;
    while pos < bytes.len() && is_ident_byte(bytes[pos]) {
        pos += 1;
    }
    if pos == tool_start {
        let end = skip_unsupported_expression(input, tools_start, b";\n");
        return (
            vec![PendingOp::Unsupported {
                raw: &input[tools_start..end],
                reason: "malformed tools call",
            }],
            end,
        );
    }
    let name = &input[tool_start..pos];
    pos = skip_trivia(input, pos);
    if bytes.get(pos) != Some(&b'(') {
        let end = skip_unsupported_expression(input, tools_start, b";\n");
        return (
            vec![PendingOp::Unsupported {
                raw: &input[tools_start..end],
                reason: "malformed tools call",
            }],
            end,
        );
    }
    let Some(close) = scan_balanced(input, pos) else {
        return (
            vec![PendingOp::Unsupported {
                raw: &input[tools_start..],
                reason: "unterminated tools call",
            }],
            input.len(),
        );
    };
    let inner = &input[pos + 1..close - 1];
    let raw_call = &input[tools_start..close];
    let args_start = skip_trivia(inner, 0);
    if args_start >= inner.len() {
        if name == "exec_command" || name == "write_stdin" {
            return (
                vec![PendingOp::Unsupported {
                    raw: raw_call,
                    reason: "missing literal tool arguments",
                }],
                close,
            );
        }
        let arguments = OperationArguments::default();
        return (
            vec![PendingOp::Generic {
                name: Some(name.to_owned()),
                arguments,
            }],
            close,
        );
    }
    let first_byte = inner.as_bytes()[args_start];
    match name {
        "exec_command" => {
            if matches!(first_byte, b'\'' | b'"' | b'`') {
                let Some((script, end, _)) = parse_string_or_template(inner, args_start, store)
                else {
                    return (
                        vec![PendingOp::Unsupported {
                            raw: raw_call,
                            reason: "malformed command string",
                        }],
                        close,
                    );
                };
                if skip_trivia(inner, end) != inner.len() {
                    return (
                        vec![PendingOp::Unsupported {
                            raw: raw_call,
                            reason: "unsupported exec_command arguments",
                        }],
                        close,
                    );
                }
                return (
                    vec![PendingOp::Command {
                        parsed_script: script,
                        cwd: None,
                        arguments: OperationArguments::default(),
                        approval: None,
                    }],
                    close,
                );
            }
            if first_byte != b'{' {
                return (
                    vec![PendingOp::Unsupported {
                        raw: raw_call,
                        reason: "unsupported exec_command expression",
                    }],
                    close,
                );
            }
            let Some((map, obj_end)) = parse_js_object(inner, args_start, store) else {
                return (
                    vec![PendingOp::Unsupported {
                        raw: raw_call,
                        reason: "malformed exec_command object",
                    }],
                    close,
                );
            };
            if skip_trivia(inner, obj_end) != inner.len() {
                return (
                    vec![PendingOp::Unsupported {
                        raw: raw_call,
                        reason: "unsupported exec_command arguments",
                    }],
                    close,
                );
            }
            let Some(Value::String(script)) = map.get("cmd").cloned() else {
                return (
                    vec![PendingOp::Unsupported {
                        raw: raw_call,
                        reason: "exec_command cmd is not a supported literal",
                    }],
                    close,
                );
            };
            let raw_args = &inner[args_start..obj_end];
            let arguments = arguments_from_map(map, raw_args);
            let cwd = arguments
                .string("workdir")
                .or_else(|| arguments.string("cwd"))
                .map(str::to_owned);
            let approval = approval_from_arguments(&arguments);
            let mut ops = Vec::new();
            if let Some(approval) = approval.clone() {
                ops.push(PendingOp::Approval(approval));
            }
            ops.push(PendingOp::Command {
                parsed_script: script,
                cwd,
                arguments,
                approval,
            });
            (ops, close)
        }
        "write_stdin" => {
            if first_byte != b'{' {
                return (
                    vec![PendingOp::Unsupported {
                        raw: raw_call,
                        reason: "unsupported write_stdin expression",
                    }],
                    close,
                );
            }
            let Some((map, obj_end)) = parse_js_object(inner, args_start, store) else {
                return (
                    vec![PendingOp::Unsupported {
                        raw: raw_call,
                        reason: "malformed write_stdin object",
                    }],
                    close,
                );
            };
            if skip_trivia(inner, obj_end) != inner.len() {
                return (
                    vec![PendingOp::Unsupported {
                        raw: raw_call,
                        reason: "unsupported write_stdin arguments",
                    }],
                    close,
                );
            }
            let raw_args = &inner[args_start..obj_end];
            let arguments = arguments_from_map(map, raw_args);
            let Some(session_id) = arguments.field("session_id").and_then(id_u64) else {
                return (
                    vec![PendingOp::Unsupported {
                        raw: raw_call,
                        reason: "write_stdin session_id is not a supported literal",
                    }],
                    close,
                );
            };
            let chars = arguments.string("chars").map(str::to_owned);
            let terminate = arguments.bool("terminate");
            (
                vec![PendingOp::Poll {
                    kind: PollKind::WriteStdin,
                    session_id: Some(session_id),
                    cell_id: None,
                    chars,
                    terminate,
                    arguments,
                }],
                close,
            )
        }
        "sleep" => {
            let arguments = if first_byte == b'{' {
                let Some((map, obj_end)) = parse_js_object(inner, args_start, store) else {
                    return (
                        vec![PendingOp::Unsupported {
                            raw: raw_call,
                            reason: "malformed sleep object",
                        }],
                        close,
                    );
                };
                if skip_trivia(inner, obj_end) != inner.len() {
                    return (
                        vec![PendingOp::Unsupported {
                            raw: raw_call,
                            reason: "unsupported sleep arguments",
                        }],
                        close,
                    );
                }
                arguments_from_map(map, &inner[args_start..obj_end])
            } else {
                parse_literal_arguments(inner, args_start, store)
            };
            let duration_ms = arguments
                .u64("duration_ms")
                .or_else(|| arguments.u64("durationMs"))
                .or_else(|| arguments.value().and_then(Value::as_u64));
            (
                vec![PendingOp::Sleep {
                    duration_ms,
                    arguments,
                }],
                close,
            )
        }
        "request_user_input_async" | "request_user_input" => {
            let arguments = if first_byte == b'{' {
                let Some((map, obj_end)) = parse_js_object(inner, args_start, store) else {
                    return (
                        vec![PendingOp::Unsupported {
                            raw: raw_call,
                            reason: "malformed question arguments",
                        }],
                        close,
                    );
                };
                if skip_trivia(inner, obj_end) != inner.len() {
                    return (
                        vec![PendingOp::Unsupported {
                            raw: raw_call,
                            reason: "unsupported question arguments",
                        }],
                        close,
                    );
                }
                arguments_from_map(map, &inner[args_start..obj_end])
            } else {
                parse_literal_arguments(inner, args_start, store)
            };
            let questions = parse_question_arguments(&arguments);
            (
                vec![PendingOp::Question {
                    questions,
                    arguments,
                }],
                close,
            )
        }
        "wait" => {
            let arguments = if first_byte == b'{' {
                let Some((map, obj_end)) = parse_js_object(inner, args_start, store) else {
                    return (
                        vec![PendingOp::Unsupported {
                            raw: raw_call,
                            reason: "malformed wait object",
                        }],
                        close,
                    );
                };
                if skip_trivia(inner, obj_end) != inner.len() {
                    return (
                        vec![PendingOp::Unsupported {
                            raw: raw_call,
                            reason: "unsupported wait arguments",
                        }],
                        close,
                    );
                }
                arguments_from_map(map, &inner[args_start..obj_end])
            } else {
                parse_literal_arguments(inner, args_start, store)
            };
            let session_id = arguments.field("session_id").and_then(id_u64);
            let cell_id = arguments
                .field("cell_id")
                .and_then(id_string)
                .or_else(|| arguments.string("cell_id").map(str::to_owned));
            if session_id.is_none() && cell_id.is_none() {
                return (
                    vec![PendingOp::Unsupported {
                        raw: raw_call,
                        reason: "wait lacks a literal process or cell identity",
                    }],
                    close,
                );
            }
            (
                vec![PendingOp::Poll {
                    kind: PollKind::Wait,
                    session_id,
                    cell_id,
                    chars: None,
                    terminate: arguments.bool("terminate"),
                    arguments,
                }],
                close,
            )
        }
        _ => {
            let arguments = parse_literal_arguments(inner, args_start, store);
            (
                vec![PendingOp::Generic {
                    name: Some(name.to_owned()),
                    arguments,
                }],
                close,
            )
        }
    }
}

fn parse_js_operations<'a>(input: &'a str, store: &mut Store) -> Vec<PendingOp<'a>> {
    let bytes = input.as_bytes();
    let mut ops = Vec::new();
    let mut pos = 0usize;
    loop {
        pos = skip_statements(input, pos);
        if pos >= bytes.len() {
            break;
        }
        let statement_start = pos;
        let mut text_parens = 0usize;
        if keyword_at(input, pos, "text") {
            let open = skip_trivia(input, pos + "text".len());
            if bytes.get(open) == Some(&b'(') {
                text_parens = 1;
                pos = skip_trivia(input, open + 1);
                if bytes.get(pos) == Some(&b'(') {
                    text_parens += 1;
                    pos = skip_trivia(input, pos + 1);
                }
            }
        }
        if keyword_at(input, pos, "await") {
            pos = skip_trivia(input, pos + "await".len());
        }
        if keyword_at(input, pos, "store") {
            let (mut parsed, end) = parse_store_call(input, pos, store);
            ops.append(&mut parsed);
            pos = end;
        } else if keyword_at(input, pos, "eval") {
            let (mut parsed, end) = parse_eval_helper(input, pos, store);
            ops.append(&mut parsed);
            pos = end;
        } else if keyword_at(input, pos, "tools") {
            let (mut parsed, end) = parse_tools_call(input, pos, store);
            ops.append(&mut parsed);
            pos = end;
        } else {
            ops.push(PendingOp::Unsupported {
                raw: &input[statement_start..],
                reason: "unsupported expression",
            });
            break;
        }
        if text_parens > 0 {
            let mut closed = 0;
            while closed < text_parens {
                pos = skip_trivia(input, pos);
                if input[pos..].starts_with(".output")
                    && !input
                        .as_bytes()
                        .get(pos + ".output".len())
                        .is_some_and(|byte| is_ident_byte(*byte))
                {
                    pos += ".output".len();
                    continue;
                }
                if bytes.get(pos) == Some(&b')') {
                    pos += 1;
                    closed += 1;
                    continue;
                }
                break;
            }
        }
    }
    ops
}

fn call_occurrence<'a>(
    session: &'a Session,
    activity: &'a Activity,
) -> Option<(&'a Value, Evidence)> {
    let occurrence = activity
        .details
        .iter()
        .find(|occurrence| occurrence.role.ends_with("_call"))?;
    let value = session.content.get(occurrence.content_id.as_deref()?)?;
    Some((value, occurrence.evidence))
}

fn tool_name<'a>(session: &'a Session, activity: &'a Activity) -> Option<&'a str> {
    call_occurrence(session, activity)
        .and_then(|(value, _)| value.get("name"))
        .and_then(Value::as_str)
}

fn prior_store<'a>(session: &'a Session, current: &'a Activity) -> Store {
    let mut store = Store::new();
    let current_line = current.first_observation().unwrap_or(usize::MAX);
    let mut prior: Vec<&'a Activity> = session
        .activities
        .iter()
        .filter(|activity| {
            activity.id != current.id
                && activity.kind == Kind::Tool
                && activity
                    .first_observation()
                    .is_some_and(|line| line < current_line)
        })
        .collect();
    prior.sort_by_key(|activity| activity.first_observation());
    for activity in prior {
        if tool_name(session, activity) != Some("exec") {
            continue;
        }
        let Some((call, _)) = call_occurrence(session, activity) else {
            continue;
        };
        let Some(input) = call.get("input").and_then(Value::as_str) else {
            continue;
        };
        let _ = parse_js_operations(input, &mut store);
    }
    store
}

fn direct_arguments(call: &Value) -> OperationArguments {
    let arguments = call.get("arguments").filter(|value| !value.is_null());
    match arguments {
        Some(Value::String(raw)) => {
            let value = serde_json::from_str::<Value>(raw).ok();
            OperationArguments {
                raw: Some(raw.clone()),
                value,
            }
        }
        Some(value) => OperationArguments {
            raw: Some(value.to_string()),
            value: Some(value.clone()),
        },
        None => OperationArguments::default(),
    }
}

fn call_raw(call: &Value) -> &str {
    call.get("arguments")
        .and_then(Value::as_str)
        .or_else(|| call.get("input").and_then(Value::as_str))
        .unwrap_or_default()
}

fn direct_pending<'a>(call: &'a Value) -> Vec<PendingOp<'a>> {
    let name = call.get("name").and_then(Value::as_str).unwrap_or_default();
    let arguments = direct_arguments(call);
    match name {
        "request_user_input_async" | "request_user_input" => {
            let questions = parse_question_arguments(&arguments);
            vec![PendingOp::Question {
                questions,
                arguments,
            }]
        }
        "sleep" => {
            let duration_ms = arguments
                .u64("duration_ms")
                .or_else(|| arguments.u64("durationMs"))
                .or_else(|| arguments.value().and_then(Value::as_u64));
            vec![PendingOp::Sleep {
                duration_ms,
                arguments,
            }]
        }
        "write_stdin" => {
            let Some(session_id) = arguments.field("session_id").and_then(id_u64) else {
                return vec![PendingOp::Unsupported {
                    raw: call_raw(call),
                    reason: "write_stdin session_id is not a literal",
                }];
            };
            let chars = arguments.string("chars").map(str::to_owned);
            let terminate = arguments.bool("terminate");
            vec![PendingOp::Poll {
                kind: PollKind::WriteStdin,
                session_id: Some(session_id),
                cell_id: None,
                chars,
                terminate,
                arguments,
            }]
        }
        "wait" => {
            let session_id = arguments.field("session_id").and_then(id_u64);
            let cell_id = arguments.field("cell_id").and_then(id_string);
            if session_id.is_none() && cell_id.is_none() {
                return vec![PendingOp::Unsupported {
                    raw: call_raw(call),
                    reason: "wait lacks a literal process or cell identity",
                }];
            }
            vec![PendingOp::Poll {
                kind: PollKind::Wait,
                session_id,
                cell_id,
                chars: None,
                terminate: arguments.bool("terminate"),
                arguments,
            }]
        }
        "exec_command" => {
            let Some(Value::String(script)) = arguments.field("cmd").cloned() else {
                return vec![PendingOp::Unsupported {
                    raw: call_raw(call),
                    reason: "exec_command cmd is not a literal",
                }];
            };
            let cwd = arguments
                .string("workdir")
                .or_else(|| arguments.string("cwd"))
                .map(str::to_owned);
            let approval = approval_from_arguments(&arguments);
            let mut ops = Vec::new();
            if let Some(approval) = approval.clone() {
                ops.push(PendingOp::Approval(approval));
            }
            ops.push(PendingOp::Command {
                parsed_script: script,
                cwd,
                arguments,
                approval,
            });
            ops
        }
        _ => vec![PendingOp::Generic {
            name: (!name.is_empty()).then(|| name.to_owned()),
            arguments,
        }],
    }
}

fn approval_operation(raw: RawApproval, evidence: Evidence) -> ApprovalOperation {
    ApprovalOperation {
        permissions: raw.permissions,
        justification: raw.justification,
        state: ApprovalState::Requested,
        requested: true,
        evidence,
        decision_evidence: None,
    }
}

fn details_consume_result(detail: &OperationDetail<'_>) -> bool {
    matches!(
        detail,
        OperationDetail::Command(_)
            | OperationDetail::Poll(_)
            | OperationDetail::Question(_)
            | OperationDetail::Sleep(_)
            | OperationDetail::Write(_)
            | OperationDetail::Generic(_)
    )
}

fn pending_to_detail<'a>(
    pending: PendingOp<'a>,
    session: &'a Session,
    activity: &'a Activity,
    invocation_evidence: Evidence,
) -> OperationDetail<'a> {
    match pending {
        PendingOp::Command {
            parsed_script,
            cwd,
            arguments,
            approval,
        } => {
            let approval =
                approval.map(|approval| approval_operation(approval, invocation_evidence));
            OperationDetail::Command(CommandOperation {
                session,
                invocation: activity,
                native: None,
                recorded_script: None,
                parsed_script: Some(parsed_script),
                cwd,
                arguments,
                approval,
                result: None,
                yielded_session_id: None,
                invocation_evidence,
            })
        }
        PendingOp::Poll {
            kind,
            session_id,
            cell_id,
            chars,
            terminate,
            arguments,
        } => OperationDetail::Poll(PollOperation {
            session,
            invocation: activity,
            kind,
            session_id,
            cell_id,
            chars,
            terminate,
            arguments,
            result: None,
            invocation_evidence,
        }),
        PendingOp::Question {
            questions,
            arguments,
        } => OperationDetail::Question(QuestionOperation {
            questions,
            state: QuestionState::Asked,
            accepted: None,
            answer: None,
            arguments,
            result: None,
            invocation_evidence,
        }),
        PendingOp::Approval(approval) => {
            OperationDetail::Approval(approval_operation(approval, invocation_evidence))
        }
        PendingOp::Sleep {
            duration_ms,
            arguments,
        } => OperationDetail::Sleep(SleepOperation {
            duration_ms,
            elapsed: None,
            arguments,
            result: None,
            completed: None,
            invocation_evidence,
        }),
        PendingOp::Write {
            label,
            body,
            arguments,
        } => OperationDetail::Write(WriteOperation {
            label,
            body,
            arguments,
            result: None,
            invocation_evidence,
        }),
        PendingOp::Generic { name, arguments } => OperationDetail::Generic(GenericOperation {
            invocation: activity,
            name,
            arguments,
            results: Vec::new(),
            invocation_evidence,
        }),
        PendingOp::Unsupported { raw, reason } => {
            OperationDetail::Unsupported(UnsupportedOperation {
                raw,
                reason,
                invocation_evidence,
            })
        }
    }
}

fn assign_result_to_detail<'a>(detail: &mut OperationDetail<'a>, result: OperationResult<'a>) {
    match detail {
        OperationDetail::Command(command) => {
            command.yielded_session_id = result.session_id();
            command.result = Some(result);
        }
        OperationDetail::Poll(poll) => poll.result = Some(result),
        OperationDetail::Question(question) => question.result = Some(result),
        OperationDetail::Sleep(sleep) => {
            let completed = sleep_result_completed(&result);
            sleep.elapsed = result
                .wall_time_seconds()
                .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok());
            sleep.completed = completed;
            sleep.result = Some(result);
        }
        OperationDetail::Write(write) => write.result = Some(result),
        OperationDetail::Generic(generic) => generic.results.push(result),
        OperationDetail::Approval(_) | OperationDetail::Unsupported(_) => (),
    }
}

fn sleep_result_completed(result: &OperationResult<'_>) -> Option<bool> {
    let text = result.text()?;
    let lower = text.to_ascii_lowercase();
    if lower.contains("sleep completed") {
        Some(true)
    } else if lower.contains("sleep failed") || lower.contains("sleep cancelled") {
        Some(false)
    } else {
        None
    }
}

fn question_result_state(
    result: Option<&OperationResult<'_>>,
) -> (QuestionState, Option<bool>, Option<Value>) {
    let Some(value) = result.and_then(OperationResult::value) else {
        return (QuestionState::Asked, None, None);
    };
    let accepted = value.get("accepted").and_then(Value::as_bool);
    let answer = value
        .get("answer")
        .or_else(|| value.get("answers"))
        .filter(|answer| !answer.is_null())
        .cloned();
    let state = if answer.is_some() {
        QuestionState::Answered
    } else if accepted == Some(true) {
        QuestionState::Accepted
    } else {
        QuestionState::Asked
    };
    (state, accepted, answer)
}

fn response_process_id(activity: &Activity) -> Option<String> {
    activity
        .records
        .iter()
        .rev()
        .find_map(|record| record.native.get("process_id").and_then(id_string))
}

fn normalize_pending(detail: &mut OperationDetail<'_>) {
    if let OperationDetail::Question(question) = detail {
        let (state, accepted, answer) = question_result_state(question.result.as_ref());
        question.state = state;
        question.accepted = accepted;
        question.answer = answer;
    }
}

pub(crate) fn execution_operations<'a>(
    session: &'a Session,
    activity: &'a Activity,
) -> Vec<ExecutionOperation<'a>> {
    if activity.kind == Kind::Retrieval {
        return Vec::new();
    }
    let Some((call, invocation_evidence)) = call_occurrence(session, activity) else {
        return Vec::new();
    };
    let name = call.get("name").and_then(Value::as_str);
    let exec_input = (name == Some("exec"))
        .then(|| call.get("input").and_then(Value::as_str))
        .flatten();
    let exec_mode = exec_input.is_some();
    let parsed_output = parse_output(session, activity, exec_mode);
    let pending = match exec_input {
        Some(input) => {
            let mut store = prior_store(session, activity);
            parse_js_operations(input, &mut store)
        }
        None => direct_pending(call),
    };
    let mut details: Vec<OperationDetail<'a>> = pending
        .into_iter()
        .map(|pending| pending_to_detail(pending, session, activity, invocation_evidence))
        .collect();

    if exec_mode {
        let mut chunks = parsed_output.chunks.into_iter();
        for detail in &mut details {
            if !details_consume_result(detail) {
                continue;
            }
            let Some(chunk) = chunks.next() else {
                break;
            };
            assign_result_to_detail(detail, chunk);
        }
    } else if !parsed_output.results.is_empty() {
        if let Some(generic) = details.iter_mut().find_map(|detail| match detail {
            OperationDetail::Generic(generic) => Some(generic),
            _ => None,
        }) {
            generic.results.extend(parsed_output.results);
        } else if let Some(detail) = details
            .iter_mut()
            .find(|detail| details_consume_result(detail))
        {
            if let Some(result) = parsed_output.results.into_iter().last() {
                assign_result_to_detail(detail, result);
            }
        }
    }

    // Map recorded native CommandExecution activities onto parsed command
    // operations, preferring explicit yielded process/session identity matches.
    let native_rows = super::hierarchy::execution_command_activities(session, activity);
    let mut used = vec![false; native_rows.len()];
    let command_indices: Vec<usize> = details
        .iter()
        .enumerate()
        .filter_map(|(index, detail)| {
            matches!(detail, OperationDetail::Command(_)).then_some(index)
        })
        .collect();
    for &index in &command_indices {
        let session_id = match &details[index] {
            OperationDetail::Command(command) => command
                .result
                .as_ref()
                .and_then(OperationResult::session_id),
            _ => None,
        };
        let Some(session_id) = session_id else {
            continue;
        };
        if let Some((row_index, (native, _))) =
            native_rows
                .iter()
                .enumerate()
                .find(|(row_index, (native, _))| {
                    !used[*row_index]
                        && response_process_id(native)
                            .is_some_and(|pid| pid == session_id.to_string())
                })
        {
            if let OperationDetail::Command(command) = &mut details[index] {
                command.native = Some(*native);
                if let Some(script) = recorded_command_script(session, native) {
                    command.recorded_script = Some(script.to_owned());
                }
                if let Some(cwd) = recorded_command_cwd(session, native) {
                    if !cwd.is_empty() {
                        command.cwd = Some(cwd.to_owned());
                    }
                }
            }
            used[row_index] = true;
        }
    }
    let mut next_native = 0usize;
    for &index in &command_indices {
        if matches!(&details[index], OperationDetail::Command(command) if command.native.is_some())
        {
            continue;
        }
        while next_native < native_rows.len() && used[next_native] {
            next_native += 1;
        }
        if next_native >= native_rows.len() {
            break;
        }
        let (native, _) = native_rows[next_native];
        if let OperationDetail::Command(command) = &mut details[index] {
            command.native = Some(native);
            if let Some(script) = recorded_command_script(session, native) {
                command.recorded_script = Some(script.to_owned());
            }
            if let Some(cwd) = recorded_command_cwd(session, native) {
                if !cwd.is_empty() {
                    command.cwd = Some(cwd.to_owned());
                }
            }
        }
        used[next_native] = true;
        next_native += 1;
    }
    for (index, (native, parent_evidence)) in native_rows.iter().enumerate() {
        if used[index] {
            continue;
        }
        let script = recorded_command_script(session, native).map(str::to_owned);
        let cwd = recorded_command_cwd(session, native).map(str::to_owned);
        details.push(OperationDetail::Command(CommandOperation {
            session,
            invocation: activity,
            native: Some(native),
            recorded_script: script,
            parsed_script: None,
            cwd,
            arguments: OperationArguments::default(),
            approval: None,
            result: None,
            yielded_session_id: None,
            invocation_evidence: *parent_evidence,
        }));
    }

    for detail in &mut details {
        normalize_pending(detail);
    }

    details
        .into_iter()
        .enumerate()
        .map(|(index, detail)| ExecutionOperation { index, detail })
        .collect()
}

fn direct_wrapper<'a>(
    session: &'a Session,
    activity: &'a Activity,
) -> Option<ExecutionWrapper<'a>> {
    let mut wrapper = None;
    for (content, evidence) in output_content_values(session, activity) {
        let mut parts = Vec::new();
        extract_text_parts(content, &mut parts);
        for (text, _) in parts {
            if let Some(parsed) = parse_wrapper(text, evidence) {
                if wrapper.is_none() {
                    wrapper = Some(parsed);
                }
            }
        }
    }
    wrapper
}

pub(crate) fn execution_wrapper<'a>(
    session: &'a Session,
    activity: &'a Activity,
) -> Option<ExecutionWrapper<'a>> {
    if tool_name(session, activity) == Some("exec") {
        parse_output(session, activity, true).wrapper
    } else {
        direct_wrapper(session, activity)
    }
}

pub(crate) fn execution_status(session: &Session, activity: &Activity) -> Status {
    if activity.kind == Kind::Retrieval {
        return super::semantic::status(activity);
    }
    let operations = execution_operations(session, activity);
    if operations.is_empty() {
        return super::semantic::status(activity);
    }
    let wrapper_status = execution_wrapper(session, activity).and_then(|wrapper| wrapper.status());
    let has_command = operations
        .iter()
        .any(|operation| operation.kind() == OperationKind::Command);
    if has_command {
        let mut running = false;
        let mut failed = false;
        let mut cancelled = false;
        let mut incomplete = false;
        let mut completed = false;
        let mut unknown = false;
        for operation in &operations {
            let Some(command) = operation.command() else {
                continue;
            };
            match command.status() {
                Status::Running => running = true,
                Status::Failed => failed = true,
                Status::Cancelled => cancelled = true,
                Status::Incomplete => incomplete = true,
                Status::Completed => completed = true,
                Status::Unknown => unknown = true,
            }
        }
        if running || wrapper_status == Some(Status::Running) {
            return Status::Running;
        }
        if failed || wrapper_status == Some(Status::Failed) {
            return Status::Failed;
        }
        if cancelled {
            return Status::Cancelled;
        }
        if incomplete {
            return Status::Incomplete;
        }
        if completed && !unknown {
            return Status::Completed;
        }
        return Status::Unknown;
    }
    for operation in &operations {
        match operation.detail() {
            OperationDetail::Question(question) => {
                if question.result().is_some() {
                    return Status::Completed;
                }
                return Status::Running;
            }
            OperationDetail::Sleep(sleep) => {
                if let Some(completed) = sleep.completed() {
                    return if completed {
                        Status::Completed
                    } else {
                        Status::Failed
                    };
                }
                return if sleep.result().is_some() {
                    Status::Completed
                } else {
                    Status::Running
                };
            }
            OperationDetail::Poll(poll) => {
                if let Some(result) = poll.result() {
                    if let Some(text) = result.text() {
                        if let Some(wrapper) = parse_wrapper(text, result.evidence()) {
                            if let Some(status) = wrapper.status() {
                                return status;
                            }
                        }
                    }
                    if let Some(code) = result.exit_code() {
                        return if code == 0 {
                            Status::Completed
                        } else {
                            Status::Failed
                        };
                    }
                    if result.session_id().is_some() {
                        return Status::Running;
                    }
                    return Status::Completed;
                }
                return Status::Running;
            }
            OperationDetail::Write(write) => {
                if write.result().is_some() || wrapper_status == Some(Status::Completed) {
                    return Status::Completed;
                }
                return Status::Running;
            }
            OperationDetail::Generic(_) | OperationDetail::Unsupported(_) => {
                return super::semantic::status(activity);
            }
            OperationDetail::Command(_) | OperationDetail::Approval(_) => (),
        }
    }
    if let Some(status) = wrapper_status {
        if status != Status::Unknown {
            return status;
        }
    }
    super::semantic::status(activity)
}
