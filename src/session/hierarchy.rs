//! Presentation-independent Turn -> Round -> Execution hierarchy.
//!
//! Every resource borrows the installed [`Session`] snapshot. Ownership uses
//! native identities, recorded links and the existing input/output ownership
//! rules. Activities that cannot be attached unambiguously stay accessible in
//! the unassociated and ambiguous collections.

use super::access::{ActivityResource, ContextOccurrence, RoundResource, SessionAccess};
use super::semantic::{self, Content, DurationSource, Role, Status, Timing, Tokens};
use super::{
    Activity, ConsumptionAttribution, Evidence, Kind, Link, Observation, Occurrence, Round, Session,
};
use serde::Serialize;
use serde_json::Value;
#[allow(unused_imports)]
use std::collections::BTreeSet;
use std::time::Duration;

/// Observed state of one delegated turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum TurnState {
    Completed,
    Failed,
    Interrupted,
    Open,
}

/// Compatibility alias for consumers naming the turn state an outcome.
pub type TurnOutcome = TurnState;

impl TurnState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Interrupted => "interrupted",
            Self::Open => "open",
        }
    }
    pub fn is_terminal(self) -> bool {
        self != Self::Open
    }
    pub fn is_open(self) -> bool {
        self == Self::Open
    }
}

/// Explicit aggregate of recorded round usage, counted once per round.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct UsageSummary {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cached_input: Option<u64>,
    pub cache_write: Option<u64>,
    pub reasoning: Option<u64>,
    pub total: Option<u64>,
    pub rounds_total: usize,
    pub rounds_with_usage: usize,
    pub rounds_missing_usage: usize,
    pub partial_fields: bool,
    pub partial: bool,
}

impl UsageSummary {
    pub fn tokens(&self) -> Tokens {
        Tokens {
            input: self.input,
            output: self.output,
            cached_input: self.cached_input,
            cache_write: self.cache_write,
            reasoning: self.reasoning,
            total: self.total,
        }
    }
    pub fn is_available(&self) -> bool {
        self.rounds_with_usage > 0
    }
    pub fn is_partial(&self) -> bool {
        self.partial
    }
    pub fn is_complete(&self) -> bool {
        self.rounds_total > 0 && !self.partial
    }
    pub fn missing_rounds(&self) -> usize {
        self.rounds_missing_usage
    }
}

fn add_token(total: &mut Option<u64>, value: Option<u64>, partial: &mut bool) {
    match value {
        Some(value) => *total = Some(total.unwrap_or(0).saturating_add(value)),
        None => *partial = true,
    }
}

pub(crate) fn summarize_usage<'a>(rounds: impl IntoIterator<Item = &'a Round>) -> UsageSummary {
    let mut summary = UsageSummary::default();
    let mut core_fields_missing = false;
    let mut add_core = |total: &mut Option<u64>, value: Option<u64>, partial: &mut bool| {
        if value.is_none() {
            core_fields_missing = true;
        }
        add_token(total, value, partial);
    };
    for round in rounds {
        summary.rounds_total += 1;
        let Some(value) = round.usage.as_ref() else {
            summary.rounds_missing_usage += 1;
            continue;
        };
        summary.rounds_with_usage += 1;
        let tokens = semantic::tokens(value);
        add_core(
            &mut summary.input,
            tokens.input,
            &mut summary.partial_fields,
        );
        add_core(
            &mut summary.output,
            tokens.output,
            &mut summary.partial_fields,
        );
        add_token(
            &mut summary.cached_input,
            tokens.cached_input,
            &mut summary.partial_fields,
        );
        add_token(
            &mut summary.cache_write,
            tokens.cache_write,
            &mut summary.partial_fields,
        );
        add_token(
            &mut summary.reasoning,
            tokens.reasoning,
            &mut summary.partial_fields,
        );
        add_core(
            &mut summary.total,
            tokens.total,
            &mut summary.partial_fields,
        );
    }
    summary.partial = summary.rounds_missing_usage > 0 || core_fields_missing;
    summary
}

pub(crate) fn summarize_round_usage(round: &Round) -> UsageSummary {
    summarize_usage(std::iter::once(round))
}

use super::projection::{
    AssociationProjection, FinalAnswerProjection, OccurrenceLoc, RoundLinkProjection,
    TurnMessageProjection,
};

fn execution_resource_at<'a>(session: &'a Session, index: usize) -> ExecutionResource<'a> {
    ExecutionResource {
        session,
        activity: &session.activities[index],
        index,
    }
}

fn round_resource_at<'a>(session: &'a Session, round_index: usize) -> RoundResource<'a> {
    let projection = session.semantic_projection();
    let round = &projection.rounds[round_index];
    let model = &session.activities[round.activity_index];
    let round_data = model
        .round
        .as_ref()
        .expect("round projection references a round");
    RoundResource {
        session,
        model,
        model_index: round.activity_index,
        number: round.number,
        round: round_data,
    }
}

