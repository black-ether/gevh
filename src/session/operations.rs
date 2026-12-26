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
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

const MAX_LITERAL_DEPTH: usize = 64;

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
///
/// Supported literal fields are exposed through [`Self::value`]. Fields whose
/// values were present but not structurally supported remain in `raw` and are
/// listed by [`Self::unsupported_fields`] so callers can distinguish absence
/// from unsupported evidence.
#[derive(Clone, Debug, Default)]
pub struct OperationArguments {
    raw: Option<String>,
    value: Option<Value>,
    unsupported: BTreeMap<String, String>,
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
    /// Whether a field was present in the recorded arguments at all, either
    /// with a supported literal value or as preserved unsupported evidence.
    pub fn contains(&self, key: &str) -> bool {
        self.field(key).is_some() || self.unsupported.contains_key(key)
    }
    pub fn unsupported_field(&self, key: &str) -> Option<&str> {
        self.unsupported.get(key).map(String::as_str)
    }
    pub fn unsupported_fields(&self) -> impl Iterator<Item = (&str, &str)> {
        self.unsupported
            .iter()
            .map(|(key, raw)| (key.as_str(), raw.as_str()))
    }
    pub fn has_unsupported_fields(&self) -> bool {
        !self.unsupported.is_empty()
    }
}

/// One recorded result or result chunk returned for an operation.
#[derive(Clone, Debug)]
pub struct OperationResult<'a> {
    text: Option<&'a str>,
    raw_value: Option<&'a Value>,
    parsed: Option<Value>,
    evidence: Evidence,
    line: Option<usize>,
}

impl<'a> OperationResult<'a> {
    /// Record line of the occurrence that delivered this result, when recorded.
    /// Playback reveal gating uses this source line without re-projecting.
    pub fn source_line(&self) -> Option<usize> {
        self.line
    }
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
}

/// Tool wrapper completion/timing, kept separate from subprocess completion.
#[derive(Clone, Debug)]
pub struct ExecutionWrapper<'a> {
    status: Option<Status>,
    duration: Option<Duration>,
    text: Option<&'a str>,
    evidence: Evidence,
    line: Option<usize>,
}

impl<'a> ExecutionWrapper<'a> {
    /// Record line of the occurrence that delivered this wrapper, when recorded.
    pub fn source_line(&self) -> Option<usize> {
        self.line
    }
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
    parsed_from_script: bool,
    recovered_native: bool,
    native: Option<&'a Activity>,
    recorded_script: Option<String>,
    parsed_script: Option<String>,
    cwd: Option<String>,
    arguments: OperationArguments,
    approval: Option<ApprovalOperation>,
    result: Option<OperationResult<'a>>,
    yielded_session_id: Option<u64>,
    invocation_evidence: Evidence,
    projected_lifecycle: Option<CommandLifecycleState>,
    projected_status: Option<Status>,
    projected_exit_code: Option<i64>,
}

impl<'a> CommandOperation<'a> {
    pub fn invocation(&self) -> ActivityResource<'a> {
        ActivityResource::from_ref(self.session, self.invocation)
    }
    pub fn native(&self) -> Option<ActivityResource<'a>> {
        self.native
            .map(|activity| ActivityResource::from_ref(self.session, activity))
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
    /// Whether this command was recovered from an invocation-level native
    /// command record without a parsed expression owning it.
    pub fn is_recovered_native(&self) -> bool {
        self.recovered_native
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
    /// Actual yielded-session evidence from this command's result. Native
    /// process IDs are not promoted into yielded-session evidence.
    pub fn yielded_session_id(&self) -> Option<u64> {
        self.yielded_session_id
    }
    pub fn has_execution_evidence(&self) -> bool {
        self.native.is_some()
            || self.result.is_some()
            || !self.parsed_from_script
            || self
                .command_lifecycle()
                .is_some_and(|state| !matches!(state, CommandLifecycleState::Absent))
    }
    pub fn is_parsed_only(&self) -> bool {
        !self.has_execution_evidence()
    }
    fn command_lifecycle(&self) -> Option<CommandLifecycleState> {
        match &self.projected_lifecycle {
            Some(CommandLifecycleState::Absent) | None => None,
            Some(state) => Some(state.clone()),
        }
    }
    pub fn process_id(&self) -> Option<String> {
        self.native_process_id()
            .or_else(|| self.yielded_session_id.map(|id| id.to_string()))
    }
    pub fn status(&self) -> Status {
        self.projected_status.unwrap_or(Status::Unknown)
    }
    pub fn exit_code(&self) -> Option<i64> {
        if self.projected_status.is_some() {
            return self.projected_exit_code;
        }
        self.native_exit_code()
            .or_else(|| self.result.as_ref().and_then(OperationResult::exit_code))
    }
    pub fn native_exit_code(&self) -> Option<i64> {
        self.native
            .and_then(|activity| native_value(activity, "exit_code"))
            .and_then(Value::as_i64)
    }
    pub fn duration(&self) -> Option<(Duration, DurationSource)> {
        if let Some(native) = self.native {
            let activity = ActivityResource::from_ref(self.session, native);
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
        ActivityResource::from_ref(self.session, native).duration()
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
    parsed_from_script: bool,
    kind: PollKind,
    session_id: Option<u64>,
    cell_id: Option<String>,
    chars: Option<String>,
    terminate: Option<bool>,
    arguments: OperationArguments,
    result: Option<OperationResult<'a>>,
    invocation_evidence: Evidence,
    projected_link: Option<PollLinkState>,
    projected_status: Option<Status>,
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
    fn poll_link(&self) -> PollLinkState {
        self.projected_link
            .clone()
            .unwrap_or(PollLinkState::Unresolved)
    }
    pub fn referenced_command(&self) -> Option<ActivityResource<'a>> {
        let PollLinkState::Resolved(link) = self.poll_link() else {
            return None;
        };
        if let Some(index) = link.native_index {
            return self
                .session
                .activities
                .get(index)
                .map(|_| ActivityResource::at(self.session, index));
        }
        let id = link.native_id?;
        self.session
            .resolve(&id)
            .map(|activity| ActivityResource::from_ref(self.session, activity))
    }
    /// The invocation that originated the command this poll references.
    pub fn referenced_execution(&self) -> Option<ActivityResource<'a>> {
        let PollLinkState::Resolved(link) = self.poll_link() else {
            return None;
        };
        if let Some(index) = link.invocation_index {
            return self
                .session
                .activities
                .get(index)
                .map(|_| ActivityResource::at(self.session, index));
        }
        self.session
            .resolve(&link.invocation_id)
            .map(|activity| ActivityResource::from_ref(self.session, activity))
    }
    pub fn referenced_execution_id(&self) -> Option<String> {
        let PollLinkState::Resolved(link) = self.poll_link() else {
            return None;
        };
        if let Some(index) = link.invocation_index {
            return self
                .session
                .activities
                .get(index)
                .map(|activity| activity.id.clone());
        }
        Some(link.invocation_id)
    }
    pub fn originating_execution(&self) -> Option<ActivityResource<'a>> {
        self.referenced_execution()
    }
    pub fn referenced_process_id(&self) -> Option<String> {
        match self.poll_link() {
            PollLinkState::Resolved(link) => link
                .process_id
                .or_else(|| self.referenced_command_process_id())
                .or_else(|| self.session_id.map(|id| id.to_string())),
            _ => self
                .referenced_command_process_id()
                .or_else(|| self.session_id.map(|id| id.to_string())),
        }
    }
    fn referenced_command_process_id(&self) -> Option<String> {
        self.referenced_command().and_then(|command| {
            command
                .activity
                .records
                .iter()
                .rev()
                .find_map(|r| r.native.get("process_id").and_then(id_string))
        })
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
    pub fn reference_ambiguous(&self) -> bool {
        matches!(self.poll_link(), PollLinkState::Ambiguous)
    }
    pub fn has_execution_evidence(&self) -> bool {
        self.result.is_some() || !self.parsed_from_script
    }
    pub fn status(&self) -> Status {
        self.projected_status
            .unwrap_or_else(|| poll_status(self, self.parsed_from_script))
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
        ActivityResource::from_ref(self.session, self.invocation)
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

/// Evidence-based operation identity. Native-backed commands use their native
/// activity identity; parsed operations without one remain explicitly
/// invocation-indexed rather than inventing a native source identity.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum OperationIdentity<'a> {
    NativeActivity {
        activity_id: &'a str,
    },
    InvocationOperation {
        invocation_id: &'a str,
        index: usize,
    },
}

/// One ordered operation within an execution.
#[derive(Clone)]
pub struct ExecutionOperation<'a> {
    index: usize,
    invocation_id: &'a str,
    source_line: Option<usize>,
    parsed_from_script: bool,
    detail: OperationDetail<'a>,
}

