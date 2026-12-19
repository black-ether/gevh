//! Presentation-independent Turn -> Round -> Execution hierarchy.
//!
//! Every resource borrows the installed [`Session`] snapshot. Ownership uses
//! native identities, recorded links and the existing input/output ownership
//! rules. Activities that cannot be attached unambiguously stay accessible in
//! the unassociated and ambiguous collections.

use super::access::{ActivityResource, ContextOccurrence, RoundResource, SessionAccess};
use super::group::{self, MemberRelation};
use super::semantic::{self, Category, Content, DurationSource, Role, Status, Timing, Tokens};
use super::{Activity, Evidence, Kind, Link, Observation, Occurrence, Round, Session};
use serde::Serialize;
use serde_json::Value;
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

struct RoundLink<'a> {
    round: Option<&'a Activity>,
    evidence: Evidence,
    ambiguous: bool,
}

fn round_link<'a>(session: &'a Session, activity: &'a Activity) -> RoundLink<'a> {
    let mut parents: BTreeSet<&str> = BTreeSet::new();
    let mut resolved = None;
    let mut evidence = Evidence::Unavailable;
    let mut contradiction = false;
    for link in &activity.links {
        let (parent, link_evidence) = match link {
            Link::Parent { parent, evidence } => (parent.as_str(), *evidence),
            Link::RequestedBy(parent) => (parent.as_str(), Evidence::Recorded),
            _ => continue,
        };
        if !parents.insert(parent) {
            continue;
        }
        if let Some(candidate) = session.resolve(parent) {
            if candidate.round.is_some() {
                if group::turn_conflict(activity.turn.as_deref(), candidate.turn.as_deref()) {
                    contradiction = true;
                } else if resolved.is_none() {
                    resolved = Some(candidate);
                    evidence = link_evidence;
                }
            }
        }
    }
    if parents.len() > 1 || contradiction {
        RoundLink {
            round: None,
            evidence: Evidence::Unavailable,
            ambiguous: true,
        }
    } else {
        RoundLink {
            round: resolved,
            evidence,
            ambiguous: false,
        }
    }
}

fn command_parent<'a>(
    session: &'a Session,
    activity: &'a Activity,
) -> (Option<&'a str>, Evidence, bool) {
    let mut parents: Vec<(&str, Evidence)> = Vec::new();
    for link in &activity.links {
        if let Link::Parent { parent, evidence } = link {
            if !parents.iter().any(|(id, _)| *id == parent.as_str()) {
                parents.push((parent.as_str(), *evidence));
            }
        }
    }
    match parents.as_slice() {
        [] => (None, Evidence::Unavailable, false),
        [(parent, evidence)] => match session.resolve(parent) {
            Some(target) if is_execution(target) => {
                if group::turn_conflict(activity.turn.as_deref(), target.turn.as_deref()) {
                    (None, Evidence::Unavailable, true)
                } else {
                    (Some(*parent), *evidence, false)
                }
            }
            Some(target)
                if group::turn_conflict(activity.turn.as_deref(), target.turn.as_deref()) =>
            {
                (None, Evidence::Unavailable, true)
            }
            _ => (None, Evidence::Unavailable, false),
        },
        _ => (None, Evidence::Unavailable, true),
    }
}

struct Association<'a> {
    turn: Option<&'a str>,
    round: Option<&'a Activity>,
    ambiguous: bool,
}

fn link_turn_conflict(session: &Session, activity: &Activity) -> bool {
    let turn = activity.turn.as_deref();
    activity.links.iter().any(|link| match link {
        Link::Parent { parent, .. } | Link::RequestedBy(parent) => session
            .resolve(parent)
            .is_some_and(|target| group::turn_conflict(turn, target.turn.as_deref())),
        _ => false,
    })
}