fn round_resource_for_activity<'a>(
    session: &'a Session,
    activity_index: usize,
) -> Option<RoundResource<'a>> {
    let projection = session.semantic_projection();
    let round_index = projection
        .round_by_activity
        .get(activity_index)
        .copied()
        .flatten()?;
    Some(round_resource_at(session, round_index))
}

pub(crate) fn round_resource<'a>(
    session: &'a Session,
    model: &'a Activity,
) -> Option<RoundResource<'a>> {
    let projection = session.semantic_projection();
    let index = projection.activity_index(&model.id)?;
    round_resource_for_activity(session, index)
}

fn turn_resource_at<'a>(session: &'a Session, turn_index: usize) -> TurnResource<'a> {
    let projection = session.semantic_projection();
    let turn = &projection.turns[turn_index];
    TurnResource {
        session,
        index: turn_index,
        id: turn.id.as_str(),
        number: turn.number,
        observations: session
            .turns
            .get(&turn.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]),
    }
}

fn turn_resource_for_id<'a>(session: &'a Session, id: &str) -> Option<TurnResource<'a>> {
    let projection = session.semantic_projection();
    let index = projection.turn_by_id.get(id).copied()?;
    Some(turn_resource_at(session, index))
}

/// Aggregate child counts for one turn. Commands are the native commands
/// associated with the turn's executions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct TurnCounts {
    pub rounds: usize,
    pub executions: usize,
    pub commands: usize,
}

/// One explicit final-answer message produced by a round.
#[derive(Clone, Copy)]
pub struct FinalAnswer<'a> {
    session: &'a Session,
    model: &'a Activity,
    occurrence: &'a Occurrence,
    activity: Option<&'a Activity>,
}

impl<'a> FinalAnswer<'a> {
    pub fn occurrence(&self) -> &'a Occurrence {
        self.occurrence
    }
    pub fn line(&self) -> usize {
        self.occurrence.line
    }
    pub fn content_id(&self) -> Option<&'a str> {
        self.occurrence.content_id.as_deref()
    }
    pub fn content(&self) -> Option<&'a Value> {
        self.occurrence
            .content_id
            .as_deref()
            .and_then(|id| self.session.content_value(id))
    }
    pub fn evidence(&self) -> Evidence {
        self.occurrence.evidence
    }
    pub fn phase(&self) -> Option<&'a str> {
        self.occurrence.phase.as_deref()
    }
    pub fn round_id(&self) -> &'a str {
        &self.model.id
    }
    pub fn round(&self) -> RoundResource<'a> {
        round_resource(self.session, self.model).expect("final answer model is a round")
    }
    pub fn activity(&self) -> Option<ActivityResource<'a>> {
        self.activity.map(|activity| {
            let projection = self.session.semantic_projection();
            let index = projection
                .activity_index(&activity.id)
                .expect("final answer activity belongs to this session");
            ActivityResource::at(self.session, index)
        })
    }
    pub fn activity_id(&self) -> Option<&'a str> {
        self.activity.map(|activity| activity.id.as_str())
    }
    pub fn semantic(&self) -> semantic::SemanticActivity<'a> {
        if let Some(activity) = self.activity {
            return self.session.project_activity(activity);
        }
        self.session.semantic_input(self.model, self.occurrence)
    }
}

fn final_answer_at<'a>(
    session: &'a Session,
    round_index: usize,
    answer: FinalAnswerProjection,
) -> FinalAnswer<'a> {
    let projection = session.semantic_projection();
    let round = &projection.rounds[round_index];
    let model = &session.activities[round.activity_index];
    let occurrence = &model.round.as_ref().expect("round activity").outputs[answer.output_index];
    FinalAnswer {
        session,
        model,
        occurrence,
        activity: answer
            .activity_index
            .map(|index| session.activities[index].as_ref()),
    }
}

/// One user request or steering message associated with a turn.
#[derive(Clone, Copy)]
pub struct TurnMessage<'a> {
    session: &'a Session,
    occurrence: &'a Occurrence,
    activity: Option<&'a Activity>,
    round: Option<&'a Activity>,
    round_evidence: Evidence,
}

impl<'a> TurnMessage<'a> {
    pub fn occurrence(&self) -> &'a Occurrence {
        self.occurrence
    }
    pub fn line(&self) -> usize {
        self.occurrence.line
    }
    pub fn role(&self) -> &'a str {
        &self.occurrence.role
    }
    pub fn content_id(&self) -> Option<&'a str> {
        self.occurrence.content_id.as_deref()
    }
    pub fn evidence(&self) -> Evidence {
        self.occurrence.evidence
    }
    pub fn phase(&self) -> Option<&'a str> {
        self.occurrence.phase.as_deref()
    }
    pub fn status(&self) -> Option<&'a str> {
        self.occurrence.status.as_deref()
    }
    pub fn reference(&self) -> Option<&'a str> {
        self.occurrence.reference.as_deref()
    }
    pub fn content(&self) -> Option<&'a Value> {
        self.occurrence
            .content_id
            .as_deref()
            .and_then(|id| self.session.content_value(id))
    }
    pub fn activity(&self) -> Option<ActivityResource<'a>> {
        self.activity.map(|activity| {
            let projection = self.session.semantic_projection();
            let index = projection
                .activity_index(&activity.id)
                .expect("turn message activity belongs to this session");
            ActivityResource::at(self.session, index)
        })
    }
    pub fn activity_id(&self) -> Option<&'a str> {
        self.activity.map(|activity| activity.id.as_str())
    }
    pub fn round(&self) -> Option<RoundResource<'a>> {
        self.round
            .and_then(|model| round_resource(self.session, model))
    }
    pub fn round_id(&self) -> Option<&'a str> {
        self.round.map(|model| model.id.as_str())
    }
    pub fn round_evidence(&self) -> Evidence {
        self.round_evidence
    }
    pub fn semantic(&self) -> semantic::SemanticActivity<'a> {
        if let Some(activity) = self.activity {
            return self.session.project_activity(activity);
        }
        let model = self
            .round
            .expect("unattached occurrence has its context round");
        self.session.semantic_input(model, self.occurrence)
    }
}

