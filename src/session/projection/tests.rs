use super::*;
use crate::session::{import, Ingestor, Round};
use std::fmt::Write as _;
use std::path::Path;

fn occurrence_text(occurrence: &Occurrence) -> String {
    format!(
        "(line={},role={:?},cid={:?},ev={:?},phase={:?},status={:?},ref={:?})",
        occurrence.line,
        occurrence.role,
        occurrence.content_id,
        occurrence.evidence,
        occurrence.phase,
        occurrence.status,
        occurrence.reference
    )
}

fn round_text(round: &Round) -> String {
    let inputs: Vec<String> = round.inputs.iter().map(occurrence_text).collect();
    let outputs: Vec<String> = round.outputs.iter().map(occurrence_text).collect();
    format!(
        "Round(response_id={:?},inputs={inputs:?},outputs={outputs:?},gaps={:?},usage={:?},sampled_through={:?},window={:?})",
        round.response_id,
        round.gaps,
        round.usage,
        round.sampled_through,
        round.window
    )
}

fn occurrence_at(session: &Session, occurrence: &Occurrence) -> String {
    let _ = session;
    occurrence_text(occurrence)
}

fn semantic_fingerprint(session: &Session) -> String {
    let projection = build(session);
    let mut out = String::new();

    writeln!(out, "source={:?}", session.source).unwrap();
    for (index, activity) in session.activities.iter().enumerate() {
        let details: Vec<String> = activity.details.iter().map(occurrence_text).collect();
        let records: Vec<(usize, &str)> = activity
            .records
            .iter()
            .map(|record| (record.line, record.event.as_str()))
            .collect();
        writeln!(
            out,
            "activity[{index}] id={:?} kind={:?} turn={:?} records={records:?} details={details:?} round={:?}",
            activity.id,
            activity.kind,
            activity.turn,
            activity.round.as_ref().map(round_text),
        )
        .unwrap();
    }

    let execution_order: Vec<(usize, &str)> = projection
        .execution_order
        .iter()
        .map(|&index| (index, session.activities[index].id.as_str()))
        .collect();
    writeln!(out, "execution_order={execution_order:?}").unwrap();
    writeln!(out, "activity_by_id={:?}", projection.activity_by_id).unwrap();

    for turn in &projection.turns {
        let rounds: Vec<(usize, &str)> = turn
            .rounds
            .iter()
            .map(|&index| {
                let round = &projection.rounds[index];
                (index, session.activities[round.activity_index].id.as_str())
            })
            .collect();
        let executions: Vec<(usize, &str)> = turn
            .executions
            .iter()
            .map(|&index| (index, session.activities[index].id.as_str()))
            .collect();
        let activities: Vec<(usize, &str)> = turn
            .activities
            .iter()
            .map(|&index| (index, session.activities[index].id.as_str()))
            .collect();
        let final_answers: Vec<(usize, usize, Option<usize>, Option<&str>, Option<String>)> = turn
            .final_answers
            .iter()
            .map(|&(round_index, answer)| {
                let round = &projection.rounds[round_index];
                let model = &session.activities[round.activity_index];
                let output = model
                    .round
                    .as_ref()
                    .and_then(|round| round.outputs.get(answer.output_index));
                (
                    round_index,
                    answer.output_index,
                    answer.activity_index,
                    answer
                        .activity_index
                        .map(|index| session.activities[index].id.as_str()),
                    output.map(occurrence_text),
                )
            })
            .collect();
        let messages: Vec<String> = turn
            .messages
            .iter()
            .map(|message| {
                let occurrence = match message.occurrence {
                    OccurrenceLoc::ActivityDetail {
                        activity_index,
                        detail_index,
                    } => &session.activities[activity_index].details[detail_index],
                    OccurrenceLoc::RoundInput {
                        round_activity_index,
                        input_index,
                    } => {
                        &session.activities[round_activity_index]
                            .round
                            .as_ref()
                            .expect("round activity")
                            .inputs[input_index]
                    }
                };
                format!(
                    "TurnMessage(occ={},loc={:?},activity={:?},round={:?},evidence={:?})",
                    occurrence_at(session, occurrence),
                    message.occurrence,
                    message
                        .activity_index
                        .map(|index| session.activities[index].id.as_str()),
                    message
                        .round_activity_index
                        .map(|index| session.activities[index].id.as_str()),
                    message.round_evidence,
                )
            })
            .collect();
        writeln!(
            out,
            "turn id={:?} number={} state={:?} rounds={rounds:?} executions={executions:?} activities={activities:?} counts={:?} final_answers={final_answers:?} messages={messages:?} usage={:?} started={:?} completed={:?} duration={:?}",
            turn.id,
            turn.number,
            turn.state,
            turn.counts,
            turn.usage,
            turn.started_at_ms,
            turn.completed_at_ms,
            turn.duration,
        )
        .unwrap();
    }
    writeln!(out, "turn_by_id={:?}", projection.turn_by_id).unwrap();

    for (index, round) in projection.rounds.iter().enumerate() {
        let activity = &session.activities[round.activity_index];
        let executions: Vec<(usize, &str)> = round
            .executions
            .iter()
            .map(|&i| (i, session.activities[i].id.as_str()))
            .collect();
        let owned_all: Vec<(usize, &str)> = round
            .owned_all
            .iter()
            .map(|&i| (i, session.activities[i].id.as_str()))
            .collect();
        let owned_input: Vec<(usize, &str)> = round
            .owned_input
            .iter()
            .map(|&i| (i, session.activities[i].id.as_str()))
            .collect();
        let owned_output: Vec<(usize, &str)> = round
            .owned_output
            .iter()
            .map(|&i| (i, session.activities[i].id.as_str()))
            .collect();
        let standalone: Vec<(usize, &str)> = round
            .standalone
            .iter()
            .map(|&i| (i, session.activities[i].id.as_str()))
            .collect();
        let final_answers: Vec<(usize, Option<usize>, Option<&str>, Option<String>)> = round
            .final_answers
            .iter()
            .map(|answer| {
                let output = activity
                    .round
                    .as_ref()
                    .and_then(|round| round.outputs.get(answer.output_index));
                (
                    answer.output_index,
                    answer.activity_index,
                    answer
                        .activity_index
                        .map(|i| session.activities[i].id.as_str()),
                    output.map(occurrence_text),
                )
            })
            .collect();
        let consumed: Vec<String> = round
            .consumed_inputs
            .iter()
            .map(|entry| {
                let origin = entry
                    .origin_execution_activity_index
                    .map(|i| session.activities[i].id.as_str());
                match entry.source {
                    ConsumedInputSource::RoundInput { input_index } => {
                        let occurrence = &activity
                            .round
                            .as_ref()
                            .expect("round activity")
                            .inputs[input_index];
                        format!(
                            "RoundInput(index={input_index},occ={},attr={:?},origin={origin:?})",
                            occurrence_at(session, occurrence),
                            entry.attribution
                        )
                    }
                    ConsumedInputSource::ExecutionResult {
                        execution_activity_index,
                        detail_index,
                    } => {
                        let execution = &session.activities[execution_activity_index];
                        let occurrence = &execution.details[detail_index];
                        format!(
                            "ExecutionResult(exec={:?},detail={detail_index},occ={},attr={:?},origin={origin:?})",
                            execution.id,
                            occurrence_at(session, occurrence),
                            entry.attribution
                        )
                    }
                }
            })
            .collect();
        writeln!(
            out,
            "round[{index}] activity={:?} number={} executions={executions:?} owned_all={owned_all:?} owned_input={owned_input:?} owned_output={owned_output:?} standalone={standalone:?} final_answers={final_answers:?} usage={:?} consumed={consumed:?}",
            activity.id,
            round.number,
            round.usage,
        )
        .unwrap();
    }

    let round_by_activity: Vec<(usize, &str, Option<usize>)> = projection
        .round_by_activity
        .iter()
        .enumerate()
        .map(|(index, value)| {
            (
                index,
                session.activities[index].id.as_str(),
                value.map(|round_index| projection.rounds[round_index].number),
            )
        })
        .collect();
    writeln!(out, "round_by_activity={round_by_activity:?}").unwrap();

    for (index, association) in projection.associations.iter().enumerate() {
        let turn_id = association
            .turn_index
            .map(|turn_index| projection.turns[turn_index].id.as_str());
        let round_id = association.round_activity_index.map(|activity_index| {
            let round = &projection.rounds[projection.round_by_activity[activity_index].unwrap()];
            session.activities[round.activity_index].id.as_str()
        });
        writeln!(
            out,
            "association[{index}] activity={:?} turn={turn_id:?} round={round_id:?} ambiguous={}",
            session.activities[index].id, association.ambiguous
        )
        .unwrap();
    }
    for (index, link) in projection.round_links.iter().enumerate() {
        let round_id = link
            .round_activity_index
            .map(|activity_index| session.activities[activity_index].id.as_str());
        writeln!(
            out,
            "round_link[{index}] activity={:?} round={round_id:?} evidence={:?} ambiguous={}",
            session.activities[index].id, link.evidence, link.ambiguous
        )
        .unwrap();
    }
    let unassociated: Vec<&str> = projection
        .unassociated
        .iter()
        .map(|&i| session.activities[i].id.as_str())
        .collect();
    let ambiguous: Vec<&str> = projection
        .ambiguous
        .iter()
        .map(|&i| session.activities[i].id.as_str())
        .collect();
    writeln!(out, "unassociated={unassociated:?}").unwrap();
    writeln!(out, "ambiguous={ambiguous:?}").unwrap();

    for (execution_index, commands) in &projection.commands_by_execution {
        let execution = session.activities[*execution_index].id.as_str();
        let commands: Vec<(&str, Evidence)> = commands
            .iter()
            .map(|&(index, evidence)| (session.activities[index].id.as_str(), evidence))
            .collect();
        writeln!(out, "commands_by_execution[{execution:?}]={commands:?}").unwrap();
    }

    for (execution_index, entries) in &projection.result_consumptions {
        let execution = &session.activities[*execution_index];
        let entries: Vec<String> = entries
            .iter()
            .map(|entry| {
                let occurrence = &execution.details[entry.result_detail_index];
                let round = entry.consumer_round_index.map(|round_index| {
                    let round = &projection.rounds[round_index];
                    session.activities[round.activity_index].id.as_str()
                });
                format!(
                    "ResultConsumption(detail={},occ={},round={round:?},round_number={:?},attr={:?})",
                    entry.result_detail_index,
                    occurrence_at(session, occurrence),
                    entry
                        .consumer_round_index
                        .map(|round_index| projection.rounds[round_index].number),
                    entry.attribution,
                )
            })
            .collect();
        writeln!(
            out,
            "result_consumptions[exec={:?}]={entries:?}",
            execution.id
        )
        .unwrap();
    }

    for (index, execution) in projection.executions.iter().enumerate() {
        writeln!(
            out,
            "execution[{index}] activity_index={} id={:?} status={:?} unsupported={:?}",
            execution.activity_index,
            session.activities[execution.activity_index].id,
            execution.status(),
            execution.unsupported_reasons()
        )
        .unwrap();
    }
    let execution_by_activity: Vec<(usize, &str, Option<usize>)> = projection
        .execution_by_activity
        .iter()
        .enumerate()
        .map(|(index, value)| (index, session.activities[index].id.as_str(), *value))
        .collect();
    writeln!(out, "execution_by_activity={execution_by_activity:?}").unwrap();
    writeln!(out, "usage={:?}", projection.usage).unwrap();
    writeln!(out, "progress={:?}", projection.progress_numbers).unwrap();

    out
}

