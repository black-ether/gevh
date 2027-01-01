use super::{narration::Narration, RoundResource, Session};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::io;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Only {
    Narration,
    Tools,
    Failures,
}

#[derive(Default)]
pub struct Slice {
    selection: Vec<Selector>,
    pub only: Option<Only>,
}

struct Selector {
    label: String,
    target: Target,
}

enum Target {
    Rounds {
        turn: usize,
        rounds: Option<(usize, usize)>,
    },
    Block {
        turn: usize,
        round: usize,
        block: usize,
    },
    Latest,
    Answer(Option<usize>),
}

#[derive(Default)]
pub(super) struct Picks {
    blocks: HashMap<(usize, usize), Vec<usize>>,
    answers: Vec<(usize, usize)>,
}

impl Picks {
    pub fn blocks(&self, turn: usize, round: usize) -> &[usize] {
        self.blocks.get(&(turn, round)).map_or(&[], Vec::as_slice)
    }

    pub fn answer(&self, turn: usize, round: usize) -> bool {
        self.answers.contains(&(turn, round))
    }
}

impl Target {
    fn parse(label: &str) -> Option<Self> {
        let positive = |value: &str| {
            if !value.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            value.parse::<usize>().ok().filter(|&number| number > 0)
        };
        match label {
            "latest" => return Some(Self::Latest),
            "answer" => return Some(Self::Answer(None)),
            _ => {}
        }
        let input = label.strip_prefix('t')?;
        if let Some(turn) = input.strip_suffix("-answer") {
            return Some(Self::Answer(Some(positive(turn)?)));
        }
        let (turn, rounds) = if let Some((turn, rounds)) = input.split_once("-r") {
            if let Some((round, block)) = rounds.split_once("-b") {
                return Some(Self::Block {
                    turn: positive(turn)?,
                    round: positive(round)?,
                    block: positive(block)?,
                });
            }
            let (first, last) = match rounds.split_once("..r") {
                Some((first, last)) => (positive(first)?, positive(last)?),
                None => {
                    let round = positive(rounds)?;
                    (round, round)
                }
            };
            if first > last {
                return None;
            }
            (turn, Some((first, last)))
        } else {
            (input, None)
        };
        Some(Self::Rounds {
            turn: positive(turn)?,
            rounds,
        })
    }
}

fn unknown(label: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("unknown transcript address '{label}'"),
    )
}

impl Slice {
    pub fn parse(select: Option<&str>, only: Option<Only>) -> io::Result<Self> {
        let mut selection = Vec::new();
        if let Some(list) = select {
            for label in list.split(',').map(str::trim) {
                let target = Target::parse(label).ok_or_else(|| unknown(label))?;
                selection.push(Selector {
                    label: label.into(),
                    target,
                });
            }
        }
        Ok(Self { selection, only })
    }

    pub fn is_active(&self) -> bool {
        !self.selection.is_empty() || self.only.is_some()
    }

    pub(super) fn selects_narration(&self) -> bool {
        self.selection
            .iter()
            .any(|entry| !matches!(entry.target, Target::Rounds { .. }))
    }

    pub(super) fn resolve(
        &self,
        turns: &BTreeMap<usize, Vec<RoundResource<'_>>>,
        turn_count: usize,
        narration: &Narration,
    ) -> io::Result<Picks> {
        let mut picks = Picks::default();
        for entry in &self.selection {
            match entry.target {
                Target::Rounds { turn, rounds } => {
                    let count = turns.get(&turn).map_or(0, Vec::len);
                    if (turn > turn_count && count == 0)
                        || rounds.is_some_and(|(_, last)| last > count)
                    {
                        return Err(unknown(&entry.label));
                    }
                }
                Target::Block { turn, round, block } => {
                    if narration
                        .rounds
                        .get(&(turn, round))
                        .is_none_or(|data| block > data.blocks.len())
                    {
                        return Err(unknown(&entry.label));
                    }
                    picks.blocks.entry((turn, round)).or_default().push(block);
                }
                Target::Latest => {
                    if let Some((round, block)) = narration.latest() {
                        picks.blocks.entry(round).or_default().push(block);
                    }
                }
                Target::Answer(turn) => {
                    if turn.is_some_and(|turn| turn > turn_count) {
                        return Err(unknown(&entry.label));
                    }
                    if let Some(address) = narration.answer(turn) {
                        picks.answers.push(address);
                    }
                }
            }
        }
        Ok(picks)
    }