fn turn_message_at<'a>(session: &'a Session, message: &TurnMessageProjection) -> TurnMessage<'a> {
    let (occurrence, activity) = match message.occurrence {
        OccurrenceLoc::ActivityDetail {
            activity_index,
            detail_index,
        } => (
            &session.activities[activity_index].details[detail_index],
            message
                .activity_index
                .map(|index| session.activities[index].as_ref()),
        ),
        OccurrenceLoc::RoundInput {
            round_activity_index,
            input_index,
        } => {
            let model = &session.activities[round_activity_index];
            let round = model.round.as_ref().expect("round input has a model round");
            (&round.inputs[input_index], None)
        }
    };
    TurnMessage {
        session,
        occurrence,
        activity,
        round: message
            .round_activity_index
            .map(|index| session.activities[index].as_ref()),
        round_evidence: message.round_evidence,
    }
}

fn turn_messages_at<'a>(session: &'a Session, turn_index: usize) -> Vec<TurnMessage<'a>> {
    let projection = session.semantic_projection();
    projection.turns[turn_index]
        .messages
        .iter()
        .map(|message| turn_message_at(session, message))
        .collect()
}

/// Borrowed access to one delegated turn.
#[derive(Clone, Copy)]
pub struct TurnResource<'a> {
    session: &'a Session,
    index: usize,
    id: &'a str,
    number: usize,
    observations: &'a [Observation],
}

impl<'a> TurnResource<'a> {
    pub fn id(&self) -> &'a str {
        self.id
    }
    pub fn turn_id(&self) -> &'a str {
        self.id
    }
    pub fn number(&self) -> usize {
        self.number
    }
    pub fn observations(&self) -> &'a [Observation] {
        self.observations
    }
    pub fn records(&self) -> &'a [Observation] {
        self.observations
    }
    fn projected(&self) -> &'a super::projection::TurnProjection {
        &self.session.semantic_projection().turns[self.index]
    }
    pub fn state(&self) -> TurnState {
        self.projected().state
    }
    pub fn outcome(&self) -> TurnState {
        self.state()
    }
    pub fn status(&self) -> TurnState {
        self.state()
    }
    pub fn is_completed(&self) -> bool {
        self.state() == TurnState::Completed
    }
    pub fn is_failed(&self) -> bool {
        self.state() == TurnState::Failed
    }
    pub fn is_interrupted(&self) -> bool {
        self.state() == TurnState::Interrupted
    }
    pub fn is_open(&self) -> bool {
        self.state() == TurnState::Open
    }
    pub fn rounds(&self) -> impl Iterator<Item = RoundResource<'a>> + 'a {
        let session = self.session;
        let projection = session.semantic_projection();
        projection.turns[self.index]
            .rounds
            .iter()
            .copied()
            .map(move |round_index| round_resource_at(session, round_index))
    }
    pub fn round_ids(&self) -> impl Iterator<Item = &'a str> + 'a {
        self.rounds().map(|round| round.id())
    }
    pub fn executions(&self) -> impl Iterator<Item = ExecutionResource<'a>> + 'a {
        let session = self.session;
        let projection = session.semantic_projection();
        projection.turns[self.index]
            .executions
            .iter()
            .copied()
            .map(move |index| execution_resource_at(session, index))
    }
    /// Turn-owned standalone activities in chronological order. Rounds are
    /// exposed separately by [`Self::rounds`].
    pub fn activities(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        let session = self.session;
        let projection = session.semantic_projection();
        projection.turns[self.index]
            .activities
            .iter()
            .copied()
            .map(move |index| ActivityResource::at(session, index))
    }
    pub fn standalone_activities(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        self.activities()
    }
    pub fn counts(&self) -> TurnCounts {
        self.projected().counts
    }
    pub fn round_count(&self) -> usize {
        self.counts().rounds
    }
    pub fn execution_count(&self) -> usize {
        self.counts().executions
    }
    pub fn command_count(&self) -> usize {
        self.counts().commands
    }
    pub fn final_answers(&self) -> impl Iterator<Item = FinalAnswer<'a>> + 'a {
        let session = self.session;
        let projection = session.semantic_projection();
        projection.turns[self.index]
            .final_answers
            .iter()
            .copied()
            .map(move |(round_index, answer)| final_answer_at(session, round_index, answer))
            .collect::<Vec<_>>()
            .into_iter()
    }
    pub fn final_answer(&self) -> Option<FinalAnswer<'a>> {
        self.final_answers().last()
    }
    pub fn requests(&self) -> impl Iterator<Item = TurnMessage<'a>> + 'a {
        turn_messages_at(self.session, self.index).into_iter()
    }
    pub fn initial_request(&self) -> Option<TurnMessage<'a>> {
        turn_messages_at(self.session, self.index)
            .into_iter()
            .next()
    }
    pub fn request(&self) -> Option<TurnMessage<'a>> {
        self.initial_request()
    }
    pub fn steering(&self) -> impl Iterator<Item = TurnMessage<'a>> + 'a {
        turn_messages_at(self.session, self.index)
            .into_iter()
            .skip(1)
    }
    pub fn usage_summary(&self) -> UsageSummary {
        self.projected().usage
    }
    pub fn usage(&self) -> Option<UsageSummary> {
        let summary = self.usage_summary();
        summary.is_available().then_some(summary)
    }
    pub fn started_at_ms(&self) -> Option<u64> {
        self.projected().started_at_ms
    }
    pub fn completed_at_ms(&self) -> Option<u64> {
        self.projected().completed_at_ms
    }
    pub fn duration(&self) -> Option<(Duration, DurationSource)> {
        self.projected().duration
    }
    pub fn markdown(&self) -> String {
        self.session.markdown().turn(self.id).unwrap_or_default()
    }
    pub fn timing(&self) -> Timing<'a> {
        let projected = self.projected();
        let first = self
            .observations
            .first()
            .and_then(|observation| observation.observed_at.as_deref());
        let last = self
            .observations
            .last()
            .and_then(|observation| observation.observed_at.as_deref());
        Timing {
            first_observed: first,
            last_observed: last,
            started_at_ms: projected.started_at_ms,
            completed_at_ms: projected.completed_at_ms,
            duration: projected.duration.map(|(duration, _)| duration),
            first_token: None,
        }
    }
}

