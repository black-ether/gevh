use super::{
    codex, is_codex_session, line_source_ids, request_records, Payloads, RoundResource, Session,
};
use crate::session::{id, narration::Segment, semantic::Role};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

pub(super) type RoundAddress = (usize, usize);

#[derive(Default)]
pub(super) struct Narration {
    pub rounds: BTreeMap<RoundAddress, RoundNarration>,
}

#[derive(Default)]
pub(super) struct RoundNarration {
    pub blocks: Vec<Block>,
    pub answers: Vec<Block>,
}

pub(super) struct Block {
    pub segments: Vec<Segment>,
    chronology: &'static str,
    pub complete: bool,
    capture_partial: Option<bool>,
    capture_malformed: Option<bool>,
    boundary: Option<Boundary>,
    pub lines: Vec<usize>,
}

#[derive(Clone, Serialize)]
struct Boundary {
    kind: &'static str,
    frame: Option<u64>,
    request_id: Option<Value>,
    slot_count: Option<u64>,
    status: Option<String>,
}

impl Block {
    pub fn has_boundary(&self) -> bool {
        self.boundary.is_some()
    }

    fn new(chronology: &'static str) -> Self {
        Self {
            segments: Vec::new(),
            chronology,
            complete: false,
            capture_partial: None,
            capture_malformed: None,
            boundary: None,
            lines: Vec::new(),
        }
    }

    fn push(&mut self, segment: Segment, line: usize) {
        self.segments.push(segment);
        if self.lines.last() != Some(&line) {
            self.lines.push(line);
        }
    }

    pub fn index(&self, session: &Session, address: &str, round: &str, answer: bool) -> Value {
        let mut row = json!({
            "type": if answer { "answer" } else { "narration_block" },
            "address": address,
            "round": round,
            "source_ids": line_source_ids(session, self.lines.iter().copied()),
            "chronology": self.chronology,
            "complete": self.complete,
        });
        if let Some(boundary) = &self.boundary {
            row["boundary"] = json!(boundary);
        }
        if let Some(partial) = self.capture_partial {
            row["capture_partial"] = json!(partial);
        }
        if let Some(malformed) = self.capture_malformed {
            row["capture_malformed"] = json!(malformed);
        }
        row
    }

    pub fn ndjson(&self, session: &Session, address: &str, round: &str, answer: bool) -> Value {
        let mut row = self.index(session, address, round, answer);
        row["segments"] = json!(self.segments);
        if answer {
            let text: String = self
                .segments
                .iter()
                .filter_map(|segment| segment.text.as_deref())
                .collect();
            row["text"] = json!(text);
        }
        row
    }

    pub fn markdown(&self, out: &mut String, address: &str, answer: bool) {
        let title = if answer { "Final answer" } else { "Narration" };
        writeln!(out, "### {title} · {address}\n").unwrap();
        if !answer {
            match self.chronology {
                "frames" => out
                    .push_str("Recorded frame order. Ordering within a frame is unspecified.\n\n"),
                "unverified" => out.push_str("Chronology unverified.\n\n"),
                _ => {}
            }
        }
        if !self.complete {
            let note = if self.capture_malformed == Some(true) {
                "Malformed narration capture."
            } else if self.capture_partial == Some(true) {
                "Partial narration capture."
            } else {
                "No closing boundary recorded."
            };
            writeln!(out, "{note}\n").unwrap();
        }
        let mut segments = self.segments.iter().peekable();
        while let Some(segment) = segments.next() {
            if let Some(text) = &segment.text {
                if !answer {
                    writeln!(out, "**{}**\n", segment.label()).unwrap();
                }
                out.push_str(text);
                if self.chronology == "frames" {
                    while segments
                        .peek()
                        .is_some_and(|next| next.role == segment.role && next.text.is_some())
                    {
                        out.push_str(segments.next().unwrap().text.as_deref().unwrap());
                    }
                }
                out.push_str("\n\n");
            } else {
                writeln!(out, "{}.\n", segment.unavailable()).unwrap();
            }
        }
        if let Some(boundary) = &self.boundary {
            let label = if boundary.kind == "native_tool_batch" {
                "Native tool batch"
            } else {
                "Tool calls"
            };
            write!(out, "**{label}**").unwrap();
            if let Some(request) = &boundary.request_id {
                write!(
                    out,
                    " · Request {}",
                    request.as_str().unwrap_or(&request.to_string())
                )
                .unwrap();
            }
            if let Some(slots) = boundary.slot_count {
                write!(out, " · {slots} calls").unwrap();
            }
            out.push_str("\n\n");
        }
    }
}

