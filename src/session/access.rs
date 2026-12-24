//! Structured, presentation-independent access to authoritative session data.
//!
//! Every accessor borrows the installed [`Session`] snapshot instead of cloning
//! histories or rendering text. Activities and round-specific Context
//! occurrences remain distinct resources with their own stable identity.

use super::semantic::{self, Content, SemanticActivity, Status, Timing, Tokens};
use super::{
    Activity, ConsumptionAttribution, Evidence, Kind, Link, Observation, Occurrence, Round, Session,
};
use serde_json::Value;
use std::time::Duration;

/// Lightweight, borrowed session header information.
#[derive(Clone, Debug)]
pub struct SessionInfo<'a> {
    pub source: &'a str,
    pub session_id: Option<&'a str>,
    pub thread_id: Option<&'a str>,
    pub metadata: &'a super::SessionMetadata,
    pub activity_count: usize,
    pub round_count: usize,
    pub turn_count: usize,
    pub execution_count: usize,
    pub diagnostic_count: usize,
}

/// One session diagnostic location and message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Diagnostic<'a> {
    pub line: usize,
    pub message: &'a str,
}

/// Which side of a model round an occurrence belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextDirection {
    Input,
    Output,
}

/// An occurrence attached to an activity's own detail list.
#[derive(Clone, Copy)]
pub struct OccurrenceResource<'a> {
    session: &'a Session,
    occurrence: &'a Occurrence,
}

impl<'a> OccurrenceResource<'a> {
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
    /// The authoritative content value for this occurrence, when recorded.
    pub fn content(&self) -> Option<&'a Value> {
        self.occurrence
            .content_id
            .as_deref()
            .and_then(|id| self.session.content_value(id))
    }
}

/// Borrowed access to one activity's structured fields and full content.
#[derive(Clone, Copy)]
pub struct ActivityResource<'a> {
    pub(super) session: &'a Session,
    pub(super) activity: &'a Activity,
    pub(super) index: usize,
}

impl<'a> ActivityResource<'a> {
    pub(super) fn at(session: &'a Session, index: usize) -> Self {
        Self {
            session,
            activity: session.activities[index].as_ref(),
            index,
        }
    }
    pub(super) fn from_ref(session: &'a Session, activity: &'a Activity) -> Self {
        let index = session
            .semantic_projection()
            .activity_index(&activity.id)
            .or_else(|| {
                session
                    .activities
                    .iter()
                    .position(|a| std::ptr::eq(a.as_ref(), activity))
            })
            .unwrap_or(0);
        Self {
            session,
            activity,
            index,
        }
    }
    pub fn activity(&self) -> &'a Activity {
        self.activity
    }
    pub fn session(&self) -> &'a Session {
        self.session
    }
    pub fn id(&self) -> &'a str {
        &self.activity.id
    }
    pub fn kind(&self) -> &'a Kind {
        &self.activity.kind
    }
    pub fn turn(&self) -> Option<&'a str> {
        self.activity.turn.as_deref()
    }
    pub fn status(&self) -> Status {
        semantic::status(self.activity)
    }
    pub fn timing(&self) -> Timing<'a> {
        semantic::timing(self.activity)
    }
    pub fn duration(&self) -> Option<(Duration, semantic::DurationSource)> {
        let timing = self.timing();
        if let Some(duration) = timing.duration {
            return Some((duration, semantic::DurationSource::Recorded));
        }
        if let (Some(start), Some(end)) = (timing.started_at_ms, timing.completed_at_ms) {
            if let Some(ms) = end.checked_sub(start) {
                return Some((
                    Duration::from_millis(ms),
                    semantic::DurationSource::Timestamps,
                ));
            }
        }
        if self.activity.kind == Kind::Tool {
            let view = self.semantic();
            return view.duration();
        }
        None
    }
    pub fn model_name(&self) -> Option<&'a str> {
        self.activity
            .records
            .iter()
            .rev()
            .find_map(|record| record.native.get("model")?.as_str())
    }
    pub fn usage(&self) -> Option<Tokens> {
        self.activity
            .round
            .as_ref()?
            .usage
            .as_ref()
            .map(semantic::tokens)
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
    pub fn occurrences(&self) -> impl Iterator<Item = OccurrenceResource<'a>> + 'a {
        let session = self.session;
        self.activity
            .details
            .iter()
            .map(move |occurrence| OccurrenceResource {
                session,
                occurrence,
            })
    }
    pub fn round(&self) -> Option<&'a Round> {
        self.activity.round.as_ref()
    }
    /// One-based position among model rounds in authoritative ingestion order.
    pub fn round_number(&self) -> Option<usize> {
        self.activity.round.as_ref()?;
        Some(
            self.session
                .activities
                .iter()
                .take_while(|activity| activity.id != self.activity.id)
                .filter(|activity| activity.round.is_some())
                .count()
                + 1,
        )
    }
    /// The complete typed semantic view of this activity.
    pub fn semantic(&self) -> SemanticActivity<'a> {
        self.session.project_activity(self.activity)
    }
    /// The complete typed content of this activity.
    pub fn content(&self) -> Content<'a> {
        self.semantic().content
    }
    pub fn raw_record(&self, line: usize) -> Option<&'a Value> {
        self.session.raw_record_value(line)
    }
    /// Markdown document for this activity, including its metadata and evidence.
    pub fn markdown(&self) -> String {
        super::MarkdownSerializer::new(self.session)
            .activity(&self.activity.id)
            .expect("activity belongs to this session")
    }
    /// Markdown for just this activity's content, without the outer metadata.
    pub fn content_markdown(&self) -> String {
        super::MarkdownSerializer::new(self.session)
            .activity_content(&self.activity.id)
            .expect("activity belongs to this session")
    }
}