/// One consuming-inference relationship for an execution result.
///
/// The originating execution stays owned by its producing round. This resource
/// separately records which inference received the result as new input and
/// whether that relationship was recorded in the round input list, inferred
/// from accounting evidence, or ambiguous.
#[derive(Clone, Copy)]
pub struct ResultConsumption<'a> {
    round: Option<RoundResource<'a>>,
    attribution: ConsumptionAttribution,
    result_line: Option<usize>,
}

impl std::fmt::Debug for ResultConsumption<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ResultConsumption")
            .field("round_id", &self.round_id())
            .field("attribution", &self.attribution)
            .field("result_line", &self.result_line)
            .finish()
    }
}

impl<'a> ResultConsumption<'a> {
    pub fn round(&self) -> Option<RoundResource<'a>> {
        self.round
    }
    pub fn round_id(&self) -> Option<&'a str> {
        self.round.map(|round| round.id())
    }
    pub fn attribution(&self) -> ConsumptionAttribution {
        self.attribution
    }
    pub fn result_line(&self) -> Option<usize> {
        self.result_line
    }
}

/// Borrowed access to one model-issued tool invocation (including gev retrieval).
#[derive(Clone, Copy)]
pub struct ExecutionResource<'a> {
    session: &'a Session,
    activity: &'a Activity,
    index: usize,
}