impl Narration {
    pub fn read(
        session: &Session,
        turns: &BTreeMap<usize, Vec<RoundResource<'_>>>,
        payloads: &Payloads,
        include_legacy: bool,
    ) -> Self {
        let is_codex = is_codex_session(session);
        if !include_legacy
            && turns
                .values()
                .flatten()
                .all(|round| round.round().narration.is_none())
        {
            return Self::default();
        }
        let mut batches = HashMap::new();
        if !is_codex {
            for (&line, row) in &session.raw_records {
                if row["kind"] == "native_batch"
                    && id(&row["session_id"])
                        .as_deref()
                        .zip(session.native_id())
                        .is_none_or(|(row, session)| row == session)
                {
                    if let Some(key) = id(&row["turn_id"]).zip(id(&row["request_id"])) {
                        batches.insert(key, (line, row.as_ref()));
                    }
                }
            }
        }
        let mut narration = Self::default();
        for (&turn, rounds) in turns {
            for (index, &round) in rounds.iter().enumerate() {
                let address = (turn, index + 1);
                let projected = if is_codex {
                    codex_round(session, round)
                } else if include_legacy || round.round().narration.is_some() {
                    let end = request_records(round, "request_end").last();
                    let request = end.and_then(|end| end.native.get("request_id"));
                    let batch = round
                        .turn()
                        .map(str::to_owned)
                        .zip(request.and_then(id))
                        .and_then(|key| batches.get(&key).copied());
                    let response = end.and_then(|end| payloads.responses.get(&end.line));
                    gev_round(round, end, request, batch, response)
                } else {
                    continue;
                };
                narration.rounds.insert(address, projected);
            }
        }
        narration
    }

    pub fn latest(&self) -> Option<(RoundAddress, usize)> {
        self.rounds
            .iter()
            .flat_map(|(&round, data)| {
                data.blocks
                    .iter()
                    .enumerate()
                    .filter(|(_, block)| block.complete && !block.segments.is_empty())
                    .map(move |(index, block)| ((round, index + 1), block.lines.first().copied()))
            })
            .max_by_key(|&(address, line)| (line, address))
            .map(|(address, _)| address)
    }

    pub fn answer(&self, turn: Option<usize>) -> Option<RoundAddress> {
        self.rounds
            .iter()
            .filter(|&(&(number, _), _)| turn.is_none_or(|turn| turn == number))
            .flat_map(|(&round, data)| data.answers.iter().map(move |answer| (round, answer)))
            .max_by_key(|&(round, answer)| (round.0, answer.lines.last().copied(), round.1))
            .map(|(address, _)| address)
    }
}

fn gev_round(
    round: RoundResource<'_>,
    end: Option<&crate::session::Observation>,
    request: Option<&Value>,
    batch: Option<(usize, &Value)>,
    response: Option<&Value>,
) -> RoundNarration {
    let mut result = RoundNarration::default();
    let answer_end = round.gev_answer_end();
    let is_answer = answer_end.is_some();
    let capture = round.round().narration.as_ref();
    let chronology = if capture.is_some_and(|capture| !capture.malformed) {
        "frames"
    } else {
        "unverified"
    };
    let mut block = Block::new(chronology);
    let mut answer = Block::new(chronology);
    if let Some(capture) = capture {
        block.capture_partial = Some(capture.partial);
        block.capture_malformed = Some(capture.malformed);
        answer.capture_partial = block.capture_partial;
        answer.capture_malformed = block.capture_malformed;
    } else if end.is_some_and(|end| end.native.get("partial") == Some(&Value::Bool(true))) {
        block.capture_partial = Some(true);
        answer.capture_partial = Some(true);
    }
    let capture_complete = end
        .is_some_and(|end| end.native.get("partial") != Some(&Value::Bool(true)))
        && capture.is_none_or(|capture| !capture.partial && !capture.malformed);
    let boundary = |frame| Boundary {
        kind: "native_tool_batch",
        frame,
        request_id: request.cloned(),
        slot_count: batch
            .and_then(|(_, row)| row["slot_count"].as_u64())
            .or_else(|| Some(response?["native"]["tool_calls"].as_array()?.len() as u64))
            .or_else(|| {
                end.and_then(|end| Some(end.native.get("tool_calls")?.as_array()?.len() as u64))
            }),
        status: batch
            .and_then(|(_, row)| row["status"].as_str())
            .map(str::to_owned),
    };
    if let Some(capture) = capture {
        // Keep records at one frame together, including a batch marker tied
        // with text. A tied marker cannot place that text after the batch.
        for frame in capture
            .segments
            .chunk_by(|left, right| left.frame == right.frame)
        {
            for segment in frame.iter().filter(|segment| segment.role != "tool_batch") {
                if is_answer && segment.role == "assistant" {
                    answer.push(segment.clone(), capture.line);
                } else {
                    block.push(segment.clone(), capture.line);
                }
            }
            if frame.iter().any(|segment| segment.role == "tool_batch") {
                close_block(
                    &mut result,
                    &mut block,
                    boundary(frame[0].frame),
                    capture.line,
                    capture_complete,
                );
            }
        }
    } else {
        if round.reasoning().next().is_none() {
            if let Some((text, end)) = response
                .and_then(|body| body["reasoning"].as_str())
                .zip(end)
                .filter(|(text, _)| !text.is_empty())
            {
                block.push(
                    Segment {
                        frame: None,
                        role: "thinking".into(),
                        text: Some(text.into()),
                        fidelity: None,
                    },
                    end.line,
                );
            }
        }
        for occurrence in round.outputs() {
            let role = match Session::role(occurrence.occurrence()) {
                Role::Assistant | Role::Commentary | Role::FinalAnswer => "assistant",
                _ if occurrence.role() == "reasoning" => "thinking",
                _ => continue,
            };
            if is_answer && role == "assistant" {
                add_occurrence(&mut answer, occurrence, role);
            } else {
                add_occurrence(&mut block, occurrence, role);
            }
        }
    }
    if let Some((line, _)) = batch {
        if result.blocks.is_empty() {
            close_block(
                &mut result,
                &mut block,
                boundary(None),
                line,
                capture_complete,
            );
        } else if let Some(closed) = result.blocks.last_mut() {
            closed.lines.push(line);
        }
    }
    if !block.segments.is_empty()
        || capture.is_some_and(|capture| {
            result.blocks.is_empty() && (capture.partial || capture.malformed)
        })
    {
        result.blocks.push(block);
    }
    if !answer.segments.is_empty() {
        answer.complete = capture_complete;
        answer.lines.extend(answer_end.map(|record| record.line));
        result.answers.push(answer);
    }
    result
}