/// Borrowed access to one model round and its ordered occurrences.
#[derive(Clone, Copy)]
pub struct RoundResource<'a> {
    pub(super) session: &'a Session,
    pub(super) model: &'a Activity,
    pub(super) model_index: usize,
    pub(super) number: usize,
    pub(super) round: &'a Round,
}

impl<'a> RoundResource<'a> {
    pub fn id(&self) -> &'a str {
        &self.model.id
    }
    pub fn number(&self) -> usize {
        self.number
    }
    pub fn model(&self) -> ActivityResource<'a> {
        ActivityResource::at(self.session, self.model_index)
    }
    pub fn turn(&self) -> Option<&'a str> {
        self.model.turn.as_deref()
    }
    pub fn round(&self) -> &'a Round {
        self.round
    }
    pub fn response_id(&self) -> Option<&'a str> {
        self.round.response_id.as_deref()
    }
    pub fn window(&self) -> Option<&'a str> {
        self.round.window.as_deref()
    }
    pub fn sampled_through(&self) -> Option<u64> {
        self.round.sampled_through
    }
    pub fn gaps(&self) -> &'a [String] {
        &self.round.gaps
    }
    pub fn usage_value(&self) -> Option<&'a Value> {
        self.round.usage.as_ref()
    }
    pub fn usage(&self) -> Option<Tokens> {
        self.round.usage.as_ref().map(semantic::tokens)
    }
    pub fn inputs(&self) -> impl Iterator<Item = ContextOccurrence<'a>> + 'a {
        let session = self.session;
        let model = self.model;
        let number = self.number;
        self.round
            .inputs
            .iter()
            .enumerate()
            .map(move |(index, occurrence)| ContextOccurrence {
                session,
                model,
                round_number: number,
                direction: ContextDirection::Input,
                index,
                occurrence,
            })
    }
    pub fn outputs(&self) -> impl Iterator<Item = ContextOccurrence<'a>> + 'a {
        let session = self.session;
        let model = self.model;
        let number = self.number;
        self.round
            .outputs
            .iter()
            .enumerate()
            .map(move |(index, occurrence)| ContextOccurrence {
                session,
                model,
                round_number: number,
                direction: ContextDirection::Output,
                index,
                occurrence,
            })
    }
    /// Inputs newly consumed by this inference, in recorded semantic order.
    ///
    /// Recorded inputs follow the round's sampled/request input list; an
    /// inferred consumption (for a usage-only inference without a sampled
    /// input list) is exposed through the shared resource relationship rather
    /// than fabricated into the recorded input list.
    pub fn consumed_inputs(&self) -> impl Iterator<Item = ConsumedInput<'a>> + 'a {
        let session = self.session;
        let model = self.model;
        let number = self.number;
        let projection = session.semantic_projection();
        let round_index = projection
            .round_by_activity
            .get(self.model_index)
            .copied()
            .flatten()
            .expect("round resource has a round projection");
        let rows: Vec<ConsumedInput<'a>> = projection.rounds[round_index]
            .consumed_inputs
            .iter()
            .filter_map(|entry| {
                let (occurrence, input_index, origin) = match entry.source {
                    super::projection::ConsumedInputSource::RoundInput { input_index } => (
                        self.round.inputs.get(input_index)?,
                        Some(input_index),
                        entry
                            .origin_execution_activity_index
                            .and_then(|index| session.activities.get(index)),
                    ),
                    super::projection::ConsumedInputSource::ExecutionResult {
                        execution_activity_index,
                        detail_index,
                    } => {
                        let activity = session.activities.get(execution_activity_index)?;
                        (activity.details.get(detail_index)?, None, Some(activity))
                    }
                };
                Some(ConsumedInput {
                    session,
                    model,
                    round_number: number,
                    occurrence,
                    attribution: entry.attribution,
                    input_index,
                    origin_execution: origin.map(|activity| activity.as_ref()),
                })
            })
            .collect();
        rows.into_iter()
    }
    pub fn occurrence(
        &self,
        direction: ContextDirection,
        index: usize,
    ) -> Option<ContextOccurrence<'a>> {
        let occurrences = match direction {
            ContextDirection::Input => &self.round.inputs,
            ContextDirection::Output => &self.round.outputs,
        };
        occurrences.get(index).map(|occurrence| ContextOccurrence {
            session: self.session,
            model: self.model,
            round_number: self.number,
            direction,
            index,
            occurrence,
        })
    }
    pub fn markdown(&self) -> String {
        super::MarkdownSerializer::new(self.session)
            .context_round(&self.model.id)
            .expect("round belongs to this session")
    }
}

