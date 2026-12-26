//! Derived Execution-wall ownership for inference rounds.
//!
//! Grouping is a read-only presentation projection over the shared session
//! model. It never mutates activities, rounds, occurrences or relationships.

use super::semantic::{self, Content, Status};
use super::{Activity, Evidence, Kind, Link, Occurrence, Session};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// How an absorbed activity belongs to its inference brick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MemberRelation {
    Input,
    Output,
}

/// One activity absorbed into an inference brick.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GroupMember {
    pub id: String,
    pub relation: MemberRelation,
    pub evidence: Evidence,
    pub line: usize,
}

/// A directly linked activity that remains a standalone brick.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RelatedActivity {
    pub id: String,
    pub kind: Kind,
    pub label: String,
    pub status: Status,
    pub slot: usize,
}

/// One model round's grouped presentation.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct InferenceGroup {
    pub model: String,
    pub members: Vec<GroupMember>,
    pub related: Vec<RelatedActivity>,
}

/// One reliable one-to-one tool invocation and observed shell execution.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ActionGroup {
    pub tool: String,
    pub command: String,
    pub evidence: Evidence,
}

/// Derived Execution-wall projection. `slots` resolves every original activity
/// identity to its owning brick slot, including absorbed activities.
#[derive(Clone, Debug, Default, PartialEq)]
#[allow(dead_code)]
pub(crate) struct WallProjection {
    pub bricks: Vec<String>,
    pub groups: BTreeMap<String, InferenceGroup>,
    pub actions: BTreeMap<String, ActionGroup>,
    pub slots: BTreeMap<String, usize>,
}

#[allow(dead_code)]
impl WallProjection {
    pub(crate) fn group(&self, id: &str) -> Option<&InferenceGroup> {
        self.groups.get(id)
    }

    pub(crate) fn action(&self, id: &str) -> Option<&ActionGroup> {
        self.actions.get(id)
    }

    pub(crate) fn slot_of(&self, id: &str) -> Option<usize> {
        self.slots.get(id).copied()
    }

    pub(crate) fn brick_id(&self, id: &str) -> Option<&str> {
        let slot = self.slot_of(id)?;
        self.bricks.get(slot).map(String::as_str)
    }
}

/// Ownership record used by both the shared hierarchy and the wall projection.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ActivityOwner {
    pub model: String,
    pub relation: MemberRelation,
    pub evidence: Evidence,
    pub line: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ActivityOwnership {
    pub owners: BTreeMap<String, ActivityOwner>,
    pub ambiguous: BTreeSet<String>,
}

/// Missing turn identity is a wildcard only when the other side is known;
/// two explicit native turns must agree.
pub(crate) fn turn_conflict(a: Option<&str>, b: Option<&str>) -> bool {
    matches!((a, b), (Some(a), Some(b)) if a != b)
}

/// Shared occurrence matching, including folded base instructions. Only sampled
/// native history has a cross-round identity.
pub(crate) fn owns_input(a: &Activity, item: &Occurrence) -> bool {
    // A command's parent link does not make the command the owner of a tool result.
    item.reference.is_some()
        && matches!(
            a.kind,
            Kind::Instruction | Kind::User | Kind::Assistant | Kind::Tool
        )
        && (a.details.iter().any(|o| {
            o.line == item.line && o.role == item.role && o.reference == item.reference
        })
            // Codex can fold a repeated developer message into base instructions.
            || (a.kind == Kind::Instruction
                && a.records.iter().any(|r| r.line == item.line && r.event == "message")))
}

fn output_owner(
    session: &Session,
    activity: &Activity,
) -> (Option<(String, Evidence, usize)>, bool) {
    if activity.kind != Kind::Assistant {
        return (None, false);
    }
    let parents: BTreeSet<&str> = activity
        .links
        .iter()
        .filter_map(|link| match link {
            Link::Parent { parent, .. }
                if session.resolve(parent).is_some_and(|a| a.round.is_some()) =>
            {
                Some(parent.as_str())
            }
            _ => None,
        })
        .collect();
    if parents.is_empty() {
        return (None, false);
    }
    if parents.len() != 1 {
        return (None, true);
    }
    let Some(parent) = parents.into_iter().next().map(str::to_owned) else {
        return (None, false);
    };
    let Some(model) = session.resolve(&parent) else {
        return (None, false);
    };
    if turn_conflict(activity.turn.as_deref(), model.turn.as_deref()) {
        return (None, true);
    }
    let evidence = activity
        .links
        .iter()
        .find_map(|link| match link {
            Link::Parent {
                parent: id,
                evidence,
            } if id == &parent => Some(*evidence),
            _ => None,
        })
        .unwrap_or(Evidence::Unavailable);
    let line = activity
        .details
        .last()
        .map(|o| o.line)
        .or_else(|| activity.first_observation())
        .unwrap_or_default();
    (Some((parent, evidence, line)), false)
}

#[derive(Clone, Copy)]
struct DenseOwner {
    model_slot: usize,
    relation: MemberRelation,
    evidence: Evidence,
    line: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct DetailOccurrenceKey<'a> {
    line: usize,
    role: &'a str,
    reference: &'a str,
}

struct MergedCandidates<'a> {
    detail: &'a [usize],
    folded: &'a [usize],
    detail_pos: usize,
    folded_pos: usize,
}

impl<'a> MergedCandidates<'a> {
    fn new(detail: &'a [usize], folded: &'a [usize]) -> Self {
        Self {
            detail,
            folded,
            detail_pos: 0,
            folded_pos: 0,
        }
    }
}

impl Iterator for MergedCandidates<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        let detail = self.detail.get(self.detail_pos).copied();
        let folded = self.folded.get(self.folded_pos).copied();
        match (detail, folded) {
            (None, None) => None,
            (Some(detail), None) => {
                self.detail_pos += 1;
                Some(detail)
            }
            (None, Some(folded)) => {
                self.folded_pos += 1;
                Some(folded)
            }
            (Some(detail), Some(folded)) if detail < folded => {
                self.detail_pos += 1;
                Some(detail)
            }
            (Some(detail), Some(folded)) if folded < detail => {
                self.folded_pos += 1;
                Some(folded)
            }
            (Some(detail), Some(_)) => {
                self.detail_pos += 1;
                self.folded_pos += 1;
                Some(detail)
            }
        }
    }
}

pub(crate) fn activity_ownership<'a>(
    session: &'a Session,
    order: &[&'a Activity],
) -> ActivityOwnership {
    // Dense membership state keyed by activity identity slot. Activity IDs are
    // unique in normal sessions; sharing a slot preserves the accepted
    // ID-keyed map/set semantics even if a caller constructs duplicates.
    let mut slot_by_id: HashMap<&'a str, usize> = HashMap::new();
    let mut slot_ids: Vec<&'a str> = Vec::new();
    for activity in session
        .activities
        .iter()
        .map(|a| a.as_ref())
        .chain(order.iter().copied())
    {
        let id = activity.id.as_str();
        if !slot_by_id.contains_key(id) {
            let slot = slot_ids.len();
            slot_by_id.insert(id, slot);
            slot_ids.push(id);
        }
    }
    let order_slots: Vec<usize> = order
        .iter()
        .map(|activity| slot_by_id[activity.id.as_str()])
        .collect();
    let mut owner_state: Vec<Option<DenseOwner>> = vec![None; slot_ids.len()];
    let mut ambiguous_state: Vec<bool> = vec![false; slot_ids.len()];
    // Producing relationships take precedence. A previous response sampled as a
    // later input stays owned by the inference that produced it.
    for (order_index, activity) in order.iter().enumerate() {
        let slot = order_slots[order_index];
        let (owner, contradiction) = output_owner(session, activity);
        if contradiction {
            ambiguous_state[slot] = true;
        }
        if let Some((model, evidence, line)) = owner {
            let model_slot = slot_by_id[model.as_str()];
            owner_state[slot] = Some(DenseOwner {
                model_slot,
                relation: MemberRelation::Output,
                evidence,
                line,
            });
        }
    }

    // Instructions and user messages belong to the earliest reliably matching
    // inference input occurrence in the same turn. Index every candidate that
    // can satisfy owns_input: exact (line, role, reference) details and folded
    // base-instruction message lines. Buckets stay in candidate order.
    let candidates: Vec<&Activity> = order
        .iter()
        .copied()
        .filter(|a| matches!(a.kind, Kind::Instruction | Kind::User))
        .collect();
    let candidate_slots: Vec<usize> = candidates
        .iter()
        .map(|activity| slot_by_id[activity.id.as_str()])
        .collect();
    let mut detail_index: HashMap<DetailOccurrenceKey<'a>, Vec<usize>> = HashMap::new();
    let mut folded_instruction_index: HashMap<usize, Vec<usize>> = HashMap::new();
    for (candidate_index, &activity) in candidates.iter().enumerate() {
        for detail in &activity.details {
            let Some(reference) = detail.reference.as_deref() else {
                continue;
            };
            let key = DetailOccurrenceKey {
                line: detail.line,
                role: detail.role.as_str(),
                reference,
            };
            let entries = detail_index.entry(key).or_default();
            if entries.last() != Some(&candidate_index) {
                entries.push(candidate_index);
            }
        }
        if activity.kind == Kind::Instruction {
            for record in &activity.records {
                if record.event == "message" {
                    let entries = folded_instruction_index.entry(record.line).or_default();
                    if entries.last() != Some(&candidate_index) {
                        entries.push(candidate_index);
                    }
                }
            }
        }
    }
    for (order_index, &model) in order.iter().enumerate() {
        let Some(round) = model.round.as_ref() else {
            continue;
        };
        let model_slot = order_slots[order_index];
        for occurrence in &round.inputs {
            let Some(reference) = occurrence.reference.as_deref() else {
                continue;
            };
            let detail_matches = detail_index
                .get(&DetailOccurrenceKey {
                    line: occurrence.line,
                    role: occurrence.role.as_str(),
                    reference,
                })
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let folded_matches = folded_instruction_index
                .get(&occurrence.line)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            if detail_matches.is_empty() && folded_matches.is_empty() {
                continue;
            }

            let mut first: Option<usize> = None;
            let mut multiple = false;
            for candidate_index in MergedCandidates::new(detail_matches, folded_matches) {
                let slot = candidate_slots[candidate_index];
                if owner_state[slot].is_some() || ambiguous_state[slot] {
                    continue;
                }
                let candidate = candidates[candidate_index];
                if turn_conflict(candidate.turn.as_deref(), model.turn.as_deref()) {
                    continue;
                }
                if !owns_input(candidate, occurrence) {
                    continue;
                }
                if first.is_some() {
                    multiple = true;
                    break;
                }
                first = Some(candidate_index);
            }

            if multiple {
                // Two independent activities claim the same recorded input.
                // Neither may be folded into the brick without guessing.
                for candidate_index in MergedCandidates::new(detail_matches, folded_matches) {
                    let slot = candidate_slots[candidate_index];
                    if owner_state[slot].is_some() {
                        continue;
                    }
                    let candidate = candidates[candidate_index];
                    if turn_conflict(candidate.turn.as_deref(), model.turn.as_deref()) {
                        continue;
                    }
                    if owns_input(candidate, occurrence) {
                        ambiguous_state[slot] = true;
                    }
                }
                continue;
            }

            let Some(candidate_index) = first else {
                continue;
            };
            let slot = candidate_slots[candidate_index];
            if ambiguous_state[slot] || owner_state[slot].is_some() {
                continue;
            }
            owner_state[slot] = Some(DenseOwner {
                model_slot,
                relation: MemberRelation::Input,
                evidence: occurrence.evidence,
                line: occurrence.line,
            });
        }
    }

    let mut owners: BTreeMap<String, ActivityOwner> = BTreeMap::new();
    for (slot, owner) in owner_state.into_iter().enumerate() {
        if let Some(owner) = owner {
            owners.insert(
                slot_ids[slot].to_owned(),
                ActivityOwner {
                    model: slot_ids[owner.model_slot].to_owned(),
                    relation: owner.relation,
                    evidence: owner.evidence,
                    line: owner.line,
                },
            );
        }
    }
    let mut ambiguous: BTreeSet<String> = BTreeSet::new();
    for (slot, is_ambiguous) in ambiguous_state.into_iter().enumerate() {
        if is_ambiguous {
            ambiguous.insert(slot_ids[slot].to_owned());
        }
    }
    ActivityOwnership { owners, ambiguous }
}

/// Accepted exhaustive ownership algorithm retained as an independent
/// reference for equivalence tests. It deliberately uses the original linear
/// candidate scans and string-keyed membership state.
#[cfg(test)]
pub(crate) fn reference_activity_ownership(
    session: &Session,
    order: &[&Activity],
) -> ActivityOwnership {
    let mut owners: BTreeMap<String, ActivityOwner> = BTreeMap::new();
    let mut ambiguous: BTreeSet<String> = BTreeSet::new();
    for activity in order {
        let (owner, contradiction) = output_owner(session, activity);
        if contradiction {
            ambiguous.insert(activity.id.clone());
        }
        if let Some((model, evidence, line)) = owner {
            owners.insert(
                activity.id.clone(),
                ActivityOwner {
                    model,
                    relation: MemberRelation::Output,
                    evidence,
                    line,
                },
            );
        }
    }

    let candidates: Vec<&Activity> = order
        .iter()
        .copied()
        .filter(|a| matches!(a.kind, Kind::Instruction | Kind::User))
        .collect();
    for model in order.iter().filter(|a| a.round.is_some()) {
        let round = model.round.as_ref().expect("model round");
        for occurrence in &round.inputs {
            let mut matches = candidates.iter().copied().filter(|activity| {
                !owners.contains_key(&activity.id)
                    && !ambiguous.contains(&activity.id)
                    && !turn_conflict(activity.turn.as_deref(), model.turn.as_deref())
                    && owns_input(activity, occurrence)
            });
            let Some(activity) = matches.next() else {
                continue;
            };
            if matches.next().is_some() {
                for candidate in candidates.iter().copied().filter(|a| {
                    !owners.contains_key(&a.id)
                        && !turn_conflict(a.turn.as_deref(), model.turn.as_deref())
                        && owns_input(a, occurrence)
                }) {
                    ambiguous.insert(candidate.id.clone());
                }
                continue;
            }
            if ambiguous.contains(&activity.id) {
                continue;
            }
            owners.insert(
                activity.id.clone(),
                ActivityOwner {
                    model: model.id.clone(),
                    relation: MemberRelation::Input,
                    evidence: occurrence.evidence,
                    line: occurrence.line,
                },
            );
        }
    }
    ActivityOwnership { owners, ambiguous }
}