fn build_consumption_reference(
    session: &Session,
    execution_order: &[usize],
    round_activity_indices: &[usize],
    round_by_activity: &[Option<usize>],
    round_links: &[RoundLinkProjection],
) -> (
    Vec<Vec<ConsumedInputProjection>>,
    BTreeMap<usize, Vec<ResultConsumptionProjection>>,
) {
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

    let mut consumed_by_round: Vec<Vec<ConsumedInputProjection>> =
        vec![Vec::new(); round_activity_indices.len()];
    let mut result_consumptions: BTreeMap<usize, Vec<ResultConsumptionProjection>> =
        BTreeMap::new();
    let mut consumed_results: BTreeMap<usize, usize> = BTreeMap::new();
    let mut seen: Vec<Occurrence> = Vec::new();

    for round_index in 0..round_activity_indices.len() {
        let activity = &session.activities[round_activity_indices[round_index]];
        let round = activity.round.as_ref().expect("round activity");
        let mut consumed: Vec<ConsumedInputProjection> = Vec::new();
        if !round.inputs.is_empty() {
            for (input_index, occurrence) in round.inputs.iter().enumerate() {
                if seen
                    .iter()
                    .any(|prior| same_retained_occurrence(session, prior, occurrence))
                {
                    continue;
                }
                if occurrence.role.ends_with("_output") {
                    let matches: Vec<usize> = results
                        .iter()
                        .enumerate()
                        .filter(|(_, result)| same_membership(result.occurrence, occurrence))
                        .map(|(index, _)| index)
                        .collect();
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
                            for result_index in matches {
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
                let mut candidates: Vec<usize> = results_by_producer[producer]
                    .iter()
                    .copied()
                    .filter(|&result_index| {
                        results[result_index].occurrence.line < usage_line
                            && !consumed_results.contains_key(&result_index)
                    })
                    .collect();
                candidates.sort_by_key(|&result_index| results[result_index].occurrence.line);
                let mut groups: Vec<Vec<usize>> = Vec::new();
                for result_index in candidates {
                    if let Some(group) = groups.iter_mut().find(|group| {
                        same_membership(
                            results[group[0]].occurrence,
                            results[result_index].occurrence,
                        )
                    }) {
                        group.push(result_index);
                    } else {
                        groups.push(vec![result_index]);
                    }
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
            seen.push(occurrence.clone());
        }
    }
    (consumed_by_round, result_consumptions)
}

fn assert_consumption_matches_reference(session: &Session) {
    let projection = build(session);
    let round_activity_indices: Vec<usize> = projection
        .rounds
        .iter()
        .map(|round| round.activity_index)
        .collect();
    let (reference_consumed, reference_results) = build_consumption_reference(
        session,
        &projection.execution_order,
        &round_activity_indices,
        &projection.round_by_activity,
        &projection.round_links,
    );
    let optimized_consumed: Vec<Vec<ConsumedInputProjection>> = projection
        .rounds
        .iter()
        .map(|round| round.consumed_inputs.clone())
        .collect();
    assert_eq!(
        format!("{optimized_consumed:?}"),
        format!("{reference_consumed:?}")
    );
    assert_eq!(
        format!("{:?}", projection.result_consumptions),
        format!("{reference_results:?}")
    );
}

fn direct_consumption_matches_reference(
    session: &Session,
    execution_order: &[usize],
    round_activity_indices: &[usize],
    round_by_activity: &[Option<usize>],
    round_links: &[RoundLinkProjection],
) -> (
    Vec<Vec<ConsumedInputProjection>>,
    BTreeMap<usize, Vec<ResultConsumptionProjection>>,
) {
    let optimized = build_consumption(
        session,
        execution_order,
        round_activity_indices,
        round_by_activity,
        round_links,
    );
    let reference = build_consumption_reference(
        session,
        execution_order,
        round_activity_indices,
        round_by_activity,
        round_links,
    );
    assert_eq!(format!("{:?}", optimized.0), format!("{:?}", reference.0));
    assert_eq!(format!("{:?}", optimized.1), format!("{:?}", reference.1));
    optimized
}

fn occurrence(
    line: usize,
    role: &str,
    content_id: Option<&str>,
    reference: Option<&str>,
) -> Occurrence {
    Occurrence {
        line,
        role: role.into(),
        content_id: content_id.map(Into::into),
        evidence: Evidence::Recorded,
        phase: None,
        status: None,
        reference: reference.map(Into::into),
    }
}

fn observation(line: usize, event: &str) -> Observation {
    Observation {
        line,
        ordinal: None,
        event: event.to_owned(),
        observed_at: None,
        duration_ms: None,
        native: BTreeMap::new(),
    }
}

fn model_round_activity(
    id: &str,
    _line: usize,
    inputs: Vec<Occurrence>,
    outputs: Vec<Occurrence>,
    records: Vec<Observation>,
) -> Activity {
    Activity {
        id: id.to_owned(),
        turn: Some("t1".to_owned()),
        kind: Kind::Model,
        records,
        message_completion: None,
        links: Vec::new(),
        details: Vec::new(),
        gaps: Vec::new(),
        round: Some(Round {
            inputs,
            outputs,
            ..Default::default()
        }),
    }
}

fn tool_activity(
    id: &str,
    line: usize,
    parent: Option<&str>,
    details: Vec<Occurrence>,
) -> Activity {
    Activity {
        id: id.to_owned(),
        turn: Some("t1".to_owned()),
        kind: Kind::Tool,
        records: vec![observation(line, "tool")],
        message_completion: None,
        links: parent
            .map(|parent| {
                vec![Link::Parent {
                    parent: parent.to_owned(),
                    evidence: Evidence::Recorded,
                }]
            })
            .unwrap_or_default(),
        details,
        gaps: Vec::new(),
        round: None,
    }
}

fn round_link(round_activity_index: Option<usize>, ambiguous: bool) -> RoundLinkProjection {
    RoundLinkProjection {
        round_activity_index,
        evidence: Evidence::Unavailable,
        ambiguous,
    }
}

#[test]
fn seen_membership_matches_exhaustive_reference_for_all_key_branches() {
    let occurrences = vec![
        occurrence(1, "user", Some("a"), Some("ref-1")),
        occurrence(1, "user", Some("b"), Some("ref-1")),
        occurrence(1, "user", Some("a"), Some("ref-2")),
        occurrence(1, "user", Some("a"), None),
        occurrence(1, "user", Some("a"), None),
        occurrence(1, "user", Some("b"), None),
        occurrence(1, "assistant", Some("a"), None),
        occurrence(2, "user", Some("a"), None),
        occurrence(1, "user", None, None),
        occurrence(1, "user", None, None),
        occurrence(1, "user", None, Some("ref-1")),
        occurrence(2, "user", Some("a"), Some("ref-1")),
        occurrence(3, "assistant", Some("same"), None),
        occurrence(4, "assistant", Some("same"), None),
        occurrence(5, "tool_output", Some("same"), None),
        occurrence(6, "tool_output", Some("same"), None),
        occurrence(7, "result", Some("same"), None),
        occurrence(8, "result", Some("same"), None),
        occurrence(9, "system", Some("same"), None),
        occurrence(10, "system", Some("same"), None),
        occurrence(10, "system", Some("same"), Some("ref-9")),
    ];
    for source in ["codex:fixture", "gev:fixture"] {
        let session = Session {
            source: source.to_owned(),
            ..Default::default()
        };
        let mut seen = SeenOccurrences::new();
        let mut prior: Vec<&Occurrence> = Vec::new();
        for current in &occurrences {
            let optimized = seen.contains(current, source.starts_with("gev:"));
            let expected = prior
                .iter()
                .any(|previous| same_retained_occurrence(&session, previous, current));
            assert_eq!(
                optimized, expected,
                "source={source} occurrence={current:?}"
            );
            seen.insert(current, source.starts_with("gev:"));
            prior.push(current);
        }
    }
}

#[test]
fn exhaustive_reference_matches_available_fixtures() {
    for (adapter, path) in [
        ("codex", "tests/fixtures/codex.jsonl"),
        ("codex", "tests/fixtures/greeting-codex.jsonl"),
        ("gev", "tests/fixtures/gev/direct/events.jsonl"),
        ("gev", "tests/fixtures/gev/need/events.jsonl"),
        ("gev", "tests/fixtures/gev/native/basic/events.jsonl"),
        ("gev", "tests/fixtures/gev/native/parallel/events.jsonl"),
        ("gev", "tests/fixtures/gev/native/files/events.jsonl"),
        ("codex", "tests/fixtures/context-window.jsonl"),
        ("codex", "tests/fixtures/window.jsonl"),
    ] {
        let session = import(adapter, Path::new(path)).unwrap();
        assert_consumption_matches_reference(&session);
    }
}

#[test]
fn exhaustive_reference_matches_late_ambiguous_inferred_and_unresolved_results() {
    let delayed_rows = [
        serde_json::json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"start"}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"custom_tool_call","response_id":"r1","call_id":"call-a","name":"exec","input":"text(await tools.exec_command({cmd:\"echo delayed\"}))"}}),
        serde_json::json!({"type":"token_usage_record","payload":{"response_id":"r1","usage":{"input_tokens":10,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":2,"reasoning_output_tokens":0,"total_tokens":12}}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":3,"sampled_through_sequence":2},"payload":{"type":"message","role":"assistant","phase":"commentary","response_id":"r2","content":"waiting"}}),
        serde_json::json!({"type":"token_usage_record","payload":{"response_id":"r2","usage":{"input_tokens":11,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":3,"reasoning_output_tokens":0,"total_tokens":14}}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":4},"payload":{"type":"custom_tool_call_output","call_id":"call-a","output":"DELAYED-RESULT"}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":5,"sampled_through_sequence":4},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r3","content":"after delayed"}}),
        serde_json::json!({"type":"token_usage_record","payload":{"response_id":"r3","usage":{"input_tokens":12,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":4,"reasoning_output_tokens":0,"total_tokens":16}}}),
    ];
    let ambiguous_rows = [
        serde_json::json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"start"}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"custom_tool_call","response_id":"r1","call_id":"call-a","name":"exec","input":"text(await tools.exec_command({cmd:\"echo ambiguous\"}));"}}),
        serde_json::json!({"type":"token_usage_record","payload":{"response_id":"r1","usage":{"input_tokens":10,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":2,"reasoning_output_tokens":0,"total_tokens":12}}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":3,"sampled_through_sequence":2},"payload":{"type":"message","role":"assistant","phase":"commentary","response_id":"r2","content":"intermediate"}}),
        serde_json::json!({"type":"token_usage_record","payload":{"response_id":"r2","usage":{"input_tokens":11,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":3,"reasoning_output_tokens":0,"total_tokens":14}}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":4},"payload":{"type":"custom_tool_call_output","call_id":"call-a","output":"AMBIGUOUS-RESULT"}}),
        serde_json::json!({"type":"token_usage_record","payload":{"response_id":"r3","usage":{"input_tokens":1,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":1,"reasoning_output_tokens":0,"total_tokens":2}}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":5,"sampled_through_sequence":4},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r4","content":"later"}}),
        serde_json::json!({"type":"token_usage_record","payload":{"response_id":"r4","usage":{"input_tokens":12,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":4,"reasoning_output_tokens":0,"total_tokens":16}}}),
    ];
    let usage_only_rows = [
        serde_json::json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"start"}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"commentary","response_id":"r1","content":"working"}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":3,"sampled_through_sequence":1},"payload":{"type":"function_call","response_id":"r1","call_id":"call-sleep","name":"sleep","arguments":"{\"duration_ms\":20000}"}}),
        serde_json::json!({"type":"token_usage_record","payload":{"response_id":"r1","usage":{"input_tokens":100,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":20,"reasoning_output_tokens":0,"total_tokens":120}}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":4},"payload":{"type":"function_call_output","call_id":"call-sleep","output":"Wall time: 20.000 seconds\nSleep completed."}}),
        serde_json::json!({"type":"token_usage_record","payload":{"response_id":"r2","usage":{"input_tokens":1,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":1,"reasoning_output_tokens":0,"total_tokens":2}}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":5,"sampled_through_sequence":4},"payload":{"type":"message","role":"user","content":"steer next"}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":6,"sampled_through_sequence":5},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r3","content":"answer after steering"}}),
        serde_json::json!({"type":"token_usage_record","payload":{"response_id":"r3","usage":{"input_tokens":120,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":10,"reasoning_output_tokens":0,"total_tokens":130}}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":7,"sampled_through_sequence":6},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r4","content":"answer after retained steering"}}),
        serde_json::json!({"type":"token_usage_record","payload":{"response_id":"r4","usage":{"input_tokens":130,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":12,"reasoning_output_tokens":0,"total_tokens":142}}}),
    ];
    let orphan_rows = [
        serde_json::json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"run orphan"}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"custom_tool_call","response_id":"r1","call_id":"call-a","name":"exec","input":"text(await tools.exec_command({cmd:\"echo orphan\"}));"}}),
        serde_json::json!({"type":"token_usage_record","payload":{"response_id":"r1","usage":{"input_tokens":10,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":2,"reasoning_output_tokens":0,"total_tokens":12}}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"custom_tool_call_output","call_id":"call-a","output":"ORPHAN-RESULT-PAYLOAD"}}),
    ];
    for rows in [
        &delayed_rows[..],
        &ambiguous_rows[..],
        &usage_only_rows[..],
        &orphan_rows[..],
    ] {
        let mut bytes = String::new();
        for row in rows {
            bytes.push_str(&row.to_string());
            bytes.push('\n');
        }
        let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        reader.push(bytes.as_bytes());
        let session = reader.finish();
        assert_consumption_matches_reference(&session);
    }
}

#[test]
fn exhaustive_reference_matches_distinct_content_identities_and_multiple_candidates() {
    let rows = [
        serde_json::json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"same message"}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":2},"payload":{"type":"message","role":"user","content":"same message"}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":3,"sampled_through_sequence":2},"payload":{"type":"custom_tool_call","response_id":"r1","call_id":"call-a","name":"exec","input":"text(await tools.exec_command({cmd:\"echo one\"}));"}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":2},"payload":{"type":"custom_tool_call","response_id":"r1","call_id":"call-b","name":"exec","input":"text(await tools.exec_command({cmd:\"echo two\"}));"}}),
        serde_json::json!({"type":"token_usage_record","payload":{"response_id":"r1","usage":{"input_tokens":10,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":2,"reasoning_output_tokens":0,"total_tokens":12}}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":5},"payload":{"type":"custom_tool_call_output","call_id":"call-a","output":"SAME-OUTPUT"}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":6},"payload":{"type":"custom_tool_call_output","call_id":"call-b","output":"SAME-OUTPUT"}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":7,"sampled_through_sequence":6},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r2","content":"done"}}),
        serde_json::json!({"type":"token_usage_record","payload":{"response_id":"r2","usage":{"input_tokens":11,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":3,"reasoning_output_tokens":0,"total_tokens":14}}}),
    ];
    let mut bytes = String::new();
    for row in &rows {
        bytes.push_str(&row.to_string());
        bytes.push('\n');
    }
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    reader.push(bytes.as_bytes());
    let mut session = reader.finish();
    assert_consumption_matches_reference(&session);

    // Duplicate two result occurrences under one membership key and leave the
    // sampled output inputs in the next round, preserving ambiguity rather
    // than collapsing the match to an arbitrary execution.
    let results = session
        .activities
        .iter()
        .enumerate()
        .filter(|(_, activity)| activity.kind == Kind::Tool)
        .flat_map(|(activity_index, activity)| {
            activity
                .details
                .iter()
                .enumerate()
                .filter(|(_, detail)| detail.role.ends_with("_output"))
                .map(move |(detail_index, detail)| (activity_index, detail_index, detail.clone()))
        })
        .collect::<Vec<_>>();
    assert!(
        results.len() >= 2,
        "expected two tool results, got {results:?}"
    );
    let (first_activity, first_detail, first_occurrence) = results[0].clone();
    let (second_activity, second_detail, _) = results[1].clone();
    let duplicate = occurrence(
        first_occurrence.line,
        &first_occurrence.role,
        first_occurrence.content_id.as_deref(),
        first_occurrence.reference.as_deref(),
    );
    std::sync::Arc::make_mut(&mut session.activities[second_activity]).details[second_detail] =
        duplicate.clone();
    std::sync::Arc::make_mut(&mut session.activities[first_activity]).details[first_detail] =
        duplicate.clone();
    assert_consumption_matches_reference(&session);

    let projection = build(&session);
    for execution_index in [first_activity, second_activity] {
        let entries = projection
            .result_consumptions
            .get(&execution_index)
            .unwrap_or_else(|| panic!("missing result consumption for {execution_index}"));
        assert!(entries.iter().any(|entry| {
            entry.attribution == ConsumptionAttribution::Ambiguous
                && entry.consumer_round_index.is_none()
        }));
    }
    let last_round = projection.rounds.last().unwrap();
    assert!(last_round.consumed_inputs.iter().any(|entry| {
        entry.attribution == ConsumptionAttribution::Recorded
            && entry.origin_execution_activity_index.is_none()
    }));
}

#[test]
fn exhaustive_reference_matches_direct_retained_membership_and_result_groups() {
    for (source, expect_second_consumed) in [("codex:test", true), ("gev:test", false)] {
        let first = occurrence(1, "user", Some("same-content"), None);
        let second = occurrence(2, "user", Some("same-content"), None);
        let mut session = Session {
            source: source.to_owned(),
            ..Default::default()
        };
        session.activities.push(
            model_round_activity(
                "round-0",
                1,
                vec![first],
                Vec::new(),
                vec![observation(1, "message")],
            )
            .into(),
        );
        session.activities.push(
            model_round_activity(
                "round-1",
                2,
                vec![second],
                Vec::new(),
                vec![observation(2, "message")],
            )
            .into(),
        );
        let links = vec![round_link(None, false), round_link(None, false)];
        let (consumed, _) = direct_consumption_matches_reference(
            &session,
            &[],
            &[0, 1],
            &[Some(0), Some(1)],
            &links,
        );
        assert_eq!(consumed[0].len(), 1);
        assert_eq!(consumed[1].len(), usize::from(expect_second_consumed));
    }

    // Duplicate result membership keys produce ambiguity for both recorded
    // matching and usage-only inferred grouping.
    let result = occurrence(10, "tool_output", Some("result-content"), None);
    let mut session = Session {
        source: "codex:test".to_owned(),
        ..Default::default()
    };
    session.activities.push(
        model_round_activity(
            "round-0",
            1,
            vec![occurrence(1, "user", Some("request"), None)],
            Vec::new(),
            vec![observation(1, "message")],
        )
        .into(),
    );
    session
        .activities
        .push(tool_activity("tool-0", 10, Some("round-0"), vec![result.clone()]).into());
    session
        .activities
        .push(tool_activity("tool-1", 10, Some("round-0"), vec![result.clone()]).into());
    session.activities.push(
        model_round_activity(
            "round-1",
            11,
            vec![result.clone()],
            Vec::new(),
            vec![observation(11, "message")],
        )
        .into(),
    );
    session.activities.push(
        model_round_activity(
            "round-usage",
            12,
            Vec::new(),
            Vec::new(),
            vec![observation(12, "token_usage_record")],
        )
        .into(),
    );
    let links = vec![
        round_link(None, false),
        round_link(Some(0), false),
        round_link(Some(0), false),
        round_link(None, false),
        round_link(None, false),
    ];
    let round_by_activity = vec![Some(0), None, None, Some(1), Some(2)];
    let (consumed, consumptions) = direct_consumption_matches_reference(
        &session,
        &[1, 2],
        &[0, 3, 4],
        &round_by_activity,
        &links,
    );
    assert_eq!(consumed[1].len(), 1);
    assert_eq!(consumed[1][0].origin_execution_activity_index, None);
    assert_eq!(consumed[1][0].attribution, ConsumptionAttribution::Recorded);
    for execution_index in [1usize, 2usize] {
        let entries = consumptions
            .get(&execution_index)
            .unwrap_or_else(|| panic!("execution {execution_index} ambiguity"));
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].consumer_round_index, None);
        assert_eq!(entries[0].attribution, ConsumptionAttribution::Ambiguous);
    }

    // A unique result in the producer round is inferred for a usage-only round.
    let mut inferred_session = Session {
        source: "codex:test".to_owned(),
        ..Default::default()
    };
    inferred_session.activities.push(
        model_round_activity(
            "round-0",
            1,
            vec![occurrence(1, "user", Some("request"), None)],
            Vec::new(),
            vec![observation(1, "message")],
        )
        .into(),
    );
    inferred_session
        .activities
        .push(tool_activity("tool-0", 10, Some("round-0"), vec![result.clone()]).into());
    inferred_session.activities.push(
        model_round_activity(
            "round-usage",
            11,
            Vec::new(),
            Vec::new(),
            vec![observation(11, "token_usage_record")],
        )
        .into(),
    );
    let links = vec![
        round_link(None, false),
        round_link(Some(0), false),
        round_link(None, false),
    ];
    let (consumed, consumptions) = direct_consumption_matches_reference(
        &inferred_session,
        &[1],
        &[0, 2],
        &[Some(0), None, Some(1)],
        &links,
    );
    assert_eq!(consumed[1].len(), 1);
    assert_eq!(consumed[1][0].attribution, ConsumptionAttribution::Inferred);
    let entries = consumptions.get(&1).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].consumer_round_index, Some(1));
    assert_eq!(entries[0].attribution, ConsumptionAttribution::Inferred);
}

fn write_fixture_fingerprints(out_dir: &Path) {
    std::fs::create_dir_all(out_dir).unwrap();
    let fixtures = [
        ("codex", "tests/fixtures/codex.jsonl"),
        ("greeting-codex", "tests/fixtures/greeting-codex.jsonl"),
        ("gev-direct", "tests/fixtures/gev/direct/events.jsonl"),
        ("gev-need", "tests/fixtures/gev/need/events.jsonl"),
        ("context-window", "tests/fixtures/context-window.jsonl"),
        ("window", "tests/fixtures/window.jsonl"),
    ];
    for (name, path) in fixtures {
        let session = import("codex", Path::new(path))
            .or_else(|_| import("gev", Path::new(path)))
            .unwrap_or_else(|error| panic!("import {path}: {error}"));
        let fingerprint = semantic_fingerprint(&session);
        std::fs::write(out_dir.join(format!("{name}.txt")), fingerprint).unwrap();
    }
}

fn write_private_fingerprints(out_dir: &Path, reference_dir: &Path) {
    std::fs::create_dir_all(out_dir).unwrap();
    let files = [
        ("reference-45-round", "reference-45-round.jsonl"),
        ("session-946aaba0d8bc", "session-946aaba0d8bc.jsonl"),
        ("prefix-25", "prefix-25.jsonl"),
        ("prefix-50", "prefix-50.jsonl"),
        ("prefix-75", "prefix-75.jsonl"),
        ("prefix-100", "prefix-100.jsonl"),
    ];
    for (name, file) in files {
        let path = reference_dir.join(file);
        let session = import("codex", &path).unwrap();
        let fingerprint = semantic_fingerprint(&session);
        std::fs::write(out_dir.join(format!("{name}.txt")), fingerprint).unwrap();
    }

    // Unfinished snapshot: feed complete records without finish().
    let path = reference_dir.join("session-946aaba0d8bc.jsonl");
    let bytes = std::fs::read(&path).unwrap();
    let mut reader = Ingestor::new("codex", &path).unwrap();
    let lines: Vec<&[u8]> = bytes.split_inclusive(|&b| b == b'\n').collect();
    for line in lines.iter().take(642) {
        reader.push(line);
    }
    let fingerprint = semantic_fingerprint(reader.snapshot());
    std::fs::write(out_dir.join("unfinished-50.txt"), fingerprint).unwrap();

    let mut reader = Ingestor::new("codex", &path).unwrap();
    for line in lines.iter().take(962) {
        reader.push(line);
    }
    let fingerprint = semantic_fingerprint(reader.snapshot());
    std::fs::write(out_dir.join("unfinished-75.txt"), fingerprint).unwrap();
}

#[test]
#[ignore = "requires GEVH_Q4_FINGERPRINT_OUT and GEVH_Q4_REFERENCE_DIR to capture semantic fingerprints"]
fn semantic_fingerprint_probe() {
    let out_dir = std::path::PathBuf::from(
        std::env::var_os("GEVH_Q4_FINGERPRINT_OUT").expect("GEVH_Q4_FINGERPRINT_OUT"),
    );
    let reference_dir = std::path::PathBuf::from(
        std::env::var_os("GEVH_Q4_REFERENCE_DIR").expect("GEVH_Q4_REFERENCE_DIR"),
    );
    write_fixture_fingerprints(&out_dir.join("fixtures"));
    write_private_fingerprints(&out_dir.join("private"), &reference_dir);
}