fn association<'a>(
    session: &'a Session,
    ownership: &group::ActivityOwnership,
    activity: &'a Activity,
) -> Association<'a> {
    let mut ambiguous =
        ownership.ambiguous.contains(&activity.id) || link_turn_conflict(session, activity);
    let mut round_candidates: Vec<&'a Activity> = Vec::new();
    if let Some(owner) = ownership.owners.get(&activity.id) {
        if owner.model != activity.id {
            if let Some(model) = session.resolve(&owner.model) {
                if model.round.is_some() {
                    if group::turn_conflict(activity.turn.as_deref(), model.turn.as_deref()) {
                        ambiguous = true;
                    } else {
                        round_candidates.push(model);
                    }
                }
            }
        }
    }
    let link = round_link(session, activity);
    if link.ambiguous {
        ambiguous = true;
    }
    if let Some(round) = link.round {
        if group::turn_conflict(activity.turn.as_deref(), round.turn.as_deref()) {
            ambiguous = true;
        } else {
            round_candidates.push(round);
        }
    }
    if activity.kind == Kind::Command {
        let (parent, _, parent_ambiguous) = command_parent(session, activity);
        if parent_ambiguous {
            ambiguous = true;
        }
        if let Some(parent) = parent {
            if let Some(execution) = session.resolve(parent) {
                let execution_link = round_link(session, execution);
                if execution_link.ambiguous {
                    ambiguous = true;
                }
                if let Some(round) = execution_link.round {
                    if group::turn_conflict(activity.turn.as_deref(), round.turn.as_deref()) {
                        ambiguous = true;
                    } else {
                        round_candidates.push(round);
                    }
                }
            }
        }
    }
    let mut round: Option<&'a Activity> = None;
    for candidate in round_candidates {
        match round {
            None => round = Some(candidate),
            Some(existing) if existing.id != candidate.id => ambiguous = true,
            _ => (),
        }
    }
    let explicit_turn = activity.turn.as_deref();
    if let (Some(turn), Some(round)) = (explicit_turn, round) {
        if group::turn_conflict(Some(turn), round.turn.as_deref()) {
            ambiguous = true;
        }
    }
    if ambiguous {
        return Association {
            turn: None,
            round: None,
            ambiguous: true,
        };
    }
    let turn = explicit_turn.or_else(|| round.and_then(|model| model.turn.as_deref()));
    Association {
        turn,
        round,
        ambiguous: false,
    }
}

fn round_number(session: &Session, model: &Activity) -> usize {
    session
        .activities
        .iter()
        .take_while(|activity| activity.id != model.id)
        .filter(|activity| activity.round.is_some())
        .count()
        + 1
}

pub(crate) fn round_resource<'a>(
    session: &'a Session,
    model: &'a Activity,
) -> Option<RoundResource<'a>> {
    let round = model.round.as_ref()?;
    Some(RoundResource {
        session,
        model,
        number: round_number(session, model),
        round,
    })
}

fn turn_ids(session: &Session) -> Vec<(&str, Option<usize>)> {
    let mut ids: BTreeSet<&str> = session.turns.keys().map(String::as_str).collect();
    for activity in &session.activities {
        if let Some(turn) = activity.turn.as_deref() {
            ids.insert(turn);
        }
    }
    let mut rows: Vec<(&str, Option<usize>)> = ids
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
    rows.sort_by(|(a_id, a_line), (b_id, b_line)| {
        a_line
            .unwrap_or(usize::MAX)
            .cmp(&b_line.unwrap_or(usize::MAX))
            .then_with(|| a_id.cmp(b_id))
    });
    rows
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
            .and_then(|id| self.session.content.get(id))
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
        self.activity.map(|activity| ActivityResource {
            session: self.session,
            activity,
        })
    }
    pub fn activity_id(&self) -> Option<&'a str> {
        self.activity.map(|activity| activity.id.as_str())
    }
    pub fn semantic(&self) -> semantic::SemanticActivity<'a> {
        if let Some(activity) = self.activity {
            return self
                .session
                .semantic_activity(&activity.id)
                .expect("final answer activity belongs to this session");
        }
        self.session.semantic_input(self.model, self.occurrence)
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
            .and_then(|id| self.session.content.get(id))
    }
    pub fn activity(&self) -> Option<ActivityResource<'a>> {
        self.activity.map(|activity| ActivityResource {
            session: self.session,
            activity,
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
            return self
                .session
                .semantic_activity(&activity.id)
                .expect("turn message activity belongs to this session");
        }
        let model = self
            .round
            .expect("unattached occurrence has its context round");
        self.session.semantic_input(model, self.occurrence)
    }
}