impl<'a> ExecutionResource<'a> {
    pub fn id(&self) -> &'a str {
        &self.activity.id
    }
    pub fn execution_id(&self) -> &'a str {
        &self.activity.id
    }
    pub fn activity(&self) -> ActivityResource<'a> {
        ActivityResource::at(self.session, self.index)
    }
    pub fn kind(&self) -> &'a Kind {
        &self.activity.kind
    }
    pub fn turn(&self) -> Option<&'a str> {
        self.activity.turn.as_deref()
    }
    pub fn invocation_id(&self) -> Option<String> {
        self.activity.records.iter().rev().find_map(|record| {
            super::id(record.native.get("invocation_id").unwrap_or(&Value::Null))
                .or_else(|| super::id(record.native.get("call_id").unwrap_or(&Value::Null)))
                .or_else(|| {
                    super::id(
                        record
                            .native
                            .get("provider_call_id")
                            .unwrap_or(&Value::Null),
                    )
                })
                .or_else(|| super::id(record.native.get("retrieval_id").unwrap_or(&Value::Null)))
        })
    }
    pub fn call_id(&self) -> Option<String> {
        self.activity.records.iter().rev().find_map(|record| {
            super::id(
                record
                    .native
                    .get("provider_call_id")
                    .unwrap_or(&Value::Null),
            )
            .or_else(|| super::id(record.native.get("call_id").unwrap_or(&Value::Null)))
        })
    }
    pub fn retrieval_id(&self) -> Option<String> {
        self.activity
            .records
            .iter()
            .rev()
            .find_map(|record| super::id(record.native.get("retrieval_id").unwrap_or(&Value::Null)))
    }
    pub fn invocation(&self) -> Option<&'a Value> {
        let occurrence = self
            .activity
            .details
            .iter()
            .find(|occurrence| occurrence.role.ends_with("_call"))?;
        self.session
            .content_value(occurrence.content_id.as_deref()?)
    }
    pub fn arguments(&self) -> Option<&'a Value> {
        let invocation = self.invocation()?;
        invocation
            .get("arguments")
            .filter(|value| !value.is_null())
            .or_else(|| invocation.get("input").filter(|value| !value.is_null()))
    }
    pub fn result(&self) -> Option<&'a Value> {
        let occurrence = self.activity.details.iter().rev().find(|occurrence| {
            occurrence.role.ends_with("_output") || self.activity.kind == Kind::Retrieval
        })?;
        self.session
            .content_value(occurrence.content_id.as_deref()?)
    }
    fn projected(&self) -> Option<&'a super::operations::ProjectedExecution> {
        self.session.semantic_projection().execution(self.index)
    }
    pub fn status(&self) -> Status {
        self.projected()
            .map(|execution| execution.status())
            .unwrap_or_else(|| semantic::status(self.activity))
    }
    pub fn outcome(&self) -> Status {
        self.status()
    }
    pub fn operations(
        &self,
    ) -> impl Iterator<Item = super::operations::ExecutionOperation<'a>> + 'a {
        let operations = self
            .projected()
            .map(|execution| super::operations::materialize_operations(self.session, execution))
            .unwrap_or_default();
        operations.into_iter()
    }
    pub fn operation_count(&self) -> usize {
        self.operations().count()
    }
    /// Provenance notice for recovered invocation-level native commands.
    #[cfg(test)]
    pub(crate) fn recovered_command_provenance(&self) -> Vec<String> {
        self.recovered_provenance(None)
    }
    #[cfg(test)]
    pub(crate) fn recovered_command_provenance_for(&self, activity_id: &str) -> Vec<String> {
        self.recovered_provenance(Some(activity_id))
    }
    #[cfg(test)]
    fn recovered_provenance(&self, activity_id: Option<&str>) -> Vec<String> {
        let recovered: Vec<Evidence> = self
            .operations()
            .filter_map(|operation| {
                let command = operation.command()?;
                if !command.is_recovered_native() {
                    return None;
                }
                if let Some(id) = activity_id {
                    let matches_native = command.native().is_some_and(|native| native.id() == id);
                    let matches_invocation = command.invocation().id() == id;
                    if !matches_native && !matches_invocation {
                        return None;
                    }
                }
                Some(command.invocation_evidence())
            })
            .collect();
        let Some(&first) = recovered.first() else {
            return Vec::new();
        };
        let mixed = recovered.iter().any(|evidence| *evidence != first);
        let noun = if recovered.len() > 1 {
            "Recovered commands"
        } else {
            "Recovered command"
        };
        vec![if mixed {
            format!("{noun} · invocation-level evidence · expression ownership unresolved")
        } else {
            format!(
                "{noun} · invocation-level evidence · {first:?} · expression ownership unresolved"
            )
        }]
    }
    /// Recorded results whose operation ownership could not be established.
    pub fn unresolved_results(&self) -> Vec<super::operations::OperationResult<'a>> {
        self.projected()
            .map(|execution| {
                super::operations::materialize_unresolved_results(self.session, execution)
            })
            .unwrap_or_default()
    }
    pub fn wrapper(&self) -> Option<super::operations::ExecutionWrapper<'a>> {
        self.projected()
            .and_then(|execution| super::operations::materialize_wrapper(self.session, execution))
    }
    pub fn wrapper_status(&self) -> Option<Status> {
        self.wrapper().and_then(|wrapper| wrapper.status())
    }
    pub fn wrapper_duration(&self) -> Option<Duration> {
        self.wrapper().and_then(|wrapper| wrapper.duration())
    }
    pub fn approval_operations(
        &self,
    ) -> impl Iterator<Item = super::operations::ExecutionOperation<'a>> + 'a {
        self.operations()
            .filter(|operation| operation.kind() == super::operations::OperationKind::Approval)
    }
    pub fn approval_requests(
        &self,
    ) -> impl Iterator<Item = super::operations::ExecutionOperation<'a>> + 'a {
        self.approval_operations()
    }
    pub fn approvals(
        &self,
    ) -> impl Iterator<Item = super::operations::ExecutionOperation<'a>> + 'a {
        self.approval_operations()
    }
    pub fn poll_operations(
        &self,
    ) -> impl Iterator<Item = super::operations::ExecutionOperation<'a>> + 'a {
        self.operations()
            .filter(|operation| operation.kind() == super::operations::OperationKind::Poll)
    }
    pub fn question_operations(
        &self,
    ) -> impl Iterator<Item = super::operations::ExecutionOperation<'a>> + 'a {
        self.operations()
            .filter(|operation| operation.kind() == super::operations::OperationKind::Question)
    }
    pub fn timing(&self) -> Timing<'a> {
        semantic::timing(self.activity)
    }
    pub fn duration(&self) -> Option<(Duration, DurationSource)> {
        self.activity().duration()
    }
    fn round_link(&self) -> &'a RoundLinkProjection {
        self.session.semantic_projection().round_link(self.index)
    }
    pub fn round_id(&self) -> Option<&'a str> {
        self.round_link()
            .round_activity_index
            .map(|index| self.session.activities[index].id.as_str())
    }
    pub fn round(&self) -> Option<RoundResource<'a>> {
        let round_activity_index = self.round_link().round_activity_index?;
        round_resource_for_activity(self.session, round_activity_index)
    }
    pub fn parent_round(&self) -> Option<RoundResource<'a>> {
        self.round()
    }
    pub fn association_evidence(&self) -> Evidence {
        self.round_link().evidence
    }
    pub fn round_evidence(&self) -> Evidence {
        self.association_evidence()
    }
    pub fn parent_evidence(&self) -> Evidence {
        self.association_evidence()
    }
    /// Evidence for the execution-to-parent association.
    pub fn evidence(&self) -> Evidence {
        self.association_evidence()
    }
    pub fn invocation_evidence(&self) -> Evidence {
        self.activity
            .details
            .iter()
            .find(|occurrence| occurrence.role.ends_with("_call"))
            .map(|occurrence| occurrence.evidence)
            .unwrap_or_else(|| {
                if self.activity.kind == Kind::Retrieval && !self.activity.records.is_empty() {
                    Evidence::Recorded
                } else {
                    Evidence::Unavailable
                }
            })
    }
    pub fn result_evidence(&self) -> Option<Evidence> {
        self.activity
            .details
            .iter()
            .rev()
            .find(|occurrence| {
                occurrence.role.ends_with("_output") || self.activity.kind == Kind::Retrieval
            })
            .map(|occurrence| occurrence.evidence)
    }
    /// Consuming-inference relationships for this execution's result content,
    /// separate from its originating round ownership.
    pub fn result_consumers(&self) -> Vec<ResultConsumption<'a>> {
        let projection = self.session.semantic_projection();
        let Some(entries) = projection.result_consumptions.get(&self.index) else {
            return Vec::new();
        };
        entries
            .iter()
            .map(|entry| ResultConsumption {
                round: entry
                    .consumer_round_index
                    .map(|round_index| round_resource_at(self.session, round_index)),
                attribution: entry.attribution,
                result_line: self
                    .activity
                    .details
                    .get(entry.result_detail_index)
                    .map(|occurrence| occurrence.line),
            })
            .collect()
    }
    pub fn consuming_rounds(&self) -> impl Iterator<Item = RoundResource<'a>> + 'a {
        self.result_consumers()
            .into_iter()
            .filter_map(|consumption| consumption.round())
            .collect::<Vec<_>>()
            .into_iter()
    }
    pub fn result_consumption_ambiguous(&self) -> bool {
        self.result_consumers()
            .iter()
            .any(|consumption| consumption.attribution() == ConsumptionAttribution::Ambiguous)
    }
    pub fn records(&self) -> &'a [Observation] {
        &self.activity.records
    }
    pub fn links(&self) -> &'a [Link] {
        &self.activity.links
    }
    pub fn gaps(&self) -> &'a [String] {
        &self.activity.gaps
    }
    pub fn details(&self) -> &'a [Occurrence] {
        &self.activity.details
    }
    pub fn semantic(&self) -> semantic::SemanticActivity<'a> {
        self.activity().semantic()
    }
    pub fn content(&self) -> Content<'a> {
        self.activity().content()
    }
    fn command_rows(&self) -> &'a [(usize, Evidence)] {
        self.session
            .semantic_projection()
            .commands_by_execution
            .get(&self.index)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
    pub fn commands(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        let session = self.session;
        self.command_rows()
            .iter()
            .map(move |&(index, _)| ActivityResource::at(session, index))
    }
    pub fn commands_with_evidence(
        &self,
    ) -> impl Iterator<Item = (ActivityResource<'a>, Evidence)> + 'a {
        let session = self.session;
        self.command_rows()
            .iter()
            .map(move |&(index, evidence)| (ActivityResource::at(session, index), evidence))
    }
    pub fn command_ids(&self) -> impl Iterator<Item = &'a str> + 'a {
        self.command_rows()
            .iter()
            .map(|&(index, _)| self.session.activities[index].id.as_str())
    }
    pub fn command_count(&self) -> usize {
        self.command_rows().len()
    }
    pub fn markdown(&self) -> String {
        self.session
            .markdown()
            .execution_detail(self.id())
            .unwrap_or_default()
    }
}