pub(crate) fn wall_projection(session: &Session) -> WallProjection {
    let projection = session.semantic_projection();
    let order = &projection.execution_order;
    let owners = &projection.ownership.owners;

    // A tool invocation and its observed shell execution are one Action brick
    // only when both sides have exactly one reliable partner and the recorded
    // shell command is present. One-to-many and ambiguous links stay separate.
    let mut command_parents: BTreeMap<String, Vec<(String, Evidence)>> = BTreeMap::new();
    let mut tool_commands: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for &activity_index in order {
        let activity = &session.activities[activity_index];
        if activity.kind != Kind::Command {
            continue;
        }
        let has_command = session.semantic_activity(&activity.id).is_some_and(
            |view| matches!(view.content, Content::Shell(ref shell) if shell.command.is_some()),
        );
        if !has_command {
            continue;
        }
        let mut parents: Vec<(String, Evidence)> = Vec::new();
        for link in &activity.links {
            if let Link::Parent { parent, evidence } = link {
                if let Some(tool) = session.resolve(parent) {
                    if tool.kind == Kind::Tool
                        && !turn_conflict(activity.turn.as_deref(), tool.turn.as_deref())
                        && !parents.iter().any(|(id, _)| id == parent)
                    {
                        parents.push((parent.clone(), *evidence));
                    }
                }
            }
        }
        if parents.len() != 1 {
            continue;
        }
        let (tool, evidence) = &parents[0];
        command_parents.insert(activity.id.clone(), vec![(tool.clone(), *evidence)]);
        tool_commands
            .entry(tool.clone())
            .or_default()
            .push(activity.id.clone());
    }
    let mut action_owners: BTreeMap<String, String> = BTreeMap::new();
    let mut action_evidence: BTreeMap<String, Evidence> = BTreeMap::new();
    for (tool, commands) in &tool_commands {
        if commands.len() != 1 {
            continue;
        }
        let command = &commands[0];
        if command_parents
            .get(command)
            .is_none_or(|parents| parents.len() != 1 || parents[0].0 != *tool)
        {
            continue;
        }
        action_owners.insert(command.clone(), tool.clone());
        if let Some(parents) = command_parents.get(command) {
            action_evidence.insert(tool.clone(), parents[0].1);
        }
    }

    let mut bricks = Vec::new();
    for &activity_index in order {
        let activity = &session.activities[activity_index];
        if let Some(owner) = owners.get(&activity.id) {
            if owner.model != activity.id {
                continue;
            }
        }
        if let Some(owner) = action_owners.get(&activity.id) {
            if owner != &activity.id {
                continue;
            }
        }
        bricks.push(activity.id.clone());
    }

    let mut slots = BTreeMap::new();
    for (slot, brick) in bricks.iter().enumerate() {
        slots.insert(brick.clone(), slot);
        for (activity_id, owner) in owners {
            if &owner.model == brick && activity_id != brick {
                slots.insert(activity_id.clone(), slot);
            }
        }
        for (command_id, tool_id) in &action_owners {
            if tool_id == brick {
                slots.insert(command_id.clone(), slot);
            }
        }
    }

    let mut actions = BTreeMap::new();
    for (command, tool) in &action_owners {
        if bricks.iter().any(|brick| brick == tool) {
            actions.insert(
                tool.clone(),
                ActionGroup {
                    tool: tool.clone(),
                    command: command.clone(),
                    evidence: action_evidence
                        .get(tool)
                        .copied()
                        .unwrap_or(Evidence::Unavailable),
                },
            );
        }
    }

    // Reverse indexes for group construction. Each is built once over the
    // canonical execution order and borrows canonical ownership; final
    // self/ownership/link and slot checks preserve the accepted predicates.
    let mut members_by_model: HashMap<&str, Vec<(usize, &ActivityOwner)>> = HashMap::new();
    for &activity_index in order {
        let activity = &session.activities[activity_index];
        if let Some(owner) = owners.get(&activity.id) {
            members_by_model
                .entry(owner.model.as_str())
                .or_default()
                .push((activity_index, owner));
        }
    }
    let mut related_by_parent: HashMap<&str, Vec<usize>> = HashMap::new();
    for &activity_index in order {
        let activity = &session.activities[activity_index];
        for link in &activity.links {
            let parent = match link {
                Link::Parent { parent, .. } | Link::RequestedBy(parent) => parent,
                _ => continue,
            };
            let candidates = related_by_parent.entry(parent.as_str()).or_default();
            if candidates.last() != Some(&activity_index) {
                candidates.push(activity_index);
            }
        }
    }
    let mut groups = BTreeMap::new();
    for brick in bricks.iter() {
        let Some(model_index) = projection.activity_index(brick) else {
            continue;
        };
        let model = &session.activities[model_index];
        if model.round.is_none() {
            continue;
        }
        let member_candidates = members_by_model
            .get(model.id.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut members = Vec::with_capacity(member_candidates.len());
        for &(activity_index, owner) in member_candidates {
            let activity = &session.activities[activity_index];
            if activity.id == model.id {
                continue;
            }
            members.push(GroupMember {
                id: activity.id.clone(),
                relation: owner.relation,
                evidence: owner.evidence,
                line: owner.line,
            });
        }
        let related_candidates = related_by_parent
            .get(model.id.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let related = related_candidates
            .iter()
            .filter_map(|&activity_index| {
                let activity = &session.activities[activity_index];
                if activity.id == model.id
                    || owners
                        .get(&activity.id)
                        .is_some_and(|owner| owner.model == model.id)
                {
                    return None;
                }
                let linked = activity.links.iter().any(|link| match link {
                    Link::Parent { parent, .. } | Link::RequestedBy(parent) => parent == &model.id,
                    _ => false,
                });
                if !linked {
                    return None;
                }
                let view = projection
                    .activity_index(&activity.id)
                    .map(|index| session.project_activity(&session.activities[index]))?;
                Some(RelatedActivity {
                    id: activity.id.clone(),
                    kind: activity.kind.clone(),
                    label: view.label.to_owned(),
                    status: semantic::status(activity),
                    slot: *slots.get(&activity.id)?,
                })
            })
            .collect();
        groups.insert(
            model.id.clone(),
            InferenceGroup {
                model: model.id.clone(),
                members,
                related,
            },
        );
    }

    WallProjection {
        bricks,
        groups,
        actions,
        slots,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::document::{self, BlockKind};
    use crate::session::{grouped_activity, grouped_content, import, Ingestor, Observation, Round};
    use serde_json::{json, Value};
    use std::path::Path;

    fn load(adapter: &str, file: &str) -> Session {
        import(adapter, &Path::new("tests/fixtures").join(file)).unwrap()
    }

    fn reference_wall_projection(session: &Session) -> WallProjection {
        let order = session.execution_order();
        let ownership = reference_activity_ownership(session, &order);
        let owners = ownership.owners;
        let mut command_parents: BTreeMap<String, Vec<(String, Evidence)>> = BTreeMap::new();
        let mut tool_commands: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for activity in &order {
            if activity.kind != Kind::Command {
                continue;
            }
            let has_command = session.semantic_activity(&activity.id).is_some_and(
                |view| matches!(view.content, Content::Shell(ref shell) if shell.command.is_some()),
            );
            if !has_command {
                continue;
            }
            let mut parents: Vec<(String, Evidence)> = Vec::new();
            for link in &activity.links {
                if let Link::Parent { parent, evidence } = link {
                    if let Some(tool) = session.resolve(parent) {
                        if tool.kind == Kind::Tool
                            && !turn_conflict(activity.turn.as_deref(), tool.turn.as_deref())
                            && !parents.iter().any(|(id, _)| id == parent)
                        {
                            parents.push((parent.clone(), *evidence));
                        }
                    }
                }
            }
            if parents.len() != 1 {
                continue;
            }
            let (tool, evidence) = &parents[0];
            command_parents.insert(activity.id.clone(), vec![(tool.clone(), *evidence)]);
            tool_commands
                .entry(tool.clone())
                .or_default()
                .push(activity.id.clone());
        }
        let mut action_owners: BTreeMap<String, String> = BTreeMap::new();
        let mut action_evidence: BTreeMap<String, Evidence> = BTreeMap::new();
        for (tool, commands) in &tool_commands {
            if commands.len() != 1 {
                continue;
            }
            let command = &commands[0];
            if command_parents
                .get(command)
                .is_none_or(|parents| parents.len() != 1 || parents[0].0 != *tool)
            {
                continue;
            }
            action_owners.insert(command.clone(), tool.clone());
            if let Some(parents) = command_parents.get(command) {
                action_evidence.insert(tool.clone(), parents[0].1);
            }
        }
        let mut bricks = Vec::new();
        for activity in &order {
            if let Some(owner) = owners.get(&activity.id) {
                if owner.model != activity.id {
                    continue;
                }
            }
            if let Some(owner) = action_owners.get(&activity.id) {
                if owner != &activity.id {
                    continue;
                }
            }
            bricks.push(activity.id.clone());
        }
        let mut slots = BTreeMap::new();
        for (slot, brick) in bricks.iter().enumerate() {
            slots.insert(brick.clone(), slot);
            for (activity_id, owner) in &owners {
                if &owner.model == brick && activity_id != brick {
                    slots.insert(activity_id.clone(), slot);
                }
            }
            for (command_id, tool_id) in &action_owners {
                if tool_id == brick {
                    slots.insert(command_id.clone(), slot);
                }
            }
        }
        let mut actions = BTreeMap::new();
        for (command, tool) in &action_owners {
            if bricks.iter().any(|brick| brick == tool) {
                actions.insert(
                    tool.clone(),
                    ActionGroup {
                        tool: tool.clone(),
                        command: command.clone(),
                        evidence: action_evidence
                            .get(tool)
                            .copied()
                            .unwrap_or(Evidence::Unavailable),
                    },
                );
            }
        }
        let mut groups = BTreeMap::new();
        for brick in bricks.iter() {
            let Some(model) = session.resolve(brick) else {
                continue;
            };
            if model.round.is_none() {
                continue;
            }
            let mut members = Vec::new();
            for activity in &order {
                if activity.id == model.id {
                    continue;
                }
                let Some(owner) = owners.get(&activity.id) else {
                    continue;
                };
                if owner.model != model.id {
                    continue;
                }
                members.push(GroupMember {
                    id: activity.id.clone(),
                    relation: owner.relation,
                    evidence: owner.evidence,
                    line: owner.line,
                });
            }
            let related = order
                .iter()
                .filter_map(|activity| {
                    if activity.id == model.id
                        || owners
                            .get(&activity.id)
                            .is_some_and(|owner| owner.model == model.id)
                    {
                        return None;
                    }
                    let linked = activity.links.iter().any(|link| match link {
                        Link::Parent { parent, .. } | Link::RequestedBy(parent) => {
                            parent == &model.id
                        }
                        _ => false,
                    });
                    if !linked {
                        return None;
                    }
                    let view = session.semantic_activity(&activity.id)?;
                    Some(RelatedActivity {
                        id: activity.id.clone(),
                        kind: activity.kind.clone(),
                        label: view.label.to_owned(),
                        status: semantic::status(activity),
                        slot: *slots.get(&activity.id)?,
                    })
                })
                .collect();
            groups.insert(
                model.id.clone(),
                InferenceGroup {
                    model: model.id.clone(),
                    members,
                    related,
                },
            );
        }
        WallProjection {
            bricks,
            groups,
            actions,
            slots,
        }
    }

    #[test]
    fn wall_projection_matches_direct_ownership_reference() {
        for (adapter, file) in [
            ("codex", "codex.jsonl"),
            ("codex", "greeting-codex.jsonl"),
            ("codex", "window.jsonl"),
            ("codex", "context-window.jsonl"),
            ("gev", "gev/direct/events.jsonl"),
            ("gev", "gev/need/events.jsonl"),
            ("gev", "gev/native/basic/events.jsonl"),
            ("gev", "gev/native/parallel/events.jsonl"),
            ("gev", "gev/native/files/events.jsonl"),
        ] {
            let session = load(adapter, file);
            let actual = wall_projection(&session);
            let expected = reference_wall_projection(&session);
            assert_eq!(
                format!("{actual:?}"),
                format!("{expected:?}"),
                "finalized fixture {file}"
            );
            let projection = session.semantic_projection();
            let order = session.execution_order();
            let direct = activity_ownership(&session, &order);
            let reference = reference_activity_ownership(&session, &order);
            assert_eq!(
                direct, reference,
                "optimized/reference ownership fixture {file}"
            );
            assert_eq!(
                projection.ownership, reference,
                "canonical ownership fixture {file}"
            );
        }
    }

    #[test]
    fn wall_projection_matches_reference_across_unfinished_snapshots() {
        let path = Path::new("tests/fixtures/codex.jsonl");
        let bytes = std::fs::read(path).unwrap();
        let lines: Vec<&[u8]> = bytes.split_inclusive(|&b| b == b'\n').collect();
        let mut reader = Ingestor::new("codex", path).unwrap();
        for (index, line) in lines.iter().enumerate() {
            reader.push(line);
            if index % 37 == 0 || index + 1 == lines.len() {
                let snapshot = reader.snapshot();
                let actual = wall_projection(snapshot);
                let expected = reference_wall_projection(snapshot);
                assert_eq!(
                    format!("{actual:?}"),
                    format!("{expected:?}"),
                    "unfinished line {}",
                    index + 1
                );
            }
        }
        let finished = reader.finish();
        assert_eq!(
            format!("{:?}", wall_projection(&finished)),
            format!("{:?}", reference_wall_projection(&finished)),
            "finished fixture"
        );
    }

    fn assert_wall_matches_reference(session: &Session, label: &str) -> WallProjection {
        let actual = wall_projection(session);
        let expected = reference_wall_projection(session);
        assert_eq!(actual, expected, "{label}");
        actual
    }

    #[test]
    fn wall_groups_index_multiple_members_and_multi_group_relations() {
        let key_a = ownership_occurrence(10, "user", None, Some("key-a"), Evidence::Recorded);
        let key_b = ownership_occurrence(11, "user", None, Some("key-b"), Evidence::Recorded);
        let key_c = ownership_occurrence(12, "user", None, Some("key-c"), Evidence::Recorded);
        let activities = vec![
            ownership_activity(
                "user-a",
                Some("t1"),
                Kind::User,
                vec![key_a.clone()],
                vec![],
                vec![ownership_obs(10, "message")],
            ),
            ownership_activity(
                "user-b",
                Some("t1"),
                Kind::User,
                vec![key_b.clone()],
                vec![],
                vec![ownership_obs(11, "message")],
            ),
            ownership_activity(
                "user-c",
                Some("t1"),
                Kind::User,
                vec![key_c.clone()],
                vec![],
                vec![ownership_obs(12, "message")],
            ),
            ownership_activity(
                "answer",
                Some("t1"),
                Kind::Assistant,
                vec![ownership_occurrence(
                    13,
                    "assistant",
                    None,
                    Some("answer"),
                    Evidence::Recorded,
                )],
                vec![Link::Parent {
                    parent: "m1".into(),
                    evidence: Evidence::Inferred,
                }],
                vec![ownership_obs(13, "message")],
            ),
            ownership_activity(
                "related-both",
                Some("t2"),
                Kind::Retrieval,
                vec![ownership_occurrence(
                    14,
                    "tool",
                    None,
                    Some("related"),
                    Evidence::Recorded,
                )],
                vec![
                    Link::Parent {
                        parent: "m1".into(),
                        evidence: Evidence::Recorded,
                    },
                    Link::Parent {
                        parent: "m2".into(),
                        evidence: Evidence::Inferred,
                    },
                    Link::RequestedBy("m1".into()),
                    Link::RequestedBy("m1".into()),
                ],
                vec![ownership_obs(14, "retrieval")],
            ),
            ownership_activity(
                "related-missing",
                Some("t2"),
                Kind::Retrieval,
                vec![ownership_occurrence(
                    15,
                    "tool",
                    None,
                    Some("related-missing"),
                    Evidence::Recorded,
                )],
                vec![
                    Link::Parent {
                        parent: "ghost-model".into(),
                        evidence: Evidence::Recorded,
                    },
                    Link::RequestedBy("ghost-model".into()),
                    Link::UnresolvedThread("ghost-thread".into()),
                ],
                vec![ownership_obs(15, "retrieval")],
            ),
            ownership_model("m1", Some("t1"), vec![key_a.clone(), key_b.clone()], 100),
            ownership_model("m2", Some("t1"), vec![key_c.clone()], 110),
        ];
        let session = ownership_session(activities);
        let wall = assert_wall_matches_reference(&session, "multiple members and relations");
        let m1 = wall.group("m1").unwrap();
        let m1_members: Vec<(&str, MemberRelation)> = m1
            .members
            .iter()
            .map(|member| (member.id.as_str(), member.relation))
            .collect();
        assert_eq!(
            m1_members,
            vec![
                ("user-a", MemberRelation::Input),
                ("user-b", MemberRelation::Input),
                ("answer", MemberRelation::Output),
            ]
        );
        assert_eq!(m1.members[2].evidence, Evidence::Inferred);
        assert_eq!(
            m1.related
                .iter()
                .map(|related| related.id.as_str())
                .collect::<Vec<_>>(),
            vec!["related-both"]
        );
        assert_eq!(m1.related[0].label, "Retrieval");
        assert_eq!(m1.related[0].slot, wall.slot_of("related-both").unwrap());
        let m2 = wall.group("m2").unwrap();
        assert_eq!(
            m2.members
                .iter()
                .map(|member| member.id.as_str())
                .collect::<Vec<_>>(),
            vec!["user-c"]
        );
        assert_eq!(
            m2.related
                .iter()
                .map(|related| related.id.as_str())
                .collect::<Vec<_>>(),
            vec!["related-both"]
        );
        assert!(wall.groups.values().all(|group| group
            .related
            .iter()
            .all(|related| related.id != "related-missing")));
    }

    #[test]
    fn wall_groups_index_duplicate_missing_and_ambiguous_identities() {
        let duplicate_key =
            ownership_occurrence(10, "user", None, Some("duplicate"), Evidence::Recorded);
        let ambiguous_key =
            ownership_occurrence(20, "user", None, Some("ambiguous"), Evidence::Recorded);
        let activities = vec![
            ownership_activity(
                "dup-member",
                Some("t1"),
                Kind::User,
                vec![duplicate_key.clone()],
                vec![],
                vec![ownership_obs(10, "message")],
            ),
            ownership_activity(
                "dup-member",
                Some("t1"),
                Kind::User,
                vec![ownership_occurrence(
                    11,
                    "user",
                    None,
                    Some("duplicate-other"),
                    Evidence::Recorded,
                )],
                vec![],
                vec![ownership_obs(11, "message")],
            ),
            ownership_activity(
                "dup-brick",
                Some("t1"),
                Kind::Retrieval,
                vec![ownership_occurrence(
                    12,
                    "tool",
                    None,
                    Some("brick-1"),
                    Evidence::Recorded,
                )],
                vec![],
                vec![ownership_obs(12, "retrieval")],
            ),
            ownership_activity(
                "dup-brick",
                Some("t1"),
                Kind::Retrieval,
                vec![ownership_occurrence(
                    13,
                    "tool",
                    None,
                    Some("brick-2"),
                    Evidence::Recorded,
                )],
                vec![],
                vec![ownership_obs(13, "retrieval")],
            ),
            ownership_activity(
                "ambiguous-a",
                Some("t1"),
                Kind::User,
                vec![ambiguous_key.clone()],
                vec![Link::Parent {
                    parent: "m1".into(),
                    evidence: Evidence::Inferred,
                }],
                vec![ownership_obs(20, "message")],
            ),
            ownership_activity(
                "ambiguous-b",
                Some("t1"),
                Kind::User,
                vec![ambiguous_key.clone()],
                vec![],
                vec![ownership_obs(21, "message")],
            ),
            ownership_activity(
                "unresolved-parent",
                Some("t1"),
                Kind::Retrieval,
                vec![ownership_occurrence(
                    22,
                    "tool",
                    None,
                    Some("unresolved"),
                    Evidence::Recorded,
                )],
                vec![
                    Link::Parent {
                        parent: "missing".into(),
                        evidence: Evidence::Unavailable,
                    },
                    Link::RequestedBy("missing".into()),
                ],
                vec![ownership_obs(22, "retrieval")],
            ),
            ownership_model(
                "m1",
                Some("t1"),
                vec![duplicate_key.clone(), ambiguous_key.clone()],
                100,
            ),
        ];
        let session = ownership_session(activities);
        let ownership = assert_ownership_matches_reference(&session, "duplicate identities");
        assert!(!ownership.owners.contains_key("ambiguous-a"));
        assert!(!ownership.owners.contains_key("ambiguous-b"));
        assert!(ownership.ambiguous.contains("ambiguous-a"));
        assert!(ownership.ambiguous.contains("ambiguous-b"));
        let wall = assert_wall_matches_reference(&session, "duplicate/missing/ambiguous");
        assert_eq!(
            wall.group("m1")
                .unwrap()
                .members
                .iter()
                .map(|member| member.id.as_str())
                .collect::<Vec<_>>(),
            vec!["dup-member", "dup-member"]
        );
        assert_eq!(
            wall.group("m1")
                .unwrap()
                .related
                .iter()
                .map(|related| related.id.as_str())
                .collect::<Vec<_>>(),
            vec!["ambiguous-a"]
        );
        assert_eq!(
            wall.bricks
                .iter()
                .filter(|brick| brick.as_str() == "dup-brick")
                .count(),
            2
        );
        assert!(wall.slot_of("dup-brick").is_some());
        assert!(wall.slot_of("unresolved-parent").is_some());
        assert!(wall.groups.values().all(|group| group
            .related
            .iter()
            .all(|related| related.id != "unresolved-parent")));
    }

    #[test]
    fn wall_groups_index_cross_turn_historical_and_compaction() {
        let original = ownership_occurrence(
            1,
            "user",
            Some("same-id"),
            Some("original"),
            Evidence::Recorded,
        );
        let replacement = ownership_occurrence(
            25,
            "user",
            Some("same-id"),
            Some("replacement"),
            Evidence::HashVerified,
        );
        let activities = vec![
            ownership_activity(
                "old-user",
                Some("t1"),
                Kind::User,
                vec![original.clone()],
                vec![],
                vec![ownership_obs(1, "message")],
            ),
            ownership_activity(
                "old-answer",
                Some("t1"),
                Kind::Assistant,
                vec![ownership_occurrence(
                    2,
                    "assistant",
                    None,
                    Some("old-answer"),
                    Evidence::Recorded,
                )],
                vec![Link::Parent {
                    parent: "pre".into(),
                    evidence: Evidence::Recorded,
                }],
                vec![ownership_obs(2, "message")],
            ),
            ownership_model("pre", Some("t1"), vec![original.clone()], 3),
            ownership_activity(
                "compaction",
                Some("t1"),
                Kind::Compaction,
                vec![ownership_occurrence(
                    12,
                    "compacted",
                    None,
                    Some("compaction"),
                    Evidence::Unavailable,
                )],
                vec![
                    Link::ReplacesWindow("window-old".into()),
                    Link::Parent {
                        parent: "post".into(),
                        evidence: Evidence::Inferred,
                    },
                ],
                vec![ownership_obs(12, "compacted")],
            ),
            ownership_activity(
                "replacement-user",
                Some("t2"),
                Kind::User,
                vec![replacement.clone()],
                vec![],
                vec![ownership_obs(25, "message")],
            ),
            ownership_activity(
                "cross-related",
                Some("t2"),
                Kind::Retrieval,
                vec![ownership_occurrence(
                    30,
                    "tool",
                    None,
                    Some("cross-related"),
                    Evidence::Recorded,
                )],
                vec![
                    Link::Parent {
                        parent: "pre".into(),
                        evidence: Evidence::Inferred,
                    },
                    Link::RequestedBy("post".into()),
                    Link::UnresolvedThread("ghost-thread".into()),
                ],
                vec![ownership_obs(30, "retrieval")],
            ),
            ownership_model(
                "post",
                Some("t2"),
                vec![replacement.clone(), original.clone()],
                40,
            ),
        ];
        let session = ownership_session(activities);
        let wall = assert_wall_matches_reference(&session, "cross-turn/historical/compaction");
        let pre = wall.group("pre").unwrap();
        assert_eq!(
            pre.members
                .iter()
                .map(|member| (member.id.as_str(), member.evidence))
                .collect::<Vec<_>>(),
            vec![
                ("old-user", Evidence::Recorded),
                ("old-answer", Evidence::Recorded),
            ]
        );
        assert_eq!(
            pre.related
                .iter()
                .map(|related| related.id.as_str())
                .collect::<Vec<_>>(),
            vec!["cross-related"]
        );
        let post = wall.group("post").unwrap();
        assert_eq!(
            post.members
                .iter()
                .map(|member| (member.id.as_str(), member.evidence))
                .collect::<Vec<_>>(),
            vec![("replacement-user", Evidence::HashVerified)]
        );
        assert_eq!(
            post.related
                .iter()
                .map(|related| related.id.as_str())
                .collect::<Vec<_>>(),
            vec!["compaction", "cross-related"]
        );
        assert_eq!(post.related[0].label, "Context compaction");
        assert_eq!(post.related[1].label, "Retrieval");
        // Retained history is not reabsorbed by the later round, and the same
        // relation keeps its explicit/inferred link evidence via projection.
        assert!(!post.members.iter().any(|member| member.id == "old-user"));
        for file in ["window.jsonl", "context-window.jsonl"] {
            let session = load("codex", file);
            assert_wall_matches_reference(&session, file);
        }
    }

    #[test]
    fn wall_groups_index_action_correlation_and_partial_late_evidence() {
        let mut rows = vec![
            exec_call(1000, "call-a", "Get-Date -Format o"),
            command_row(
                2500,
                "exec-a",
                "Get-Date -Format o",
                1050,
                2600,
                "failed",
                1,
                "clock output",
            ),
            exec_result(2700, "call-a", "4242"),
        ];
        rows[1]["payload"]["item"]["process_id"] = json!("4242");
        let finished = codex_rows(&rows);
        let wall = assert_wall_matches_reference(&finished, "finished correlated action");
        let tool_id = finished
            .activities
            .iter()
            .find(|activity| activity.kind == Kind::Tool)
            .unwrap()
            .id
            .clone();
        let command_id = finished
            .activities
            .iter()
            .find(|activity| activity.kind == Kind::Command)
            .unwrap()
            .id
            .clone();
        assert_eq!(wall.actions.len(), 1);
        assert_eq!(wall.action(&tool_id).unwrap().command, command_id);
        assert_eq!(wall.action(&tool_id).unwrap().evidence, Evidence::Recorded);
        assert_eq!(wall.slot_of(&tool_id), wall.slot_of(&command_id));

        let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        for (index, row) in rows.iter().enumerate() {
            reader.push(format!("{row}\n").as_bytes());
            let snapshot = reader.snapshot();
            let partial = assert_wall_matches_reference(
                snapshot,
                &format!("partial correlated action row {index}"),
            );
            if index == 1 {
                assert_eq!(
                    partial.action(&tool_id).unwrap().evidence,
                    Evidence::Inferred
                );
            }
            if index == 2 {
                assert_eq!(
                    partial.action(&tool_id).unwrap().evidence,
                    Evidence::Recorded
                );
            }
        }
        let live = reader.finish();
        assert_eq!(
            assert_wall_matches_reference(&live, "finished partial correlated action"),
            wall
        );
    }

    #[test]
    fn wall_groups_index_matches_reference_across_playback_reveal_boundaries() {
        use crate::session::playback::{Playback, PlaybackAction};
        for file in ["context-window.jsonl", "window.jsonl"] {
            let path = Path::new("tests/fixtures").join(file);
            let (mut playback, finalized) = Playback::load("codex", &path).unwrap();
            let mut finalized = Some(finalized);
            let expected_final = assert_wall_matches_reference(
                finalized.as_ref().unwrap(),
                &format!("{file} finalized load"),
            );
            let total = playback.total().unwrap().0;
            playback.control(
                PlaybackAction::Toggle,
                std::time::Instant::now(),
                &mut finalized,
            );
            let mut checked = 0usize;
            for fraction in [0usize, 10, 25, 50, 75, 95] {
                let target = total.mul_f64(fraction as f64 / 100.0);
                playback.seek(target, &mut finalized);
                if let Some(snapshot) = playback.open() {
                    let wall = assert_wall_matches_reference(
                        snapshot,
                        &format!("{file} reveal {fraction}%"),
                    );
                    for brick in &wall.bricks {
                        assert!(
                            wall.slot_of(brick).is_some_and(|slot| {
                                slot < wall.bricks.len() && wall.bricks[slot] == *brick
                            }),
                            "{file} {fraction}% missing slot for {brick}"
                        );
                    }
                    checked += 1;
                }
            }
            assert!(checked >= 3, "{file}: checked {checked} playback prefixes");
            playback.seek(total, &mut finalized);
            let final_session = finalized.as_ref().expect("playback finalized");
            let final_wall =
                assert_wall_matches_reference(final_session, &format!("{file} playback final"));
            assert_eq!(final_wall, expected_final);
            let offline = load("codex", file);
            assert_eq!(final_wall, assert_wall_matches_reference(&offline, file));
        }
    }

    fn codex_rows(rows: &[Value]) -> Session {
        let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        let mut bytes = String::new();
        for row in rows {
            bytes.push_str(&row.to_string());
            bytes.push('\n');
        }
        reader.push(bytes.as_bytes());
        reader.finish()
    }

    fn all_brick_and_member_ids(wall: &WallProjection) -> BTreeSet<&str> {
        let mut ids: BTreeSet<&str> = wall.bricks.iter().map(String::as_str).collect();
        for group in wall.groups.values() {
            for member in &group.members {
                ids.insert(&member.id);
            }
        }
        ids
    }

    #[test]
    fn greeting_fixtures_collapse_to_one_brick_without_mutating_activities() {
        let codex = load("codex", "greeting-codex.jsonl");
        assert_eq!(codex.activities.len(), 8, "underlying Codex activities");
        assert_eq!(
            codex
                .activities
                .iter()
                .filter(|a| a.kind == Kind::Instruction)
                .count(),
            4,
            "the folded base instruction stays one activity"
        );
        let before = serde_json::to_value(&codex).unwrap();
        let wall = wall_projection(&codex);
        assert_eq!(serde_json::to_value(&codex).unwrap(), before);
        assert_eq!(wall.bricks.len(), 1);
        assert_eq!(wall.groups.len(), 1);
        let model = &wall.bricks[0];
        assert_eq!(codex.resolve(model).unwrap().kind, Kind::Model);
        let group = wall.group(model).unwrap();
        assert_eq!(group.members.len(), 7);
        assert_eq!(
            group
                .members
                .iter()
                .filter(|m| m.relation == MemberRelation::Input)
                .count(),
            6
        );
        assert_eq!(
            group
                .members
                .iter()
                .filter(|m| m.relation == MemberRelation::Output)
                .count(),
            1
        );
        assert!(group
            .members
            .iter()
            .all(|member| wall.slot_of(&member.id) == Some(0)));

        // Grouped detail collapses instruction/config sections and expands the
        // question and final answer. Ordinary Copy uses the same document.
        let doc = document::inference(&codex, group);
        let headings: Vec<(&str, bool)> = doc
            .blocks
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::Section(title) => Some((title.as_str(), block.collapsed)),
                _ => None,
            })
            .collect();
        assert!(headings.contains(&("Harness Input · base instructions", true)));
        assert!(headings.iter().any(|(title, collapsed)| {
            title.starts_with("Harness Input · configuration") && *collapsed
        }));
        assert!(headings.contains(&("Harness Input · injected instructions", true)));
        assert!(headings.contains(&("User Input", false)));
        assert!(headings.contains(&("Agent Feedback · final answer", false)));

        let ordinary = grouped_content(&codex, group).unwrap();
        assert!(ordinary.contains("Hello! What would you like to work on?"));
        assert!(ordinary.contains("hi"));
        assert!(ordinary.contains("## User Input"));
        assert!(ordinary.contains("## Agent Feedback · final answer"));
        assert!(!ordinary.contains("Previous Context"));
        assert!(!ordinary.contains("Base greeting rules"));
        assert!(!ordinary.contains("Use fixture skills"));
        assert!(!ordinary.contains("Follow fixture rules"));
        assert!(!ordinary.contains("\"role\""));
        assert!(!ordinary.contains("Raw record"));

        let full = grouped_activity(&codex, group).unwrap();
        assert!(full.contains("Base greeting rules"));
        assert!(full.contains("Use fixture skills"));
        assert!(full.contains("Follow fixture rules"));
        assert!(full.contains("Membership: Output"));
        assert!(full.contains("Membership: Input"));
        assert!(full.contains("- Activity ID:"));
        assert!(full.contains("Harness Input · unavailable"), "{full}");
        assert!(full.contains("Content unavailable"));
        assert!(!full.contains("Retained input"));
        assert!(!full.contains("Raw record"));

        let gev = load("gev", "gev/direct/events.jsonl");
        assert_eq!(gev.activities.len(), 1);
        let wall = wall_projection(&gev);
        assert_eq!(wall.bricks.len(), 1);
        assert_eq!(wall.groups.len(), 1);
        assert_eq!(wall.bricks[0], gev.activities[0].id);
        assert!(wall.group(&wall.bricks[0]).unwrap().members.is_empty());
    }

    #[test]
    fn codex_fixture_preserves_every_activity_and_round_projection() {
        let session = load("codex", "codex.jsonl");
        let wall = wall_projection(&session);
        assert_eq!(session.activities.len(), 169);
        assert_eq!(wall.bricks.len(), 147);
        assert_eq!(wall.groups.len(), 42);
        assert_eq!(all_brick_and_member_ids(&wall).len(), 169);
        for activity in &session.activities {
            assert!(wall.slot_of(&activity.id).is_some(), "{}", activity.id);
        }
        let rounds: Vec<_> = session
            .execution()
            .filter(|activity| activity.round.is_some())
            .collect();
        assert_eq!(rounds.len(), 42);
        for model in rounds {
            assert!(wall.bricks.contains(&model.id));
            assert_eq!(wall.group(&model.id).unwrap().model, model.id);
        }
        // Tools, commands and file changes stay independently addressable.
        for activity in session.execution() {
            if matches!(
                activity.kind,
                Kind::Tool
                    | Kind::Command
                    | Kind::FileChange
                    | Kind::Retrieval
                    | Kind::Compaction
                    | Kind::Child
            ) {
                assert!(wall.bricks.contains(&activity.id));
                assert!(wall
                    .groups
                    .values()
                    .all(|group| group.members.iter().all(|m| m.id != activity.id)));
            }
        }
        let first_model = &rounds_first(&session);
        let group = wall.group(first_model).unwrap();
        assert_eq!(group.related.len(), 1);
        assert_eq!(group.related[0].kind, Kind::Tool);
        assert!(wall.bricks[group.related[0].slot] == group.related[0].id);
        assert!(group.related[0].slot < wall.bricks.len());

        // Intermediate commentary is owned by its producing round and appears
        // as Progress rather than as a separate brick.
        let commentary = wall
            .groups
            .values()
            .find(|group| {
                session.semantic_activity(&group.model).is_some_and(|view| {
                    matches!(
                        &view.content,
                        crate::session::semantic::Content::Model(model)
                            if model.outputs.iter().any(|message| {
                                message.role == crate::session::semantic::Role::Commentary
                            })
                    )
                })
            })
            .expect("a commentary round");
        let content = grouped_content(&session, commentary).unwrap();
        assert!(
            content.contains("## Agent Feedback · progress"),
            "{content}"
        );
        assert!(content.contains("Evidence · Inferred"), "{content}");

        // A tool-call-only round keeps its brick and references its standalone
        // tool activity without inventing a final answer.
        let tool_only = wall
            .groups
            .values()
            .find(|group| {
                session.semantic_activity(&group.model).is_some_and(|view| {
                    matches!(
                        &view.content,
                        crate::session::semantic::Content::Model(model)
                            if model.outputs.is_empty()
                    )
                }) && !group.related.is_empty()
            })
            .expect("a tool-call-only round");
        let content = grouped_content(&session, tool_only).unwrap();
        assert!(content.contains("## Action · related"), "{content}");
        assert!(
            !content.contains("## Agent Feedback · final answer"),
            "{content}"
        );
        assert!(!content.contains("No content recorded"), "{content}");
    }

    fn rounds_first(session: &Session) -> String {
        session
            .execution()
            .find(|activity| activity.round.is_some())
            .unwrap()
            .id
            .clone()
    }

    #[test]
    fn multi_turn_previous_response_keeps_its_producing_owner() {
        let session = codex_rows(&[
            json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"question one"}}),
            json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","content":"answer one"}}),
            json!({"type":"token_usage_record","payload":{"response_id":"r1","usage":{"input_tokens":4,"output_tokens":2}}}),
            json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"message","role":"user","content":"question two"}}),
            json!({"type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":3},"payload":{"type":"message","role":"assistant","phase":"final_answer","content":"answer two"}}),
            json!({"type":"token_usage_record","payload":{"response_id":"r2","usage":{"input_tokens":7,"output_tokens":3}}}),
        ]);
        assert_eq!(session.activities.len(), 6);
        let wall = wall_projection(&session);
        assert_eq!(wall.bricks.len(), 2);
        assert_eq!(wall.groups.len(), 2);
        let rounds: Vec<_> = session.execution().filter(|a| a.round.is_some()).collect();
        assert_eq!(rounds.len(), 2);
        let first_answer = session
            .execution()
            .find(|a| a.kind == Kind::Assistant && a.details.first().is_some_and(|o| o.line == 2))
            .unwrap();
        assert_eq!(wall.slot_of(&first_answer.id), Some(0));
        assert_eq!(wall.brick_id(&first_answer.id), Some(rounds[0].id.as_str()));
        let first = wall.group(&rounds[0].id).unwrap();
        assert!(first.members.iter().any(
            |member| member.id == first_answer.id && member.relation == MemberRelation::Output
        ));
        let second = wall.group(&rounds[1].id).unwrap();
        assert!(second
            .members
            .iter()
            .all(|member| member.id != first_answer.id));
        let doc = document::inference(&session, second);
        let headings: Vec<_> = doc
            .blocks
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::Section(title) => Some((title.as_str(), block.collapsed)),
                _ => None,
            })
            .collect();
        assert!(headings.contains(&("Previous Context", true)));
        assert!(headings.contains(&("User Input", false)));
        assert!(headings
            .iter()
            .all(|(title, _)| !title.contains("Retained input")));
        let ordinary = grouped_content(&session, second).unwrap();
        assert!(ordinary.contains("question two"));
        assert!(ordinary.contains("answer two"));
        assert!(!ordinary.contains("question one"));
        assert!(!ordinary.contains("answer one"));
        let full = grouped_activity(&session, second).unwrap();
        assert!(full.contains("answer one"));
        assert!(full.contains("question one"));
        assert!(full.contains("question two"));
        assert!(full.contains("answer two"));
        assert!(full.contains("## Previous Context"));
        assert!(full.contains("Agent Feedback · final answer"));
        // Both new messages are absorbed once, and the retained answer is not a
        // second member of the second round.
        assert_eq!(
            second
                .members
                .iter()
                .filter(|m| m.relation == MemberRelation::Input)
                .count(),
            1
        );
        assert_eq!(
            second
                .members
                .iter()
                .filter(|m| m.relation == MemberRelation::Output)
                .count(),
            1
        );
    }

    #[test]
    fn parallel_tools_remain_individual_bricks_in_order() {
        let session = codex_rows(&[
            json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"run both"}}),
            json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"function_call","response_id":"parallel","call_id":"x","name":"alpha","arguments":"{}"}}),
            json!({"type":"response_item","metadata":{"history_sequence":3,"sampled_through_sequence":1},"payload":{"type":"function_call","response_id":"parallel","call_id":"y","name":"beta","arguments":"{}"}}),
            json!({"type":"token_usage_record","payload":{"response_id":"parallel","usage":{"input_tokens":3,"output_tokens":4}}}),
        ]);
        let wall = wall_projection(&session);
        let model = session.execution().find(|a| a.kind == Kind::Model).unwrap();
        assert_eq!(wall.bricks[0], model.id);
        let group = wall.group(&model.id).unwrap();
        assert_eq!(
            group
                .members
                .iter()
                .filter(|m| m.relation == MemberRelation::Input)
                .count(),
            1
        );
        let mut tools: Vec<_> = session
            .execution()
            .filter(|a| a.kind == Kind::Tool)
            .collect();
        tools.sort_by_key(|a| a.details[0].line);
        assert_eq!(tools.len(), 2);
        for (index, tool) in tools.iter().enumerate() {
            let slot = wall.slot_of(&tool.id).unwrap();
            assert_eq!(wall.bricks[slot], tool.id);
            assert!(slot > 0);
            assert_eq!(group.related[index].id, tool.id);
            assert_eq!(group.related[index].slot, slot);
            assert_eq!(group.related[index].kind, Kind::Tool);
        }
        assert_ne!(
            wall.slot_of(&tools[0].id),
            wall.slot_of(&tools[1].id),
            "parallel tools stay independently inspectable"
        );
    }

    #[test]
    fn failed_incomplete_and_unassociated_rounds_do_not_fabricate_membership() {
        let broken = load("gev", "broken.jsonl");
        assert_eq!(broken.activities.len(), 3);
        let wall = wall_projection(&broken);
        assert_eq!(wall.bricks.len(), 3);
        assert_eq!(wall.groups.len(), 2);
        assert!(wall.groups.values().all(|group| group.members.is_empty()));
        assert!(wall.bricks.contains(
            &broken
                .execution()
                .find(|a| a.kind == Kind::Retrieval)
                .unwrap()
                .id
        ));

        let window = load("codex", "window.jsonl");
        assert_eq!(window.activities.len(), 8);
        let wall = wall_projection(&window);
        assert_eq!(wall.bricks.len(), 7);
        assert_eq!(wall.groups.len(), 2);
        assert_eq!(all_brick_and_member_ids(&wall).len(), 8);
        for kind in [Kind::Compaction, Kind::Child, Kind::Tool] {
            let ids: Vec<_> = window
                .execution()
                .filter(|a| a.kind == kind)
                .map(|a| &a.id)
                .collect();
            assert!(!ids.is_empty());
            for id in ids {
                assert!(wall.bricks.contains(id));
                assert!(wall
                    .groups
                    .values()
                    .all(|group| group.members.iter().all(|m| &m.id != id)));
            }
        }
        let round = window
            .execution()
            .find(|activity| activity.round.is_some())
            .unwrap();
        let full = grouped_activity(&window, wall.group(&round.id).unwrap()).unwrap();
        assert!(full.contains("summary"), "{full}");

        // An unassociated user message stays standalone without any model round.
        let orphan = codex_rows(&[json!({
            "type":"response_item",
            "metadata":{"history_sequence":1},
            "payload":{"type":"message","role":"user","content":"never sampled"}
        })]);
        let wall = wall_projection(&orphan);
        assert_eq!(orphan.activities.len(), 1);
        assert_eq!(wall.bricks, vec![orphan.activities[0].id.clone()]);
        assert!(wall.groups.is_empty());
    }

    #[test]
    fn failed_cancelled_and_incomplete_rounds_keep_their_bricks_and_members() {
        let mut session = Session::default();
        let observation = |line, event: &str, outcome: Option<&str>| {
            let mut native = BTreeMap::new();
            if let Some(outcome) = outcome {
                native.insert("outcome".into(), json!(outcome));
            }
            Observation {
                line,
                ordinal: None,
                event: event.into(),
                observed_at: None,
                duration_ms: None,
                native,
            }
        };
        let message = session.item(2, "assistant", json!("partial answer"));
        let failed = session.activity(
            Kind::Model,
            None,
            "failed".into(),
            observation(1, "request_end", Some("failed")),
        );
        failed.round.as_mut().unwrap().outputs.push(message);
        let failed_model = failed.id.clone();
        let answer = Activity {
            id: "answer".into(),
            turn: None,
            kind: Kind::Assistant,
            records: vec![observation(2, "message", None)],
            message_completion: None,
            links: vec![Link::Parent {
                parent: failed_model.clone(),
                evidence: Evidence::Recorded,
            }],
            details: vec![session.item(2, "assistant", json!("partial answer"))],
            gaps: vec![],
            round: None,
        };
        let answer_id = answer.id.clone();
        session.activities.push(answer.into());
        let cancelled = session.activity(
            Kind::Model,
            None,
            "cancelled".into(),
            observation(3, "request_end", Some("cancelled")),
        );
        let cancelled_id = cancelled.id.clone();
        let incomplete = session.activity(
            Kind::Model,
            None,
            "incomplete".into(),
            observation(4, "request_start", None),
        );
        incomplete
            .round
            .as_mut()
            .unwrap()
            .gaps
            .push("missing request_end".into());
        let incomplete_id = incomplete.id.clone();
        let wall = wall_projection(&session);
        assert!(wall.bricks.contains(&failed_model));
        assert!(wall.bricks.contains(&cancelled_id));
        assert!(wall.bricks.contains(&incomplete_id));
        let failed_group = wall.group(&failed_model).unwrap();
        assert!(failed_group
            .members
            .iter()
            .any(|member| { member.id == answer_id && member.relation == MemberRelation::Output }));
        assert_eq!(
            semantic::status(session.resolve(&failed_model).unwrap()),
            Status::Failed
        );
        assert_eq!(
            semantic::status(session.resolve(&cancelled_id).unwrap()),
            Status::Cancelled
        );
        assert_eq!(
            semantic::status(session.resolve(&incomplete_id).unwrap()),
            Status::Incomplete
        );
        assert!(wall.group(&cancelled_id).unwrap().members.is_empty());
        assert!(wall.group(&incomplete_id).unwrap().members.is_empty());
    }

    #[test]
    fn ambiguous_input_activities_stay_standalone() {
        let mut session = Session::default();
        let observation = |line| Observation {
            line,
            ordinal: None,
            event: "message".into(),
            observed_at: None,
            duration_ms: None,
            native: BTreeMap::new(),
        };
        let occurrence = session.item(1, "user", json!("duplicate"));
        let mut occurrence = occurrence;
        occurrence.reference = Some("history:1".into());
        for key in ["a", "b"] {
            session
                .activity(Kind::User, None, key.into(), observation(1))
                .details
                .push(occurrence.clone());
        }
        let model = session.activity(Kind::Model, None, "round".into(), observation(2));
        model.round.as_mut().unwrap().inputs.push(occurrence);
        let wall = wall_projection(&session);
        assert_eq!(wall.bricks.len(), 3);
        assert_eq!(wall.groups.len(), 1);
        assert!(wall.groups.values().all(|group| group.members.is_empty()));
    }

    #[test]
    fn incremental_ingestion_matches_offline_and_absorbs_on_round_arrival() {
        let path = Path::new("tests/fixtures/greeting-codex.jsonl");
        let bytes = std::fs::read(path).unwrap();
        let expected = import("codex", path).unwrap();
        let expected_wall = wall_projection(&expected);
        let mut reader = Ingestor::new("codex", path).unwrap();
        let chunks: Vec<&[u8]> = bytes.chunks(41).collect();
        for chunk in chunks {
            reader.push(chunk);
        }
        let live = reader.finish();
        assert_eq!(
            format!("{:?}", wall_projection(&live)),
            format!("{expected_wall:?}")
        );

        let mut prefixes = Ingestor::new("codex", path).unwrap();
        let lines: Vec<&[u8]> = bytes.split_inclusive(|b| *b == b'\n').collect();
        // Lines 1-9 are the six standalone input message activities before the
        // first assistant output creates the model round.
        for line in &lines[..9] {
            prefixes.push(line);
        }
        let before = prefixes.snapshot();
        let before_wall = wall_projection(before);
        assert_eq!(before_wall.groups.len(), 0);
        assert_eq!(before_wall.bricks.len(), 6);
        assert!(before
            .execution()
            .all(|activity| activity.kind != Kind::Model));

        prefixes.push(lines[9]);
        let after_answer = prefixes.snapshot();
        let after_wall = wall_projection(after_answer);
        assert_eq!(after_wall.bricks.len(), 1);
        assert_eq!(after_wall.groups.len(), 1);
        assert_eq!(all_brick_and_member_ids(&after_wall).len(), 8);

        prefixes.push(lines[10]);
        let finished = prefixes.finish();
        assert_eq!(
            format!("{:?}", wall_projection(&finished)),
            format!("{expected_wall:?}")
        );
    }

    #[test]
    fn context_projection_is_independent_of_wall_grouping() {
        let session = load("codex", "codex.jsonl");
        let before = session.projection(None);
        let context = crate::context::Context::new(&session);
        let rounds: Vec<_> = session
            .activities
            .iter()
            .filter(|a| a.round.is_some())
            .collect();
        assert_eq!(context.rows.len(), rounds.len());
        assert_eq!(
            context.count,
            rounds
                .iter()
                .map(|a| 1 + a.round.as_ref().unwrap().inputs.len())
                .sum::<usize>()
        );
        for (row, round) in context.rows.iter().zip(rounds) {
            assert_eq!(row.id, round.id);
        }
        let _wall = wall_projection(&session);
        assert_eq!(session.projection(None), before);
        let after = crate::context::Context::new(&session);
        assert_eq!(after.rows.len(), context.rows.len());
        assert_eq!(after.count, context.count);
        assert!(after.rows.iter().zip(context.rows.iter()).all(|(a, b)| (
            a.id.as_str(),
            a.start,
            a.dot
        ) == (
            b.id.as_str(),
            b.start,
            b.dot
        )));
    }

    fn section_states(doc: &document::Document) -> Vec<(String, bool)> {
        doc.blocks
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::Section(title) => Some((title.clone(), block.collapsed)),
                _ => None,
            })
            .collect()
    }

    fn has_section(doc: &document::Document, title: &str) -> bool {
        section_states(doc).iter().any(|(name, _)| name == title)
    }

    #[test]
    fn display_policy_uses_harness_defaults_and_length_rules() {
        // Short harness input: collapsed for Codex, readable for gev.
        let codex_greeting = load("codex", "greeting-codex.jsonl");
        let wall = wall_projection(&codex_greeting);
        let group = wall.group(&wall.bricks[0]).unwrap();
        let doc = document::inference(&codex_greeting, group);
        assert!(section_states(&doc)
            .iter()
            .any(|(title, collapsed)| title == "Harness Input · base instructions" && *collapsed));
        assert!(section_states(&doc)
            .iter()
            .any(|(title, collapsed)| title == "User Input" && !*collapsed));
        assert!(section_states(&doc).iter().any(|(title, collapsed)| {
            title == "Agent Feedback · final answer" && !*collapsed
        }));

        let mut gev_greeting = codex_greeting.clone();
        gev_greeting.source = "gev:fixture".into();
        let wall = wall_projection(&gev_greeting);
        let group = wall.group(&wall.bricks[0]).unwrap();
        let doc = document::inference(&gev_greeting, group);
        assert!(section_states(&doc)
            .iter()
            .any(|(title, collapsed)| title == "Harness Input · base instructions" && !*collapsed));

        // Length-based collapse for gev instructions: a long developer message
        // collapses, and a long reasoning summary collapses as Thinking.
        let long_dev = (0..20)
            .map(|i| format!("developer rule {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let long_reasoning = (0..12)
            .map(|i| format!("reasoning line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let session = codex_rows(&[
            json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"developer","content":long_dev}}),
            json!({"type":"response_item","metadata":{"history_sequence":2},"payload":{"type":"message","role":"user","content":"question"}}),
            json!({"type":"response_item","metadata":{"history_sequence":3,"sampled_through_sequence":2},"payload":{"type":"reasoning","summary":[{"type":"summary_text","text":long_reasoning}]}}),
            json!({"type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":2},"payload":{"type":"message","role":"assistant","phase":"final_answer","content":"answer"}}),
            json!({"type":"token_usage_record","payload":{"response_id":"r","usage":{"input_tokens":5,"output_tokens":2}}}),
        ]);
        let wall = wall_projection(&session);
        let model = wall
            .bricks
            .iter()
            .find(|id| session.resolve(id).unwrap().round.is_some())
            .unwrap();
        let group = wall.group(model).unwrap();
        let codex_doc = document::inference(&session, group);
        assert!(section_states(&codex_doc)
            .iter()
            .any(
                |(title, collapsed)| title == "Harness Input · developer instructions"
                    && *collapsed
            ));
        assert!(section_states(&codex_doc)
            .iter()
            .any(|(title, collapsed)| title == "Thinking" && *collapsed));
        let mut gev_session = session.clone();
        gev_session.source = "gev:fixture".into();
        let wall = wall_projection(&gev_session);
        let model = wall
            .bricks
            .iter()
            .find(|id| gev_session.resolve(id).unwrap().round.is_some())
            .unwrap();
        let group = wall.group(model).unwrap();
        let gev_doc = document::inference(&gev_session, group);
        assert!(section_states(&gev_doc)
            .iter()
            .any(
                |(title, collapsed)| title == "Harness Input · developer instructions"
                    && *collapsed
            ));
        assert!(section_states(&gev_doc)
            .iter()
            .any(|(title, collapsed)| title == "Thinking" && *collapsed));

        // Unavailable reasoning is compact: no Thinking section is fabricated,
        // while a recorded summary remains available in a Thinking section.
        let unavailable = codex_rows(&[
            json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"question"}}),
            json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"reasoning","summary":[],"encrypted_content":"opaque"}}),
            json!({"type":"response_item","metadata":{"history_sequence":3,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","content":"answer"}}),
            json!({"type":"token_usage_record","payload":{"response_id":"r","usage":{"input_tokens":5,"output_tokens":2}}}),
        ]);
        let wall = wall_projection(&unavailable);
        let model = wall
            .bricks
            .iter()
            .find(|id| unavailable.resolve(id).unwrap().round.is_some())
            .unwrap();
        let doc = document::inference(&unavailable, wall.group(model).unwrap());
        assert!(!has_section(&doc, "Thinking"));
        assert!(doc.blocks.iter().any(|block| match &block.kind {
            BlockKind::Metrics(text) => text.starts_with("Thinking · unavailable"),
            _ => false,
        }));

        let recorded = codex_rows(&[
            json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"question"}}),
            json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"reasoning","summary":[{"type":"summary_text","text":"recorded summary"}]}}),
            json!({"type":"response_item","metadata":{"history_sequence":3,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","content":"answer"}}),
            json!({"type":"token_usage_record","payload":{"response_id":"r","usage":{"input_tokens":5,"output_tokens":2}}}),
        ]);
        let wall = wall_projection(&recorded);
        let model = wall
            .bricks
            .iter()
            .find(|id| recorded.resolve(id).unwrap().round.is_some())
            .unwrap();
        let full = grouped_activity(&recorded, wall.group(model).unwrap()).unwrap();
        assert!(full.contains("## Thinking"), "{full}");
        assert!(full.contains("recorded summary"), "{full}");

        // Lengthy Codex tool results collapse while Actions stay visible; gev
        // applies its length threshold to results.
        let ten_lines = (0..10)
            .map(|i| format!("result {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let tool_session = codex_rows(&[
            json!({"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"x","input":"run()"}}),
            json!({"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"x","output":ten_lines}}),
        ]);
        let tool = tool_session
            .execution()
            .find(|activity| activity.kind == Kind::Tool)
            .unwrap();
        let view = tool_session.semantic_activity(&tool.id).unwrap();
        let codex_doc = document::content(&tool_session, &view);
        assert!(section_states(&codex_doc)
            .iter()
            .any(|(title, collapsed)| { title == "Action · exec" && !*collapsed }));
        assert!(section_states(&codex_doc)
            .iter()
            .any(|(title, collapsed)| { title == "Tool Result" && *collapsed }));
        let mut ten_gev = tool_session.clone();
        ten_gev.source = "gev:fixture".into();
        let view = ten_gev.semantic_activity(&tool.id).unwrap();
        let gev_doc = document::content(&ten_gev, &view);
        assert!(section_states(&gev_doc)
            .iter()
            .any(|(title, collapsed)| { title == "Tool Result" && !*collapsed }));
        let long_output = (0..20)
            .map(|i| format!("result {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let long_session = codex_rows(&[
            json!({"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"x","input":"run()"}}),
            json!({"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"x","output":long_output}}),
        ]);
        let tool = long_session
            .execution()
            .find(|activity| activity.kind == Kind::Tool)
            .unwrap();
        let view = long_session.semantic_activity(&tool.id).unwrap();
        let doc = document::content(&long_session, &view);
        assert!(section_states(&doc)
            .iter()
            .any(|(title, collapsed)| { title == "Tool Result" && *collapsed }));
        let mut long_gev = long_session.clone();
        long_gev.source = "gev:fixture".into();
        let view = long_gev.semantic_activity(&tool.id).unwrap();
        let doc = document::content(&long_gev, &view);
        assert!(section_states(&doc)
            .iter()
            .any(|(title, collapsed)| { title == "Tool Result" && *collapsed }));
    }

    #[test]
    fn tool_display_deduplicates_sections_and_preserves_distinct_executions() {
        let chunk = |id: &str, code: i64, output: &str| {
            json!({
                "chunk_id": id,
                "exit_code": code,
                "output": output,
                "original_token_count": 2,
                "wall_time_seconds": 0.25
            })
            .to_string()
        };
        let session = codex_rows(&[
            json!({"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"empty","input":""}}),
            json!({"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"e","input":"run()","status":"completed"}}),
            json!({"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"e","output":[
                {"type":"input_text","text": chunk("one", 0, "ok output")},
                {"type":"input_text","text": chunk("two", 2, "err output")}
            ]}}),
        ]);
        let empty = session
            .execution()
            .find(|a| {
                a.kind == Kind::Tool
                    && a.details.iter().any(|o| {
                        o.content_id.as_ref().is_some_and(|id| {
                            session.content_value(id.as_str()).unwrap()["call_id"] == "empty"
                        })
                    })
            })
            .unwrap();
        let empty_markdown = session.markdown().activity_content(&empty.id).unwrap();
        assert!(
            empty_markdown.contains("## Action · exec"),
            "{empty_markdown}"
        );
        assert!(!empty_markdown.contains("exec · ()"), "{empty_markdown}");
        assert!(!empty_markdown.contains("## Output"), "{empty_markdown}");
        assert!(!empty_markdown.contains("## Result"), "{empty_markdown}");

        let tool = session
            .execution()
            .find(|a| {
                a.kind == Kind::Tool
                    && a.details.iter().any(|o| {
                        o.content_id.as_ref().is_some_and(|id| {
                            session.content_value(id.as_str()).unwrap()["call_id"] == "e"
                        })
                    })
            })
            .unwrap();
        let view = session.semantic_activity(&tool.id).unwrap();
        let doc = document::content(&session, &view);
        let titles = section_states(&doc);
        assert!(titles.iter().all(|(title, _)| {
            !matches!(title.as_str(), "Input" | "Result" | "Output" | "Command")
        }));
        assert!(titles.iter().any(|(title, _)| title == "Action · exec"));
        assert!(
            titles
                .iter()
                .filter(|(title, _)| title == "Tool Result")
                .count()
                == 1
        );
        let markdown = session.markdown().activity_content(&tool.id).unwrap();
        assert!(markdown.contains("## Action · exec"), "{markdown}");
        assert!(markdown.contains("## Tool Result"), "{markdown}");
        assert!(!markdown.contains("## Output"), "{markdown}");
        assert!(!markdown.contains("## Result"), "{markdown}");
        assert!(markdown.contains("Execution 1") && markdown.contains("Execution 2"));
        assert_eq!(markdown.matches("ok output").count(), 1, "{markdown}");
        assert_eq!(markdown.matches("err output").count(), 1, "{markdown}");
        assert!(markdown.contains("run()"), "{markdown}");

        let shell_session = codex_rows(&[json!({
            "type":"event_msg",
            "payload":{"type":"item_completed","item":{
                "id":"shell","type":"CommandExecution",
                "command":["sh","-c","check once"],
                "aggregated_output":"shell output","exit_code":0,"status":"completed"
            }}
        })]);
        let shell = shell_session
            .execution()
            .find(|a| a.kind == Kind::Command)
            .unwrap();
        let markdown = shell_session
            .markdown()
            .activity_content(&shell.id)
            .unwrap();
        assert!(markdown.contains("## Action"), "{markdown}");
        assert!(markdown.contains("## Tool Result"), "{markdown}");
        assert!(!markdown.contains("## Command"), "{markdown}");
        assert!(!markdown.contains("## Output"), "{markdown}");
        assert_eq!(markdown.matches("check once").count(), 1, "{markdown}");
        assert_eq!(markdown.matches("shell output").count(), 1, "{markdown}");
    }

    #[test]
    fn retention_uses_membership_not_text_and_previous_context_expands() {
        let session = codex_rows(&[
            json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"same"}}),
            json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","content":"answer one"}}),
            json!({"type":"token_usage_record","payload":{"response_id":"r1","usage":{"input_tokens":4,"output_tokens":2}}}),
            json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"message","role":"user","content":"same"}}),
            json!({"type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":3},"payload":{"type":"message","role":"assistant","phase":"final_answer","content":"answer two"}}),
            json!({"type":"token_usage_record","payload":{"response_id":"r2","usage":{"input_tokens":7,"output_tokens":3}}}),
        ]);
        let wall = wall_projection(&session);
        assert_eq!(wall.bricks.len(), 2);
        let second = session
            .execution()
            .filter(|activity| activity.round.is_some())
            .nth(1)
            .unwrap();
        let group = wall.group(&second.id).unwrap();
        let doc = document::inference(&session, group);
        let previous = doc
            .blocks
            .iter()
            .find_map(|block| match &block.kind {
                BlockKind::Section(title) if title == "Previous Context" => {
                    Some((block.section_key.clone(), block.collapsed))
                }
                _ => None,
            })
            .expect("previous context section");
        assert!(previous.1);
        let ordinary = grouped_content(&session, group).unwrap();
        // The new, identically worded user message is not mistaken for retained
        // context; the retained first answer is hidden in Previous Context.
        assert!(ordinary.contains("## User Input"), "{ordinary}");
        assert_eq!(ordinary.matches("same").count(), 1, "{ordinary}");
        assert!(!ordinary.contains("answer one"), "{ordinary}");
        assert!(ordinary.contains("answer two"), "{ordinary}");

        let mut expansion = BTreeMap::new();
        expansion.insert(previous.0, true);
        let expanded =
            crate::session::grouped_content_with_expansion(&session, group, &expansion).unwrap();
        assert!(expanded.contains("## Previous Context"), "{expanded}");
        assert!(expanded.contains("answer one"), "{expanded}");
        assert!(
            expanded.contains("Agent Feedback · final answer"),
            "{expanded}"
        );
        assert!(!expanded.contains("Retained input"), "{expanded}");

        let export = session.access().markdown_execution();
        for expected in [
            "same",
            "answer one",
            "answer two",
            "User Input",
            "Agent Feedback",
        ] {
            assert!(
                export.contains(expected),
                "export missing {expected:?}\n{export}"
            );
        }
        assert!(!export.contains("Retained input"));
    }

    const T0: u64 = 1_767_225_600_000;

    fn stamp(offset: u64) -> String {
        let total = T0 + offset;
        let seconds = (total / 1000 - T0 / 1000) % 86_400;
        format!(
            "2026-01-01T{:02}:{:02}:{:02}.{:03}Z",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60,
            total % 1000
        )
    }

    fn exec_call(offset: u64, call: &str, script: &str) -> Value {
        json!({
            "timestamp": stamp(offset),
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call",
                "turn_id": "t1",
                "name": "exec",
                "call_id": call,
                "input": format!("await eval(load(''))(`{script}`)")
            }
        })
    }

    fn exec_result(offset: u64, call: &str, output: &str) -> Value {
        json!({
            "timestamp": stamp(offset),
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call_output",
                "turn_id": "t1",
                "call_id": call,
                "output": output
            }
        })
    }

    fn command_row(
        offset: u64,
        id: &str,
        script: &str,
        started: u64,
        completed: u64,
        status: &str,
        exit: i64,
        output: &str,
    ) -> Value {
        json!({
            "timestamp": stamp(offset),
            "type": "event_msg",
            "payload": {
                "type": "item_completed",
                "turn_id": "t1",
                "started_at_ms": T0 + started,
                "completed_at_ms": T0 + completed,
                "item": {
                    "type": "CommandExecution",
                    "id": id,
                    "command": [r"C:\Program Files\PowerShell\7\pwsh.exe", "-Command", script],
                    "cwd": r"C:\repo",
                    "source": "unified_exec",
                    "status": status,
                    "exit_code": exit,
                    "aggregated_output": output,
                    "durationMs": completed - started
                }
            }
        })
    }

    #[test]
    fn correlated_exec_action_is_one_brick_and_keeps_both_activities() {
        let mut rows = vec![
            exec_call(1000, "call-a", "Get-Date -Format o"),
            command_row(
                2500,
                "exec-a",
                "Get-Date -Format o",
                1050,
                2600,
                "failed",
                1,
                "clock output",
            ),
            exec_result(2700, "call-a", "4242"),
        ];
        rows[1]["payload"]["item"]["process_id"] = json!("4242");
        let session = codex_rows(&rows);
        let tool = session
            .activities
            .iter()
            .find(|a| a.kind == Kind::Tool)
            .unwrap();
        let command = session
            .activities
            .iter()
            .find(|a| a.kind == Kind::Command)
            .unwrap();
        let tool_id = tool.id.clone();
        let command_id = command.id.clone();
        assert!(session.resolve(&tool_id).unwrap().records.len() >= 2);
        assert!(session
            .resolve(&command_id)
            .unwrap()
            .details
            .iter()
            .any(|o| {
                session
                    .content
                    .get(o.content_id.as_deref().unwrap())
                    .is_some_and(|v| v["command"].is_array())
            }));

        let wall = wall_projection(&session);
        assert!(wall.bricks.contains(&tool_id));
        assert!(!wall.bricks.contains(&command_id));
        assert_eq!(wall.slot_of(&tool_id), wall.slot_of(&command_id));
        assert!(wall.slot_of(&tool_id).is_some());
        assert_eq!(wall.actions.len(), 1);
        let action = wall.action(&tool_id).unwrap();
        assert_eq!(action.command, command_id);
        assert_eq!(action.evidence, Evidence::Recorded);
        assert!(session.resolve(&command_id).unwrap().links.iter().any(|link| {
            matches!(link, Link::Parent { parent, evidence: Evidence::Recorded } if parent == &tool_id)
        }));

        let doc = document::action(&session, action);
        assert!(doc.blocks.iter().any(|block| {
            matches!(&block.kind, BlockKind::Section(title) if title == "Action")
        }));
        assert!(doc.blocks.iter().any(|block| {
            matches!(&block.kind, BlockKind::Section(title) if title == "Action · original invocation" && block.collapsed)
        }));
        let copied =
            crate::session::action_content_with_expansion(&session, action, &BTreeMap::new())
                .unwrap();
        assert_eq!(copied.matches("Get-Date -Format o").count(), 1, "{copied}");
        assert!(!copied.contains("await eval"), "{copied}");
        assert!(copied.contains("Shell"), "{copied}");
        assert!(copied.contains("Exit code · 1"), "{copied}");
        assert!(copied.contains("clock output"), "{copied}");

        let full = crate::session::action_activity(&session, action).unwrap();
        assert!(full.contains("await eval"), "{full}");
        assert!(full.contains("## Observed command"), "{full}");
        assert!(full.contains("Status: Failed"), "{full}");
        let export = session.access().markdown_execution();
        assert_eq!(export.matches("## Activity ").count(), wall.bricks.len());
        assert!(export.contains(&tool_id) && export.contains(&command_id));
        assert!(export.contains("Observed command"), "{export}");

        // Late process evidence upgrades correlation without creating another brick.
        let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        reader.push(format!("{}\n", rows[0]).as_bytes());
        let before = reader.snapshot();
        let before_wall = wall_projection(before);
        let before_slot = before_wall.slot_of(&tool_id).unwrap();
        assert!(before_wall.actions.is_empty());
        reader.push(format!("{}\n", rows[1]).as_bytes());
        let partial = reader.snapshot();
        let partial_wall = wall_projection(partial);
        assert_eq!(partial_wall.slot_of(&tool_id), Some(before_slot));
        assert_eq!(partial_wall.slot_of(&command_id), Some(before_slot));
        assert_eq!(
            partial_wall.action(&tool_id).unwrap().evidence,
            Evidence::Inferred
        );
        reader.push(format!("{}\n", rows[2]).as_bytes());
        let live = reader.finish();
        let live_wall = wall_projection(&live);
        assert_eq!(live_wall.slot_of(&tool_id), Some(before_slot));
        assert_eq!(
            live_wall.action(&tool_id).unwrap().evidence,
            Evidence::Recorded
        );
        assert_eq!(
            format!("{:?}", live_wall),
            format!("{:?}", wall_projection(&codex_rows(&rows)))
        );
    }

    #[test]
    fn late_command_start_orders_correlated_action_before_later_invocation() {
        let rows = vec![
            exec_call(1000, "call-a", "echo A"),
            exec_result(
                1100,
                "call-a",
                "Script running with cell ID g1:2\nWall time 0.0 seconds\nOutput:\n",
            ),
            exec_call(5000, "call-b", "echo B"),
            command_row(5100, "exec-b", "echo B", 5050, 5200, "completed", 0, "B"),
            exec_result(5300, "call-b", "B"),
            command_row(6000, "exec-a", "echo A", 1050, 6000, "completed", 0, "A"),
        ];
        let session = codex_rows(&rows);
        let tool_a = session
            .activities
            .iter()
            .find(|a| a.kind == Kind::Tool && a.records[0].line == 1)
            .unwrap();
        let tool_b = session
            .activities
            .iter()
            .find(|a| a.kind == Kind::Tool && a.records[0].line == 3)
            .unwrap();
        let wall = wall_projection(&session);
        assert!(wall.bricks.contains(&tool_a.id));
        assert!(wall.bricks.contains(&tool_b.id));
        assert!(wall.slot_of(&tool_a.id) < wall.slot_of(&tool_b.id));
        assert_eq!(wall.actions.len(), 2);

        // The late-arriving completion for A still ends in the same projection
        // as offline import, and never moves selection away from A's tool brick.
        let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        let mut stable_slot = None;
        for (index, row) in rows.iter().enumerate() {
            reader.push(format!("{}\n", row).as_bytes());
            let snapshot = reader.snapshot();
            let current = wall_projection(snapshot);
            let slot = current.slot_of(&tool_a.id).unwrap();
            assert_eq!(*stable_slot.get_or_insert(slot), slot);
            if index < 5 {
                assert!(current.bricks.contains(&tool_a.id));
            }
        }
        let live = reader.finish();
        let live_wall = wall_projection(&live);
        assert_eq!(
            format!("{:?}", live_wall),
            format!("{:?}", wall_projection(&codex_rows(&rows)))
        );
        assert!(live_wall.slot_of(&tool_a.id) < live_wall.slot_of(&tool_b.id));
    }

    #[test]
    fn late_command_start_orders_before_later_invocation_without_correlation() {
        let rows = vec![
            exec_call(5000, "call-late", "echo later"),
            exec_result(5200, "call-late", "later"),
            command_row(
                6000,
                "exec-early-1",
                "echo early one",
                1050,
                6000,
                "completed",
                0,
                "one",
            ),
            command_row(
                6100,
                "exec-early-2",
                "echo early two",
                1100,
                6100,
                "completed",
                0,
                "two",
            ),
        ];
        let session = codex_rows(&rows);
        let wall = wall_projection(&session);
        let tool = session
            .activities
            .iter()
            .find(|a| a.kind == Kind::Tool)
            .unwrap();
        let early: Vec<_> = session
            .activities
            .iter()
            .filter(|a| a.kind == Kind::Command)
            .collect();
        assert_eq!(early.len(), 2);
        // Without reliable invocation evidence these remain separate operations.
        assert!(wall.actions.is_empty());
        for command in &early {
            assert_eq!(command.turn.as_deref(), Some("t1"));
            assert_eq!(
                command
                    .records
                    .iter()
                    .find_map(|r| r.native.get("started_at_ms"))
                    .and_then(Value::as_u64),
                Some(
                    T0 + if command.records[0].line == 3 {
                        1050
                    } else {
                        1100
                    }
                )
            );
        }
        let first = wall.slot_of(&early[0].id).unwrap();
        let second = wall.slot_of(&early[1].id).unwrap();
        let later = wall.slot_of(&tool.id).unwrap();
        assert!(first < second && second < later, "{wall:?}");
        let export = session.access().markdown_execution();
        let at_first = export.find(&early[0].id).unwrap();
        let at_second = export.find(&early[1].id).unwrap();
        let at_later = export.find(&tool.id).unwrap();
        assert!(at_first < at_second && at_second < at_later);
    }

    #[test]
    fn ambiguous_and_one_to_many_commands_stay_distinct() {
        let ambiguous = codex_rows(&[
            exec_call(100, "call-a", "echo same"),
            exec_call(120, "call-b", "echo same"),
            command_row(400, "exec-1", "echo same", 150, 350, "completed", 0, "same"),
            command_row(500, "exec-2", "echo same", 180, 450, "completed", 0, "same"),
            exec_result(600, "call-a", "same"),
            exec_result(700, "call-b", "same"),
        ]);
        let wall = wall_projection(&ambiguous);
        assert!(wall.actions.is_empty());
        let relevant: Vec<_> = ambiguous
            .activities
            .iter()
            .filter(|a| matches!(a.kind, Kind::Tool | Kind::Command))
            .collect();
        assert_eq!(relevant.len(), 4);
        assert!(relevant.iter().all(|a| wall.bricks.contains(&a.id)));
        for command in ambiguous
            .activities
            .iter()
            .filter(|a| a.kind == Kind::Command)
        {
            assert!(
                !command
                    .links
                    .iter()
                    .any(|link| matches!(link, Link::Parent { .. })),
                "identical concurrent commands must not be correlated"
            );
        }

        let one_to_many = codex_rows(&[
            exec_call(100, "call-a", "echo twice"),
            command_row(200, "exec-1", "echo twice", 120, 180, "completed", 0, "one"),
            command_row(300, "exec-2", "echo twice", 130, 190, "completed", 0, "two"),
            command_row(
                400,
                "exec-3",
                "diff unrelated",
                250,
                350,
                "completed",
                0,
                "x",
            ),
        ]);
        let wall = wall_projection(&one_to_many);
        assert!(wall.actions.is_empty());
        let relevant: Vec<_> = one_to_many
            .activities
            .iter()
            .filter(|a| matches!(a.kind, Kind::Tool | Kind::Command))
            .collect();
        assert_eq!(relevant.len(), 4);
        assert!(relevant.iter().all(|a| wall.bricks.contains(&a.id)));
        let tool = one_to_many
            .activities
            .iter()
            .find(|a| a.kind == Kind::Tool)
            .unwrap();
        let linked: Vec<_> = one_to_many
            .activities
            .iter()
            .filter(|a| a.kind == Kind::Command)
            .filter(|a| {
                a.links
                    .iter()
                    .any(|link| matches!(link, Link::Parent { parent, .. } if parent == &tool.id))
            })
            .collect();
        assert_eq!(
            linked.len(),
            2,
            "one invocation can retain two observed commands"
        );
        let unlinked = one_to_many
            .activities
            .iter()
            .filter(|a| a.kind == Kind::Command)
            .find(|a| !a.links.iter().any(|l| matches!(l, Link::Parent { .. })))
            .unwrap();
        assert!(wall.bricks.contains(&unlinked.id));
    }

    #[test]
    fn polling_wait_remains_separate_from_correlated_exec_action() {
        let rows = vec![
            exec_call(100, "call-exec", "echo long"),
            exec_result(
                150,
                "call-exec",
                "Script running with cell ID g1:2\nWall time 0.0 seconds\nOutput:\n",
            ),
            json!({
                "timestamp": stamp(200),
                "type": "response_item",
                "payload": {
                    "type": "function_call",
                    "turn_id": "t1",
                    "name": "wait",
                    "call_id": "call-wait",
                    "arguments": "{\"cell_id\":\"g1:2\"}"
                }
            }),
            json!({
                "timestamp": stamp(2100),
                "type": "response_item",
                "payload": {
                    "type": "function_call_output",
                    "turn_id": "t1",
                    "call_id": "call-wait",
                    "output": "Script completed\nWall time 2.0 seconds\nOutput:\nlong"
                }
            }),
            command_row(
                2200,
                "exec-1",
                "echo long",
                110,
                2150,
                "completed",
                0,
                "long",
            ),
        ];
        let session = codex_rows(&rows);
        let wall = wall_projection(&session);
        let named = |name: &str| {
            session.activities.iter().find(|a| {
                a.kind == Kind::Tool
                    && a.details.iter().any(|o| {
                        o.content_id
                            .as_deref()
                            .and_then(|id| session.content_value(id))
                            .is_some_and(|v| v["name"] == name)
                    })
            })
        };
        let exec = named("exec").unwrap();
        let wait = named("wait").unwrap();
        assert!(wall.action(&exec.id).is_some());
        assert!(wall.action(&wait.id).is_none());
        assert!(wall.bricks.contains(&exec.id));
        assert!(wall.bricks.contains(&wait.id));
        assert_eq!(wall.actions.len(), 1);
        let command = session
            .activities
            .iter()
            .find(|a| a.kind == Kind::Command)
            .unwrap();
        assert_eq!(wall.slot_of(&exec.id), wall.slot_of(&command.id));
        assert_ne!(wall.slot_of(&wait.id), wall.slot_of(&exec.id));
    }

    fn ownership_obs(line: usize, event: &str) -> Observation {
        Observation {
            line,
            ordinal: None,
            event: event.into(),
            observed_at: None,
            duration_ms: None,
            native: BTreeMap::new(),
        }
    }

    fn ownership_occurrence(
        line: usize,
        role: &str,
        content_id: Option<&str>,
        reference: Option<&str>,
        evidence: Evidence,
    ) -> Occurrence {
        Occurrence {
            line,
            role: role.into(),
            content_id: content_id.map(Into::into),
            evidence,
            phase: None,
            status: None,
            reference: reference.map(Into::into),
        }
    }

    fn ownership_activity(
        id: &str,
        turn: Option<&str>,
        kind: Kind,
        details: Vec<Occurrence>,
        links: Vec<Link>,
        records: Vec<Observation>,
    ) -> Activity {
        let round = (kind == Kind::Model).then(Round::default);
        Activity {
            id: id.into(),
            turn: turn.map(str::to_owned),
            kind,
            records,
            message_completion: None,
            links,
            details,
            gaps: vec![],
            round,
        }
    }

    fn ownership_model(
        id: &str,
        turn: Option<&str>,
        inputs: Vec<Occurrence>,
        line: usize,
    ) -> Activity {
        let mut model = ownership_activity(
            id,
            turn,
            Kind::Model,
            vec![],
            vec![],
            vec![ownership_obs(line, "request_end")],
        );
        model.round.as_mut().unwrap().inputs = inputs;
        model
    }

    fn ownership_session(activities: Vec<Activity>) -> Session {
        Session {
            activities: activities.into_iter().map(std::sync::Arc::new).collect(),
            ..Default::default()
        }
    }

    fn assert_ownership_matches_reference(session: &Session, label: &str) -> ActivityOwnership {
        let order = session.execution_order();
        let actual = activity_ownership(session, &order);
        let expected = reference_activity_ownership(session, &order);
        assert_eq!(actual, expected, "{label}");
        actual
    }

    #[test]
    fn indexed_ownership_matches_reference_across_fixtures_and_prefixes() {
        for (adapter, file) in [
            ("codex", "codex.jsonl"),
            ("codex", "greeting-codex.jsonl"),
            ("codex", "window.jsonl"),
            ("codex", "context-window.jsonl"),
            ("gev", "gev/direct/events.jsonl"),
            ("gev", "gev/need/events.jsonl"),
            ("gev", "gev/native/basic/events.jsonl"),
            ("gev", "gev/native/parallel/events.jsonl"),
            ("gev", "gev/native/files/events.jsonl"),
            ("gev", "broken.jsonl"),
        ] {
            let path = Path::new("tests/fixtures").join(file);
            let session = import(adapter, &path).unwrap();
            let outcome = assert_ownership_matches_reference(&session, &format!("final {file}"));
            let projection = session.semantic_projection();
            assert_eq!(projection.ownership, outcome, "projection {file}");
            assert_eq!(
                format!("{:?}", wall_projection(&session)),
                format!("{:?}", reference_wall_projection(&session)),
                "wall {file}"
            );
        }

        let path = Path::new("tests/fixtures/codex.jsonl");
        let bytes = std::fs::read(path).unwrap();
        let lines: Vec<&[u8]> = bytes.split_inclusive(|&b| b == b'\n').collect();
        let mut reader = Ingestor::new("codex", path).unwrap();
        for (index, line) in lines.iter().enumerate() {
            reader.push(line);
            if index > 0 {
                assert!(
                    !reader.snapshot().has_semantic_projection(),
                    "record {} must invalidate cached projection",
                    index + 1
                );
            }
            if index % 29 == 0 || index + 1 == lines.len() {
                let snapshot = reader.snapshot();
                let outcome = assert_ownership_matches_reference(
                    snapshot,
                    &format!("codex prefix {}", index + 1),
                );
                assert_eq!(snapshot.semantic_projection().ownership, outcome);
                assert!(snapshot.has_semantic_projection());
            }
        }
        let finished = reader.finish();
        let outcome = assert_ownership_matches_reference(&finished, "codex finished");
        assert_eq!(finished.semantic_projection().ownership, outcome);
    }

    #[test]
    fn ownership_repeated_content_and_missing_occurrence_identity() {
        let same_content = Some("same-content-id");
        let r1 = ownership_occurrence(1, "user", same_content, Some("hist:1"), Evidence::Recorded);
        let r2 = ownership_occurrence(2, "user", same_content, Some("hist:2"), Evidence::Recorded);
        let duplicate_key = ownership_occurrence(
            5,
            "user",
            same_content,
            Some("hist:dup"),
            Evidence::Recorded,
        );
        let missing_reference =
            ownership_occurrence(4, "user", same_content, None, Evidence::Unavailable);
        let activities = vec![
            ownership_activity(
                "user-1",
                Some("t1"),
                Kind::User,
                vec![r1.clone()],
                vec![],
                vec![ownership_obs(1, "message")],
            ),
            ownership_activity(
                "user-2",
                Some("t1"),
                Kind::User,
                vec![r2.clone()],
                vec![],
                vec![ownership_obs(2, "message")],
            ),
            ownership_activity(
                "user-missing",
                Some("t1"),
                Kind::User,
                vec![missing_reference.clone()],
                vec![],
                vec![ownership_obs(4, "message")],
            ),
            ownership_activity(
                "user-duplicate-details",
                Some("t1"),
                Kind::User,
                vec![duplicate_key.clone(), duplicate_key.clone()],
                vec![],
                vec![ownership_obs(5, "message")],
            ),
            ownership_model("round-1", Some("t1"), vec![r1.clone()], 10),
            ownership_model("round-2", Some("t1"), vec![r2.clone()], 20),
            ownership_model(
                "round-3",
                Some("t1"),
                vec![duplicate_key.clone(), missing_reference.clone(), r1.clone()],
                30,
            ),
        ];
        let session = ownership_session(activities);
        let ownership = assert_ownership_matches_reference(&session, "repeated content");
        assert_eq!(ownership.owners["user-1"].model, "round-1");
        assert_eq!(ownership.owners["user-2"].model, "round-2");
        assert_eq!(ownership.owners["user-duplicate-details"].model, "round-3");
        assert!(!ownership.owners.contains_key("user-missing"));
        assert!(ownership.ambiguous.is_empty());
    }

    #[test]
    fn ownership_multiple_candidates_order_and_prior_decisions() {
        let key_a = ownership_occurrence(10, "user", None, Some("key-a"), Evidence::Recorded);
        let key_both = ownership_occurrence(30, "user", None, Some("both"), Evidence::Recorded);
        let ambiguous_key =
            ownership_occurrence(40, "user", None, Some("ambiguous"), Evidence::Recorded);
        let solo_key = ownership_occurrence(50, "user", None, Some("solo"), Evidence::Recorded);
        let duplicate_id_key =
            ownership_occurrence(70, "user", None, Some("dup-id"), Evidence::Recorded);
        let pre_ambiguous =
            ownership_occurrence(90, "user", None, Some("pre-ambiguous"), Evidence::Recorded);
        let mixed_key = ownership_occurrence(80, "user", None, Some("mixed"), Evidence::Recorded);
        let activities = vec![
            ownership_activity(
                "c0",
                None,
                Kind::User,
                vec![key_a.clone(), key_both.clone()],
                vec![],
                vec![ownership_obs(10, "message")],
            ),
            ownership_activity(
                "c1",
                None,
                Kind::User,
                vec![key_both.clone()],
                vec![],
                vec![ownership_obs(11, "message")],
            ),
            ownership_activity(
                "c2",
                None,
                Kind::User,
                vec![ambiguous_key.clone()],
                vec![],
                vec![ownership_obs(12, "message")],
            ),
            ownership_activity(
                "c3",
                None,
                Kind::User,
                vec![ambiguous_key.clone()],
                vec![],
                vec![ownership_obs(13, "message")],
            ),
            ownership_activity(
                "c4",
                None,
                Kind::User,
                vec![ambiguous_key.clone(), solo_key.clone()],
                vec![],
                vec![ownership_obs(14, "message")],
            ),
            ownership_activity(
                "unassociated",
                None,
                Kind::User,
                vec![ownership_occurrence(
                    60,
                    "user",
                    None,
                    Some("unused"),
                    Evidence::Recorded,
                )],
                vec![],
                vec![ownership_obs(15, "message")],
            ),
            ownership_activity(
                "dup",
                None,
                Kind::User,
                vec![duplicate_id_key.clone()],
                vec![],
                vec![ownership_obs(16, "message")],
            ),
            ownership_activity(
                "dup",
                None,
                Kind::User,
                vec![duplicate_id_key.clone()],
                vec![],
                vec![ownership_obs(17, "message")],
            ),
            ownership_activity(
                "c6",
                None,
                Kind::User,
                vec![pre_ambiguous.clone(), mixed_key.clone()],
                vec![],
                vec![ownership_obs(18, "message")],
            ),
            ownership_activity(
                "c6b",
                None,
                Kind::User,
                vec![pre_ambiguous.clone()],
                vec![],
                vec![ownership_obs(19, "message")],
            ),
            ownership_activity(
                "c7",
                None,
                Kind::User,
                vec![mixed_key.clone()],
                vec![],
                vec![ownership_obs(20, "message")],
            ),
            ownership_model("m1", None, vec![key_a.clone()], 100),
            ownership_model("m2", None, vec![key_both.clone()], 110),
            ownership_model("m3", None, vec![ambiguous_key.clone()], 120),
            ownership_model("m4", None, vec![solo_key.clone()], 130),
            ownership_model("m5", None, vec![duplicate_id_key.clone()], 140),
            ownership_model("m6", None, vec![pre_ambiguous.clone()], 150),
            ownership_model("m7", None, vec![mixed_key.clone()], 160),
        ];
        let session = ownership_session(activities);
        let ownership = assert_ownership_matches_reference(&session, "multiple candidates");
        assert_eq!(ownership.owners["c0"].model, "m1");
        assert_eq!(ownership.owners["c1"].model, "m2");
        assert!(!ownership.owners.contains_key("c2"));
        assert!(!ownership.owners.contains_key("c3"));
        assert!(!ownership.owners.contains_key("c4"));
        assert!(!ownership.owners.contains_key("unassociated"));
        assert!(!ownership.owners.contains_key("dup"));
        assert!(!ownership.owners.contains_key("c6"));
        assert_eq!(ownership.owners["c7"].model, "m7");
        for id in ["c2", "c3", "c4", "dup", "c6", "c6b"] {
            assert!(ownership.ambiguous.contains(id), "missing ambiguous {id}");
        }
    }

    #[test]
    fn ownership_explicit_and_inferred_relationships() {
        let m1 = ownership_model("m1", Some("t1"), vec![], 1);
        let m2 = ownership_model("m2", Some("t1"), vec![], 2);
        let nonround = ownership_activity(
            "nonround",
            Some("t1"),
            Kind::Assistant,
            vec![ownership_occurrence(
                50,
                "assistant",
                None,
                Some("nr"),
                Evidence::Recorded,
            )],
            vec![],
            vec![ownership_obs(3, "message")],
        );
        let out1 = ownership_activity(
            "out1",
            Some("t1"),
            Kind::Assistant,
            vec![ownership_occurrence(
                100,
                "assistant",
                None,
                Some("out1"),
                Evidence::Recorded,
            )],
            vec![Link::Parent {
                parent: "m1".into(),
                evidence: Evidence::Inferred,
            }],
            vec![ownership_obs(100, "message")],
        );
        let out2 = ownership_activity(
            "out2",
            Some("t1"),
            Kind::Assistant,
            vec![ownership_occurrence(
                101,
                "assistant",
                None,
                Some("out2"),
                Evidence::Recorded,
            )],
            vec![
                Link::Parent {
                    parent: "m1".into(),
                    evidence: Evidence::Recorded,
                },
                Link::Parent {
                    parent: "m1".into(),
                    evidence: Evidence::Inferred,
                },
            ],
            vec![ownership_obs(101, "message")],
        );
        let out3 = ownership_activity(
            "out3",
            Some("t1"),
            Kind::Assistant,
            vec![ownership_occurrence(
                102,
                "assistant",
                None,
                Some("out3"),
                Evidence::Recorded,
            )],
            vec![
                Link::Parent {
                    parent: "m1".into(),
                    evidence: Evidence::Recorded,
                },
                Link::Parent {
                    parent: "m2".into(),
                    evidence: Evidence::Inferred,
                },
            ],
            vec![ownership_obs(102, "message")],
        );
        let out4 = ownership_activity(
            "out4",
            Some("t2"),
            Kind::Assistant,
            vec![ownership_occurrence(
                103,
                "assistant",
                None,
                Some("out4"),
                Evidence::Recorded,
            )],
            vec![Link::Parent {
                parent: "m1".into(),
                evidence: Evidence::Recorded,
            }],
            vec![ownership_obs(103, "message")],
        );
        let out5 = ownership_activity(
            "out5",
            Some("t1"),
            Kind::Assistant,
            vec![ownership_occurrence(
                104,
                "assistant",
                None,
                Some("out5"),
                Evidence::Recorded,
            )],
            vec![Link::Parent {
                parent: "nonround".into(),
                evidence: Evidence::Recorded,
            }],
            vec![ownership_obs(104, "message")],
        );
        let out6 = ownership_activity(
            "out6",
            Some("t1"),
            Kind::Assistant,
            vec![],
            vec![Link::Parent {
                parent: "m1".into(),
                evidence: Evidence::HashVerified,
            }],
            vec![ownership_obs(120, "message")],
        );
        let folded = ownership_occurrence(
            200,
            "developer",
            None,
            Some("fold:1"),
            Evidence::HashVerified,
        );
        let folded_missing_reference = ownership_occurrence(
            200,
            "developer",
            Some("fold-content"),
            None,
            Evidence::Unavailable,
        );
        let instruction = ownership_activity(
            "instruction",
            Some("t1"),
            Kind::Instruction,
            vec![],
            vec![],
            vec![ownership_obs(200, "message")],
        );
        let m3 = ownership_model(
            "m3",
            Some("t1"),
            vec![folded.clone(), folded_missing_reference.clone()],
            300,
        );
        let session = ownership_session(vec![
            m1,
            m2,
            nonround,
            out1,
            out2,
            out3,
            out4,
            out5,
            out6,
            instruction,
            m3,
        ]);
        let ownership = assert_ownership_matches_reference(&session, "explicit/inferred");
        let out1_owner = &ownership.owners["out1"];
        assert_eq!(out1_owner.model, "m1");
        assert_eq!(out1_owner.relation, MemberRelation::Output);
        assert_eq!(out1_owner.evidence, Evidence::Inferred);
        assert_eq!(out1_owner.line, 100);
        assert_eq!(ownership.owners["out2"].evidence, Evidence::Recorded);
        assert_eq!(ownership.owners["out6"].line, 120);
        assert_eq!(ownership.owners["out6"].evidence, Evidence::HashVerified);
        assert!(ownership.ambiguous.contains("out3"));
        assert!(ownership.ambiguous.contains("out4"));
        assert!(!ownership.owners.contains_key("out3"));
        assert!(!ownership.owners.contains_key("out4"));
        assert!(!ownership.owners.contains_key("out5"));
        let input_owner = &ownership.owners["instruction"];
        assert_eq!(input_owner.model, "m3");
        assert_eq!(input_owner.relation, MemberRelation::Input);
        assert_eq!(input_owner.evidence, Evidence::HashVerified);
        assert_eq!(input_owner.line, 200);
    }

    #[test]
    fn ownership_turn_scope_and_cross_round_claims() {
        let key1 = ownership_occurrence(10, "user", None, Some("cross-1"), Evidence::Recorded);
        let key2 = ownership_occurrence(11, "user", None, Some("cross-2"), Evidence::Recorded);
        let key3 = ownership_occurrence(12, "user", None, Some("cross-3"), Evidence::Recorded);
        let key4 = ownership_occurrence(13, "user", None, Some("cross-4"), Evidence::Recorded);
        let key5 = ownership_occurrence(14, "user", None, Some("cross-5"), Evidence::Recorded);
        let activities = vec![
            ownership_activity(
                "wildcard",
                None,
                Kind::User,
                vec![key1.clone()],
                vec![],
                vec![ownership_obs(10, "message")],
            ),
            ownership_activity(
                "turn-t2",
                Some("t2"),
                Kind::User,
                vec![key2.clone()],
                vec![],
                vec![ownership_obs(11, "message")],
            ),
            ownership_activity(
                "wildcard-none",
                None,
                Kind::User,
                vec![key3.clone()],
                vec![],
                vec![ownership_obs(12, "message")],
            ),
            ownership_activity(
                "turn-t1",
                Some("t1"),
                Kind::User,
                vec![key4.clone()],
                vec![],
                vec![ownership_obs(13, "message")],
            ),
            ownership_activity(
                "turn-t2b",
                Some("t2"),
                Kind::User,
                vec![key5.clone()],
                vec![],
                vec![ownership_obs(14, "message")],
            ),
            ownership_model("m1", Some("t1"), vec![key1.clone()], 100),
            ownership_model("m2", Some("t2"), vec![key1.clone()], 110),
            ownership_model("m3", Some("t1"), vec![key2.clone()], 120),
            ownership_model("m4", Some("t2"), vec![key2.clone()], 130),
            ownership_model("m5", None, vec![key3.clone()], 140),
            ownership_model("m6", Some("t1"), vec![key4.clone()], 150),
            ownership_model("m7", None, vec![key4.clone()], 160),
            ownership_model("m8", None, vec![key5.clone()], 170),
        ];
        let session = ownership_session(activities);
        let ownership = assert_ownership_matches_reference(&session, "turn scope");
        assert_eq!(ownership.owners["wildcard"].model, "m1");
        assert_eq!(ownership.owners["wildcard-none"].model, "m5");
        assert_eq!(ownership.owners["turn-t1"].model, "m6");
        assert_eq!(ownership.owners["turn-t2"].model, "m4");
        assert_eq!(ownership.owners["turn-t2b"].model, "m8");
        assert!(ownership.ambiguous.is_empty());
    }

    #[test]
    fn ownership_compaction_and_retained_context() {
        let original = ownership_occurrence(
            1,
            "user",
            Some("same-id"),
            Some("orig:1"),
            Evidence::Recorded,
        );
        let replacement = ownership_occurrence(
            25,
            "user",
            Some("same-id"),
            Some("replacement:2"),
            Evidence::Recorded,
        );
        let replacement_later = ownership_occurrence(
            26,
            "user",
            Some("same-id"),
            Some("replacement:3"),
            Evidence::HashVerified,
        );
        let activities = vec![
            ownership_activity(
                "old-user",
                Some("t1"),
                Kind::User,
                vec![original.clone()],
                vec![],
                vec![ownership_obs(1, "message")],
            ),
            ownership_model("pre-compaction", Some("t1"), vec![original.clone()], 10),
            ownership_activity(
                "compaction",
                Some("t1"),
                Kind::Compaction,
                vec![],
                vec![Link::ReplacesWindow("original".into())],
                vec![ownership_obs(20, "compacted")],
            ),
            ownership_activity(
                "replacement-user",
                Some("t1"),
                Kind::User,
                vec![replacement.clone(), replacement_later.clone()],
                vec![],
                vec![ownership_obs(25, "message")],
            ),
            ownership_model(
                "post-compaction",
                Some("t1"),
                vec![
                    replacement.clone(),
                    original.clone(),
                    replacement_later.clone(),
                ],
                30,
            ),
        ];
        let session = ownership_session(activities);
        let ownership = assert_ownership_matches_reference(&session, "compaction context");
        assert_eq!(ownership.owners["old-user"].model, "pre-compaction");
        assert!(!ownership.owners.contains_key("pre-compaction"));
        assert_eq!(
            ownership.owners["replacement-user"].model,
            "post-compaction"
        );
        assert_eq!(ownership.owners["replacement-user"].line, 25);
        assert!(!ownership.owners.contains_key("compaction"));
        assert!(ownership.ambiguous.is_empty());

        for file in ["window.jsonl", "context-window.jsonl"] {
            let session = load("codex", file);
            let ownership = assert_ownership_matches_reference(&session, file);
            assert_eq!(session.semantic_projection().ownership, ownership);
        }
    }

    #[test]
    fn ownership_late_evidence_and_snapshot_revision_invalidation() {
        let occurrence = ownership_occurrence(
            1,
            "user",
            Some("content"),
            Some("late:1"),
            Evidence::Recorded,
        );
        let mut session = ownership_session(vec![ownership_activity(
            "user",
            Some("t1"),
            Kind::User,
            vec![occurrence.clone()],
            vec![],
            vec![ownership_obs(1, "message")],
        )]);
        let initial = assert_ownership_matches_reference(&session, "before late model");
        assert!(initial.owners.is_empty() && initial.ambiguous.is_empty());
        assert!(session.semantic_projection().ownership.owners.is_empty());
        assert!(session.has_semantic_projection());

        session.activities.push(std::sync::Arc::new(ownership_model(
            "model",
            Some("t1"),
            vec![occurrence.clone()],
            10,
        )));
        session.invalidate_semantic_projection();
        assert!(!session.has_semantic_projection());
        let late = assert_ownership_matches_reference(&session, "after late model");
        assert_eq!(late.owners["user"].model, "model");
        assert_eq!(session.semantic_projection().ownership, late);
        assert!(session.has_semantic_projection());

        let mut cloned = session.clone();
        assert!(!cloned.has_semantic_projection());
        assert_eq!(cloned.semantic_projection().ownership, late);
        cloned
            .activities
            .push(std::sync::Arc::new(ownership_activity(
                "competing-user",
                Some("t1"),
                Kind::User,
                vec![occurrence],
                vec![],
                vec![ownership_obs(2, "message")],
            )));
        cloned.invalidate_semantic_projection();
        let revised = assert_ownership_matches_reference(&cloned, "cloned revision");
        assert!(!revised.owners.contains_key("user"));
        assert!(revised.ambiguous.contains("user"));
        assert!(revised.ambiguous.contains("competing-user"));
        assert_eq!(cloned.semantic_projection().ownership, revised);
    }

    #[test]
    fn ownership_partial_ingestion_chunks_and_finalized_snapshots() {
        for (adapter, file) in [
            ("codex", "greeting-codex.jsonl"),
            ("codex", "window.jsonl"),
            ("codex", "context-window.jsonl"),
            ("gev", "gev/direct/events.jsonl"),
            ("gev", "gev/need/events.jsonl"),
            ("gev", "gev/native/basic/events.jsonl"),
            ("gev", "gev/native/parallel/events.jsonl"),
            ("gev", "gev/native/files/events.jsonl"),
        ] {
            let path = Path::new("tests/fixtures").join(file);
            let bytes = std::fs::read(&path).unwrap();
            let mut reader = Ingestor::new(adapter, &path).unwrap();
            for (chunk_index, chunk) in bytes.chunks(7).enumerate() {
                reader.push(chunk);
                let snapshot = reader.snapshot();
                assert_ownership_matches_reference(
                    snapshot,
                    &format!("{file} chunk {chunk_index}"),
                );
                if chunk_index % 23 == 0 {
                    let outcome = assert_ownership_matches_reference(
                        snapshot,
                        &format!("{file} cached chunk {chunk_index}"),
                    );
                    assert_eq!(snapshot.semantic_projection().ownership, outcome);
                }
            }
            let finished = reader.finish();
            let outcome = assert_ownership_matches_reference(&finished, &format!("{file} finish"));
            assert_eq!(finished.semantic_projection().ownership, outcome);
        }
    }
}