fn activity_is_user_request(
    session: &Session,
    activity: &Activity,
    occurrence: &Occurrence,
) -> bool {
    if occurrence.role != "user" {
        return false;
    }
    let Some(view) = session.semantic_activity(&activity.id) else {
        return false;
    };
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

fn turn_user_messages<'a>(session: &'a Session, turn_id: &'a str) -> Vec<TurnMessage<'a>> {
    let order = session.execution_order();
    let ownership = group::activity_ownership(session, &order);
    let mut activities: Vec<&Activity> = session
        .activities
        .iter()
        .filter(|activity| activity.kind == Kind::User && activity.turn.as_deref() == Some(turn_id))
        .collect();
    activities.sort_by_key(|activity| {
        activity
            .details
            .iter()
            .map(|occurrence| occurrence.line)
            .min()
            .or_else(|| activity.first_observation())
            .unwrap_or(usize::MAX)
    });
    let mut messages = Vec::new();
    for activity in activities {
        let Some(occurrence) = activity
            .details
            .iter()
            .find(|occurrence| occurrence.role == "user")
            .or_else(|| activity.details.last())
        else {
            continue;
        };
        if !activity_is_user_request(session, activity, occurrence) {
            continue;
        }
        let (round, round_evidence) = ownership
            .owners
            .get(&activity.id)
            .filter(|owner| owner.relation == MemberRelation::Input)
            .and_then(|owner| {
                let model = session.resolve(&owner.model)?;
                (model.round.is_some()
                    && (model.turn.as_deref() == Some(turn_id) || model.turn.is_none()))
                .then_some((Some(model), owner.evidence))
            })
            .unwrap_or((None, Evidence::Unavailable));
        messages.push(TurnMessage {
            session,
            occurrence,
            activity: Some(activity),
            round,
            round_evidence,
        });
    }
    if !messages.is_empty() {
        return messages;
    }
    // gev recordings keep the user question inside request inputs rather than
    // as a standalone activity. Only the first inference supplies the initial
    // request; repeated inputs and fetched tool results are not new steering.
    // An occurrence carried by a user activity of another turn is borrowed
    // context, never this turn's request.
    for model in session.activities.iter() {
        let Some(round) = model.round.as_ref() else {
            continue;
        };
        if model.turn.as_deref() != Some(turn_id) {
            continue;
        }
        if let Some(occurrence) = round.inputs.iter().find(|occurrence| {
            input_is_user_request(session, model, occurrence)
                && !occurrence_belongs_to_other_turn(session, occurrence, turn_id)
        }) {
            messages.push(TurnMessage {
                session,
                occurrence,
                activity: None,
                round: Some(model),
                round_evidence: occurrence.evidence,
            });
            break;
        }
    }
    messages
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

/// Borrowed access to one delegated turn.
#[derive(Clone, Copy)]
pub struct TurnResource<'a> {
    session: &'a Session,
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
    pub fn state(&self) -> TurnState {
        turn_state(self.observations)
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
        let turn = self.id;
        let mut number = 0usize;
        session.activities.iter().filter_map(move |model| {
            let round = model.round.as_ref()?;
            number += 1;
            (model.turn.as_deref() == Some(turn))
                .then(|| RoundResource::new(session, model, number, round))
        })
    }
    pub fn round_ids(&self) -> impl Iterator<Item = &'a str> + 'a {
        self.rounds().map(|round| round.id())
    }
    pub fn executions(&self) -> impl Iterator<Item = ExecutionResource<'a>> + 'a {
        self.rounds().flat_map(|round| round.executions())
    }
    /// Turn-owned standalone activities in chronological order. Rounds are
    /// exposed separately by [`Self::rounds`].
    pub fn activities(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        turn_owned_activities(self.session, self.id).into_iter()
    }
    pub fn standalone_activities(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        self.activities()
    }
    pub fn counts(&self) -> TurnCounts {
        let rounds: Vec<_> = self.rounds().collect();
        let executions = rounds.iter().map(|round| round.executions().count()).sum();
        let commands = rounds
            .iter()
            .flat_map(|round| round.executions())
            .map(|execution| execution.command_count())
            .sum();
        TurnCounts {
            rounds: rounds.len(),
            executions,
            commands,
        }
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
        self.rounds()
            .flat_map(|round| round.final_answers().collect::<Vec<_>>())
            .collect::<Vec<_>>()
            .into_iter()
    }
    pub fn final_answer(&self) -> Option<FinalAnswer<'a>> {
        self.final_answers().last()
    }
    pub fn requests(&self) -> impl Iterator<Item = TurnMessage<'a>> + 'a {
        turn_user_messages(self.session, self.id).into_iter()
    }
    pub fn initial_request(&self) -> Option<TurnMessage<'a>> {
        turn_user_messages(self.session, self.id).into_iter().next()
    }
    pub fn request(&self) -> Option<TurnMessage<'a>> {
        self.initial_request()
    }
    pub fn steering(&self) -> impl Iterator<Item = TurnMessage<'a>> + 'a {
        turn_user_messages(self.session, self.id)
            .into_iter()
            .skip(1)
    }
    pub fn usage_summary(&self) -> UsageSummary {
        summarize_usage(self.rounds().map(|round| round.round()))
    }
    pub fn usage(&self) -> Option<UsageSummary> {
        let summary = self.usage_summary();
        summary.is_available().then_some(summary)
    }
    fn associated_activities(&self) -> Vec<&'a Activity> {
        self.session
            .activities
            .iter()
            .filter(|activity| {
                activity.turn.as_deref() == Some(self.id) && activity.round.is_some()
            })
            .collect()
    }
    pub fn started_at_ms(&self) -> Option<u64> {
        self.observations
            .iter()
            .filter_map(observation_ms)
            .min()
            .or_else(|| {
                self.associated_activities()
                    .into_iter()
                    .filter_map(activity_first_ms)
                    .min()
            })
    }
    pub fn completed_at_ms(&self) -> Option<u64> {
        if self.state() == TurnState::Open {
            return None;
        }
        turn_terminal_observation(self.observations)
            .and_then(observation_ms)
            .or_else(|| self.observations.iter().filter_map(observation_ms).max())
            .or_else(|| {
                self.associated_activities()
                    .into_iter()
                    .filter_map(activity_last_ms)
                    .max()
            })
    }
    pub fn duration(&self) -> Option<(Duration, DurationSource)> {
        if let Some(duration) = turn_terminal_observation(self.observations)
            .and_then(observation_duration)
            .or_else(|| {
                self.observations
                    .iter()
                    .rev()
                    .find_map(observation_duration)
            })
        {
            return Some((duration, DurationSource::Recorded));
        }
        let started = self.started_at_ms()?;
        let completed = self.completed_at_ms()?;
        Some((
            Duration::from_millis(completed.saturating_sub(started)),
            DurationSource::Timestamps,
        ))
    }
    pub fn timing(&self) -> Timing<'a> {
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
            started_at_ms: self.started_at_ms(),
            completed_at_ms: self.completed_at_ms(),
            duration: self.duration().map(|(duration, _)| duration),
            first_token: None,
        }
    }
}