/// One chronological child of a round: a recorded context occurrence, a
/// standalone round-owned activity, or an execution.
#[derive(Clone, Copy)]
pub enum RoundChild<'a> {
    Input(ContextOccurrence<'a>),
    Output(ContextOccurrence<'a>),
    Activity(ActivityResource<'a>),
    Execution(ExecutionResource<'a>),
}

impl<'a> RoundChild<'a> {
    pub fn line(&self) -> Option<usize> {
        match self {
            Self::Input(occurrence) | Self::Output(occurrence) => Some(occurrence.line()),
            Self::Activity(activity) => activity
                .details()
                .iter()
                .map(|occurrence| occurrence.line)
                .min()
                .or_else(|| activity.activity().first_observation()),
            Self::Execution(execution) => execution
                .details()
                .iter()
                .map(|occurrence| occurrence.line)
                .min()
                .or_else(|| execution.records().first().map(|record| record.line)),
        }
    }
}

impl<'a> RoundResource<'a> {
    pub(crate) fn gev_answer_end(&self) -> Option<&'a super::Observation> {
        let end = self
            .model()
            .records()
            .iter()
            .rfind(|record| record.event == "request_end")?;
        let request = super::id(end.native.get("request_id")?)?;
        let turn = self.parent_turn()?;
        let turn_end = turn
            .records()
            .iter()
            .rfind(|record| record.event == "turn_end")?;
        let answer_request = super::id(turn_end.native.get("answer_request_id")?)?;
        (request == answer_request).then_some(turn_end)
    }

    fn projected(&self) -> &'a super::projection::RoundProjection {
        let projection = self.session.semantic_projection();
        let round_index = projection
            .round_by_activity
            .get(self.model_index)
            .copied()
            .flatten()
            .expect("round resource has a round projection");
        &projection.rounds[round_index]
    }
    pub fn turn_id(&self) -> Option<&'a str> {
        self.model.turn.as_deref()
    }
    pub fn timing(&self) -> Timing<'a> {
        self.model().timing()
    }
    pub fn duration(&self) -> Option<(Duration, DurationSource)> {
        self.model().duration()
    }
    pub fn reasoning(&self) -> impl Iterator<Item = ContextOccurrence<'a>> + 'a {
        self.outputs()
            .filter(|occurrence| occurrence.role() == "reasoning")
    }
    pub fn commentary(&self) -> impl Iterator<Item = ContextOccurrence<'a>> + 'a {
        self.outputs()
            .filter(|occurrence| Session::role(occurrence.occurrence()) == Role::Commentary)
    }
    pub fn has_usage(&self) -> bool {
        self.round().usage.is_some()
    }
    pub fn usage_summary(&self) -> UsageSummary {
        self.projected().usage
    }
    pub fn has_outputs(&self) -> bool {
        !self.round().outputs.is_empty()
    }
    pub fn response_content_available(&self) -> bool {
        self.has_outputs()
    }
    pub fn executions(&self) -> impl Iterator<Item = ExecutionResource<'a>> + 'a {
        let session = self.session;
        let projection = session.semantic_projection();
        let round_index = projection
            .round_by_activity
            .get(self.model_index)
            .copied()
            .flatten()
            .expect("round resource has a round projection");
        projection.rounds[round_index]
            .executions
            .iter()
            .copied()
            .map(move |index| execution_resource_at(session, index))
    }
    pub fn parent_turn(&self) -> Option<TurnResource<'a>> {
        turn_resource_for_id(self.session, self.model.turn.as_deref()?)
    }
    pub fn turn_resource(&self) -> Option<TurnResource<'a>> {
        self.parent_turn()
    }
    pub fn owned_activities(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        let session = self.session;
        let projected = self.projected();
        projected
            .owned_all
            .iter()
            .copied()
            .map(move |index| ActivityResource::at(session, index))
            .collect::<Vec<_>>()
            .into_iter()
    }
    pub fn input_activities(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        let session = self.session;
        let projected = self.projected();
        projected
            .owned_input
            .iter()
            .copied()
            .map(move |index| ActivityResource::at(session, index))
            .collect::<Vec<_>>()
            .into_iter()
    }
    pub fn output_activities(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        let session = self.session;
        let projected = self.projected();
        projected
            .owned_output
            .iter()
            .copied()
            .map(move |index| ActivityResource::at(session, index))
            .collect::<Vec<_>>()
            .into_iter()
    }
    /// Standalone activities definitively owned by this round but not absorbed
    /// as input/output members and not executions (exposed by `executions`).
    pub fn standalone_activities(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        let session = self.session;
        let projected = self.projected();
        projected
            .standalone
            .iter()
            .copied()
            .map(move |index| ActivityResource::at(session, index))
            .collect::<Vec<_>>()
            .into_iter()
    }
    /// Explicit final-answer occurrences produced by this round.
    pub fn final_answers(&self) -> impl Iterator<Item = FinalAnswer<'a>> + 'a {
        let session = self.session;
        let projection = session.semantic_projection();
        let round_index = projection
            .round_by_activity
            .get(self.model_index)
            .copied()
            .flatten()
            .expect("round resource has a round projection");
        projection.rounds[round_index]
            .final_answers
            .iter()
            .copied()
            .map(move |answer| final_answer_at(session, round_index, answer))
            .collect::<Vec<_>>()
            .into_iter()
    }
    pub fn final_answer(&self) -> Option<FinalAnswer<'a>> {
        self.final_answers().last()
    }
    /// Chronologically interleaved round children: context occurrences,
    /// standalone round-owned activities and executions.
    pub fn children(&self) -> impl Iterator<Item = RoundChild<'a>> + 'a {
        let mut rows: Vec<((usize, u8, usize), RoundChild<'a>)> = Vec::new();
        for (index, occurrence) in self.inputs().enumerate() {
            rows.push(((occurrence.line(), 0, index), RoundChild::Input(occurrence)));
        }
        for (index, activity) in self.standalone_activities().enumerate() {
            let line = activity
                .details()
                .iter()
                .map(|occurrence| occurrence.line)
                .min()
                .or_else(|| activity.activity().first_observation())
                .unwrap_or(usize::MAX);
            rows.push(((line, 1, index), RoundChild::Activity(activity)));
        }
        for (index, occurrence) in self.outputs().enumerate() {
            rows.push((
                (occurrence.line(), 2, index),
                RoundChild::Output(occurrence),
            ));
        }
        for (index, execution) in self.executions().enumerate() {
            let line = execution
                .details()
                .iter()
                .map(|occurrence| occurrence.line)
                .min()
                .or_else(|| execution.records().first().map(|record| record.line))
                .unwrap_or(usize::MAX);
            rows.push(((line, 3, index), RoundChild::Execution(execution)));
        }
        rows.sort_by_key(|(key, _)| *key);
        rows.into_iter()
            .map(|(_, child)| child)
            .collect::<Vec<_>>()
            .into_iter()
    }
}