fn close_block(
    result: &mut RoundNarration,
    block: &mut Block,
    boundary: Boundary,
    line: usize,
    complete: bool,
) {
    let mut next = Block::new(block.chronology);
    next.capture_partial = block.capture_partial;
    next.capture_malformed = block.capture_malformed;
    let mut closed = std::mem::replace(block, next);
    closed.complete = complete;
    closed.boundary = Some(boundary);
    if closed.lines.last() != Some(&line) {
        closed.lines.push(line);
    }
    result.blocks.push(closed);
}

fn codex_round(session: &Session, round: RoundResource<'_>) -> RoundNarration {
    let mut result = RoundNarration::default();
    let mut outputs: Vec<_> = round.outputs().collect();
    outputs.sort_by_key(|occurrence| occurrence.line());
    let mut calls: Vec<_> = round
        .executions()
        .filter_map(|call| {
            call.details()
                .iter()
                .filter(|detail| detail.role.ends_with("_call"))
                .map(|detail| detail.line)
                .min()
        })
        .collect();
    calls.extend(
        outputs
            .iter()
            .filter(|output| output.role().ends_with("_call"))
            .map(|output| output.line()),
    );
    calls.sort_unstable();
    calls.dedup();
    let mut calls = calls.into_iter().peekable();
    let mut block = Block::new("records");
    for output in outputs
        .into_iter()
        .filter(|output| matches!(output.role(), "reasoning" | "assistant"))
    {
        close_codex_calls(&mut calls, output.line(), &mut result, &mut block);
        if Session::role(output.occurrence()) == Role::FinalAnswer {
            let mut answer = Block::new("records");
            add_occurrence(&mut answer, output, "assistant");
            answer.complete = true;
            result.answers.push(answer);
        } else if output.role() == "reasoning" {
            let text = output.content().and_then(codex::text_content);
            let fidelity = text.is_none().then(|| {
                if session.raw_record_value(output.line()).is_some_and(|row| {
                    [
                        &row["payload"]["encrypted_content"],
                        &row["encrypted_content"],
                    ]
                    .iter()
                    .any(|value| value.as_str().is_some_and(|text| !text.is_empty()))
                }) {
                    "encrypted"
                } else {
                    "missing"
                }
                .to_owned()
            });
            block.push(
                Segment {
                    frame: None,
                    role: "thinking".into(),
                    text,
                    fidelity,
                },
                output.line(),
            );
        } else {
            let role = if Session::role(output.occurrence()) == Role::Commentary {
                "commentary"
            } else {
                "assistant"
            };
            add_occurrence(&mut block, output, role);
        }
    }
    close_codex_calls(&mut calls, usize::MAX, &mut result, &mut block);
    if !block.segments.is_empty() {
        result.blocks.push(block);
    }
    result
}

fn close_codex_calls(
    calls: &mut std::iter::Peekable<impl Iterator<Item = usize>>,
    before: usize,
    result: &mut RoundNarration,
    block: &mut Block,
) {
    let mut lines = Vec::new();
    while calls.peek().is_some_and(|&line| line < before) {
        lines.push(calls.next().unwrap());
    }
    if let Some((&first, rest)) = lines.split_first() {
        let boundary = Boundary {
            kind: "tool_calls",
            frame: None,
            request_id: None,
            slot_count: Some(lines.len() as u64),
            status: None,
        };
        close_block(result, block, boundary, first, true);
        result.blocks.last_mut().unwrap().lines.extend(rest);
    }
}

fn add_occurrence(
    block: &mut Block,
    occurrence: crate::session::ContextOccurrence<'_>,
    role: &str,
) {
    let text = occurrence.content().and_then(codex::text_content);
    let fidelity = text.is_none().then(|| "missing".into());
    block.push(
        Segment {
            frame: None,
            role: role.into(),
            text,
            fidelity,
        },
        occurrence.line(),
    );
}