/// One retained occurrence in a specific model round.
///
/// This is deliberately distinct from [`ActivityResource`]: the same recorded
/// content can appear as an original activity and as repeated input occurrences
/// in later rounds, each with its own round, direction, position, line and
/// evidence.
#[derive(Clone, Copy)]
pub struct ContextOccurrence<'a> {
    session: &'a Session,
    model: &'a Activity,
    round_number: usize,
    direction: ContextDirection,
    index: usize,
    occurrence: &'a Occurrence,
}

impl<'a> ContextOccurrence<'a> {
    pub fn round_id(&self) -> &'a str {
        &self.model.id
    }
    pub fn round_number(&self) -> usize {
        self.round_number
    }
    pub fn direction(&self) -> ContextDirection {
        self.direction
    }
    /// Zero-based position within the round's direction list.
    pub fn index(&self) -> usize {
        self.index
    }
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
    /// The first context interval the occurrence is anchored to, using the same
    /// anchoring rule as the Context projection (history reference or
    /// compaction replacement boundary).
    pub fn origin(&self) -> Option<usize> {
        let anchored = self.occurrence.reference.is_some()
            || self.session.activities.iter().any(|activity| {
                activity.kind == Kind::Compaction
                    && activity
                        .records
                        .iter()
                        .any(|record| record.line == self.occurrence.line)
            });
        anchored.then(|| {
            self.session
                .activities
                .iter()
                .filter(|activity| {
                    activity.round.is_some()
                        && activity
                            .records
                            .first()
                            .is_some_and(|record| record.line <= self.occurrence.line)
                })
                .count()
        })
    }
    /// The earliest round whose inputs retained this referenced occurrence.
    pub fn prior(&self) -> Option<usize> {
        self.occurrence.reference.as_ref()?;
        let mut number = 0usize;
        for activity in &self.session.activities {
            let Some(round) = &activity.round else {
                continue;
            };
            number += 1;
            if number > self.round_number {
                break;
            }
            if round
                .inputs
                .iter()
                .any(|input| input.reference.is_some() && input.line == self.occurrence.line)
            {
                return Some(number);
            }
        }
        None
    }
    pub fn content(&self) -> Option<&'a Value> {
        self.occurrence
            .content_id
            .as_deref()
            .and_then(|id| self.session.content_value(id))
    }
    /// Typed semantic content projected for this occurrence alone.
    pub fn semantic(&self) -> SemanticActivity<'a> {
        self.session.semantic_input(self.model, self.occurrence)
    }
    pub fn markdown(&self) -> String {
        super::MarkdownSerializer::new(self.session)
            .context_occurrence(self.round_id(), self.direction, self.index)
            .expect("occurrence belongs to this session")
    }
    pub fn content_markdown(&self) -> String {
        super::MarkdownSerializer::new(self.session)
            .context_occurrence_content(self.round_id(), self.direction, self.index)
            .expect("occurrence belongs to this session")
    }
}