impl<'a> ExecutionOperation<'a> {
    pub fn index(&self) -> usize {
        self.index
    }
    pub fn detail(&self) -> &OperationDetail<'a> {
        &self.detail
    }
    pub fn invocation_id(&self) -> &'a str {
        self.invocation_id
    }
    pub fn source_line(&self) -> Option<usize> {
        self.source_line
    }
    pub fn native_activity_id(&self) -> Option<&'a str> {
        match &self.detail {
            OperationDetail::Command(command) => command.native.map(|native| native.id.as_str()),
            _ => None,
        }
    }
    pub fn identity(&self) -> OperationIdentity<'a> {
        if let Some(activity_id) = self.native_activity_id() {
            return OperationIdentity::NativeActivity { activity_id };
        }
        OperationIdentity::InvocationOperation {
            invocation_id: self.invocation_id,
            index: self.index,
        }
    }
    pub fn has_execution_evidence(&self) -> bool {
        match &self.detail {
            OperationDetail::Command(command) => command.has_execution_evidence(),
            OperationDetail::Poll(poll) => poll.has_execution_evidence(),
            OperationDetail::Question(question) => {
                question.result.is_some() || !self.parsed_from_script
            }
            OperationDetail::Sleep(sleep) => sleep.result.is_some() || !self.parsed_from_script,
            OperationDetail::Write(write) => write.result.is_some() || !self.parsed_from_script,
            OperationDetail::Generic(generic) => {
                !generic.results.is_empty() || !self.parsed_from_script
            }
            OperationDetail::Approval(_) | OperationDetail::Unsupported(_) => false,
        }
    }
    pub fn is_parsed_only(&self) -> bool {
        !self.has_execution_evidence()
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

#[derive(Clone, Debug)]
struct LifecycleCompletion {
    exit_code: Option<i64>,
    status: Option<Status>,
}

#[derive(Clone, Debug)]
enum CommandLifecycleState {
    Absent,
    Running,
    Completed(LifecycleCompletion),
}

#[derive(Clone, Debug)]
struct PollReference {
    invocation_id: String,
    invocation_index: Option<usize>,
    native_id: Option<String>,
    native_index: Option<usize>,
    process_id: Option<String>,
}

#[derive(Clone, Debug)]
enum PollLinkState {
    Resolved(PollReference),
    Ambiguous,
    Unresolved,
}

fn running_cell_ids(text: &str) -> Vec<String> {
    const MARKER: &str = "Script running with cell ID ";
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(index) = rest.find(MARKER) {
        rest = &rest[index + MARKER.len()..];
        let end = rest
            .find(|ch: char| ch.is_whitespace())
            .unwrap_or(rest.len());
        if end > 0 {
            found.push(rest[..end].to_owned());
        }
        rest = &rest[end..];
    }
    found
}

fn invocation_cell_ids(session: &Session, activity: &Activity) -> BTreeMap<String, ()> {
    let mut cells = BTreeMap::new();
    for (content, _) in output_content_values(session, activity) {
        let mut parts = Vec::new();
        extract_text_parts(content, &mut parts);
        for (text, _) in parts {
            for cell in running_cell_ids(text) {
                cells.insert(cell, ());
            }
        }
    }
    cells
}

fn native_terminal_completion(native: &Activity) -> Option<LifecycleCompletion> {
    let exit_code = native_value(native, "exit_code").and_then(Value::as_i64);
    let status = match super::semantic::status(native) {
        status @ (Status::Completed | Status::Failed | Status::Cancelled | Status::Incomplete) => {
            Some(status)
        }
        _ => exit_code.map(exit_status),
    };
    if status.is_none() && exit_code.is_none() {
        return None;
    }
    Some(LifecycleCompletion { exit_code, status })
}

fn exit_status(code: i64) -> Status {
    if code == 0 {
        Status::Completed
    } else {
        Status::Failed
    }
}

fn completion_status(completion: &LifecycleCompletion) -> Status {
    completion.status.unwrap_or_else(|| {
        completion
            .exit_code
            .map(exit_status)
            .unwrap_or(Status::Unknown)
    })
}

fn poll_status(poll: &PollOperation<'_>, parsed_from_script: bool) -> Status {
    if let Some(result) = poll.result.as_ref() {
        if let Some(text) = result.text() {
            if let Some(wrapper) = parse_wrapper(text, result.evidence()) {
                if let Some(status) = wrapper.status() {
                    return status;
                }
            }
        }
        if let Some(code) = result.exit_code() {
            return exit_status(code);
        }
        if result.session_id().is_some() {
            return Status::Running;
        }
        return Status::Completed;
    }
    if parsed_from_script {
        Status::Unknown
    } else {
        Status::Running
    }
}

fn recorded_command_script<'a>(session: &'a Session, activity: &'a Activity) -> Option<&'a str> {
    activity.details.iter().rev().find_map(|occurrence| {
        let value = session.content_value(occurrence.content_id.as_deref()?)?;
        super::semantic::command_script(value)
    })
}

fn recorded_command_cwd<'a>(session: &'a Session, activity: &'a Activity) -> Option<&'a str> {
    activity.details.iter().rev().find_map(|occurrence| {
        let value = session.content_value(occurrence.content_id.as_deref()?)?;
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
            let value = session.content_value(occurrence.content_id.as_deref()?)?;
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
        line: None,
    })
}

#[derive(Clone, Debug, PartialEq)]
enum HelperValue {
    Fixed(Value),
    Param(String),
}

#[derive(Clone, Debug)]
enum HelperArgument {
    Property(String, HelperValue),
    Spread(String),
}

#[derive(Clone, Debug)]
struct CommandHelper {
    params: Vec<String>,
    arguments: Vec<HelperArgument>,
}

#[derive(Clone, Debug)]
enum HelperKind {
    /// Built-in command helper before any `store` redefinition.
    DefaultCommand,
    /// Built-in write helper before any `store` redefinition.
    DefaultWrite,
    Command(CommandHelper),
    Unsupported,
}

#[derive(Clone)]
struct Store {
    values: BTreeMap<String, String>,
    helpers: BTreeMap<String, HelperKind>,
}

impl Store {
    fn new() -> Self {
        let mut helpers = BTreeMap::new();
        helpers.insert(String::new(), HelperKind::DefaultCommand);
        helpers.insert("write".into(), HelperKind::DefaultWrite);
        Self {
            values: BTreeMap::new(),
            helpers,
        }
    }
    fn helper(&self, key: &str) -> HelperKind {
        self.helpers
            .get(key)
            .cloned()
            .unwrap_or(HelperKind::Unsupported)
    }
    fn redefine(&mut self, key: &str, helper: Option<HelperKind>, value: Option<String>) {
        self.helpers.remove(key);
        self.values.remove(key);
        match (helper, value) {
            (Some(helper), None) => {
                self.helpers.insert(key.to_owned(), helper);
            }
            (None, Some(value)) => {
                self.values.insert(key.to_owned(), value);
            }
            _ => (),
        }
    }
    fn invalidate_all(&mut self) {
        // A store whose key cannot be determined may have redefined any entry.
        self.helpers.clear();
        self.values.clear();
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
            b'\n' | b'\r' if quote != '`' => return None,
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

struct ParsedObject {
    map: Map<String, Value>,
    unsupported: BTreeMap<String, String>,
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

fn parse_js_value(
    input: &str,
    start: usize,
    store: &Store,
    depth: usize,
) -> Option<(JsValue, usize)> {
    let pos = skip_trivia(input, start);
    let bytes = input.as_bytes();
    let byte = *bytes.get(pos)?;
    if matches!(byte, b'\'' | b'"' | b'`') {
        let (value, end, _) = parse_string_or_template(input, pos, store)?;
        return Some((JsValue::Supported(Value::String(value)), end));
    }
    if depth >= MAX_LITERAL_DEPTH && matches!(byte, b'{' | b'[') {
        let end = scan_balanced(input, pos)?;
        return Some((JsValue::Unsupported, end));
    }
    if byte == b'{' {
        let (object, end) = parse_js_object(input, pos, store, depth + 1)?;
        if !object.unsupported.is_empty() {
            return Some((JsValue::Unsupported, end));
        }
        return Some((JsValue::Supported(Value::Object(object.map)), end));
    }
    if byte == b'[' {
        let end = scan_balanced(input, pos)?;
        let inner = &input[pos + 1..end - 1];
        let mut items = Vec::new();
        let mut cursor = skip_trivia(inner, 0);
        while cursor < inner.len() {
            let (value, next) = parse_js_value(inner, cursor, store, depth + 1)?;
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
    if end == pos {
        return None;
    }
    Some((JsValue::Unsupported, end))
}

fn parse_js_object(
    input: &str,
    start: usize,
    store: &Store,
    depth: usize,
) -> Option<(ParsedObject, usize)> {
    if depth > MAX_LITERAL_DEPTH {
        return None;
    }
    let end = scan_balanced(input, start)?;
    let inner = &input[start + 1..end - 1];
    let mut map = Map::new();
    let mut unsupported = BTreeMap::new();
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
        let value_start = skip_trivia(inner, pos + 1);
        let (value, next) = parse_js_value(inner, value_start, store, depth)?;
        match value {
            JsValue::Supported(value) => {
                map.insert(key, value);
            }
            JsValue::Unsupported => {
                unsupported.insert(key, inner[value_start..next].trim().to_owned());
            }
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
    Some((ParsedObject { map, unsupported }, end))
}

fn arguments_from_object(object: ParsedObject, raw: &str) -> OperationArguments {
    OperationArguments {
        raw: Some(raw.to_owned()),
        value: Some(Value::Object(object.map)),
        unsupported: object.unsupported,
    }
}

fn parse_literal_arguments(input: &str, start: usize, store: &Store) -> OperationArguments {
    let start = skip_trivia(input, start);
    let raw = input[start..].trim();
    let mut arguments = OperationArguments {
        raw: (!raw.is_empty()).then(|| raw.to_owned()),
        value: None,
        unsupported: BTreeMap::new(),
    };
    if start >= input.len() {
        return arguments;
    }
    if input.as_bytes().get(start) == Some(&b'{') {
        if let Some((object, end)) = parse_js_object(input, start, store, 0) {
            if input[end..].trim().is_empty() {
                arguments.value = Some(Value::Object(object.map));
                arguments.unsupported = object.unsupported;
            }
        }
        return arguments;
    }
    if let Some((JsValue::Supported(value), end)) = parse_js_value(input, start, store, 0) {
        if input[end..].trim().is_empty() {
            arguments.value = Some(value);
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

enum HelperDefinition {
    NotFunction,
    Helper(HelperKind),
}

fn parse_simple_params(inner: &str) -> Option<Vec<String>> {
    let inner = inner.trim();
    if inner.is_empty() {
        return Some(Vec::new());
    }
    let mut params = Vec::new();
    let mut saw_trailing_comma = false;
    for part in inner.split(',') {
        let part = part.trim();
        if part.is_empty() {
            saw_trailing_comma = true;
            continue;
        }
        if saw_trailing_comma
            || !part.as_bytes().iter().all(|byte| is_ident_byte(*byte))
            || part
                .as_bytes()
                .first()
                .is_some_and(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        if params.iter().any(|existing| existing == part) {
            return None;
        }
        params.push(part.to_owned());
    }
    Some(params)
}

enum FunctionHeader {
    NotFunction,
    Unsupported,
    Parsed {
        params: Vec<String>,
        body_start: usize,
    },
}

fn parse_function_header(value: &str) -> FunctionHeader {
    let bytes = value.as_bytes();
    let mut pos = skip_trivia(value, 0);
    let mut had_async = false;
    if keyword_at(value, pos, "async") {
        had_async = true;
        pos = skip_trivia(value, pos + "async".len());
    }
    if keyword_at(value, pos, "function") {
        pos = skip_trivia(value, pos + "function".len());
        let name_start = pos;
        while pos < bytes.len() && is_ident_byte(bytes[pos]) {
            pos += 1;
        }
        if pos == name_start && bytes.get(pos) != Some(&b'(') {
            return FunctionHeader::NotFunction;
        }
        pos = skip_trivia(value, pos);
        if bytes.get(pos) != Some(&b'(') {
            return FunctionHeader::Unsupported;
        }
    } else if bytes.get(pos) == Some(&b'(') {
        // A plain parenthesized expression is only a function when followed by `=>`.
    } else if pos < bytes.len() && is_ident_byte(bytes[pos]) && !bytes[pos].is_ascii_digit() {
        let start = pos;
        while pos < bytes.len() && is_ident_byte(bytes[pos]) {
            pos += 1;
        }
        let param = &value[start..pos];
        let after = skip_trivia(value, pos);
        if !value[after..].starts_with("=>") {
            return FunctionHeader::NotFunction;
        }
        let body_start = skip_trivia(value, after + 2);
        return FunctionHeader::Parsed {
            params: vec![param.to_owned()],
            body_start,
        };
    } else {
        return FunctionHeader::NotFunction;
    }
    let Some(close) = scan_balanced(value, pos) else {
        return if had_async {
            FunctionHeader::Unsupported
        } else {
            FunctionHeader::NotFunction
        };
    };
    let Some(params) = parse_simple_params(&value[pos + 1..close - 1]) else {
        return FunctionHeader::Unsupported;
    };
    let after = skip_trivia(value, close);
    if !value[after..].starts_with("=>") {
        return if had_async {
            FunctionHeader::Unsupported
        } else {
            FunctionHeader::NotFunction
        };
    }
    FunctionHeader::Parsed {
        params,
        body_start: skip_trivia(value, after + 2),
    }
}

fn parse_template_value_exact(raw: &str, params: &[String]) -> Option<HelperValue> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let bytes = raw.as_bytes();
    if matches!(bytes[0], b'\'' | b'"' | b'`') {
        let (inner, end, quote) = scan_quoted(raw, 0)?;
        if skip_trivia(raw, end) != raw.len() {
            return None;
        }
        if quote == '`' && inner.contains("${") {
            let inner = inner.trim();
            let rest = inner.strip_prefix("${")?.strip_suffix('}')?.trim();
            if rest.is_empty()
                || !rest.as_bytes().iter().all(|byte| is_ident_byte(*byte))
                || !params.iter().any(|param| param == rest)
            {
                return None;
            }
            return Some(HelperValue::Param(rest.to_owned()));
        }
        let value = decode_js_string(inner)?.into_owned();
        return Some(HelperValue::Fixed(Value::String(value)));
    }
    if bytes[0].is_ascii_alphabetic() || matches!(bytes[0], b'_' | b'$') {
        if bytes.iter().all(|byte| is_ident_byte(*byte)) {
            let name = raw;
            return match name {
                "true" => Some(HelperValue::Fixed(Value::Bool(true))),
                "false" => Some(HelperValue::Fixed(Value::Bool(false))),
                "null" => Some(HelperValue::Fixed(Value::Null)),
                _ if params.iter().any(|param| param == name) => {
                    Some(HelperValue::Param(name.to_owned()))
                }
                _ => None,
            };
        }
        return None;
    }
    if matches!(bytes[0], b'-' | b'+' | b'0'..=b'9') {
        let (value, end) = parse_number(raw, 0)?;
        return (skip_trivia(raw, end) == raw.len()).then_some(HelperValue::Fixed(value));
    }
    if matches!(bytes[0], b'[' | b'{') {
        let empty_store = Store::new();
        let (value, end) = parse_js_value(raw, 0, &empty_store, 0)?;
        return match value {
            JsValue::Supported(value) if skip_trivia(raw, end) == raw.len() => {
                Some(HelperValue::Fixed(value))
            }
            _ => None,
        };
    }
    None
}

fn parse_helper_command_arguments(inner: &str, params: &[String]) -> Option<Vec<HelperArgument>> {
    let trimmed = inner.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed.starts_with('{') {
        let value = parse_template_value_exact(trimmed, params)?;
        if matches!(
            value,
            HelperValue::Fixed(Value::String(_)) | HelperValue::Param(_)
        ) {
            return Some(vec![HelperArgument::Property("cmd".to_owned(), value)]);
        }
        return None;
    }
    let end = scan_balanced(trimmed, 0)?;
    if skip_trivia(trimmed, end) != trimmed.len() {
        return None;
    }
    let inner = &trimmed[1..end - 1];
    let bytes = inner.as_bytes();
    let mut properties: Vec<HelperArgument> = Vec::new();
    let mut pos = skip_trivia(inner, 0);
    while pos < inner.len() {
        if inner[pos..].starts_with("...") {
            let name_start = skip_trivia(inner, pos + 3);
            let mut name_end = name_start;
            while name_end < bytes.len() && is_ident_byte(bytes[name_end]) {
                name_end += 1;
            }
            let name = &inner[name_start..name_end];
            if name.is_empty() || !params.iter().any(|param| param == name) {
                return None;
            }
            properties.push(HelperArgument::Spread(name.to_owned()));
            pos = skip_trivia(inner, name_end);
        } else {
            let key = if matches!(bytes[pos], b'\'' | b'"' | b'`') {
                let (inner_key, next, quote) = scan_quoted(inner, pos)?;
                if quote == '`' && inner_key.contains("${") {
                    return None;
                }
                let key = decode_js_string(inner_key)?.into_owned();
                pos = skip_trivia(inner, next);
                key
            } else {
                let start = pos;
                while pos < bytes.len() && is_ident_byte(bytes[pos]) {
                    pos += 1;
                }
                if pos == start || bytes[start].is_ascii_digit() {
                    return None;
                }
                let key = inner[start..pos].to_owned();
                pos = skip_trivia(inner, pos);
                key
            };
            let value = if bytes.get(pos) == Some(&b':') {
                let value_start = skip_trivia(inner, pos + 1);
                let value_end = skip_unsupported_expression(inner, value_start, b",}");
                if value_end <= value_start {
                    return None;
                }
                let value = parse_template_value_exact(&inner[value_start..value_end], params)?;
                pos = skip_trivia(inner, value_end);
                value
            } else if pos >= inner.len() || bytes.get(pos) == Some(&b',') {
                if !params.iter().any(|param| param == &key) {
                    return None;
                }
                HelperValue::Param(key.clone())
            } else {
                return None;
            };
            if properties.iter().any(
                |entry| matches!(entry, HelperArgument::Property(existing, _) if existing == &key),
            ) {
                return None;
            }
            properties.push(HelperArgument::Property(key, value));
        }
        if pos >= inner.len() {
            break;
        }
        if bytes.get(pos) != Some(&b',') {
            return None;
        }
        pos = skip_trivia(inner, pos + 1);
        if pos >= inner.len() {
            break;
        }
    }
    Some(properties)
}

fn parse_helper_body_expression(body: &str) -> Option<&str> {
    let body = body.trim();
    let expression = if body.starts_with('{') {
        let end = scan_balanced(body, 0)?;
        if skip_trivia(body, end) != body.len() {
            return None;
        }
        let inner = body[1..end - 1].trim();
        let rest = inner.strip_prefix("return")?;
        if rest
            .as_bytes()
            .first()
            .is_some_and(|byte| is_ident_byte(*byte))
        {
            return None;
        }
        rest.trim()
    } else {
        body
    };
    let expression = expression.trim();
    let expression = expression.strip_suffix(';').unwrap_or(expression).trim();
    (!expression.is_empty()).then_some(expression)
}

fn classify_helper_definition(value: &str) -> HelperDefinition {
    let trimmed = value.trim();
    let (params, body_start) = match parse_function_header(trimmed) {
        FunctionHeader::NotFunction => return HelperDefinition::NotFunction,
        FunctionHeader::Unsupported => return HelperDefinition::Helper(HelperKind::Unsupported),
        FunctionHeader::Parsed { params, body_start } => (params, body_start),
    };
    let Some(expression) = parse_helper_body_expression(&trimmed[body_start..]) else {
        return HelperDefinition::Helper(HelperKind::Unsupported);
    };
    let bytes = expression.as_bytes();
    let mut pos = skip_trivia(expression, 0);
    if keyword_at(expression, pos, "await") {
        pos = skip_trivia(expression, pos + "await".len());
    }
    if !keyword_at(expression, pos, "tools") {
        return HelperDefinition::Helper(HelperKind::Unsupported);
    }
    pos = skip_trivia(expression, pos + "tools".len());
    if bytes.get(pos) != Some(&b'.') {
        return HelperDefinition::Helper(HelperKind::Unsupported);
    }
    pos = skip_trivia(expression, pos + 1);
    let tool_start = pos;
    while pos < bytes.len() && is_ident_byte(bytes[pos]) {
        pos += 1;
    }
    if pos == tool_start {
        return HelperDefinition::Helper(HelperKind::Unsupported);
    }
    let tool = &expression[tool_start..pos];
    pos = skip_trivia(expression, pos);
    if bytes.get(pos) != Some(&b'(') {
        return HelperDefinition::Helper(HelperKind::Unsupported);
    }
    let Some(close) = scan_balanced(expression, pos) else {
        return HelperDefinition::Helper(HelperKind::Unsupported);
    };
    if skip_trivia(expression, close) != expression.len() {
        return HelperDefinition::Helper(HelperKind::Unsupported);
    }
    match tool {
        "exec_command" => {
            let Some(arguments) =
                parse_helper_command_arguments(&expression[pos + 1..close - 1], &params)
            else {
                return HelperDefinition::Helper(HelperKind::Unsupported);
            };
            let Some(command) = arguments.iter().find_map(|entry| match entry {
                HelperArgument::Property(key, value) if key == "cmd" => Some(value),
                _ => None,
            }) else {
                return HelperDefinition::Helper(HelperKind::Unsupported);
            };
            let valid_command = match command {
                HelperValue::Fixed(Value::String(_)) => true,
                HelperValue::Param(name) => params.iter().any(|param| param == name),
                _ => false,
            };
            if !valid_command {
                return HelperDefinition::Helper(HelperKind::Unsupported);
            }
            HelperDefinition::Helper(HelperKind::Command(CommandHelper { params, arguments }))
        }
        _ => HelperDefinition::Helper(HelperKind::Unsupported),
    }
}

fn parse_store_call<'a>(
    input: &'a str,
    store_start: usize,
    store: &mut Store,
    apply_effects: bool,
) -> (Vec<PendingOp<'a>>, usize) {
    let bytes = input.as_bytes();
    let mut pos = skip_trivia(input, store_start + "store".len());
    if bytes.get(pos) != Some(&b'(') {
        store.invalidate_all();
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
        store.invalidate_all();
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
        store.invalidate_all();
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
        store.redefine(&key, None, None);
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
        parse_js_value(input, value_start, store, 0)
    } else {
        None
    };
    let supported = parsed.and_then(|(value, end)| {
        let end = skip_trivia(input, end);
        (end == inner_end).then_some(value)
    });
    if !apply_effects {
        store.redefine(&key, None, None);
        return (
            vec![PendingOp::Unsupported {
                raw: &input[store_start..close],
                reason: "store effect was not established",
            }],
            close,
        );
    }
    match supported {
        Some(JsValue::Supported(Value::String(value))) => {
            match classify_helper_definition(&value) {
                HelperDefinition::NotFunction => {
                    store.redefine(&key, None, Some(value));
                }
                HelperDefinition::Helper(helper) => {
                    store.redefine(&key, Some(helper), None);
                }
            }
            (Vec::new(), close)
        }
        _ => {
            store.redefine(&key, None, None);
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

fn parse_call_argument_values(
    input: &str,
    start: usize,
    end: usize,
    store: &Store,
) -> Option<Vec<Value>> {
    let inner = &input[start..end];
    let mut values = Vec::new();
    let mut pos = skip_trivia(inner, 0);
    if pos >= inner.len() {
        return Some(values);
    }
    loop {
        let (value, next) = parse_js_value(inner, pos, store, 0)?;
        let next = skip_trivia(inner, next);
        match value {
            JsValue::Supported(value) => values.push(value),
            JsValue::Unsupported => return None,
        }
        if next >= inner.len() {
            break;
        }
        if inner.as_bytes().get(next) != Some(&b',') {
            return None;
        }
        pos = skip_trivia(inner, next + 1);
        if pos >= inner.len() {
            break;
        }
    }
    Some(values)
}

fn resolve_command_helper(
    helper: &CommandHelper,
    args: &[Value],
    raw: &str,
) -> Option<(String, OperationArguments)> {
    let mut map = Map::new();
    for entry in &helper.arguments {
        match entry {
            HelperArgument::Property(key, template) => {
                let value = match template {
                    HelperValue::Fixed(value) => value.clone(),
                    HelperValue::Param(name) => {
                        let index = helper.params.iter().position(|param| param == name)?;
                        args.get(index)?.clone()
                    }
                };
                map.insert(key.clone(), value);
            }
            HelperArgument::Spread(name) => {
                let index = helper.params.iter().position(|param| param == name)?;
                if let Some(value) = args.get(index) {
                    let object = value.as_object()?;
                    for (key, value) in object {
                        map.insert(key.clone(), value.clone());
                    }
                }
            }
        }
    }
    let script = match map.get("cmd")? {
        Value::String(script) => script.clone(),
        _ => return None,
    };
    let arguments = OperationArguments {
        raw: (!raw.trim().is_empty()).then(|| raw.trim().to_owned()),
        value: Some(Value::Object(map)),
        unsupported: BTreeMap::new(),
    };
    Some((script, arguments))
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
        HelperKind::DefaultWrite => {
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
                unsupported: BTreeMap::new(),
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
        HelperKind::DefaultCommand => {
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
        HelperKind::Command(helper) => {
            let Some(args) = parse_call_argument_values(input, inner_start, inner_end, store)
            else {
                return (
                    vec![PendingOp::Unsupported {
                        raw,
                        reason: "unsupported helper arguments",
                    }],
                    close,
                );
            };
            let caller_raw = input[inner_start..inner_end].trim();
            let Some((script, arguments)) = resolve_command_helper(&helper, &args, caller_raw)
            else {
                return (
                    vec![PendingOp::Unsupported {
                        raw,
                        reason: "helper command is not a supported literal",
                    }],
                    close,
                );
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
            let Some((object, obj_end)) = parse_js_object(inner, args_start, store, 0) else {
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
            let Some(Value::String(script)) = object.map.get("cmd").cloned() else {
                return (
                    vec![PendingOp::Unsupported {
                        raw: raw_call,
                        reason: "exec_command cmd is not a supported literal",
                    }],
                    close,
                );
            };
            let raw_args = &inner[args_start..obj_end];
            let arguments = arguments_from_object(object, raw_args);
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
            let Some((object, obj_end)) = parse_js_object(inner, args_start, store, 0) else {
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
            let arguments = arguments_from_object(object, raw_args);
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
                let Some((object, obj_end)) = parse_js_object(inner, args_start, store, 0) else {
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
                arguments_from_object(object, &inner[args_start..obj_end])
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
                let Some((object, obj_end)) = parse_js_object(inner, args_start, store, 0) else {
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
                arguments_from_object(object, &inner[args_start..obj_end])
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
                let Some((object, obj_end)) = parse_js_object(inner, args_start, store, 0) else {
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
                arguments_from_object(object, &inner[args_start..obj_end])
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Emission {
    None,
    Supported,
    Unsupported,
}

struct ParsedOp<'a> {
    pending: PendingOp<'a>,
    emission: Emission,
}

fn pending_consumes_result(pending: &PendingOp<'_>) -> bool {
    matches!(
        pending,
        PendingOp::Command { .. }
            | PendingOp::Poll { .. }
            | PendingOp::Question { .. }
            | PendingOp::Sleep { .. }
            | PendingOp::Write { .. }
            | PendingOp::Generic { .. }
    )
}

fn leading_keyword(input: &str, start: usize) -> &str {
    let bytes = input.as_bytes();
    let mut pos = start;
    while pos < bytes.len() && is_ident_byte(bytes[pos]) {
        pos += 1;
    }
    &input[start..pos]
}

fn unsupported_controls_flow(raw: &str) -> bool {
    let trimmed = raw.trim_start();
    matches!(
        leading_keyword(trimmed, 0),
        "if" | "for"
            | "while"
            | "do"
            | "switch"
            | "try"
            | "with"
            | "function"
            | "class"
            | "return"
            | "throw"
            | "break"
            | "continue"
    )
}

fn provably_non_emitting_statement(raw: &str, store: &Store) -> bool {
    let trimmed = raw.trim().trim_end_matches(';').trim_end();
    let mut rest = trimmed;
    let mut saw_declaration = false;
    for keyword in ["const", "let", "var"] {
        if keyword_at(rest, 0, keyword) {
            rest = &rest[skip_trivia(rest, keyword.len())..];
            saw_declaration = true;
            break;
        }
    }
    if !saw_declaration {
        return false;
    }
    let bytes = rest.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() && is_ident_byte(bytes[pos]) {
        pos += 1;
    }
    if pos == 0 {
        return false;
    }
    pos = skip_trivia(rest, pos);
    if bytes.get(pos) != Some(&b'=') {
        return false;
    }
    let value_start = skip_trivia(rest, pos + 1);
    let Some((value, end)) = parse_js_value(rest, value_start, store, 0) else {
        return false;
    };
    matches!(value, JsValue::Supported(_)) && skip_trivia(rest, end) == rest.len()
}

fn contains_text_output_call(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    let mut pos = 0usize;
    let mut prev_non_ws = None;
    while pos < bytes.len() {
        let byte = bytes[pos];
        if matches!(byte, b'\'' | b'"' | b'`') {
            let Some((_, end, _)) = scan_quoted(raw, pos) else {
                return true;
            };
            prev_non_ws = Some(b'`');
            pos = end;
            continue;
        }
        if byte == b'/' && bytes.get(pos + 1) == Some(&b'/') {
            pos = raw[pos..]
                .find('\n')
                .map_or(raw.len(), |offset| pos + offset + 1);
            continue;
        }
        if byte == b'/' && bytes.get(pos + 1) == Some(&b'*') {
            pos = raw[pos + 2..]
                .find("*/")
                .map_or(raw.len(), |offset| pos + 2 + offset + 2);
            continue;
        }
        if byte.is_ascii_alphabetic() || matches!(byte, b'_' | b'$') {
            let start = pos;
            while pos < bytes.len() && is_ident_byte(bytes[pos]) {
                pos += 1;
            }
            if &raw[start..pos] == "text" && prev_non_ws != Some(b'.') {
                let open = skip_trivia(raw, pos);
                if bytes.get(open) == Some(&b'(') {
                    return true;
                }
            }
            prev_non_ws = Some(b'a');
            continue;
        }
        if !byte.is_ascii_whitespace() {
            prev_non_ws = Some(byte);
        }
        pos += 1;
    }
    false
}

fn starts_recognizable_statement(input: &str, start: usize) -> bool {
    let mut pos = skip_trivia(input, start);
    if keyword_at(input, pos, "await") {
        pos = skip_trivia(input, pos + "await".len());
    }
    keyword_at(input, pos, "text")
        || keyword_at(input, pos, "store")
        || keyword_at(input, pos, "eval")
        || keyword_at(input, pos, "tools")
}

fn can_end_statement_at_newline(raw_prefix: &str, last: u8) -> bool {
    if matches!(
        last,
        b'=' | b'+'
            | b'-'
            | b'*'
            | b'/'
            | b'%'
            | b'&'
            | b'|'
            | b'^'
            | b'!'
            | b'~'
            | b'<'
            | b'>'
            | b'?'
            | b':'
            | b','
            | b'.'
            | b'('
            | b'['
            | b'{'
    ) {
        return false;
    }
    let keyword = leading_keyword(raw_prefix.trim_start(), 0);
    if matches!(
        keyword,
        "if" | "for"
            | "while"
            | "do"
            | "switch"
            | "try"
            | "with"
            | "function"
            | "class"
            | "else"
            | "catch"
            | "finally"
    ) {
        return raw_prefix.trim_end().ends_with('}');
    }
    true
}

fn unsupported_statement_end(input: &str, start: usize) -> (usize, usize) {
    let bytes = input.as_bytes();
    let mut stack: Vec<u8> = Vec::new();
    let mut pos = start;
    let mut saw_top_level_block_close = false;
    while pos < bytes.len() {
        let byte = bytes[pos];
        if matches!(byte, b'\'' | b'"' | b'`') {
            let Some((_, end, _)) = scan_quoted(input, pos) else {
                return (input.len(), input.len());
            };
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
                    return (input.len(), input.len());
                }
                stack.pop();
                if stack.is_empty() && byte == b'}' {
                    saw_top_level_block_close = true;
                    let next = skip_trivia(input, pos + 1);
                    if next < bytes.len() && starts_recognizable_statement(input, next) {
                        let keyword = leading_keyword(input[start..].trim_start(), 0);
                        if matches!(
                            keyword,
                            "if" | "for"
                                | "while"
                                | "do"
                                | "switch"
                                | "try"
                                | "with"
                                | "function"
                                | "class"
                        ) {
                            return (pos + 1, next);
                        }
                    }
                }
            }
            b';' if stack.is_empty() => {
                return (pos + 1, pos + 1);
            }
            b'\n' if stack.is_empty() => {
                let next = skip_trivia(input, pos + 1);
                if next >= input.len() {
                    let end = input[start..pos].trim_end().len() + start;
                    return (end, input.len());
                }
                if starts_recognizable_statement(input, next) {
                    let mut prev = pos;
                    while prev > start && bytes[prev - 1].is_ascii_whitespace() {
                        prev -= 1;
                    }
                    let last = prev.checked_sub(1).and_then(|i| bytes.get(i)).copied();
                    let raw_prefix = &input[start..prev];
                    let control_block_ok = !matches!(
                        leading_keyword(raw_prefix.trim_start(), 0),
                        "if" | "for"
                            | "while"
                            | "do"
                            | "switch"
                            | "try"
                            | "with"
                            | "function"
                            | "class"
                            | "else"
                            | "catch"
                            | "finally"
                    ) || saw_top_level_block_close
                        || raw_prefix.trim_end().ends_with('}');
                    if control_block_ok
                        && last.is_some_and(|last| can_end_statement_at_newline(raw_prefix, last))
                    {
                        return (prev, next);
                    }
                }
            }
            _ => (),
        }
        pos += 1;
    }
    (input.len(), input.len())
}

fn parse_js_operations<'a>(input: &'a str, store: &mut Store) -> Vec<ParsedOp<'a>> {
    let bytes = input.as_bytes();
    let mut ops = Vec::new();
    let mut pos = 0usize;
    let mut reliable_store_flow = true;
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
        let parsed = if keyword_at(input, pos, "store") {
            Some(parse_store_call(input, pos, store, reliable_store_flow))
        } else if keyword_at(input, pos, "eval") {
            Some(parse_eval_helper(input, pos, store))
        } else if keyword_at(input, pos, "tools") {
            Some(parse_tools_call(input, pos, store))
        } else {
            None
        };
        let Some((parsed, end)) = parsed else {
            let (statement_end, next) = unsupported_statement_end(input, statement_start);
            let raw = input[statement_start..statement_end].trim_end();
            if !raw.is_empty() {
                if unsupported_controls_flow(raw) {
                    reliable_store_flow = false;
                }
                let emission = if contains_text_output_call(raw)
                    || !provably_non_emitting_statement(raw, store)
                {
                    Emission::Unsupported
                } else {
                    Emission::None
                };
                ops.push(ParsedOp {
                    pending: PendingOp::Unsupported {
                        raw,
                        reason: "unsupported expression",
                    },
                    emission,
                });
            }
            if next <= statement_start {
                break;
            }
            pos = next;
            continue;
        };
        pos = end;
        let mut closed = true;
        if text_parens > 0 {
            let mut count = 0usize;
            while count < text_parens {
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
                    count += 1;
                    continue;
                }
                closed = false;
                break;
            }
        }
        if !closed {
            let (statement_end, next) = unsupported_statement_end(input, statement_start);
            let raw = input[statement_start..statement_end].trim_end();
            if !raw.is_empty() {
                ops.push(ParsedOp {
                    pending: PendingOp::Unsupported {
                        raw,
                        reason: "malformed text output expression",
                    },
                    emission: Emission::Unsupported,
                });
            }
            if next <= statement_start {
                break;
            }
            pos = next;
            continue;
        }
        for pending in parsed {
            let emission = if matches!(pending, PendingOp::Unsupported { .. }) {
                // An unsupported helper or expression may emit any number of
                // results internally; it must block positional assignment.
                Emission::Unsupported
            } else if text_parens > 0 {
                if pending_consumes_result(&pending) {
                    Emission::Supported
                } else {
                    Emission::None
                }
            } else {
                Emission::None
            };
            ops.push(ParsedOp { pending, emission });
        }
    }
    ops
}

fn call_line(activity: &Activity) -> Option<usize> {
    activity
        .details
        .iter()
        .find(|occurrence| occurrence.role.ends_with("_call"))
        .map(|occurrence| occurrence.line)
        .or_else(|| activity.first_observation())
}

fn direct_arguments(call: &Value) -> OperationArguments {
    let arguments = call
        .get("arguments")
        .filter(|value| !value.is_null())
        .or_else(|| call.get("input").filter(|value| !value.is_null()));
    match arguments {
        Some(Value::String(raw)) => {
            let value = serde_json::from_str::<Value>(raw).ok();
            OperationArguments {
                raw: Some(raw.clone()),
                value,
                unsupported: BTreeMap::new(),
            }
        }
        Some(value) => OperationArguments {
            raw: Some(value.to_string()),
            value: Some(value.clone()),
            unsupported: BTreeMap::new(),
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
        "shell" if arguments.contains("command") => {
            let Some(Value::String(script)) = arguments.field("command").cloned() else {
                return vec![PendingOp::Unsupported {
                    raw: call_raw(call),
                    reason: "shell command is not a literal",
                }];
            };
            let cwd = arguments.string("cwd").map(str::to_owned);
            vec![PendingOp::Command {
                parsed_script: script,
                cwd,
                arguments,
                approval: None,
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

fn response_process_id(activity: &Activity) -> Option<String> {
    activity
        .records
        .iter()
        .rev()
        .find_map(|record| record.native.get("process_id").and_then(id_string))
}

fn recorded_command_value<'a>(session: &'a Session, activity: &'a Activity) -> Option<&'a Value> {
    activity.details.iter().rev().find_map(|occurrence| {
        let value = session.content_value(occurrence.content_id.as_deref()?)?;
        value.get("command").map(|_| value)
    })
}

fn native_command_matches_script(session: &Session, native: &Activity, script: &str) -> bool {
    if let Some(recorded) = recorded_command_script(session, native) {
        return recorded == script;
    }
    let Some(value) = recorded_command_value(session, native) else {
        return false;
    };
    match value.get("command") {
        Some(Value::String(command)) => command == script,
        Some(Value::Array(items)) => {
            let Some(args) = items.iter().map(Value::as_str).collect::<Option<Vec<_>>>() else {
                return false;
            };
            if args.len() == 1 {
                args[0] == script
            } else {
                args.join(" ") == script
            }
        }
        _ => false,
    }
}

fn normalized_path(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_owned()
}

// ---------------------------------------------------------------------------
// Owned per-snapshot operation projection. Views below borrow this data.

#[derive(Clone, Copy, Debug)]
enum RawField {
    Input,
    Arguments,
}

#[derive(Clone, Debug)]
enum RawSource {
    Empty,
    Content {
        content_id: String,
        field: RawField,
        start: usize,
        end: usize,
    },
    Owned(String),
}

impl RawSource {
    fn resolve<'a>(&'a self, session: &'a Session) -> &'a str {
        match self {
            Self::Empty => "",
            Self::Owned(text) => text.as_str(),
            Self::Content {
                content_id,
                field,
                start,
                end,
            } => {
                let value = session.content_value(content_id).unwrap_or(&Value::Null);
                let base = match field {
                    RawField::Input => value.get("input").and_then(Value::as_str),
                    RawField::Arguments => value.get("arguments").and_then(Value::as_str),
                }
                .unwrap_or("");
                base.get(*start..*end).unwrap_or("")
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct RawOrigin<'a> {
    content_id: Option<&'a str>,
    field: RawField,
    base: &'a str,
}

fn raw_source_from(origin: &RawOrigin<'_>, raw: &str) -> RawSource {
    if raw.is_empty() {
        return RawSource::Empty;
    }
    let Some(content_id) = origin.content_id else {
        return RawSource::Owned(raw.to_owned());
    };
    let base_start = origin.base.as_ptr() as usize;
    let ptr = raw.as_ptr() as usize;
    let limit = base_start.saturating_add(origin.base.len());
    if ptr >= base_start && ptr.saturating_add(raw.len()) <= limit {
        RawSource::Content {
            content_id: content_id.to_owned(),
            field: origin.field,
            start: ptr - base_start,
            end: ptr - base_start + raw.len(),
        }
    } else {
        RawSource::Owned(raw.to_owned())
    }
}

#[derive(Clone, Copy, Debug)]
enum ResultSource {
    Whole {
        activity_index: usize,
        detail_index: usize,
    },
    Text {
        activity_index: usize,
        detail_index: usize,
        part_index: usize,
    },
}

fn result_content(session: &Session, activity_index: usize, detail_index: usize) -> Option<&Value> {
    let activity = session.activities.get(activity_index)?;
    let occurrence = activity.details.get(detail_index)?;
    session.content_value(occurrence.content_id.as_deref()?)
}

fn result_source_line(session: &Session, source: &ResultSource) -> Option<usize> {
    let (activity_index, detail_index) = match source {
        ResultSource::Whole {
            activity_index,
            detail_index,
        }
        | ResultSource::Text {
            activity_index,
            detail_index,
            ..
        } => (*activity_index, *detail_index),
    };
    session
        .activities
        .get(activity_index)?
        .details
        .get(detail_index)
        .map(|occurrence| occurrence.line)
}

fn result_source_value<'a>(session: &'a Session, source: &ResultSource) -> Option<&'a Value> {
    match source {
        ResultSource::Whole {
            activity_index,
            detail_index,
        } => result_content(session, *activity_index, *detail_index),
        ResultSource::Text { .. } => None,
    }
}

fn result_source_text<'a>(session: &'a Session, source: &ResultSource) -> Option<&'a str> {
    match source {
        ResultSource::Whole {
            activity_index,
            detail_index,
        } => result_content(session, *activity_index, *detail_index).and_then(Value::as_str),
        ResultSource::Text {
            activity_index,
            detail_index,
            part_index,
        } => {
            let content = result_content(session, *activity_index, *detail_index)?;
            let mut parts = Vec::new();
            extract_text_parts(content, &mut parts);
            parts.get(*part_index).map(|(text, _)| *text)
        }
    }
}

#[derive(Clone, Debug)]
struct ProjectedResult {
    source: ResultSource,
    parsed: Option<Value>,
    evidence: Evidence,
}

impl ProjectedResult {
    fn source_value<'a>(&self, session: &'a Session) -> Option<&'a Value> {
        result_source_value(session, &self.source)
    }
    fn value<'a>(&'a self, session: &'a Session) -> Option<&'a Value> {
        self.parsed.as_ref().or_else(|| self.source_value(session))
    }
    fn text<'a>(&'a self, session: &'a Session) -> Option<&'a str> {
        result_source_text(session, &self.source)
    }
    fn session_id(&self, session: &Session) -> Option<u64> {
        let value = self
            .parsed
            .as_ref()
            .or_else(|| self.source_value(session))?;
        id_u64(value.get("session_id")?)
    }
    fn exit_code(&self, session: &Session) -> Option<i64> {
        let value = self
            .parsed
            .as_ref()
            .or_else(|| self.source_value(session))?;
        value.get("exit_code")?.as_i64()
    }
    fn wall_time_seconds(&self, session: &Session) -> Option<f64> {
        if let Some(value) = self
            .parsed
            .as_ref()
            .or_else(|| self.source_value(session))
            .and_then(|value| value.get("wall_time_seconds"))
        {
            return value
                .as_f64()
                .or_else(|| value.as_str().and_then(|text| text.parse().ok()));
        }
        self.text(session).and_then(parse_wall_time_seconds)
    }
}

fn materialize_result<'a>(
    session: &'a Session,
    result: &'a ProjectedResult,
) -> OperationResult<'a> {
    let raw_value = match &result.source {
        ResultSource::Whole { .. } => result.source_value(session),
        ResultSource::Text { .. } => None,
    };
    OperationResult {
        text: result.text(session),
        raw_value,
        parsed: result.parsed.clone(),
        evidence: result.evidence,
        line: result_source_line(session, &result.source),
    }
}

#[derive(Clone, Debug)]
struct ProjectedWrapper {
    status: Option<Status>,
    duration: Option<Duration>,
    source: ResultSource,
    evidence: Evidence,
}

#[derive(Clone, Debug)]
struct ProjectedCommand {
    parsed_from_script: bool,
    recovered_native: bool,
    native_index: Option<usize>,
    recorded_script: Option<String>,
    parsed_script: Option<String>,
    cwd: Option<String>,
    arguments: OperationArguments,
    approval: Option<ApprovalOperation>,
    result: Option<ProjectedResult>,
    yielded_session_id: Option<u64>,
    invocation_evidence: Evidence,
    lifecycle: CommandLifecycleState,
    status: Status,
    exit_code: Option<i64>,
}

#[derive(Clone, Debug)]
struct ProjectedPoll {
    parsed_from_script: bool,
    kind: PollKind,
    session_id: Option<u64>,
    cell_id: Option<String>,
    chars: Option<String>,
    terminate: Option<bool>,
    arguments: OperationArguments,
    result: Option<ProjectedResult>,
    invocation_evidence: Evidence,
    link: PollLinkState,
    status: Status,
}

#[derive(Clone, Debug)]
struct ProjectedQuestion {
    questions: Vec<Question>,
    state: QuestionState,
    accepted: Option<bool>,
    answer: Option<Value>,
    arguments: OperationArguments,
    result: Option<ProjectedResult>,
    invocation_evidence: Evidence,
}

#[derive(Clone, Debug)]
struct ProjectedSleep {
    duration_ms: Option<u64>,
    elapsed: Option<Duration>,
    arguments: OperationArguments,
    result: Option<ProjectedResult>,
    completed: Option<bool>,
    invocation_evidence: Evidence,
}

#[derive(Clone, Debug)]
struct ProjectedWrite {
    label: Option<String>,
    body: String,
    arguments: OperationArguments,
    result: Option<ProjectedResult>,
    invocation_evidence: Evidence,
}

#[derive(Clone, Debug)]
struct ProjectedGeneric {
    name: Option<String>,
    arguments: OperationArguments,
    results: Vec<ProjectedResult>,
    invocation_evidence: Evidence,
}

#[derive(Clone, Debug)]
struct ProjectedUnsupported {
    raw: RawSource,
    reason: &'static str,
    invocation_evidence: Evidence,
}

#[derive(Clone, Debug)]
enum ProjectedOperation {
    Command(ProjectedCommand),
    Poll(ProjectedPoll),
    Question(ProjectedQuestion),
    Approval(ApprovalOperation),
    Sleep(ProjectedSleep),
    Write(ProjectedWrite),
    Generic(ProjectedGeneric),
    Unsupported(ProjectedUnsupported),
}

#[derive(Clone, Debug)]
pub(crate) struct ProjectedExecution {
    pub(crate) activity_index: usize,
    source_line: Option<usize>,
    parsed_from_script: bool,
    operations: Vec<ProjectedOperation>,
    unresolved_results: Vec<ProjectedResult>,
    wrapper: Option<ProjectedWrapper>,
    status: Status,
}

impl ProjectedExecution {
    pub(crate) fn status(&self) -> Status {
        self.status
    }

    pub(crate) fn unsupported_reasons(&self) -> Vec<&'static str> {
        self.operations
            .iter()
            .filter_map(|operation| match operation {
                ProjectedOperation::Unsupported(unsupported) => Some(unsupported.reason),
                _ => None,
            })
            .collect()
    }
}

struct ProjectedParsedOutput {
    wrapper: Option<ProjectedWrapper>,
    outputs: Vec<ProjectedResult>,
}

fn parse_output_projected(
    session: &Session,
    activity_index: usize,
    exec_mode: bool,
) -> ProjectedParsedOutput {
    let activity = &session.activities[activity_index];
    let mut wrapper = None;
    let mut outputs = Vec::new();
    for (detail_index, occurrence) in activity.details.iter().enumerate() {
        if !(occurrence.role.ends_with("_output") || activity.kind == Kind::Retrieval) {
            continue;
        }
        let Some(content) = occurrence
            .content_id
            .as_deref()
            .and_then(|id| session.content_value(id))
        else {
            continue;
        };
        let evidence = occurrence.evidence;
        let mut parts = Vec::new();
        extract_text_parts(content, &mut parts);
        if parts.is_empty() {
            if content.is_object() || content.is_array() {
                outputs.push(ProjectedResult {
                    source: ResultSource::Whole {
                        activity_index,
                        detail_index,
                    },
                    parsed: None,
                    evidence,
                });
            }
            continue;
        }
        for (part_index, (text, _)) in parts.iter().enumerate() {
            if exec_mode {
                if let Some(parsed_wrapper) = parse_wrapper(text, evidence) {
                    if wrapper.is_none() {
                        wrapper = Some(ProjectedWrapper {
                            status: parsed_wrapper.status(),
                            duration: parsed_wrapper.duration(),
                            source: ResultSource::Text {
                                activity_index,
                                detail_index,
                                part_index,
                            },
                            evidence,
                        });
                    }
                    continue;
                }
            }
            let trimmed = text.trim();
            let parsed = (trimmed.starts_with('{') || trimmed.starts_with('['))
                .then(|| serde_json::from_str::<Value>(trimmed).ok())
                .flatten();
            outputs.push(ProjectedResult {
                source: ResultSource::Text {
                    activity_index,
                    detail_index,
                    part_index,
                },
                parsed,
                evidence,
            });
        }
    }
    ProjectedParsedOutput { wrapper, outputs }
}

fn direct_wrapper_projected(session: &Session, activity_index: usize) -> Option<ProjectedWrapper> {
    let activity = &session.activities[activity_index];
    for (detail_index, occurrence) in activity.details.iter().enumerate() {
        if !(occurrence.role.ends_with("_output") || activity.kind == Kind::Retrieval) {
            continue;
        }
        let Some(content) = occurrence
            .content_id
            .as_deref()
            .and_then(|id| session.content_value(id))
        else {
            continue;
        };
        let evidence = occurrence.evidence;
        let mut parts = Vec::new();
        extract_text_parts(content, &mut parts);
        for (part_index, (text, _)) in parts.iter().enumerate() {
            if let Some(parsed_wrapper) = parse_wrapper(text, evidence) {
                return Some(ProjectedWrapper {
                    status: parsed_wrapper.status(),
                    duration: parsed_wrapper.duration(),
                    source: ResultSource::Text {
                        activity_index,
                        detail_index,
                        part_index,
                    },
                    evidence,
                });
            }
        }
    }
    None
}

fn call_occurrence_with_id<'a>(
    session: &'a Session,
    activity: &'a Activity,
) -> Option<(&'a Value, Evidence, &'a str)> {
    let occurrence = activity
        .details
        .iter()
        .find(|occurrence| occurrence.role.ends_with("_call"))?;
    let content_id = occurrence.content_id.as_deref()?;
    let value = session.content_value(content_id)?;
    Some((value, occurrence.evidence, content_id))
}

fn direct_origin<'a>(call: &'a Value, content_id: Option<&'a str>) -> RawOrigin<'a> {
    if let Some(arguments) = call.get("arguments").and_then(Value::as_str) {
        RawOrigin {
            content_id,
            field: RawField::Arguments,
            base: arguments,
        }
    } else if let Some(input) = call.get("input").and_then(Value::as_str) {
        RawOrigin {
            content_id,
            field: RawField::Input,
            base: input,
        }
    } else {
        RawOrigin {
            content_id,
            field: RawField::Input,
            base: "",
        }
    }
}

fn pending_to_projected(
    pending: PendingOp<'_>,
    activity_index: usize,
    parsed_from_script: bool,
    invocation_evidence: Evidence,
    origin: &RawOrigin<'_>,
) -> ProjectedOperation {
    let _ = activity_index;
    match pending {
        PendingOp::Command {
            parsed_script,
            cwd,
            arguments,
            approval,
        } => {
            let approval =
                approval.map(|approval| approval_operation(approval, invocation_evidence));
            ProjectedOperation::Command(ProjectedCommand {
                parsed_from_script,
                recovered_native: false,
                native_index: None,
                recorded_script: None,
                parsed_script: Some(parsed_script),
                cwd,
                arguments,
                approval,
                result: None,
                yielded_session_id: None,
                invocation_evidence,
                lifecycle: CommandLifecycleState::Absent,
                status: Status::Unknown,
                exit_code: None,
            })
        }
        PendingOp::Poll {
            kind,
            session_id,
            cell_id,
            chars,
            terminate,
            arguments,
        } => ProjectedOperation::Poll(ProjectedPoll {
            parsed_from_script,
            kind,
            session_id,
            cell_id,
            chars,
            terminate,
            arguments,
            result: None,
            invocation_evidence,
            link: PollLinkState::Unresolved,
            status: Status::Unknown,
        }),
        PendingOp::Question {
            questions,
            arguments,
        } => ProjectedOperation::Question(ProjectedQuestion {
            questions,
            state: QuestionState::Asked,
            accepted: None,
            answer: None,
            arguments,
            result: None,
            invocation_evidence,
        }),
        PendingOp::Approval(approval) => {
            ProjectedOperation::Approval(approval_operation(approval, invocation_evidence))
        }
        PendingOp::Sleep {
            duration_ms,
            arguments,
        } => ProjectedOperation::Sleep(ProjectedSleep {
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
        } => ProjectedOperation::Write(ProjectedWrite {
            label,
            body,
            arguments,
            result: None,
            invocation_evidence,
        }),
        PendingOp::Generic { name, arguments } => ProjectedOperation::Generic(ProjectedGeneric {
            name,
            arguments,
            results: Vec::new(),
            invocation_evidence,
        }),
        PendingOp::Unsupported { raw, reason } => {
            ProjectedOperation::Unsupported(ProjectedUnsupported {
                raw: raw_source_from(origin, raw),
                reason,
                invocation_evidence,
            })
        }
    }
}

fn sleep_result_completed_projected(result: &ProjectedResult, session: &Session) -> Option<bool> {
    let text = result.text(session)?;
    let lower = text.to_ascii_lowercase();
    if lower.contains("sleep completed") {
        Some(true)
    } else if lower.contains("sleep failed") || lower.contains("sleep cancelled") {
        Some(false)
    } else {
        None
    }
}

fn question_result_state_projected(
    result: Option<&ProjectedResult>,
    session: &Session,
) -> (QuestionState, Option<bool>, Option<Value>) {
    let Some(value) = result.and_then(|result| result.value(session)) else {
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

fn normalize_projected_question(session: &Session, question: &mut ProjectedQuestion) {
    let (state, accepted, answer) =
        question_result_state_projected(question.result.as_ref(), session);
    question.state = state;
    question.accepted = accepted;
    question.answer = answer;
}

fn assign_result_to_projected(
    session: &Session,
    detail: &mut ProjectedOperation,
    result: ProjectedResult,
) {
    match detail {
        ProjectedOperation::Command(command) => {
            command.yielded_session_id = result.session_id(session);
            command.result = Some(result);
        }
        ProjectedOperation::Poll(poll) => poll.result = Some(result),
        ProjectedOperation::Question(question) => question.result = Some(result),
        ProjectedOperation::Sleep(sleep) => {
            let completed = sleep_result_completed_projected(&result, session);
            sleep.elapsed = result
                .wall_time_seconds(session)
                .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok());
            sleep.completed = completed;
            sleep.result = Some(result);
        }
        ProjectedOperation::Write(write) => write.result = Some(result),
        ProjectedOperation::Generic(generic) => generic.results.push(result),
        ProjectedOperation::Approval(_) | ProjectedOperation::Unsupported(_) => (),
    }
}

fn projected_details_consume_result(detail: &ProjectedOperation) -> bool {
    !matches!(
        detail,
        ProjectedOperation::Approval(_) | ProjectedOperation::Unsupported(_)
    )
}

fn collect_session_ids_from_value(value: &Value, out: &mut BTreeSet<u64>) {
    match value {
        Value::String(text) => {
            let trimmed = text.trim();
            if !trimmed.is_empty()
                && trimmed.len() <= 20
                && trimmed.chars().all(|c| c.is_ascii_digit())
            {
                if let Ok(id) = trimmed.parse() {
                    out.insert(id);
                }
            }
            if trimmed.starts_with('{') || trimmed.starts_with('[') {
                if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
                    collect_session_ids_from_value(&parsed, out);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_session_ids_from_value(item, out);
            }
        }
        Value::Object(map) => {
            if let Some(session) = map.get("session_id").and_then(id_u64) {
                out.insert(session);
            }
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                collect_session_ids_from_value(&Value::String(text.to_owned()), out);
            }
        }
        _ => (),
    }
}

fn recorded_session_ids(result: &ProjectedResult, session: &Session) -> BTreeSet<u64> {
    let mut out = BTreeSet::new();
    if let Some(value) = result.value(session) {
        collect_session_ids_from_value(value, &mut out);
    }
    if let Some(text) = result.text(session) {
        collect_session_ids_from_value(&Value::String(text.to_owned()), &mut out);
    }
    out
}

fn assign_projected_exec_outputs(
    session: &Session,
    details: &mut [ProjectedOperation],
    emissions: &[Emission],
    outputs: Vec<ProjectedResult>,
) -> Vec<ProjectedResult> {
    let mut consumed = vec![false; outputs.len()];
    let mut assigned = vec![false; details.len()];
    let mut out_index = 0usize;
    let mut blocked = false;
    for (index, (detail, emission)) in details
        .iter_mut()
        .zip(emissions.iter().copied())
        .enumerate()
    {
        match emission {
            Emission::None => (),
            Emission::Supported => {
                if blocked {
                    continue;
                }
                if let Some(output) = outputs.get(out_index) {
                    assign_result_to_projected(session, detail, output.clone());
                    consumed[out_index] = true;
                    assigned[index] = true;
                    out_index += 1;
                }
            }
            Emission::Unsupported => {
                blocked = true;
            }
        }
    }
    // An unsupported statement blocks positional ownership for everything
    // after it, but a result with an explicit recorded session identity can
    // still be associated with a uniquely matching poll operation.
    let mut results_by_session: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (index, output) in outputs.iter().enumerate() {
        if consumed[index] {
            continue;
        }
        if let Some(session_id) = output.session_id(session) {
            results_by_session
                .entry(session_id)
                .or_default()
                .push(index);
        }
    }
    for (session_id, result_indices) in results_by_session {
        if result_indices.len() != 1 {
            continue;
        }
        let result_index = result_indices[0];
        let candidates: Vec<usize> = details
            .iter()
            .enumerate()
            .filter_map(|(index, detail)| {
                if assigned[index] {
                    return None;
                }
                match detail {
                    ProjectedOperation::Poll(poll)
                        if poll.result.is_none() && poll.session_id == Some(session_id) =>
                    {
                        Some(index)
                    }
                    _ => None,
                }
            })
            .collect();
        if candidates.len() == 1 {
            let index = candidates[0];
            assign_result_to_projected(session, &mut details[index], outputs[result_index].clone());
            assigned[index] = true;
            consumed[result_index] = true;
        }
    }
    outputs
        .into_iter()
        .enumerate()
        .filter_map(|(index, output)| (!consumed[index]).then_some(output))
        .collect()
}

fn projected_native_process_id(session: &Session, command: &ProjectedCommand) -> Option<String> {
    command
        .native_index
        .and_then(|index| session.activities.get(index))
        .and_then(|native| native_value(native, "process_id"))
        .and_then(id_string)
}

fn assign_recovered_native_evidence(
    session: &Session,
    details: &mut [ProjectedOperation],
    unresolved: Vec<ProjectedResult>,
) -> Vec<ProjectedResult> {
    if unresolved.is_empty() {
        return unresolved;
    }
    let mut results_by_session: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (index, result) in unresolved.iter().enumerate() {
        if let Some(session_id) = result.session_id(session) {
            results_by_session
                .entry(session_id)
                .or_default()
                .push(index);
        }
    }
    let mut recovered_by_process: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (index, detail) in details.iter().enumerate() {
        let ProjectedOperation::Command(command) = detail else {
            continue;
        };
        if !command.recovered_native || command.result.is_some() {
            continue;
        }
        let Some(process_id) = projected_native_process_id(session, command)
            .and_then(|process| process.parse::<u64>().ok())
        else {
            continue;
        };
        recovered_by_process
            .entry(process_id)
            .or_default()
            .push(index);
    }
    let mut consumed = vec![false; unresolved.len()];
    for (session_id, result_indices) in &results_by_session {
        if result_indices.len() != 1 {
            continue;
        }
        let Some(command_indices) = recovered_by_process.get(session_id) else {
            continue;
        };
        if command_indices.len() != 1 {
            continue;
        }
        let command_index = command_indices[0];
        assign_result_to_projected(
            session,
            &mut details[command_index],
            unresolved[result_indices[0]].clone(),
        );
        consumed[result_indices[0]] = true;
    }
    let remaining: Vec<ProjectedResult> = unresolved
        .into_iter()
        .enumerate()
        .filter_map(|(index, result)| (!consumed[index]).then_some(result))
        .collect();
    // An explicit numeric session token in the remaining invocation output
    // corroborates a recovered native process identity, but never invents a
    // yielded session from the process id alone.
    let mut corroborating_ids = BTreeSet::new();
    for result in &remaining {
        corroborating_ids.extend(recorded_session_ids(result, session));
    }
    for (process_id, command_indices) in recovered_by_process {
        if command_indices.len() != 1 || !corroborating_ids.contains(&process_id) {
            continue;
        }
        if let ProjectedOperation::Command(command) = &mut details[command_indices[0]] {
            if command.result.is_none() && command.yielded_session_id.is_none() {
                command.yielded_session_id = Some(process_id);
            }
        }
    }
    remaining
}

fn assign_projected_direct_outputs(
    session: &Session,
    details: &mut [ProjectedOperation],
    outputs: Vec<ProjectedResult>,
) -> Vec<ProjectedResult> {
    if outputs.is_empty() {
        return outputs;
    }
    if let Some(generic) = details.iter_mut().find_map(|detail| match detail {
        ProjectedOperation::Generic(generic) => Some(generic),
        _ => None,
    }) {
        generic.results.extend(outputs);
        return Vec::new();
    }
    if let Some(detail) = details
        .iter_mut()
        .find(|detail| projected_details_consume_result(detail))
    {
        if let Some(result) = outputs.last().cloned() {
            assign_result_to_projected(session, detail, result);
        }
        let keep = outputs.len().saturating_sub(1);
        return outputs.into_iter().take(keep).collect();
    }
    outputs
}

fn projected_native_matches_command(
    session: &Session,
    native: &Activity,
    command: &ProjectedCommand,
) -> bool {
    let mut positive = false;
    if let Some(parsed) = command.parsed_script.as_deref() {
        if let Some(recorded) = recorded_command_script(session, native) {
            if parsed != recorded {
                return false;
            }
            positive = true;
        } else if native_command_matches_script(session, native, parsed) {
            positive = true;
        } else {
            return false;
        }
    }
    if let (Some(parsed), Some(recorded)) = (
        command.cwd.as_deref().filter(|cwd| !cwd.is_empty()),
        recorded_command_cwd(session, native).filter(|cwd| !cwd.is_empty()),
    ) {
        if normalized_path(parsed) != normalized_path(recorded) {
            return false;
        }
        positive = true;
    }
    let result_session = command.result.as_ref().and_then(|r| r.session_id(session));
    if let (Some(session_id), Some(process_id)) = (result_session, response_process_id(native)) {
        if process_id != session_id.to_string() {
            return false;
        }
        positive = true;
    }
    positive
}

fn attach_projected_native(session: &Session, command: &mut ProjectedCommand, native_index: usize) {
    let native = &session.activities[native_index];
    command.native_index = Some(native_index);
    if let Some(script) = recorded_command_script(session, native) {
        command.recorded_script = Some(script.to_owned());
    }
    if let Some(cwd) = recorded_command_cwd(session, native) {
        if !cwd.is_empty() {
            command.cwd = Some(cwd.to_owned());
        }
    }
}

struct PreparedActivity<'a> {
    activity_index: usize,
    exec_input: Option<(&'a str, RawOrigin<'a>)>,
    call: Option<&'a Value>,
    call_content_id: Option<&'a str>,
    call_evidence: Evidence,
    source_line: Option<usize>,
    parsed_outputs: Vec<ProjectedResult>,
    wrapper: Option<ProjectedWrapper>,
    wrap_completed: bool,
}

fn prepare_activity<'a>(session: &'a Session, activity_index: usize) -> PreparedActivity<'a> {
    let activity = &session.activities[activity_index];
    let call_info = call_occurrence_with_id(session, activity);
    let name = call_info.and_then(|(value, _, _)| value.get("name").and_then(Value::as_str));
    let exec_input = if name == Some("exec") {
        call_info.and_then(|(call, _, content_id)| {
            call.get("input").and_then(Value::as_str).map(|input| {
                (
                    input,
                    RawOrigin {
                        content_id: Some(content_id),
                        field: RawField::Input,
                        base: input,
                    },
                )
            })
        })
    } else {
        None
    };
    let exec_mode = exec_input.is_some();
    let analysis = parse_output_projected(session, activity_index, exec_mode);
    let wrap_completed = exec_input.is_some()
        && analysis.wrapper.as_ref().and_then(|wrapper| wrapper.status) == Some(Status::Completed);
    let wrapper = if name == Some("exec") {
        if exec_mode {
            analysis.wrapper.clone()
        } else {
            parse_output_projected(session, activity_index, true).wrapper
        }
    } else {
        direct_wrapper_projected(session, activity_index)
    };
    let (call, call_content_id, call_evidence) = match call_info {
        Some((value, evidence, content_id)) => (Some(value), Some(content_id), evidence),
        None => (None, None, Evidence::Unavailable),
    };
    PreparedActivity {
        activity_index,
        exec_input,
        call,
        call_content_id,
        call_evidence,
        source_line: call_line(activity),
        parsed_outputs: analysis.outputs,
        wrapper,
        wrap_completed,
    }
}

fn analyze_projected_one(
    session: &Session,
    prepared: PreparedActivity<'_>,
    base_store: &Store,
    commands_by_execution: &BTreeMap<usize, Vec<(usize, Evidence)>>,
) -> (ProjectedExecution, Option<Store>) {
    let PreparedActivity {
        activity_index,
        exec_input,
        call,
        call_content_id,
        call_evidence,
        source_line,
        parsed_outputs,
        wrapper,
        wrap_completed,
    } = prepared;
    let activity = &session.activities[activity_index];
    if activity.kind == Kind::Retrieval || call.is_none() {
        return (
            ProjectedExecution {
                activity_index,
                source_line,
                parsed_from_script: exec_input.is_some(),
                operations: Vec::new(),
                unresolved_results: Vec::new(),
                wrapper,
                status: Status::Unknown,
            },
            None,
        );
    }
    let call = call.expect("call is present");
    let exec_mode = exec_input.is_some();
    let (pending, emissions, post_store) = if let Some((input, _)) = exec_input {
        let mut store = base_store.clone();
        let parsed = parse_js_operations(input, &mut store);
        let emissions = parsed.iter().map(|op| op.emission).collect();
        let pending = parsed.into_iter().map(|op| op.pending).collect();
        let post_store = if wrap_completed { Some(store) } else { None };
        (pending, emissions, post_store)
    } else {
        let pending = direct_pending(call);
        let emissions = vec![Emission::None; pending.len()];
        (pending, emissions, None)
    };
    let origin = if let Some((_, origin)) = exec_input {
        origin
    } else {
        direct_origin(call, call_content_id)
    };
    let mut details: Vec<ProjectedOperation> = pending
        .into_iter()
        .map(|pending| {
            pending_to_projected(pending, activity_index, exec_mode, call_evidence, &origin)
        })
        .collect();
    let unresolved_results = if exec_mode {
        assign_projected_exec_outputs(session, &mut details, &emissions, parsed_outputs)
    } else {
        assign_projected_direct_outputs(session, &mut details, parsed_outputs)
    };

    let native_rows: &[(usize, Evidence)] = commands_by_execution
        .get(&activity_index)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let command_indices: Vec<usize> = details
        .iter()
        .enumerate()
        .filter_map(|(index, detail)| {
            matches!(detail, ProjectedOperation::Command(_)).then_some(index)
        })
        .collect();
    let candidate_sets: Vec<Vec<usize>> = command_indices
        .iter()
        .map(|&index| {
            let ProjectedOperation::Command(command) = &details[index] else {
                return Vec::new();
            };
            native_rows
                .iter()
                .enumerate()
                .filter_map(|(row_index, (native_index, _))| {
                    projected_native_matches_command(
                        session,
                        &session.activities[*native_index],
                        command,
                    )
                    .then_some(row_index)
                })
                .collect()
        })
        .collect();
    let mut used_commands = vec![false; command_indices.len()];
    let mut used_native = vec![false; native_rows.len()];
    let mut native_positions: Vec<Option<usize>> = vec![None; details.len()];
    loop {
        let mut assigned_any = false;
        for (position, &index) in command_indices.iter().enumerate() {
            if used_commands[position] {
                continue;
            }
            let available: Vec<usize> = candidate_sets[position]
                .iter()
                .copied()
                .filter(|row| !used_native[*row])
                .collect();
            if available.len() != 1 {
                continue;
            }
            let row = available[0];
            let referencing = candidate_sets
                .iter()
                .enumerate()
                .filter(|(other_position, candidates)| {
                    !used_commands[*other_position] && candidates.contains(&row)
                })
                .count();
            if referencing != 1 {
                continue;
            }
            let (native_index, _) = native_rows[row];
            if let ProjectedOperation::Command(command) = &mut details[index] {
                attach_projected_native(session, command, native_index);
            }
            native_positions[index] = Some(row);
            used_commands[position] = true;
            used_native[row] = true;
            assigned_any = true;
        }
        if !assigned_any {
            break;
        }
    }

    let mut unmatched: Vec<(usize, ProjectedOperation)> = Vec::new();
    for (row_index, (native_index, parent_evidence)) in native_rows.iter().enumerate() {
        if used_native[row_index] {
            continue;
        }
        let native = &session.activities[*native_index];
        let script = recorded_command_script(session, native).map(str::to_owned);
        let cwd = recorded_command_cwd(session, native).map(str::to_owned);
        unmatched.push((
            row_index,
            ProjectedOperation::Command(ProjectedCommand {
                parsed_from_script: false,
                recovered_native: true,
                native_index: Some(*native_index),
                recorded_script: script,
                parsed_script: None,
                cwd,
                arguments: OperationArguments::default(),
                approval: None,
                result: None,
                yielded_session_id: None,
                invocation_evidence: *parent_evidence,
                lifecycle: CommandLifecycleState::Absent,
                status: Status::Unknown,
                exit_code: None,
            }),
        ));
    }
    if !unmatched.is_empty() {
        let mut merged = Vec::with_capacity(details.len() + unmatched.len());
        let mut unmatched_iter = unmatched.into_iter().peekable();
        for (index, detail) in details.into_iter().enumerate() {
            if let Some(row_index) = native_positions[index] {
                while let Some((unmatched_row, _)) = unmatched_iter.peek() {
                    if *unmatched_row < row_index {
                        merged.push(unmatched_iter.next().unwrap().1);
                    } else {
                        break;
                    }
                }
            }
            merged.push(detail);
        }
        for (_, detail) in unmatched_iter {
            merged.push(detail);
        }
        details = merged;
    }

    let unresolved_results =
        assign_recovered_native_evidence(session, &mut details, unresolved_results);
    for detail in &mut details {
        if let ProjectedOperation::Question(question) = detail {
            normalize_projected_question(session, question);
        }
    }
    (
        ProjectedExecution {
            activity_index,
            source_line,
            parsed_from_script: exec_mode,
            operations: details,
            unresolved_results,
            wrapper,
            status: Status::Unknown,
        },
        post_store,
    )
}

struct ProjectedRuntimeLifecycle {
    keys: Vec<String>,
    invocation_index: usize,
    native_index: Option<usize>,
    process_id: Option<String>,
    completion: Option<LifecycleCompletion>,
    completion_native: bool,
}

enum ProjectedLifecycleEvent {
    Start {
        id: usize,
    },
    Poll {
        invocation_index: usize,
        op_index: usize,
        session_id: Option<u64>,
        cell_id: Option<String>,
        completion: Option<LifecycleCompletion>,
    },
    Native {
        id: usize,
        completion: LifecycleCompletion,
    },
}

fn poll_terminal_completion_projected(
    session: &Session,
    poll: &ProjectedPoll,
) -> Option<LifecycleCompletion> {
    let result = poll.result.as_ref()?;
    if let Some(exit_code) = result.exit_code(session) {
        return Some(LifecycleCompletion {
            exit_code: Some(exit_code),
            status: Some(exit_status(exit_code)),
        });
    }
    let text = result.text(session)?;
    let wrapper = parse_wrapper(text, result.evidence)?;
    match wrapper.status() {
        Some(status @ (Status::Completed | Status::Failed | Status::Cancelled)) => {
            Some(LifecycleCompletion {
                exit_code: None,
                status: Some(status),
            })
        }
        _ => None,
    }
}

fn projected_command_status(session: &Session, command: &ProjectedCommand) -> Status {
    if let Some(native) = command
        .native_index
        .and_then(|index| session.activities.get(index))
    {
        let status = super::semantic::status(native);
        if status != Status::Unknown {
            return status;
        }
    }
    if let Some(result) = command.result.as_ref() {
        if let Some(code) = result.exit_code(session) {
            return exit_status(code);
        }
        if result.session_id(session).is_some() {
            return match &command.lifecycle {
                CommandLifecycleState::Completed(completion) => completion_status(completion),
                CommandLifecycleState::Running | CommandLifecycleState::Absent => Status::Running,
            };
        }
    }
    if command.native_index.is_none() && command.result.is_none() {
        return match &command.lifecycle {
            CommandLifecycleState::Completed(completion) => completion_status(completion),
            CommandLifecycleState::Running => Status::Running,
            CommandLifecycleState::Absent => {
                if command.parsed_from_script {
                    Status::Unknown
                } else {
                    Status::Running
                }
            }
        };
    }
    Status::Unknown
}

fn projected_command_exit_code(session: &Session, command: &ProjectedCommand) -> Option<i64> {
    let native_exit = command
        .native_index
        .and_then(|index| session.activities.get(index))
        .and_then(|native| native_value(native, "exit_code"))
        .and_then(Value::as_i64);
    native_exit
        .or_else(|| command.result.as_ref().and_then(|r| r.exit_code(session)))
        .or(match &command.lifecycle {
            CommandLifecycleState::Completed(completion) => completion.exit_code,
            _ => None,
        })
}

fn projected_poll_status(session: &Session, poll: &ProjectedPoll) -> Status {
    if let Some(result) = poll.result.as_ref() {
        if let Some(text) = result.text(session) {
            if let Some(wrapper) = parse_wrapper(text, result.evidence) {
                if let Some(status) = wrapper.status() {
                    return status;
                }
            }
        }
        if let Some(code) = result.exit_code(session) {
            return exit_status(code);
        }
        if result.session_id(session).is_some() {
            return Status::Running;
        }
        return Status::Completed;
    }
    if poll.parsed_from_script {
        Status::Unknown
    } else {
        Status::Running
    }
}

fn apply_projected_lifecycle(
    session: &Session,
    execution_order: &[usize],
    projections: &mut BTreeMap<usize, ProjectedExecution>,
) {
    let mut lifecycles: Vec<ProjectedRuntimeLifecycle> = Vec::new();
    let mut lifecycle_by_command: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    type EventKey = (usize, u8, usize, usize, usize);
    let mut events: Vec<(EventKey, ProjectedLifecycleEvent)> = Vec::new();
    let mut sequence = 0usize;
    for (order_index, &activity_index) in execution_order.iter().enumerate() {
        let activity = &session.activities[activity_index];
        if activity.kind != Kind::Tool {
            continue;
        }
        let Some(execution) = projections.get(&activity_index) else {
            continue;
        };
        let cells = invocation_cell_ids(session, activity);
        let command_count = execution
            .operations
            .iter()
            .filter(|operation| matches!(operation, ProjectedOperation::Command(_)))
            .count();
        let line = activity
            .first_observation()
            .or_else(|| call_line(activity))
            .unwrap_or(usize::MAX);
        for (op_index, operation) in execution.operations.iter().enumerate() {
            match operation {
                ProjectedOperation::Command(command) => {
                    let mut keys = std::collections::BTreeSet::new();
                    if let Some(session_id) = command
                        .yielded_session_id
                        .or_else(|| command.result.as_ref().and_then(|r| r.session_id(session)))
                    {
                        keys.insert(format!("s:{session_id}"));
                    }
                    let native_process_id = projected_native_process_id(session, command);
                    if let Some(process_id) = &native_process_id {
                        // Native process identity is indexed separately from
                        // explicit yielded-session identity so process-based
                        // poll correlation does not fabricate yielded state.
                        keys.insert(format!("p:{process_id}"));
                    }
                    if command_count == 1 {
                        for cell in cells.keys() {
                            keys.insert(format!("c:{cell}"));
                        }
                    }
                    if keys.is_empty() {
                        continue;
                    }
                    let id = lifecycles.len();
                    let process_id = native_process_id
                        .or_else(|| {
                            command
                                .yielded_session_id
                                .map(|session_id| session_id.to_string())
                        })
                        .or_else(|| {
                            command
                                .result
                                .as_ref()
                                .and_then(|r| r.session_id(session))
                                .map(|session_id| session_id.to_string())
                        });
                    lifecycles.push(ProjectedRuntimeLifecycle {
                        keys: keys.into_iter().collect(),
                        invocation_index: activity_index,
                        native_index: command.native_index,
                        process_id,
                        completion: None,
                        completion_native: false,
                    });
                    lifecycle_by_command.insert((activity_index, op_index), id);
                    events.push((
                        (line, 0, order_index, op_index, sequence),
                        ProjectedLifecycleEvent::Start { id },
                    ));
                    sequence += 1;
                    if let Some(native_index) = command.native_index {
                        let native = &session.activities[native_index];
                        if let Some(completion) = native_terminal_completion(native) {
                            let native_line = native.first_observation().unwrap_or(line);
                            events.push((
                                (native_line, 1, order_index, usize::MAX, sequence),
                                ProjectedLifecycleEvent::Native { id, completion },
                            ));
                            sequence += 1;
                        }
                    }
                }
                ProjectedOperation::Poll(poll) => {
                    events.push((
                        (line, 0, order_index, op_index, sequence),
                        ProjectedLifecycleEvent::Poll {
                            invocation_index: activity_index,
                            op_index,
                            session_id: poll.session_id,
                            cell_id: poll.cell_id.clone(),
                            completion: poll_terminal_completion_projected(session, poll),
                        },
                    ));
                    sequence += 1;
                }
                _ => (),
            }
        }
    }
    events.sort_by_key(|(key, _)| *key);

    let mut started_by_key: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut poll_links: BTreeMap<(usize, usize), PollLinkState> = BTreeMap::new();
    for (_, event) in events {
        match event {
            ProjectedLifecycleEvent::Start { id } => {
                for key in &lifecycles[id].keys {
                    started_by_key.entry(key.clone()).or_default().push(id);
                }
            }
            ProjectedLifecycleEvent::Native { id, completion } => {
                lifecycles[id].completion = Some(completion);
                lifecycles[id].completion_native = true;
            }
            ProjectedLifecycleEvent::Poll {
                invocation_index,
                op_index,
                session_id,
                cell_id,
                completion,
            } => {
                let mut provided: Vec<Vec<usize>> = Vec::new();
                if let Some(session_id) = session_id {
                    let explicit = started_by_key
                        .get(&format!("s:{session_id}"))
                        .cloned()
                        .unwrap_or_default();
                    let candidates = if explicit.is_empty() {
                        started_by_key
                            .get(&format!("p:{session_id}"))
                            .cloned()
                            .unwrap_or_default()
                    } else {
                        explicit
                    };
                    provided.push(candidates);
                }
                if let Some(cell_id) = cell_id {
                    provided.push(
                        started_by_key
                            .get(&format!("c:{cell_id}"))
                            .cloned()
                            .unwrap_or_default(),
                    );
                }
                let mut ambiguous = false;
                let mut candidates: Vec<usize> = if provided.is_empty() {
                    Vec::new()
                } else if provided.len() == 1 {
                    provided[0].clone()
                } else if !provided[0].is_empty() && !provided[1].is_empty() {
                    let intersection: Vec<usize> = provided[0]
                        .iter()
                        .copied()
                        .filter(|id| provided[1].contains(id))
                        .collect();
                    if intersection.is_empty() {
                        ambiguous = true;
                    }
                    intersection
                } else if !provided[0].is_empty() {
                    provided[0].clone()
                } else {
                    provided[1].clone()
                };
                candidates.sort_unstable();
                candidates.dedup();
                let active: Vec<usize> = candidates
                    .iter()
                    .copied()
                    .filter(|id| lifecycles[*id].completion.is_none())
                    .collect();
                let reference = |id: usize| {
                    let invocation_index = lifecycles[id].invocation_index;
                    PollReference {
                        invocation_id: session.activities[invocation_index].id.clone(),
                        invocation_index: Some(invocation_index),
                        native_id: lifecycles[id]
                            .native_index
                            .map(|index| session.activities[index].id.clone()),
                        native_index: lifecycles[id].native_index,
                        process_id: lifecycles[id].process_id.clone(),
                    }
                };
                let (state, target) = if ambiguous {
                    (PollLinkState::Ambiguous, None)
                } else if active.len() == 1 {
                    let id = active[0];
                    (PollLinkState::Resolved(reference(id)), Some((id, true)))
                } else if active.len() > 1 {
                    (PollLinkState::Ambiguous, None)
                } else {
                    let completed: Vec<usize> = candidates
                        .iter()
                        .copied()
                        .filter(|id| lifecycles[*id].completion.is_some())
                        .collect();
                    if completed.len() == 1 {
                        let id = completed[0];
                        (PollLinkState::Resolved(reference(id)), Some((id, false)))
                    } else if completed.len() > 1 {
                        (PollLinkState::Ambiguous, None)
                    } else {
                        (PollLinkState::Unresolved, None)
                    }
                };
                poll_links.insert((invocation_index, op_index), state);
                if let Some((id, active_target)) = target {
                    if active_target && !lifecycles[id].completion_native {
                        if let Some(completion) = completion {
                            if lifecycles[id].completion.is_none() {
                                lifecycles[id].completion = Some(completion);
                            }
                        }
                    }
                }
            }
        }
    }

    let mut command_states: BTreeMap<(usize, usize), CommandLifecycleState> = BTreeMap::new();
    for ((invocation_index, op_index), id) in lifecycle_by_command {
        let state = match &lifecycles[id].completion {
            Some(completion) => CommandLifecycleState::Completed(completion.clone()),
            None => CommandLifecycleState::Running,
        };
        command_states.insert((invocation_index, op_index), state);
    }
    for (&activity_index, execution) in projections.iter_mut() {
        for (op_index, operation) in execution.operations.iter_mut().enumerate() {
            match operation {
                ProjectedOperation::Command(command) => {
                    command.lifecycle = command_states
                        .get(&(activity_index, op_index))
                        .cloned()
                        .unwrap_or(CommandLifecycleState::Absent);
                    command.status = projected_command_status(session, command);
                    command.exit_code = projected_command_exit_code(session, command);
                }
                ProjectedOperation::Poll(poll) => {
                    poll.link = poll_links
                        .get(&(activity_index, op_index))
                        .cloned()
                        .unwrap_or(PollLinkState::Unresolved);
                    poll.status = projected_poll_status(session, poll);
                }
                _ => (),
            }
        }
    }
    for (&activity_index, execution) in projections.iter_mut() {
        let activity = &session.activities[activity_index];
        if activity.kind == Kind::Retrieval || execution.operations.is_empty() {
            execution.status = super::semantic::status(activity);
            continue;
        }
        let wrapper_status = execution
            .wrapper
            .as_ref()
            .and_then(|wrapper| wrapper.status);
        let mut running = false;
        let mut failed = false;
        let mut cancelled = false;
        let mut incomplete = false;
        let mut completed = false;
        let mut unknown = false;
        let mut considered = 0usize;
        for operation in &execution.operations {
            let status = match operation {
                ProjectedOperation::Command(command) => Some(command.status),
                ProjectedOperation::Poll(poll) => Some(poll.status),
                ProjectedOperation::Question(question) => {
                    if question.result.is_some() {
                        Some(Status::Completed)
                    } else if execution.parsed_from_script {
                        Some(Status::Unknown)
                    } else {
                        Some(Status::Running)
                    }
                }
                ProjectedOperation::Sleep(sleep) => {
                    if let Some(done) = sleep.completed {
                        Some(if done {
                            Status::Completed
                        } else {
                            Status::Failed
                        })
                    } else if sleep.result.is_some() {
                        Some(Status::Completed)
                    } else if execution.parsed_from_script {
                        Some(Status::Unknown)
                    } else {
                        Some(Status::Running)
                    }
                }
                ProjectedOperation::Write(write) => {
                    if write.result.is_some() || wrapper_status == Some(Status::Completed) {
                        Some(Status::Completed)
                    } else if execution.parsed_from_script {
                        Some(Status::Unknown)
                    } else {
                        Some(Status::Running)
                    }
                }
                ProjectedOperation::Generic(_) => Some(Status::Unknown),
                ProjectedOperation::Approval(_) | ProjectedOperation::Unsupported(_) => None,
            };
            let Some(status) = status else {
                continue;
            };
            considered += 1;
            match status {
                Status::Running => running = true,
                Status::Failed => failed = true,
                Status::Cancelled => cancelled = true,
                Status::Incomplete => incomplete = true,
                Status::Completed => completed = true,
                Status::Unknown => unknown = true,
            }
        }
        execution.status = if considered == 0 {
            super::semantic::status(activity)
        } else if running || wrapper_status == Some(Status::Running) {
            Status::Running
        } else if failed || wrapper_status == Some(Status::Failed) {
            Status::Failed
        } else if cancelled || wrapper_status == Some(Status::Cancelled) {
            Status::Cancelled
        } else if incomplete {
            Status::Incomplete
        } else if completed && !unknown {
            Status::Completed
        } else {
            Status::Unknown
        };
    }
}

pub(crate) fn analyze_all_executions(
    session: &Session,
    execution_order: &[usize],
    commands_by_execution: &BTreeMap<usize, Vec<(usize, Evidence)>>,
) -> BTreeMap<usize, ProjectedExecution> {
    let mut prepared: BTreeMap<usize, PreparedActivity<'_>> = BTreeMap::new();
    for (index, activity) in session.activities.iter().enumerate() {
        if matches!(activity.kind, Kind::Tool | Kind::Retrieval) {
            prepared.insert(index, prepare_activity(session, index));
        }
    }
    let mut tool_indices: Vec<usize> = prepared
        .keys()
        .copied()
        .filter(|&index| session.activities[index].kind == Kind::Tool)
        .collect();
    tool_indices.sort_by_key(|&index| {
        (
            session.activities[index]
                .first_observation()
                .unwrap_or(usize::MAX),
            index,
        )
    });
    let mut forward_store = Store::new();
    let mut projections: BTreeMap<usize, ProjectedExecution> = BTreeMap::new();
    let mut pos = 0usize;
    while pos < tool_indices.len() {
        let line = session.activities[tool_indices[pos]]
            .first_observation()
            .unwrap_or(usize::MAX);
        let mut end = pos + 1;
        while end < tool_indices.len()
            && session.activities[tool_indices[end]]
                .first_observation()
                .unwrap_or(usize::MAX)
                == line
        {
            end += 1;
        }
        let group: Vec<usize> = tool_indices[pos..end].to_vec();
        let base_store = forward_store.clone();
        let mut completed: Vec<(&str, Store)> = Vec::new();
        for index in group {
            let prep = prepared.remove(&index).expect("tool was prepared");
            let exec_input = prep.exec_input.map(|(input, _)| input);
            let wrap_completed = prep.wrap_completed;
            let (projected, post_store) =
                analyze_projected_one(session, prep, &base_store, commands_by_execution);
            projections.insert(index, projected);
            if let (Some(input), Some(store)) = (exec_input, post_store) {
                if wrap_completed {
                    completed.push((input, store));
                }
            }
        }
        if completed.len() == 1 {
            let (_, store) = completed.remove(0);
            forward_store = store;
        } else if completed.len() > 1 {
            for (input, _) in completed {
                let _ = parse_js_operations(input, &mut forward_store);
            }
        }
        pos = end;
    }
    let empty_store = Store::new();
    for (index, prep) in prepared {
        let (projected, _) =
            analyze_projected_one(session, prep, &empty_store, commands_by_execution);
        projections.insert(index, projected);
    }
    apply_projected_lifecycle(session, execution_order, &mut projections);
    projections
}

fn materialize_detail<'a>(
    session: &'a Session,
    execution: &'a ProjectedExecution,
    operation: &'a ProjectedOperation,
) -> OperationDetail<'a> {
    let invocation = &session.activities[execution.activity_index];
    match operation {
        ProjectedOperation::Command(command) => {
            let native = command
                .native_index
                .and_then(|native_index| session.activities.get(native_index))
                .map(|activity| activity.as_ref());
            let result = command
                .result
                .as_ref()
                .map(|result| materialize_result(session, result));
            OperationDetail::Command(CommandOperation {
                session,
                invocation,
                parsed_from_script: command.parsed_from_script,
                recovered_native: command.recovered_native,
                native,
                recorded_script: command.recorded_script.clone(),
                parsed_script: command.parsed_script.clone(),
                cwd: command.cwd.clone(),
                arguments: command.arguments.clone(),
                approval: command.approval.clone(),
                result,
                yielded_session_id: command.yielded_session_id,
                invocation_evidence: command.invocation_evidence,
                projected_lifecycle: Some(command.lifecycle.clone()),
                projected_status: Some(command.status),
                projected_exit_code: command.exit_code,
            })
        }
        ProjectedOperation::Poll(poll) => {
            let result = poll
                .result
                .as_ref()
                .map(|result| materialize_result(session, result));
            OperationDetail::Poll(PollOperation {
                session,
                invocation,
                parsed_from_script: poll.parsed_from_script,
                kind: poll.kind,
                session_id: poll.session_id,
                cell_id: poll.cell_id.clone(),
                chars: poll.chars.clone(),
                terminate: poll.terminate,
                arguments: poll.arguments.clone(),
                result,
                invocation_evidence: poll.invocation_evidence,
                projected_link: Some(poll.link.clone()),
                projected_status: Some(poll.status),
            })
        }
        ProjectedOperation::Question(question) => {
            let result = question
                .result
                .as_ref()
                .map(|result| materialize_result(session, result));
            OperationDetail::Question(QuestionOperation {
                questions: question.questions.clone(),
                state: question.state,
                accepted: question.accepted,
                answer: question.answer.clone(),
                arguments: question.arguments.clone(),
                result,
                invocation_evidence: question.invocation_evidence,
            })
        }
        ProjectedOperation::Approval(approval) => OperationDetail::Approval(approval.clone()),
        ProjectedOperation::Sleep(sleep) => {
            let result = sleep
                .result
                .as_ref()
                .map(|result| materialize_result(session, result));
            OperationDetail::Sleep(SleepOperation {
                duration_ms: sleep.duration_ms,
                elapsed: sleep.elapsed,
                arguments: sleep.arguments.clone(),
                result,
                completed: sleep.completed,
                invocation_evidence: sleep.invocation_evidence,
            })
        }
        ProjectedOperation::Write(write) => {
            let result = write
                .result
                .as_ref()
                .map(|result| materialize_result(session, result));
            OperationDetail::Write(WriteOperation {
                label: write.label.clone(),
                body: write.body.clone(),
                arguments: write.arguments.clone(),
                result,
                invocation_evidence: write.invocation_evidence,
            })
        }
        ProjectedOperation::Generic(generic) => {
            let results = generic
                .results
                .iter()
                .map(|result| materialize_result(session, result))
                .collect();
            OperationDetail::Generic(GenericOperation {
                invocation,
                name: generic.name.clone(),
                arguments: generic.arguments.clone(),
                results,
                invocation_evidence: generic.invocation_evidence,
            })
        }
        ProjectedOperation::Unsupported(unsupported) => {
            OperationDetail::Unsupported(UnsupportedOperation {
                raw: unsupported.raw.resolve(session),
                reason: unsupported.reason,
                invocation_evidence: unsupported.invocation_evidence,
            })
        }
    }
}

fn recovered_provenance_lines(evidence: &[Evidence]) -> Vec<String> {
    let Some(&first) = evidence.first() else {
        return Vec::new();
    };
    let mixed = evidence.iter().any(|value| *value != first);
    let noun = if evidence.len() > 1 {
        "Recovered commands"
    } else {
        "Recovered command"
    };
    vec![if mixed {
        format!("{noun} · invocation-level evidence · expression ownership unresolved")
    } else {
        format!("{noun} · invocation-level evidence · {first:?} · expression ownership unresolved")
    }]
}

pub(crate) fn recovered_provenance_index(
    session: &Session,
    executions: &[ProjectedExecution],
    activity_by_id: &BTreeMap<String, usize>,
    execution_by_activity: &[Option<usize>],
) -> BTreeMap<String, Vec<String>> {
    let mut index: BTreeMap<String, Vec<String>> = BTreeMap::new();
    // An activity id that names an execution resolves to that execution's own
    // recovered commands, including an empty result, before any target scan.
    for (position, execution) in executions.iter().enumerate() {
        let activity_index = execution.activity_index;
        let invocation_id = &session.activities[activity_index].id;
        if activity_by_id.get(invocation_id).copied() != Some(activity_index)
            || execution_by_activity.get(activity_index).copied().flatten() != Some(position)
        {
            continue;
        }
        let all: Vec<Evidence> = execution
            .operations
            .iter()
            .filter_map(|operation| {
                let ProjectedOperation::Command(command) = operation else {
                    return None;
                };
                command
                    .recovered_native
                    .then_some(command.invocation_evidence)
            })
            .collect();
        index.insert(invocation_id.clone(), recovered_provenance_lines(&all));
    }
    // Otherwise the first execution in execution order with recovered native
    // evidence for the invocation or native activity id supplies the result.
    for execution in executions {
        let invocation_id = &session.activities[execution.activity_index].id;
        let mut all = Vec::new();
        let mut by_native: BTreeMap<&str, Vec<Evidence>> = BTreeMap::new();
        for operation in &execution.operations {
            let ProjectedOperation::Command(command) = operation else {
                continue;
            };
            if !command.recovered_native {
                continue;
            }
            let evidence = command.invocation_evidence;
            all.push(evidence);
            let native_id = command
                .native_index
                .and_then(|native_index| session.activities.get(native_index))
                .map(|activity| activity.id.as_str());
            if let Some(native_id) = native_id.filter(|native_id| *native_id != invocation_id) {
                by_native.entry(native_id).or_default().push(evidence);
            }
        }
        if !all.is_empty() && !index.contains_key(invocation_id) {
            index.insert(invocation_id.clone(), recovered_provenance_lines(&all));
        }
        for (target, evidence) in by_native {
            if !index.contains_key(target) {
                index.insert(target.to_owned(), recovered_provenance_lines(&evidence));
            }
        }
    }
    index
}

pub(crate) fn materialize_operations<'a>(
    session: &'a Session,
    execution: &'a ProjectedExecution,
) -> Vec<ExecutionOperation<'a>> {
    let invocation_id = session.activities[execution.activity_index].id.as_str();
    execution
        .operations
        .iter()
        .enumerate()
        .map(|(index, operation)| ExecutionOperation {
            index,
            invocation_id,
            source_line: execution.source_line,
            parsed_from_script: execution.parsed_from_script,
            detail: materialize_detail(session, execution, operation),
        })
        .collect()
}

pub(crate) fn materialize_unresolved_results<'a>(
    session: &'a Session,
    execution: &'a ProjectedExecution,
) -> Vec<OperationResult<'a>> {
    execution
        .unresolved_results
        .iter()
        .map(|result| materialize_result(session, result))
        .collect()
}

pub(crate) fn materialize_wrapper<'a>(
    session: &'a Session,
    execution: &'a ProjectedExecution,
) -> Option<ExecutionWrapper<'a>> {
    execution.wrapper.as_ref().map(|wrapper| ExecutionWrapper {
        status: wrapper.status,
        duration: wrapper.duration,
        text: Some(
            result_source_text(session, &wrapper.source)
                .expect("wrapper text source belongs to this session"),
        ),
        evidence: wrapper.evidence,
        line: result_source_line(session, &wrapper.source),
    })
}