impl<'a> SessionAccess<'a> {
    /// Turns in chronological order.
    pub fn turns(&self) -> impl Iterator<Item = TurnResource<'a>> + 'a {
        let session = self.session;
        let projection = session.semantic_projection();
        (0..projection.turns.len()).map(move |index| turn_resource_at(session, index))
    }
    pub fn turn_ids(&self) -> impl Iterator<Item = &'a str> + 'a {
        self.turns().map(|turn| turn.id())
    }
    pub fn turn(&self, id: &str) -> Option<TurnResource<'a>> {
        turn_resource_for_id(self.session, id)
    }
    /// Model-issued executions (tool invocations and gev retrieval) in order.
    pub fn executions(&self) -> impl Iterator<Item = ExecutionResource<'a>> + 'a {
        let session = self.session;
        let projection = session.semantic_projection();
        projection
            .executions
            .iter()
            .map(|execution| execution.activity_index)
            .collect::<Vec<_>>()
            .into_iter()
            .map(move |index| execution_resource_at(session, index))
    }
    pub fn execution(&self, id: &str) -> Option<ExecutionResource<'a>> {
        let projection = self.session.semantic_projection();
        let index = projection.activity_index(id)?;
        projection.execution(index)?;
        Some(execution_resource_at(self.session, index))
    }
    pub fn execution_at(&self, index: usize) -> Option<ExecutionResource<'a>> {
        let projection = self.session.semantic_projection();
        projection
            .executions
            .get(index)
            .map(|execution| execution_resource_at(self.session, execution.activity_index))
    }
    pub fn unassociated_activities(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        let session = self.session;
        let projection = session.semantic_projection();
        projection
            .unassociated
            .iter()
            .copied()
            .map(move |index| ActivityResource::at(session, index))
    }
    pub fn unassociated(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        self.unassociated_activities()
    }
    pub fn ambiguous_activities(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        let session = self.session;
        let projection = session.semantic_projection();
        projection
            .ambiguous
            .iter()
            .copied()
            .map(move |index| ActivityResource::at(session, index))
    }
    pub fn ambiguous(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        self.ambiguous_activities()
    }
    pub fn usage_summary(&self) -> UsageSummary {
        self.session.semantic_projection().usage
    }
    pub fn usage(&self) -> Option<UsageSummary> {
        let summary = self.usage_summary();
        summary.is_available().then_some(summary)
    }
}