/// Borrowed access to one model-issued tool invocation (including gev retrieval).
#[derive(Clone, Copy)]
pub struct ExecutionResource<'a> {
    session: &'a Session,
    activity: &'a Activity,
}

impl<'a> ExecutionResource<'a> {
    pub fn id(&self) -> &'a str {
        &self.activity.id
    }
    pub fn execution_id(&self) -> &'a str {
        &self.activity.id
    }
    pub fn activity(&self) -> ActivityResource<'a> {
        ActivityResource {
            session: self.session,
            activity: self.activity,
        }
    }
    pub fn kind(&self) -> &'a Kind {
        &self.activity.kind
    }
    pub fn turn(&self) -> Option<&'a str> {
        self.activity.turn.as_deref()
    }
    pub fn invocation_id(&self) -> Option<String> {
        self.activity.records.iter().rev().find_map(|record| {
            super::id(record.native.get("call_id").unwrap_or(&Value::Null))
                .or_else(|| super::id(record.native.get("retrieval_id").unwrap_or(&Value::Null)))
        })
    }
    pub fn call_id(&self) -> Option<String> {
        self.activity
            .records
            .iter()
            .rev()
            .find_map(|record| super::id(record.native.get("call_id").unwrap_or(&Value::Null)))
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
        self.session.content.get(occurrence.content_id.as_deref()?)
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
        self.session.content.get(occurrence.content_id.as_deref()?)
    }
    pub fn status(&self) -> Status {
        super::operations::execution_status(self.session, self.activity)
    }
    pub fn outcome(&self) -> Status {
        self.status()
    }
    pub fn operations(
        &self,
    ) -> impl Iterator<Item = super::operations::ExecutionOperation<'a>> + 'a {
        super::operations::execution_operations(self.session, self.activity).into_iter()
    }
    pub fn operation_count(&self) -> usize {
        self.operations().count()
    }
    /// Recorded results whose operation ownership could not be established.
    pub fn unresolved_results(&self) -> Vec<super::operations::OperationResult<'a>> {
        super::operations::execution_unresolved_results(self.session, self.activity)
    }
    pub fn wrapper(&self) -> Option<super::operations::ExecutionWrapper<'a>> {
        super::operations::execution_wrapper(self.session, self.activity)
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
    pub fn round_id(&self) -> Option<&'a str> {
        round_link(self.session, self.activity)
            .round
            .map(|model| model.id.as_str())
    }
    pub fn round(&self) -> Option<RoundResource<'a>> {
        let link = round_link(self.session, self.activity);
        link.round
            .and_then(|model| round_resource(self.session, model))
    }
    pub fn parent_round(&self) -> Option<RoundResource<'a>> {
        self.round()
    }
    pub fn association_evidence(&self) -> Evidence {
        round_link(self.session, self.activity).evidence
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
    fn command_rows(&self) -> Vec<(ActivityResource<'a>, Evidence)> {
        execution_command_activities(self.session, self.activity)
            .into_iter()
            .map(|(activity, evidence)| {
                (
                    ActivityResource {
                        session: self.session,
                        activity,
                    },
                    evidence,
                )
            })
            .collect()
    }
    pub fn commands(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        self.command_rows().into_iter().map(|(command, _)| command)
    }
    pub fn commands_with_evidence(
        &self,
    ) -> impl Iterator<Item = (ActivityResource<'a>, Evidence)> + 'a {
        self.command_rows().into_iter()
    }
    pub fn command_ids(&self) -> impl Iterator<Item = &'a str> + 'a {
        self.command_rows()
            .into_iter()
            .map(|(command, _)| command.id())
    }
    pub fn command_count(&self) -> usize {
        self.command_rows().len()
    }
    pub fn markdown(&self) -> String {
        self.activity().markdown()
    }
}

pub(super) fn execution_command_activities<'a>(
    session: &'a Session,
    parent: &'a Activity,
) -> Vec<(&'a Activity, Evidence)> {
    session
        .execution_order()
        .into_iter()
        .filter(|activity| activity.kind == Kind::Command)
        .filter_map(|activity| {
            let (owner, evidence, ambiguous) = command_parent(session, activity);
            (!ambiguous && owner == Some(parent.id.as_str())).then_some((activity, evidence))
        })
        .collect()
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
        summarize_round_usage(self.round())
    }
    pub fn has_outputs(&self) -> bool {
        !self.round().outputs.is_empty()
    }
    pub fn response_content_available(&self) -> bool {
        self.has_outputs()
    }
    pub fn executions(&self) -> impl Iterator<Item = ExecutionResource<'a>> + 'a {
        let session = self.session;
        let model = self.model;
        session
            .execution_order()
            .into_iter()
            .filter(|activity| is_execution(activity))
            .filter_map(move |activity| {
                let link = round_link(session, activity);
                (!link.ambiguous && link.round.is_some_and(|round| round.id == model.id))
                    .then_some(ExecutionResource { session, activity })
            })
            .collect::<Vec<_>>()
            .into_iter()
    }
    pub fn parent_turn(&self) -> Option<TurnResource<'a>> {
        turn_for_id(self.session, self.model.turn.as_deref()?)
    }
    pub fn turn_resource(&self) -> Option<TurnResource<'a>> {
        self.parent_turn()
    }
    pub fn owned_activities(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        owned_activities(self.session, &self.model.id, None).into_iter()
    }
    pub fn input_activities(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        owned_activities(self.session, &self.model.id, Some(MemberRelation::Input)).into_iter()
    }
    pub fn output_activities(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        owned_activities(self.session, &self.model.id, Some(MemberRelation::Output)).into_iter()
    }
    /// Standalone activities definitively owned by this round but not absorbed
    /// as input/output members and not executions (exposed by `executions`).
    pub fn standalone_activities(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        round_standalone_activities(self.session, self.model).into_iter()
    }
    /// Explicit final-answer occurrences produced by this round.
    pub fn final_answers(&self) -> impl Iterator<Item = FinalAnswer<'a>> + 'a {
        round_final_answers(self.session, self.model, self.round).into_iter()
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

fn round_standalone_activities<'a>(
    session: &'a Session,
    model: &'a Activity,
) -> Vec<ActivityResource<'a>> {
    let order = session.execution_order();
    let ownership = group::activity_ownership(session, &order);
    order
        .into_iter()
        .filter_map(|activity| {
            if activity.id == model.id || is_execution(activity) {
                return None;
            }
            if ownership
                .owners
                .get(&activity.id)
                .is_some_and(|owner| owner.model == model.id)
            {
                return None;
            }
            let state = association(session, &ownership, activity);
            (!state.ambiguous && state.round.is_some_and(|round| round.id == model.id))
                .then_some(ActivityResource { session, activity })
        })
        .collect()
}

