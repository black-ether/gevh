//! Owned, presentation-independent semantic projection for one Session
//! snapshot revision. All relationships are stored as indexes into the
//! session's existing activities, occurrences and content.

use super::group::{self, MemberRelation};
use super::hierarchy::{summarize_round_usage, summarize_usage, TurnCounts, TurnState};
use super::operations::{self, ProjectedExecution};
use super::semantic::{self, Category, Content, DurationSource, Role};
use super::{
    Activity, ConsumptionAttribution, Evidence, Kind, Link, Observation, Occurrence, Session,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Duration;

#[derive(Clone, Debug)]
pub(crate) struct AssociationProjection {
    pub(crate) turn_index: Option<usize>,
    pub(crate) round_activity_index: Option<usize>,
    pub(crate) ambiguous: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct RoundLinkProjection {
    pub(crate) round_activity_index: Option<usize>,
    pub(crate) evidence: Evidence,
    pub(crate) ambiguous: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConsumedInputSource {
    RoundInput {
        input_index: usize,
    },
    ExecutionResult {
        execution_activity_index: usize,
        detail_index: usize,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct ConsumedInputProjection {
    pub(crate) source: ConsumedInputSource,
    pub(crate) attribution: ConsumptionAttribution,
    pub(crate) origin_execution_activity_index: Option<usize>,
}

#[derive(Clone, Debug)]
pub(crate) struct ResultConsumptionProjection {
    pub(crate) result_detail_index: usize,
    pub(crate) consumer_round_index: Option<usize>,
    pub(crate) attribution: ConsumptionAttribution,
}

#[derive(Clone, Debug)]
pub(crate) struct CommandParentProjection {
    pub(crate) parent_activity_index: Option<usize>,
    pub(crate) evidence: Evidence,
    pub(crate) ambiguous: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct FinalAnswerProjection {
    pub(crate) output_index: usize,
    pub(crate) activity_index: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum OccurrenceLoc {
    ActivityDetail {
        activity_index: usize,
        detail_index: usize,
    },
    RoundInput {
        round_activity_index: usize,
        input_index: usize,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct TurnMessageProjection {
    pub(crate) occurrence: OccurrenceLoc,
    pub(crate) activity_index: Option<usize>,
    pub(crate) round_activity_index: Option<usize>,
    pub(crate) round_evidence: Evidence,
}

#[derive(Clone, Debug)]
pub(crate) struct TurnProjection {
    pub(crate) id: String,
    pub(crate) number: usize,
    pub(crate) state: TurnState,
    pub(crate) rounds: Vec<usize>,
    pub(crate) executions: Vec<usize>,
    pub(crate) activities: Vec<usize>,
    pub(crate) counts: TurnCounts,
    pub(crate) final_answers: Vec<(usize, FinalAnswerProjection)>,
    pub(crate) messages: Vec<TurnMessageProjection>,
    pub(crate) usage: super::hierarchy::UsageSummary,
    pub(crate) started_at_ms: Option<u64>,
    pub(crate) completed_at_ms: Option<u64>,
    pub(crate) duration: Option<(Duration, DurationSource)>,
}

#[derive(Clone, Debug)]
pub(crate) struct RoundProjection {
    pub(crate) activity_index: usize,
    pub(crate) number: usize,
    pub(crate) executions: Vec<usize>,
    pub(crate) owned_all: Vec<usize>,
    pub(crate) owned_input: Vec<usize>,
    pub(crate) owned_output: Vec<usize>,
    pub(crate) standalone: Vec<usize>,
    pub(crate) final_answers: Vec<FinalAnswerProjection>,
    pub(crate) usage: super::hierarchy::UsageSummary,
    pub(crate) consumed_inputs: Vec<ConsumedInputProjection>,
}

pub(crate) struct SemanticProjection {
    pub(crate) execution_order: Vec<usize>,
    pub(crate) activity_by_id: BTreeMap<String, usize>,
    pub(crate) turns: Vec<TurnProjection>,
    pub(crate) turn_by_id: BTreeMap<String, usize>,
    pub(crate) rounds: Vec<RoundProjection>,
    pub(crate) round_by_activity: Vec<Option<usize>>,
    /// Earliest one-based round number whose inputs contained a referenced
    /// occurrence for a source line. Kept on the revision projection so both
    /// document access and Context presentation share one retention result.
    context_first_round: HashMap<usize, usize>,
    pub(crate) associations: Vec<AssociationProjection>,
    pub(crate) round_links: Vec<RoundLinkProjection>,
    pub(crate) unassociated: Vec<usize>,
    pub(crate) ambiguous: Vec<usize>,
    pub(crate) commands_by_execution: BTreeMap<usize, Vec<(usize, Evidence)>>,
    pub(crate) result_consumptions: BTreeMap<usize, Vec<ResultConsumptionProjection>>,
    pub(crate) executions: Vec<ProjectedExecution>,
    pub(crate) execution_by_activity: Vec<Option<usize>>,
    pub(crate) usage: super::hierarchy::UsageSummary,
    pub(crate) ownership: group::ActivityOwnership,
    progress_numbers: BTreeMap<usize, usize>,
    pub(crate) recovered_provenance: BTreeMap<String, Vec<String>>,
}

impl SemanticProjection {
    pub(crate) fn activity_index(&self, id: &str) -> Option<usize> {
        self.activity_by_id.get(id).copied()
    }
    pub(crate) fn execution(&self, activity_index: usize) -> Option<&ProjectedExecution> {
        self.execution_by_activity
            .get(activity_index)
            .copied()
            .flatten()
            .and_then(|index| self.executions.get(index))
    }
    pub(crate) fn round_link(&self, activity_index: usize) -> &RoundLinkProjection {
        &self.round_links[activity_index]
    }
    pub(crate) fn association(&self, activity_index: usize) -> &AssociationProjection {
        &self.associations[activity_index]
    }
    pub(crate) fn progress_number(&self, line: usize) -> Option<usize> {
        self.progress_numbers.get(&line).copied()
    }

    /// Whether one projected execution is a semantic Execution wall slot.
    /// Unassociated and ambiguous evidence stays in supplementary collections.
    fn execution_in_wall(&self, activity_index: usize) -> bool {
        if self
            .execution_by_activity
            .get(activity_index)
            .copied()
            .flatten()
            .is_none()
        {
            return false;
        }
        let Some(association) = self.associations.get(activity_index) else {
            return false;
        };
        !association.ambiguous
            && (association.turn_index.is_some() || association.round_activity_index.is_some())
    }

    /// Semantic Executions on the Execution wall, in canonical execution order.
    pub(crate) fn execution_wall_count(&self) -> usize {
        self.executions
            .iter()
            .filter(|execution| self.execution_in_wall(execution.activity_index))
            .count()
    }

    /// Activity index of one wall slot, resolved on demand from the existing
    /// execution projection without a duplicate index.
    pub(crate) fn execution_wall_activity(&self, slot: usize) -> Option<usize> {
        self.executions
            .iter()
            .filter(|execution| self.execution_in_wall(execution.activity_index))
            .nth(slot)
            .map(|execution| execution.activity_index)
    }

    /// Wall slot of an existing execution activity identity.
    pub(crate) fn execution_wall_slot(&self, activity_index: usize) -> Option<usize> {
        if !self.execution_in_wall(activity_index) {
            return None;
        }
        self.executions
            .iter()
            .filter(|execution| self.execution_in_wall(execution.activity_index))
            .position(|execution| execution.activity_index == activity_index)
    }

    pub(crate) fn execution_wall_slot_for_id(&self, id: &str) -> Option<usize> {
        let activity_index = self.activity_index(id)?;
        self.execution_wall_slot(activity_index)
    }
    /// Earliest round whose inputs retained a referenced occurrence of `line`,
    /// provided it is strictly earlier than `round_number`.
    ///
    /// Retention follows existing source-line/reference evidence, not equal
    /// content. It is not reset by compaction; replacement occurrences without
    /// references never qualify.
    pub(crate) fn prior_round(&self, line: usize, round_number: usize) -> Option<usize> {
        self.context_first_round
            .get(&line)
            .copied()
            .filter(|&first| first < round_number)
    }
}

fn time_ms(raw: &str) -> Option<u64> {
    if let Ok(ms) = raw.parse::<i64>() {
        return u64::try_from(ms).ok();
    }
    let ts =
        time::OffsetDateTime::parse(raw, &time::format_description::well_known::Rfc3339).ok()?;
    u64::try_from(ts.unix_timestamp_nanos() / 1_000_000).ok()
}

fn observation_ms(observation: &Observation) -> Option<u64> {
    observation.observed_at.as_deref().and_then(time_ms)
}

fn observation_duration(observation: &Observation) -> Option<Duration> {
    if let Some(ms) = observation.duration_ms {
        return Some(Duration::from_millis(ms));
    }
    let duration = observation.native.get("duration")?;
    let nanos = duration["nanos"].as_u64()?;
    if nanos >= 1_000_000_000 {
        return None;
    }
    Some(Duration::new(duration["secs"].as_u64()?, nanos as u32))
}

fn activity_first_ms(activity: &Activity) -> Option<u64> {
    activity
        .records
        .iter()
        .filter_map(observation_ms)
        .min()
        .or_else(|| {
            activity
                .records
                .iter()
                .find_map(|r| r.native.get("started_at_ms")?.as_u64())
        })
}

fn activity_last_ms(activity: &Activity) -> Option<u64> {
    activity
        .records
        .iter()
        .filter_map(observation_ms)
        .max()
        .or_else(|| {
            activity
                .records
                .iter()
                .find_map(|r| r.native.get("completed_at_ms")?.as_u64())
        })
}

fn is_execution(activity: &Activity) -> bool {
    matches!(activity.kind, Kind::Tool | Kind::Retrieval)
}

fn turn_explicit_state(observation: &Observation) -> Option<TurnState> {
    ["outcome", "status", "reason"].into_iter().find_map(|key| {
        observation
            .native
            .get(key)
            .and_then(Value::as_str)
            .and_then(parse_turn_state)
    })
}

fn is_turn_terminal_event(event: &str) -> bool {
    matches!(
        event,
        "task_complete" | "turn_aborted" | "task_aborted" | "interrupted" | "turn_end" | "task_end"
    )
}

fn terminal_turn_state(observation: &Observation) -> TurnState {
    let explicit = turn_explicit_state(observation).filter(|state| *state != TurnState::Open);
    match observation.event.as_str() {
        "turn_aborted" | "task_aborted" | "interrupted" => match explicit {
            Some(TurnState::Failed) => TurnState::Failed,
            Some(TurnState::Completed) => TurnState::Interrupted,
            _ => TurnState::Interrupted,
        },
        _ => explicit.unwrap_or(TurnState::Completed),
    }
}

fn turn_terminal_observation(observations: &[Observation]) -> Option<&Observation> {
    observations
        .iter()
        .rev()
        .find(|observation| is_turn_terminal_event(&observation.event))
}

fn turn_state(observations: &[Observation]) -> TurnState {
    let terminal: Vec<TurnState> = observations
        .iter()
        .filter(|observation| is_turn_terminal_event(&observation.event))
        .map(terminal_turn_state)
        .collect();
    if !terminal.is_empty() {
        if terminal.contains(&TurnState::Failed) {
            return TurnState::Failed;
        }
        if terminal.contains(&TurnState::Interrupted) {
            return TurnState::Interrupted;
        }
        return TurnState::Completed;
    }
    for observation in observations.iter().rev() {
        if let Some(state) = turn_explicit_state(observation) {
            if state != TurnState::Open {
                return state;
            }
        }
    }
    TurnState::Open
}

fn parse_turn_state(value: &str) -> Option<TurnState> {
    Some(match value {
        "completed" | "complete" | "success" | "succeeded" | "answered" | "ok" => {
            TurnState::Completed
        }
        "failed" | "failure" | "error" | "timeout" | "timed_out" => TurnState::Failed,
        "cancelled" | "canceled" | "aborted" | "interrupted" => TurnState::Interrupted,
        "running" | "in_progress" | "open" | "started" => TurnState::Open,
        _ => return None,
    })
}

fn activity_is_user_request(
    session: &Session,
    activity: &Activity,
    occurrence: &Occurrence,
) -> bool {
    if occurrence.role != "user" {
        return false;
    }
    let view = session.project_activity(activity);
    let Content::Message(message) = view.content else {
        return false;
    };
    semantic::message_category(message.role, &semantic::message_text(&message))
        == Category::UserInput
}

fn input_is_user_request(session: &Session, model: &Activity, occurrence: &Occurrence) -> bool {
    if occurrence.role != "user" {
        return false;
    }
    let view = session.semantic_input(model, occurrence);
    let Content::Message(message) = view.content else {
        return false;
    };
    semantic::message_category(message.role, &semantic::message_text(&message))
        == Category::UserInput
}

fn occurrence_belongs_to_other_turn(
    session: &Session,
    occurrence: &Occurrence,
    turn_id: &str,
) -> bool {
    session.activities.iter().any(|activity| {
        activity.kind == Kind::User
            && activity.turn.as_deref().is_some_and(|turn| turn != turn_id)
            && activity.details.iter().any(|detail| {
                detail.line == occurrence.line
                    && detail.role == occurrence.role
                    && (detail.content_id == occurrence.content_id
                        || detail.reference == occurrence.reference)
            })
    })
}

#[cfg(test)]
fn same_membership(a: &Occurrence, b: &Occurrence) -> bool {
    if a.reference.is_some() || b.reference.is_some() {
        a.reference == b.reference && a.line == b.line && a.role == b.role
    } else {
        a.line == b.line
            && a.role == b.role
            && a.content_id.is_some()
            && a.content_id == b.content_id
    }
}

#[cfg(test)]
fn same_retained_occurrence(session: &Session, a: &Occurrence, b: &Occurrence) -> bool {
    if same_membership(a, b) {
        return true;
    }
    // gev records each request's complete message snapshot on a fresh record
    // line. Identical messages in later requests are retained history, not new
    // inputs. Tool outputs are identified by their call reference and content,
    // so a repeated snapshot stays retained while a reused call ID with new
    // content is still consumed.
    if !session.source.starts_with("gev:")
        || a.role != b.role
        || a.role == "result"
        || a.content_id.is_none()
        || a.content_id != b.content_id
    {
        return false;
    }
    if a.role.ends_with("_output") {
        a.reference.is_some() && a.reference == b.reference
    } else {
        !b.role.ends_with("_output")
    }
}

/// Borrowed `same_membership` key. Reference-bearing occurrences match only
/// reference-bearing occurrences with the same reference/line/role; otherwise
/// only content-bearing occurrence matches with the same content ID/line/role.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum MembershipKey<'a> {
    Reference {
        reference: &'a str,
        line: usize,
        role: &'a str,
    },
    Content {
        content_id: &'a str,
        line: usize,
        role: &'a str,
    },
}

fn membership_key(occurrence: &Occurrence) -> Option<MembershipKey<'_>> {
    if let Some(reference) = occurrence.reference.as_deref() {
        Some(MembershipKey::Reference {
            reference,
            line: occurrence.line,
            role: occurrence.role.as_str(),
        })
    } else {
        occurrence
            .content_id
            .as_deref()
            .map(|content_id| MembershipKey::Content {
                content_id,
                line: occurrence.line,
                role: occurrence.role.as_str(),
            })
    }
}

/// Borrowed key for the gev retained-history rule: identical messages are
/// retained across request snapshots by role and content ID. Tool outputs also
/// require their call reference so duplicate text from different calls stays
/// distinct; tool results without a reference are not retained.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct RetainedOccurrenceKey<'a> {
    role: &'a str,
    content_id: &'a str,
    reference: Option<&'a str>,
}

fn retained_occurrence_key(
    occurrence: &Occurrence,
    gev: bool,
) -> Option<RetainedOccurrenceKey<'_>> {
    if !gev || occurrence.role == "result" {
        return None;
    }
    let content_id = occurrence.content_id.as_deref()?;
    let reference = if occurrence.role.ends_with("_output") {
        Some(occurrence.reference.as_deref()?)
    } else {
        None
    };
    Some(RetainedOccurrenceKey {
        role: occurrence.role.as_str(),
        content_id,
        reference,
    })
}

struct SeenOccurrences<'a> {
    membership: HashSet<MembershipKey<'a>>,
    retained: HashSet<RetainedOccurrenceKey<'a>>,
}

impl<'a> SeenOccurrences<'a> {
    fn new() -> Self {
        Self {
            membership: HashSet::new(),
            retained: HashSet::new(),
        }
    }

    fn contains(&self, occurrence: &Occurrence, gev: bool) -> bool {
        if membership_key(occurrence).is_some_and(|key| self.membership.contains(&key)) {
            return true;
        }
        retained_occurrence_key(occurrence, gev).is_some_and(|key| self.retained.contains(&key))
    }

    fn insert(&mut self, occurrence: &'a Occurrence, gev: bool) {
        if let Some(key) = membership_key(occurrence) {
            self.membership.insert(key);
        }
        if let Some(key) = retained_occurrence_key(occurrence, gev) {
            self.retained.insert(key);
        }
    }
}

fn add_consumption(
    map: &mut BTreeMap<usize, Vec<ResultConsumptionProjection>>,
    execution_index: usize,
    entry: ResultConsumptionProjection,
) {
    let rows = map.entry(execution_index).or_default();
    if !rows.iter().any(|row| {
        row.result_detail_index == entry.result_detail_index
            && row.consumer_round_index == entry.consumer_round_index
            && row.attribution == entry.attribution
    }) {
        rows.push(entry);
    }
}

struct ResultRef<'a> {
    execution_index: usize,
    detail_index: usize,
    occurrence: &'a Occurrence,
    producer_round_index: Option<usize>,
}

fn build_consumption(
    session: &Session,
    execution_order: &[usize],
    round_activity_indices: &[usize],
    round_by_activity: &[Option<usize>],
    round_links: &[RoundLinkProjection],
) -> (
    Vec<Vec<ConsumedInputProjection>>,
    BTreeMap<usize, Vec<ResultConsumptionProjection>>,
) {
    let gev = session.source.starts_with("gev:");
    let mut results: Vec<ResultRef<'_>> = Vec::new();
    let mut results_by_producer: Vec<Vec<usize>> = vec![Vec::new(); round_activity_indices.len()];
    for &execution_index in execution_order {
        let activity = &session.activities[execution_index];
        if !is_execution(activity) {
            continue;
        }
        let link = &round_links[execution_index];
        let producer_round_index = (!link.ambiguous)
            .then_some(link.round_activity_index)
            .flatten()
            .and_then(|activity_index| round_by_activity.get(activity_index).copied().flatten());
        for (detail_index, occurrence) in activity.details.iter().enumerate() {
            let is_result = match activity.kind {
                Kind::Tool => occurrence.role.ends_with("_output"),
                Kind::Retrieval => occurrence.role == "result",
                _ => false,
            };
            if !is_result {
                continue;
            }
            let result_index = results.len();
            results.push(ResultRef {
                execution_index,
                detail_index,
                occurrence,
                producer_round_index,
            });
            if let Some(producer) = producer_round_index {
                results_by_producer[producer].push(result_index);
            }
        }
    }

    let mut results_by_key: HashMap<MembershipKey<'_>, Vec<usize>> = HashMap::new();
    for (result_index, result) in results.iter().enumerate() {
        if let Some(key) = membership_key(result.occurrence) {
            results_by_key.entry(key).or_default().push(result_index);
        }
    }
    // Stable line order preserves the prior per-usage-round filter-then-sort
    // order (ties retain result index order).
    for producer_results in &mut results_by_producer {
        producer_results.sort_by_key(|&result_index| results[result_index].occurrence.line);
    }

    let mut consumed_by_round: Vec<Vec<ConsumedInputProjection>> =
        vec![Vec::new(); round_activity_indices.len()];
    let mut result_consumptions: BTreeMap<usize, Vec<ResultConsumptionProjection>> =
        BTreeMap::new();
    let mut consumed_results: BTreeMap<usize, usize> = BTreeMap::new();
    let mut seen = SeenOccurrences::new();

    for round_index in 0..round_activity_indices.len() {
        let activity = &session.activities[round_activity_indices[round_index]];
        let round = activity.round.as_ref().expect("round activity");
        let mut consumed: Vec<ConsumedInputProjection> = Vec::new();
        if !round.inputs.is_empty() {
            for (input_index, occurrence) in round.inputs.iter().enumerate() {
                if seen.contains(occurrence, gev) {
                    continue;
                }
                if occurrence.role.ends_with("_output") {
                    let matches: &[usize] = membership_key(occurrence)
                        .and_then(|key| results_by_key.get(&key))
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    if !matches.is_empty() {
                        if matches
                            .iter()
                            .any(|result_index| consumed_results.contains_key(result_index))
                        {
                            continue;
                        }
                        if matches.len() == 1 {
                            let result_index = matches[0];
                            let result = &results[result_index];
                            let mut intervening_usage_only = false;
                            if let Some(producer) = result.producer_round_index {
                                if producer < round_index {
                                    intervening_usage_only = (producer + 1..round_index).any(|j| {
                                        let other = &session.activities[round_activity_indices[j]];
                                        let other_round =
                                            other.round.as_ref().expect("round activity");
                                        other_round.inputs.is_empty()
                                            && other_round.outputs.is_empty()
                                            && other.records.iter().any(|record| {
                                                record.event == "token_usage_record"
                                                    && record.line > occurrence.line
                                            })
                                    });
                                }
                            }
                            if intervening_usage_only {
                                add_consumption(
                                    &mut result_consumptions,
                                    result.execution_index,
                                    ResultConsumptionProjection {
                                        result_detail_index: result.detail_index,
                                        consumer_round_index: None,
                                        attribution: ConsumptionAttribution::Ambiguous,
                                    },
                                );
                                consumed_results.insert(result_index, round_index);
                                continue;
                            }
                            consumed.push(ConsumedInputProjection {
                                source: ConsumedInputSource::RoundInput { input_index },
                                attribution: ConsumptionAttribution::Recorded,
                                origin_execution_activity_index: Some(result.execution_index),
                            });
                            add_consumption(
                                &mut result_consumptions,
                                result.execution_index,
                                ResultConsumptionProjection {
                                    result_detail_index: result.detail_index,
                                    consumer_round_index: Some(round_index),
                                    attribution: ConsumptionAttribution::Recorded,
                                },
                            );
                            consumed_results.insert(result_index, round_index);
                        } else {
                            consumed.push(ConsumedInputProjection {
                                source: ConsumedInputSource::RoundInput { input_index },
                                attribution: ConsumptionAttribution::Recorded,
                                origin_execution_activity_index: None,
                            });
                            for &result_index in matches {
                                let result = &results[result_index];
                                add_consumption(
                                    &mut result_consumptions,
                                    result.execution_index,
                                    ResultConsumptionProjection {
                                        result_detail_index: result.detail_index,
                                        consumer_round_index: None,
                                        attribution: ConsumptionAttribution::Ambiguous,
                                    },
                                );
                                consumed_results.insert(result_index, round_index);
                            }
                        }
                    } else {
                        consumed.push(ConsumedInputProjection {
                            source: ConsumedInputSource::RoundInput { input_index },
                            attribution: ConsumptionAttribution::Recorded,
                            origin_execution_activity_index: None,
                        });
                    }
                } else {
                    consumed.push(ConsumedInputProjection {
                        source: ConsumedInputSource::RoundInput { input_index },
                        attribution: ConsumptionAttribution::Recorded,
                        origin_execution_activity_index: None,
                    });
                }
            }
        } else if round.outputs.is_empty() {
            let usage_line = activity
                .records
                .iter()
                .filter(|record| record.event == "token_usage_record")
                .map(|record| record.line)
                .min();
            if let (Some(usage_line), Some(producer)) = (usage_line, round_index.checked_sub(1)) {
                let candidates: Vec<usize> = results_by_producer[producer]
                    .iter()
                    .copied()
                    .filter(|&result_index| {
                        results[result_index].occurrence.line < usage_line
                            && !consumed_results.contains_key(&result_index)
                    })
                    .collect();
                let mut groups: Vec<Vec<usize>> = Vec::new();
                let mut group_by_key: HashMap<MembershipKey<'_>, usize> = HashMap::new();
                for result_index in candidates {
                    if let Some(key) = membership_key(results[result_index].occurrence) {
                        if let Some(&group_index) = group_by_key.get(&key) {
                            groups[group_index].push(result_index);
                            continue;
                        }
                        group_by_key.insert(key, groups.len());
                    }
                    groups.push(vec![result_index]);
                }
                for group in groups {
                    if group.len() == 1 {
                        let result_index = group[0];
                        let result = &results[result_index];
                        consumed.push(ConsumedInputProjection {
                            source: ConsumedInputSource::ExecutionResult {
                                execution_activity_index: result.execution_index,
                                detail_index: result.detail_index,
                            },
                            attribution: ConsumptionAttribution::Inferred,
                            origin_execution_activity_index: Some(result.execution_index),
                        });
                        add_consumption(
                            &mut result_consumptions,
                            result.execution_index,
                            ResultConsumptionProjection {
                                result_detail_index: result.detail_index,
                                consumer_round_index: Some(round_index),
                                attribution: ConsumptionAttribution::Inferred,
                            },
                        );
                        consumed_results.insert(result_index, round_index);
                    } else {
                        for result_index in group {
                            let result = &results[result_index];
                            add_consumption(
                                &mut result_consumptions,
                                result.execution_index,
                                ResultConsumptionProjection {
                                    result_detail_index: result.detail_index,
                                    consumer_round_index: None,
                                    attribution: ConsumptionAttribution::Ambiguous,
                                },
                            );
                            consumed_results.insert(result_index, round_index);
                        }
                    }
                }
            }
        }
        consumed_by_round[round_index].extend(consumed);
        for occurrence in round.inputs.iter().chain(round.outputs.iter()) {
            seen.insert(occurrence, gev);
        }
    }
    (consumed_by_round, result_consumptions)
}

#[derive(Clone, Copy)]
struct OwnerData {
    model_index: usize,
    relation: MemberRelation,
    evidence: Evidence,
}

pub(crate) fn build(session: &Session) -> SemanticProjection {
    let order_refs = session.execution_order();
    let pointer_index: BTreeMap<usize, usize> = session
        .activities
        .iter()
        .enumerate()
        .map(|(index, activity)| (activity.as_ref() as *const Activity as usize, index))
        .collect();
    let execution_order: Vec<usize> = order_refs
        .iter()
        .map(|activity| pointer_index[&(*activity as *const Activity as usize)])
        .collect();
    let mut activity_by_id: BTreeMap<String, usize> = BTreeMap::new();
    for (index, activity) in session.activities.iter().enumerate() {
        activity_by_id.entry(activity.id.clone()).or_insert(index);
    }
    let resolve = |id: &str| activity_by_id.get(id).copied();

    // Turn identities and chronological order.
    let mut turn_ids: BTreeSet<&str> = session.turns.keys().map(String::as_str).collect();
    for activity in &session.activities {
        if let Some(turn) = activity.turn.as_deref() {
            turn_ids.insert(turn);
        }
    }
    let mut turn_rows: Vec<(&str, Option<usize>)> = turn_ids
        .into_iter()
        .map(|id| {
            let observations = session.turns.get(id);
            let observation_line =
                observations.and_then(|records| records.iter().map(|r| r.line).min());
            let activity_line = session
                .activities
                .iter()
                .filter(|activity| activity.turn.as_deref() == Some(id))
                .map(|activity| {
                    activity
                        .records
                        .iter()
                        .map(|r| r.line)
                        .min()
                        .unwrap_or(usize::MAX)
                })
                .min();
            let line = observation_line.into_iter().chain(activity_line).min();
            (id, line)
        })
        .collect();
    turn_rows.sort_by(|(a_id, a_line), (b_id, b_line)| {
        a_line
            .unwrap_or(usize::MAX)
            .cmp(&b_line.unwrap_or(usize::MAX))
            .then_with(|| a_id.cmp(b_id))
    });
    let mut turn_by_id: BTreeMap<String, usize> = BTreeMap::new();
    for (index, (id, _)) in turn_rows.iter().enumerate() {
        turn_by_id.insert((*id).to_owned(), index);
    }

    // Shared ownership from group rules.
    let ownership = group::activity_ownership(session, &order_refs);
    let owner_info: Vec<Option<OwnerData>> = session
        .activities
        .iter()
        .map(|activity| {
            ownership.owners.get(&activity.id).and_then(|owner| {
                activity_by_id
                    .get(&owner.model)
                    .map(|&model_index| OwnerData {
                        model_index,
                        relation: owner.relation,
                        evidence: owner.evidence,
                    })
            })
        })
        .collect();
    let ownership_ambiguous: Vec<bool> = session
        .activities
        .iter()
        .map(|activity| ownership.ambiguous.contains(&activity.id))
        .collect();

    // Per-activity round links and command parents.
    let mut round_links = Vec::with_capacity(session.activities.len());
    for activity in &session.activities {
        let mut parents: BTreeSet<&str> = BTreeSet::new();
        let mut resolved = None;
        let mut evidence = Evidence::Unavailable;
        let mut contradiction = false;
        for link in &activity.links {
            let (parent, link_evidence) = match link {
                Link::Parent {
                    parent,
                    evidence: link_evidence,
                } => (parent.as_str(), *link_evidence),
                Link::RequestedBy(parent) => (parent.as_str(), Evidence::Recorded),
                _ => continue,
            };
            if !parents.insert(parent) {
                continue;
            }
            if let Some(candidate_index) = resolve(parent) {
                let candidate = &session.activities[candidate_index];
                if candidate.round.is_some() {
                    if group::turn_conflict(activity.turn.as_deref(), candidate.turn.as_deref()) {
                        contradiction = true;
                    } else if resolved.is_none() {
                        resolved = Some(candidate_index);
                        evidence = link_evidence;
                    }
                }
            }
        }
        if parents.len() > 1 || contradiction {
            round_links.push(RoundLinkProjection {
                round_activity_index: None,
                evidence: Evidence::Unavailable,
                ambiguous: true,
            });
        } else {
            round_links.push(RoundLinkProjection {
                round_activity_index: resolved,
                evidence,
                ambiguous: false,
            });
        }
    }
    let mut command_parents = Vec::with_capacity(session.activities.len());
    for activity in &session.activities {
        let mut parents: Vec<(&str, Evidence)> = Vec::new();
        for link in &activity.links {
            if let Link::Parent { parent, evidence } = link {
                if !parents.iter().any(|(id, _)| *id == parent.as_str()) {
                    parents.push((parent.as_str(), *evidence));
                }
            }
        }
        let value = match parents.as_slice() {
            [] => CommandParentProjection {
                parent_activity_index: None,
                evidence: Evidence::Unavailable,
                ambiguous: false,
            },
            [(parent, evidence)] => match resolve(parent) {
                Some(target_index) if is_execution(&session.activities[target_index]) => {
                    let target = &session.activities[target_index];
                    if group::turn_conflict(activity.turn.as_deref(), target.turn.as_deref()) {
                        CommandParentProjection {
                            parent_activity_index: None,
                            evidence: Evidence::Unavailable,
                            ambiguous: true,
                        }
                    } else {
                        CommandParentProjection {
                            parent_activity_index: Some(target_index),
                            evidence: *evidence,
                            ambiguous: false,
                        }
                    }
                }
                Some(target_index)
                    if group::turn_conflict(
                        activity.turn.as_deref(),
                        session.activities[target_index].turn.as_deref(),
                    ) =>
                {
                    CommandParentProjection {
                        parent_activity_index: None,
                        evidence: Evidence::Unavailable,
                        ambiguous: true,
                    }
                }
                _ => CommandParentProjection {
                    parent_activity_index: None,
                    evidence: Evidence::Unavailable,
                    ambiguous: false,
                },
            },
            _ => CommandParentProjection {
                parent_activity_index: None,
                evidence: Evidence::Unavailable,
                ambiguous: true,
            },
        };
        command_parents.push(value);
    }

    // Association per activity.
    let mut associations = Vec::with_capacity(session.activities.len());
    for (index, activity) in session.activities.iter().enumerate() {
        let mut ambiguous = ownership_ambiguous[index];
        for link in &activity.links {
            let target = match link {
                Link::Parent { parent, .. } | Link::RequestedBy(parent) => resolve(parent),
                _ => None,
            };
            if let Some(target_index) = target {
                if group::turn_conflict(
                    activity.turn.as_deref(),
                    session.activities[target_index].turn.as_deref(),
                ) {
                    ambiguous = true;
                }
            }
        }
        let mut round_candidates: Vec<usize> = Vec::new();
        if let Some(owner) = owner_info[index] {
            if owner.model_index != index {
                let model = &session.activities[owner.model_index];
                if model.round.is_some() {
                    if group::turn_conflict(activity.turn.as_deref(), model.turn.as_deref()) {
                        ambiguous = true;
                    } else {
                        round_candidates.push(owner.model_index);
                    }
                }
            }
        }
        let link = &round_links[index];
        if link.ambiguous {
            ambiguous = true;
        }
        if let Some(round_index) = link.round_activity_index {
            let round = &session.activities[round_index];
            if group::turn_conflict(activity.turn.as_deref(), round.turn.as_deref()) {
                ambiguous = true;
            } else {
                round_candidates.push(round_index);
            }
        }
        if activity.kind == Kind::Command {
            let parent = &command_parents[index];
            if parent.ambiguous {
                ambiguous = true;
            }
            if let Some(parent_index) = parent.parent_activity_index {
                let execution_link = &round_links[parent_index];
                if execution_link.ambiguous {
                    ambiguous = true;
                }
                if let Some(round_index) = execution_link.round_activity_index {
                    let round = &session.activities[round_index];
                    if group::turn_conflict(activity.turn.as_deref(), round.turn.as_deref()) {
                        ambiguous = true;
                    } else {
                        round_candidates.push(round_index);
                    }
                }
            }
        }
        let mut round: Option<usize> = None;
        for candidate in round_candidates {
            match round {
                None => round = Some(candidate),
                Some(existing) if existing != candidate => ambiguous = true,
                _ => (),
            }
        }
        let explicit_turn = activity.turn.as_deref();
        if let (Some(turn), Some(round_index)) = (explicit_turn, round) {
            if group::turn_conflict(Some(turn), session.activities[round_index].turn.as_deref()) {
                ambiguous = true;
            }
        }
        if ambiguous {
            associations.push(AssociationProjection {
                turn_index: None,
                round_activity_index: None,
                ambiguous: true,
            });
            continue;
        }
        let turn_id = explicit_turn
            .or_else(|| round.and_then(|index| session.activities[index].turn.as_deref()));
        let turn_index = turn_id.and_then(|id| turn_by_id.get(id).copied());
        associations.push(AssociationProjection {
            turn_index,
            round_activity_index: round,
            ambiguous: false,
        });
    }

    // Commands owned by each execution.
    let mut commands_by_execution: BTreeMap<usize, Vec<(usize, Evidence)>> = BTreeMap::new();
    for &index in &execution_order {
        let activity = &session.activities[index];
        if activity.kind != Kind::Command {
            continue;
        }
        let parent = &command_parents[index];
        if parent.ambiguous {
            continue;
        }
        if let Some(parent_index) = parent.parent_activity_index {
            if is_execution(&session.activities[parent_index]) {
                commands_by_execution
                    .entry(parent_index)
                    .or_default()
                    .push((index, parent.evidence));
            }
        }
    }

    // Rounds in authoritative order.
    let mut rounds: Vec<RoundProjection> = Vec::new();
    let mut round_by_activity: Vec<Option<usize>> = vec![None; session.activities.len()];
    let mut context_first_round: HashMap<usize, usize> = HashMap::new();
    for (activity_index, activity) in session.activities.iter().enumerate() {
        let Some(round) = activity.round.as_ref() else {
            continue;
        };
        let round_index = rounds.len();
        round_by_activity[activity_index] = Some(round_index);
        for occurrence in &round.inputs {
            if occurrence.reference.is_some() {
                context_first_round
                    .entry(occurrence.line)
                    .or_insert(round_index + 1);
            }
        }
        rounds.push(RoundProjection {
            activity_index,
            number: round_index + 1,
            executions: Vec::new(),
            owned_all: Vec::new(),
            owned_input: Vec::new(),
            owned_output: Vec::new(),
            standalone: Vec::new(),
            final_answers: Vec::new(),
            usage: summarize_round_usage(round),
            consumed_inputs: Vec::new(),
        });
    }
    for &index in &execution_order {
        let activity = &session.activities[index];
        if !is_execution(activity) {
            continue;
        }
        let link = &round_links[index];
        if !link.ambiguous {
            if let Some(round_activity_index) = link.round_activity_index {
                if let Some(round_index) = round_by_activity[round_activity_index] {
                    rounds[round_index].executions.push(index);
                }
            }
        }
    }
    for &index in &execution_order {
        let Some(owner) = owner_info[index] else {
            continue;
        };
        let Some(round_index) = round_by_activity[owner.model_index] else {
            continue;
        };
        rounds[round_index].owned_all.push(index);
        match owner.relation {
            MemberRelation::Input => rounds[round_index].owned_input.push(index),
            MemberRelation::Output => rounds[round_index].owned_output.push(index),
        }
    }
    for round in &mut rounds {
        let model_index = round.activity_index;
        for &index in &execution_order {
            let activity = &session.activities[index];
            if index == model_index || is_execution(activity) {
                continue;
            }
            if owner_info[index].is_some_and(|owner| owner.model_index == model_index) {
                continue;
            }
            let state = &associations[index];
            if !state.ambiguous && state.round_activity_index == Some(model_index) {
                round.standalone.push(index);
            }
        }
        let model = &session.activities[model_index];
        let model_round = model.round.as_ref().expect("round activity");
        let mut answers = Vec::new();
        for (output_index, occurrence) in model_round.outputs.iter().enumerate() {
            if Session::role(occurrence) != Role::FinalAnswer {
                continue;
            }
            let activity_index = execution_order.iter().copied().find(|&index| {
                let activity = &session.activities[index];
                activity.kind == Kind::Assistant
                    && owner_info[index].is_some_and(|owner| {
                        owner.model_index == model_index && owner.relation == MemberRelation::Output
                    })
                    && activity.details.iter().any(|detail| {
                        detail.line == occurrence.line
                            && (detail.content_id == occurrence.content_id
                                || detail.reference == occurrence.reference)
                    })
            });
            answers.push(FinalAnswerProjection {
                output_index,
                activity_index,
            });
        }
        round.final_answers = answers;
    }

    let round_activity_indices: Vec<usize> =
        rounds.iter().map(|round| round.activity_index).collect();
    let (mut consumed_by_round, result_consumptions) = build_consumption(
        session,
        &execution_order,
        &round_activity_indices,
        &round_by_activity,
        &round_links,
    );
    for (round, consumed) in rounds.iter_mut().zip(consumed_by_round.iter_mut()) {
        round.consumed_inputs.append(consumed);
    }

    // Process lifecycle and operation projection.
    let projected =
        operations::analyze_all_executions(session, &execution_order, &commands_by_execution);
    let mut executions = Vec::new();
    let mut execution_by_activity: Vec<Option<usize>> = vec![None; session.activities.len()];
    let mut projected = projected;
    for &index in &execution_order {
        if !is_execution(&session.activities[index]) {
            continue;
        }
        if let Some(execution) = projected.remove(&index) {
            let position = executions.len();
            execution_by_activity[index] = Some(position);
            executions.push(execution);
        }
    }

    // Turns: membership, counts, final answers, requests/steering, usage, timing.
    let mut turns = Vec::with_capacity(turn_rows.len());
    for (turn_index, (turn_id, _)) in turn_rows.iter().enumerate() {
        let turn_id = (*turn_id).to_owned();
        let observations = session
            .turns
            .get(&turn_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let state = turn_state(observations);
        let turn_rounds: Vec<usize> = rounds
            .iter()
            .enumerate()
            .filter_map(|(round_index, round)| {
                (session.activities[round.activity_index].turn.as_deref() == Some(turn_id.as_str()))
                    .then_some(round_index)
            })
            .collect();
        let turn_executions: Vec<usize> = turn_rounds
            .iter()
            .flat_map(|&round_index| rounds[round_index].executions.iter().copied())
            .collect();
        let mut turn_activities = Vec::new();
        for &index in &execution_order {
            let activity = &session.activities[index];
            if activity.kind == Kind::Model {
                continue;
            }
            let association = &associations[index];
            if !association.ambiguous && association.turn_index == Some(turn_index) {
                turn_activities.push(index);
            }
        }
        let final_answers: Vec<(usize, FinalAnswerProjection)> = turn_rounds
            .iter()
            .flat_map(|&round_index| {
                rounds[round_index]
                    .final_answers
                    .iter()
                    .map(move |answer| (round_index, *answer))
            })
            .collect();
        let usage = summarize_usage(turn_rounds.iter().filter_map(|&round_index| {
            session.activities[rounds[round_index].activity_index]
                .round
                .as_ref()
        }));

        // Requests and steering.
        let mut candidates: Vec<usize> = session
            .activities
            .iter()
            .enumerate()
            .filter(|(_, activity)| {
                activity.kind == Kind::User && activity.turn.as_deref() == Some(turn_id.as_str())
            })
            .map(|(index, _)| index)
            .collect();
        candidates.sort_by_key(|&index| {
            let activity = &session.activities[index];
            activity
                .details
                .iter()
                .map(|occurrence| occurrence.line)
                .min()
                .or_else(|| activity.first_observation())
                .unwrap_or(usize::MAX)
        });
        let mut messages = Vec::new();
        for activity_index in candidates {
            let activity = &session.activities[activity_index];
            let Some(detail_index) = activity
                .details
                .iter()
                .position(|occurrence| occurrence.role == "user")
                .or_else(|| activity.details.len().checked_sub(1))
            else {
                continue;
            };
            let occurrence = &activity.details[detail_index];
            if !activity_is_user_request(session, activity, occurrence) {
                continue;
            }
            let (round_activity_index, round_evidence) = owner_info[activity_index]
                .filter(|owner| owner.relation == MemberRelation::Input)
                .and_then(|owner| {
                    let model = &session.activities[owner.model_index];
                    (model.round.is_some()
                        && (model.turn.as_deref() == Some(turn_id.as_str())
                            || model.turn.is_none()))
                    .then_some((Some(owner.model_index), owner.evidence))
                })
                .unwrap_or((None, Evidence::Unavailable));
            messages.push(TurnMessageProjection {
                occurrence: OccurrenceLoc::ActivityDetail {
                    activity_index,
                    detail_index,
                },
                activity_index: Some(activity_index),
                round_activity_index,
                round_evidence,
            });
        }
        if messages.is_empty() {
            for (model_index, model) in session.activities.iter().enumerate() {
                let Some(round) = model.round.as_ref() else {
                    continue;
                };
                if model.turn.as_deref() != Some(turn_id.as_str()) {
                    continue;
                }
                if let Some(input_index) = round.inputs.iter().position(|occurrence| {
                    input_is_user_request(session, model, occurrence)
                        && !occurrence_belongs_to_other_turn(session, occurrence, &turn_id)
                }) {
                    let occurrence = &round.inputs[input_index];
                    messages.push(TurnMessageProjection {
                        occurrence: OccurrenceLoc::RoundInput {
                            round_activity_index: model_index,
                            input_index,
                        },
                        activity_index: None,
                        round_activity_index: Some(model_index),
                        round_evidence: occurrence.evidence,
                    });
                    break;
                }
            }
        }

        let associated_activities = session.activities.iter().filter(|activity| {
            activity.turn.as_deref() == Some(turn_id.as_str()) && activity.round.is_some()
        });
        let started_at_ms = observations
            .iter()
            .filter_map(observation_ms)
            .min()
            .or_else(|| {
                associated_activities
                    .clone()
                    .filter_map(|activity| activity_first_ms(activity.as_ref()))
                    .min()
            });
        let completed_at_ms = if state == TurnState::Open {
            None
        } else {
            turn_terminal_observation(observations)
                .and_then(observation_ms)
                .or_else(|| observations.iter().filter_map(observation_ms).max())
                .or_else(|| {
                    associated_activities
                        .clone()
                        .filter_map(|activity| activity_last_ms(activity.as_ref()))
                        .max()
                })
        };
        let duration = if let Some(duration) = turn_terminal_observation(observations)
            .and_then(observation_duration)
            .or_else(|| observations.iter().rev().find_map(observation_duration))
        {
            Some((duration, DurationSource::Recorded))
        } else {
            started_at_ms
                .zip(completed_at_ms)
                .map(|(started, completed)| {
                    (
                        Duration::from_millis(completed.saturating_sub(started)),
                        DurationSource::Timestamps,
                    )
                })
        };

        turns.push(TurnProjection {
            id: turn_id,
            number: turn_index + 1,
            state,
            rounds: turn_rounds,
            executions: turn_executions,
            activities: turn_activities,
            counts: TurnCounts {
                rounds: 0,
                executions: 0,
                commands: 0,
            },
            final_answers,
            messages,
            usage,
            started_at_ms,
            completed_at_ms,
            duration,
        });
    }
    // Fill counts now that round/execution membership is complete.
    for turn in &mut turns {
        let rounds_len = turn.rounds.len();
        let executions_len = turn.executions.len();
        let commands = turn
            .executions
            .iter()
            .map(|index| commands_by_execution.get(index).map(Vec::len).unwrap_or(0))
            .sum();
        turn.counts = TurnCounts {
            rounds: rounds_len,
            executions: executions_len,
            commands,
        };
    }

    // Unassociated and ambiguous partition, in execution order.
    let mut unassociated = Vec::new();
    let mut ambiguous = Vec::new();
    for &index in &execution_order {
        let activity = &session.activities[index];
        let mut state = associations[index].clone();
        let round_parents: BTreeSet<&str> = activity
            .links
            .iter()
            .filter_map(|link| match link {
                Link::Parent { parent, .. } | Link::RequestedBy(parent) => Some(parent.as_str()),
                _ => None,
            })
            .collect();
        if round_parents.len() > 1 {
            state.ambiguous = true;
            state.turn_index = None;
            state.round_activity_index = None;
        }
        if state.ambiguous {
            ambiguous.push(index);
            continue;
        }
        let round_model = activity.round.is_some() && activity.kind == Kind::Model;
        if state.turn_index.is_some() || state.round_activity_index.is_some() || round_model {
            continue;
        }
        unassociated.push(index);
    }

    let usage = summarize_usage(
        rounds
            .iter()
            .filter_map(|round| session.activities[round.activity_index].round.as_ref()),
    );
    let mut progress_lines = BTreeSet::new();
    for activity in &session.activities {
        for occurrence in &activity.details {
            if Session::role(occurrence) == Role::Commentary {
                progress_lines.insert(occurrence.line);
            }
        }
        if let Some(round) = &activity.round {
            for occurrence in round.outputs.iter().chain(round.inputs.iter()) {
                if Session::role(occurrence) == Role::Commentary {
                    progress_lines.insert(occurrence.line);
                }
            }
        }
    }
    let progress_numbers = progress_lines
        .into_iter()
        .enumerate()
        .map(|(index, line)| (line, index + 1))
        .collect();
    let recovered_provenance = operations::recovered_provenance_index(
        session,
        &executions,
        &activity_by_id,
        &execution_by_activity,
    );
    SemanticProjection {
        execution_order,
        activity_by_id,
        turns,
        turn_by_id,
        rounds,
        round_by_activity,
        context_first_round,
        associations,
        round_links,
        unassociated,
        ambiguous,
        commands_by_execution,
        result_consumptions,
        executions,
        execution_by_activity,
        usage,
        ownership,
        progress_numbers,
        recovered_provenance,
    }
}

#[cfg(test)]
mod tests;