/// One newly consumed input of a model inference through the shared resource
/// relationship. Recorded inputs come from the round's recorded/sampled input
/// list; inferred consumption comes from recorded execution ownership and
/// accounting evidence for a usage-only inference.
#[derive(Clone, Copy)]
pub struct ConsumedInput<'a> {
    session: &'a Session,
    model: &'a Activity,
    round_number: usize,
    occurrence: &'a Occurrence,
    attribution: ConsumptionAttribution,
    input_index: Option<usize>,
    origin_execution: Option<&'a Activity>,
}

impl<'a> ConsumedInput<'a> {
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
        if self.attribution == ConsumptionAttribution::Inferred {
            Evidence::Inferred
        } else {
            self.occurrence.evidence
        }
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
    pub fn round_number(&self) -> usize {
        self.round_number
    }
    pub fn attribution(&self) -> ConsumptionAttribution {
        self.attribution
    }
    pub fn is_inferred(&self) -> bool {
        self.attribution == ConsumptionAttribution::Inferred
    }
    /// Position in the round's recorded/sampled input list, when present.
    pub fn recorded_input_index(&self) -> Option<usize> {
        self.input_index
    }
    /// The originating execution that produced this tool result, when known.
    pub fn origin_execution(&self) -> Option<ActivityResource<'a>> {
        self.origin_execution
            .map(|activity| ActivityResource::from_ref(self.session, activity))
    }
    pub fn origin_execution_id(&self) -> Option<&'a str> {
        self.origin_execution.map(|activity| activity.id.as_str())
    }
    /// Typed semantic content projected for this consumed input alone.
    pub fn semantic(&self) -> SemanticActivity<'a> {
        self.session.semantic_input(self.model, self.occurrence)
    }
}

/// A borrowed, presentation-independent view of one session snapshot.
#[derive(Clone, Copy)]
pub struct SessionAccess<'a> {
    pub(super) session: &'a Session,
}