fn round_final_answers<'a>(
    session: &'a Session,
    model: &'a Activity,
    round: &'a Round,
) -> Vec<FinalAnswer<'a>> {
    let order = session.execution_order();
    let ownership = group::activity_ownership(session, &order);
    let mut answers = Vec::new();
    for occurrence in &round.outputs {
        if Session::role(occurrence) != Role::FinalAnswer {
            continue;
        }
        let activity = order.iter().copied().find(|activity| {
            activity.kind == Kind::Assistant
                && ownership.owners.get(&activity.id).is_some_and(|owner| {
                    owner.model == model.id && owner.relation == MemberRelation::Output
                })
                && activity.details.iter().any(|detail| {
                    detail.line == occurrence.line
                        && (detail.content_id == occurrence.content_id
                            || detail.reference == occurrence.reference)
                })
        });
        answers.push(FinalAnswer {
            session,
            model,
            occurrence,
            activity,
        });
    }
    answers
}

fn owned_activities<'a>(
    session: &'a Session,
    model_id: &str,
    relation: Option<MemberRelation>,
) -> Vec<ActivityResource<'a>> {
    let order = session.execution_order();
    let ownership = group::activity_ownership(session, &order);
    order
        .into_iter()
        .filter_map(|activity| {
            let owner = ownership.owners.get(&activity.id)?;
            (owner.model == model_id && relation.is_none_or(|relation| owner.relation == relation))
                .then_some(ActivityResource { session, activity })
        })
        .collect()
}