    pub(super) fn includes(&self, turn: usize, round: usize) -> bool {
        self.selection.is_empty()
            || self.selection.iter().any(|entry| {
                matches!(entry.target, Target::Rounds { turn: selected, rounds } if
                    selected == turn && rounds.is_none_or(|(first, last)| (first..=last).contains(&round)))
            })
    }

    pub(super) fn narration(&self) -> bool {
        self.only != Some(Only::Tools)
    }

    pub(super) fn tools(&self) -> bool {
        self.only != Some(Only::Narration)
    }

    pub(super) fn unassociated(&self) -> bool {
        self.selection.is_empty() && self.only != Some(Only::Failures)
    }

    pub(super) fn whole_round(&self) -> bool {
        matches!(self.only, None | Some(Only::Failures))
    }

    pub(super) fn manifest(&self) -> Value {
        let addresses: Vec<_> = self
            .selection
            .iter()
            .map(|entry| entry.label.as_str())
            .collect();
        serde_json::json!({"select": addresses, "only": self.only})
    }
}

fn has_error_value(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::String(text) => !text.trim().is_empty(),
        _ => true,
    }
}

fn failed_status(source: &Value) -> bool {
    ["status", "outcome"].iter().any(|key| {
        matches!(
            source[*key].as_str(),
            Some("failed" | "error" | "errored" | "timeout" | "timed_out")
        )
    })
}

pub(super) fn is_error(row: &Value) -> bool {
    let kind = row["kind"].as_str().unwrap_or_default();
    kind == "error"
        || kind.ends_with("_error")
        || kind == "execution_attempt"
        || has_error_value(&row["error"])
        || failed_status(row)
        || row["exit_code"].as_i64().is_some_and(|code| code != 0)
}

fn is_codex_error(row: &Value) -> bool {
    let row_type = row["type"].as_str().unwrap_or_default();
    let payload = &row["payload"];
    let kind = payload["type"].as_str().unwrap_or_default();
    let item = &payload["item"];
    row_type == "error"
        || kind == "error"
        || kind.ends_with("_error")
        || payload["kind"]
            .as_str()
            .is_some_and(|kind| kind == "error" || kind.ends_with("_error"))
        || has_error_value(&row["error"])
        || has_error_value(&payload["error"])
        || row["exit_code"].as_i64().is_some_and(|code| code != 0)
        || (row_type == "event_msg"
            && (failed_status(payload)
                || payload["exit_code"].as_i64().is_some_and(|code| code != 0)
                || kind == "item_completed"
                    && (failed_status(item)
                        || item["exit_code"].as_i64().is_some_and(|code| code != 0))))
}

type Address = (usize, usize);

pub(super) struct RecordedError<'a> {
    pub line: usize,
    pub row: &'a Value,
}

impl RecordedError<'_> {
    pub fn message(&self) -> &Value {
        for source in [self.row, &self.row["payload"], &self.row["payload"]["item"]] {
            if let Some(value) = ["error", "message", "reason", "error_kind"]
                .iter()
                .find_map(|key| source.get(key).filter(|value| !value.is_null()))
            {
                return value;
            }
        }
        &Value::Null
    }

    pub fn write(&self, body: &mut String) {
        let kind = self.row["kind"]
            .as_str()
            .or_else(|| self.row["payload"]["type"].as_str())
            .or_else(|| self.row["payload"]["item"]["type"].as_str())
            .or_else(|| self.row["type"].as_str())
            .unwrap_or("error");
        write!(body, "**Error:** {}", super::inline_code(kind)).unwrap();
        let code = self.row["exit_code"]
            .as_i64()
            .or_else(|| self.row["payload"]["exit_code"].as_i64())
            .or_else(|| self.row["payload"]["item"]["exit_code"].as_i64());
        if let Some(code) = code {
            write!(body, " · exit {code}").unwrap();
        }
        let message = self.message();
        if !message.is_null() {
            writeln!(
                body,
                " · {}",
                message
                    .as_str()
                    .map_or_else(|| message.to_string(), str::to_owned)
            )
            .unwrap();
        } else {
            body.push('\n');
        }
        body.push('\n');
    }
}