impl<'a> SessionAccess<'a> {
    pub fn new(session: &'a Session) -> Self {
        Self { session }
    }
    pub fn session(&self) -> &'a Session {
        self.session
    }
    pub fn info(&self) -> SessionInfo<'a> {
        let projection = self.session.semantic_projection();
        SessionInfo {
            source: &self.session.source,
            session_id: self.session.session_id.as_deref(),
            thread_id: self.session.thread_id.as_deref(),
            metadata: &self.session.metadata,
            activity_count: self.session.activities.len(),
            round_count: projection.rounds.len(),
            turn_count: projection.turns.len(),
            execution_count: projection.executions.len(),
            diagnostic_count: self.session.diagnostics.len(),
        }
    }
    pub fn diagnostics(&self) -> impl Iterator<Item = Diagnostic<'a>> + 'a {
        self.session
            .diagnostics
            .iter()
            .map(|(line, message)| Diagnostic {
                line: *line,
                message: message.as_str(),
            })
    }
    /// Activities in chronological Execution order, borrowing each activity.
    pub fn activities(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        let session: &'a Session = self.session;
        let projection = session.semantic_projection();
        projection
            .execution_order
            .iter()
            .copied()
            .map(move |index| ActivityResource::at(session, index))
    }
    pub fn activity_ids(&self) -> impl Iterator<Item = &'a str> + 'a {
        self.activities().map(|activity| activity.id())
    }
    pub fn activity(&self, id: &str) -> Option<ActivityResource<'a>> {
        let projection = self.session.semantic_projection();
        let index = projection.activity_index(id)?;
        Some(ActivityResource::at(self.session, index))
    }
    /// Activity at a zero-based slot in chronological Execution order.
    pub fn activity_at(&self, index: usize) -> Option<ActivityResource<'a>> {
        let projection = self.session.semantic_projection();
        let activity_index = *projection.execution_order.get(index)?;
        Some(ActivityResource::at(self.session, activity_index))
    }
    /// Model activities in authoritative round order, one-based numbered.
    pub fn rounds(&self) -> impl Iterator<Item = RoundResource<'a>> + 'a {
        let session = self.session;
        let projection = session.semantic_projection();
        projection
            .rounds
            .iter()
            .map(|round| {
                let model = &session.activities[round.activity_index];
                RoundResource {
                    session,
                    model,
                    model_index: round.activity_index,
                    number: round.number,
                    round: model.round.as_ref().expect("round activity"),
                }
            })
            .collect::<Vec<_>>()
            .into_iter()
    }
    pub fn round(&self, model_activity_id: &str) -> Option<RoundResource<'a>> {
        let projection = self.session.semantic_projection();
        let index = projection.activity_index(model_activity_id)?;
        let round_index = projection.round_by_activity.get(index).copied().flatten()?;
        let round = &projection.rounds[round_index];
        let model = &self.session.activities[round.activity_index];
        Some(RoundResource {
            session: self.session,
            model,
            model_index: round.activity_index,
            number: round.number,
            round: model.round.as_ref()?,
        })
    }
    pub fn context_occurrence(
        &self,
        round_id: &str,
        direction: ContextDirection,
        index: usize,
    ) -> Option<ContextOccurrence<'a>> {
        self.round(round_id)?.occurrence(direction, index)
    }
    pub fn content(&self, content_id: &str) -> Option<&'a Value> {
        self.session.content_value(content_id)
    }
    pub fn raw_record(&self, line: usize) -> Option<&'a Value> {
        self.session.raw_record_value(line)
    }
    pub fn markdown(&self) -> super::MarkdownSerializer<'a> {
        super::MarkdownSerializer::new(self.session)
    }
    pub fn markdown_activity(&self, id: &str) -> Option<String> {
        self.markdown().activity(id)
    }
    pub fn markdown_activity_content(&self, id: &str) -> Option<String> {
        self.markdown().activity_content(id)
    }
    pub fn markdown_execution(&self) -> String {
        self.markdown().execution()
    }
    pub fn markdown_context_round(&self, id: &str) -> Option<String> {
        self.markdown().context_round(id)
    }
    pub fn markdown_context_round_content(&self, id: &str) -> Option<String> {
        self.markdown().context_round_content(id)
    }
    pub fn markdown_context(&self) -> String {
        self.markdown().context()
    }
    pub fn markdown_context_occurrence(
        &self,
        round_id: &str,
        direction: ContextDirection,
        index: usize,
    ) -> Option<String> {
        self.markdown()
            .context_occurrence(round_id, direction, index)
    }
    pub fn markdown_context_occurrence_content(
        &self,
        round_id: &str,
        direction: ContextDirection,
        index: usize,
    ) -> Option<String> {
        self.markdown()
            .context_occurrence_content(round_id, direction, index)
    }
}

impl Session {
    /// Structured, presentation-independent access to this snapshot.
    pub fn access(&self) -> SessionAccess<'_> {
        SessionAccess::new(self)
    }
    /// Markdown serializer over this snapshot.
    pub fn markdown(&self) -> super::MarkdownSerializer<'_> {
        super::MarkdownSerializer::new(self)
    }
}