fn turn_owned_activities<'a>(session: &'a Session, turn_id: &str) -> Vec<ActivityResource<'a>> {
    let order = session.execution_order();
    let ownership = group::activity_ownership(session, &order);
    order
        .into_iter()
        .filter_map(|activity| {
            if activity.kind == Kind::Model {
                return None;
            }
            let state = association(session, &ownership, activity);
            (!state.ambiguous && state.turn == Some(turn_id))
                .then_some(ActivityResource { session, activity })
        })
        .collect()
}

fn turn_for_id<'a>(session: &'a Session, id: &str) -> Option<TurnResource<'a>> {
    let rows = turn_ids(session);
    let index = rows.iter().position(|(turn, _)| *turn == id)?;
    let observations = session.turns.get(id).map(Vec::as_slice).unwrap_or(&[]);
    Some(TurnResource {
        session,
        id: rows[index].0,
        number: index + 1,
        observations,
    })
}

fn turn_resources(session: &Session) -> Vec<TurnResource<'_>> {
    turn_ids(session)
        .into_iter()
        .enumerate()
        .map(|(index, (id, _))| TurnResource {
            session,
            id,
            number: index + 1,
            observations: session.turns.get(id).map(Vec::as_slice).unwrap_or(&[]),
        })
        .collect()
}

fn execution_resource<'a>(
    session: &'a Session,
    activity: &'a Activity,
) -> Option<ExecutionResource<'a>> {
    is_execution(activity).then_some(ExecutionResource { session, activity })
}