#[derive(Default)]
pub(super) struct Errors<'a> {
    rounds: HashMap<Address, Vec<RecordedError<'a>>>,
    pub unassociated: Vec<RecordedError<'a>>,
}

impl<'a> Errors<'a> {
    pub fn read(session: &'a Session, turns: &BTreeMap<usize, Vec<RoundResource<'a>>>) -> Self {
        let codex = session.source.starts_with("codex:");
        let rows: Vec<_> = session
            .raw_records
            .iter()
            .filter(|(_, row)| {
                let error = if codex {
                    is_error(row) || is_codex_error(row)
                } else {
                    is_error(row)
                };
                error
                    && !crate::session::id(&row["session_id"])
                        .as_deref()
                        .zip(session.native_id())
                        .is_some_and(|(row, session)| row != session)
            })
            .collect();
        if rows.is_empty() {
            return Self::default();
        }
        let mut owned_lines = HashMap::new();
        let mut requests = HashMap::new();
        let mut turn_rounds = HashMap::<&str, Vec<_>>::new();
        let mut spans = Vec::new();
        for (&turn, rounds) in turns {
            for (index, &round) in rounds.iter().enumerate() {
                let address = (turn, index + 1);
                let model = round.model();
                let first = model.records().first().map(|record| record.line);
                let mut last = model.records().last().map(|record| record.line);
                if let Some(id) = round.turn() {
                    if let Some(first) = first {
                        turn_rounds.entry(id).or_default().push((first, address));
                    }
                }
                for record in model.records() {
                    owned_lines.insert(record.line, address);
                    if let Some(request) =
                        record.native.get("request_id").and_then(crate::session::id)
                    {
                        requests.insert((round.turn(), request), address);
                    }
                }
                for activity in round.owned_activities() {
                    for record in activity.records() {
                        owned_lines.insert(record.line, address);
                        last = last.max(Some(record.line));
                    }
                }
                if let Some((first, last)) = first.zip(last) {
                    spans.push((first..=last, address));
                }
            }
        }
        let mut errors = Self::default();
        for (&line, row) in rows {
            let nested = |key: &str| {
                [
                    row,
                    &row["payload"],
                    &row["metadata"],
                    &row["payload"]["item"],
                    &row["payload"]["turn_attribution"],
                ]
                .into_iter()
                .find_map(|source| crate::session::id(source.get(key)?))
            };
            let turn = crate::session::id(&row["origin_turn"])
                .or_else(|| crate::session::id(&row["turn_id"]))
                .or_else(|| nested("turn_id"));
            let request = crate::session::id(&row["origin_request"])
                .or_else(|| crate::session::id(&row["request_id"]))
                .or_else(|| nested("request_id"));
            let address = owned_lines.get(&line).copied().or_else(|| {
                if let Some(request) = request {
                    return requests.get(&(turn.as_deref(), request)).copied();
                }
                if let Some(turn) = turn {
                    return turn_rounds
                        .get(turn.as_str())?
                        .iter()
                        .rfind(|(first, _)| *first <= line)
                        .map(|(_, address)| *address);
                }
                // An ID-less error belongs to a round only when it is inside
                // exactly one recorded interval.
                let mut matches = spans.iter().filter(|(span, _)| span.contains(&line));
                let (_, address) = matches.next()?;
                matches.next().is_none().then_some(*address)
            });
            let error = RecordedError { line, row };
            if let Some(address) = address {
                errors.rounds.entry(address).or_default().push(error);
            } else {
                errors.unassociated.push(error);
            }
        }
        errors
    }

    pub fn get(&self, turn: usize, round: usize) -> &[RecordedError<'a>] {
        self.rounds.get(&(turn, round)).map_or(&[], Vec::as_slice)
    }
}