impl<'a> ActivityResource<'a> {
    fn association(&self) -> &'a AssociationProjection {
        self.session.semantic_projection().association(self.index)
    }
    pub fn owner_round_id(&self) -> Option<&'a str> {
        let activity = self.activity();
        if activity.round.is_some() && activity.kind == Kind::Model {
            return Some(&activity.id);
        }
        let state = self.association();
        if state.ambiguous {
            return None;
        }
        state
            .round_activity_index
            .map(|index| self.session.activities[index].id.as_str())
    }
    pub fn owner_round(&self) -> Option<RoundResource<'a>> {
        if self.activity().round.is_some() && self.activity().kind == Kind::Model {
            return round_resource_for_activity(self.session, self.index);
        }
        let state = self.association();
        if state.ambiguous {
            return None;
        }
        round_resource_for_activity(self.session, state.round_activity_index?)
    }
    pub fn owner_turn_id(&self) -> Option<&'a str> {
        let state = self.association();
        if state.ambiguous {
            return None;
        }
        state
            .turn_index
            .map(|index| self.session.semantic_projection().turns[index].id.as_str())
    }
    pub fn owner_turn(&self) -> Option<TurnResource<'a>> {
        let index = self.association().turn_index?;
        if self.association().ambiguous {
            return None;
        }
        Some(turn_resource_at(self.session, index))
    }
}

#[cfg(test)]
mod tests;