fn unassociated_and_ambiguous<'a>(
    session: &'a Session,
) -> (Vec<ActivityResource<'a>>, Vec<ActivityResource<'a>>) {
    let order = session.execution_order();
    let ownership = group::activity_ownership(session, &order);
    let mut unassociated = Vec::new();
    let mut ambiguous = Vec::new();
    for activity in order {
        let mut state = association(session, &ownership, activity);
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
            state.turn = None;
            state.round = None;
        }
        if state.ambiguous {
            ambiguous.push(ActivityResource { session, activity });
            continue;
        }
        let round_model = activity.round.is_some() && activity.kind == Kind::Model;
        if state.turn.is_some() || state.round.is_some() || round_model {
            continue;
        }
        unassociated.push(ActivityResource { session, activity });
    }
    (unassociated, ambiguous)
}

pub(crate) fn turn_count(session: &Session) -> usize {
    turn_ids(session).len()
}

pub(crate) fn execution_count(session: &Session) -> usize {
    session
        .activities
        .iter()
        .filter(|activity| is_execution(activity))
        .count()
}

impl<'a> SessionAccess<'a> {
    /// Turns in chronological order.
    pub fn turns(&self) -> impl Iterator<Item = TurnResource<'a>> + 'a {
        turn_resources(self.session).into_iter()
    }
    pub fn turn_ids(&self) -> impl Iterator<Item = &'a str> + 'a {
        turn_resources(self.session)
            .into_iter()
            .map(|turn| turn.id())
    }
    pub fn turn(&self, id: &str) -> Option<TurnResource<'a>> {
        turn_for_id(self.session, id)
    }
    /// Model-issued executions (tool invocations and gev retrieval) in order.
    pub fn executions(&self) -> impl Iterator<Item = ExecutionResource<'a>> + 'a {
        let session = self.session;
        session
            .execution_order()
            .into_iter()
            .filter_map(move |activity| execution_resource(session, activity))
            .collect::<Vec<_>>()
            .into_iter()
    }
    pub fn execution(&self, id: &str) -> Option<ExecutionResource<'a>> {
        let activity = self.session.resolve(id)?;
        execution_resource(self.session, activity)
    }
    pub fn execution_at(&self, index: usize) -> Option<ExecutionResource<'a>> {
        self.executions().nth(index)
    }
    pub fn unassociated_activities(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        unassociated_and_ambiguous(self.session).0.into_iter()
    }
    pub fn unassociated(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        self.unassociated_activities()
    }
    pub fn ambiguous_activities(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        unassociated_and_ambiguous(self.session).1.into_iter()
    }
    pub fn ambiguous(&self) -> impl Iterator<Item = ActivityResource<'a>> + 'a {
        self.ambiguous_activities()
    }
    pub fn usage_summary(&self) -> UsageSummary {
        summarize_usage(self.rounds().map(|round| round.round()))
    }
    pub fn usage(&self) -> Option<UsageSummary> {
        let summary = self.usage_summary();
        summary.is_available().then_some(summary)
    }
}

impl<'a> ActivityResource<'a> {
    pub fn owner_round_id(&self) -> Option<&'a str> {
        let activity = self.activity();
        if activity.round.is_some() && activity.kind == Kind::Model {
            return Some(&activity.id);
        }
        let order = self.session.execution_order();
        let ownership = group::activity_ownership(self.session, &order);
        let state = association(self.session, &ownership, activity);
        if state.ambiguous {
            return None;
        }
        state.round.map(|model| model.id.as_str())
    }
    pub fn owner_round(&self) -> Option<RoundResource<'a>> {
        let id = self.owner_round_id()?;
        let model = self.session.resolve(id)?;
        round_resource(self.session, model)
    }
    pub fn owner_turn_id(&self) -> Option<&'a str> {
        let activity = self.activity();
        let order = self.session.execution_order();
        let ownership = group::activity_ownership(self.session, &order);
        let state = association(self.session, &ownership, activity);
        (!state.ambiguous).then_some(state.turn).flatten()
    }
    pub fn owner_turn(&self) -> Option<TurnResource<'a>> {
        turn_for_id(self.session, self.owner_turn_id()?)
    }
}

#[cfg(test)]
mod tests;
