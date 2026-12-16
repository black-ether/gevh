use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(super) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
pub enum Evidence {
    Recorded,

    HashVerified,
    Inferred,
    Unavailable,
}

#[derive(Serialize, Clone, Debug)]
pub struct Occurrence {
    pub line: usize,
    pub role: String,
    pub content_id: Option<String>,
    pub evidence: Evidence,
    pub phase: Option<String>,
    pub status: Option<String>,
    pub reference: Option<String>,
}

#[derive(Clone, Serialize, Default)]
pub struct Round {
    pub response_id: Option<String>,
    pub inputs: Vec<Occurrence>,
    pub outputs: Vec<Occurrence>,
    pub gaps: Vec<String>,
    pub usage: Option<Value>,
    pub sampled_through: Option<u64>,
    pub window: Option<String>,
}

#[derive(Clone, Serialize, PartialEq, Debug)]
pub enum Kind {
    Instruction,
    User,
    Assistant,
    Model,
    Tool,
    Retrieval,
    Command,
    FileChange,
    Compaction,
    Child,
}

#[derive(Clone, Serialize)]
pub enum Link {
    Parent { parent: String, evidence: Evidence },
    RequestedBy(String),
    UnresolvedThread(String),
    ReplacesWindow(String),
}

#[derive(Clone, Serialize)]
pub struct Observation {
    pub line: usize,
    pub ordinal: Option<u64>,
    pub event: String,
    pub observed_at: Option<String>,
    pub duration_ms: Option<u64>,
    pub native: BTreeMap<String, Value>,
}

#[derive(Clone, Serialize)]
pub struct Activity {
    pub id: String,
    pub turn: Option<String>,
    pub kind: Kind,
    pub records: Vec<Observation>,
    // Supplemental timing must not reorder Live or alter the Context projection.
    #[serde(skip)]
    pub(super) message_completion: Option<Box<Observation>>,
    pub links: Vec<Link>,
    pub details: Vec<Occurrence>,
    pub gaps: Vec<String>,
    pub round: Option<Round>,
}

impl Activity {
    pub(crate) fn first_observation(&self) -> Option<usize> {
        self.records
            .first()
            .into_iter()
            .chain(self.message_completion.as_deref())
            .map(|o| o.line)
            .min()
    }
}

/// Authoritative conversation title reported by a recording adapter.
///
/// The three states are distinct on purpose: a legacy recording that never
/// wrote title metadata is [`SessionTitle::Unavailable`], a recording that
/// explicitly cleared its title is [`SessionTitle::Cleared`], and a current
/// title is [`SessionTitle::Established`]. Presentation may show the same
/// neutral fallback for the first two, but neither is fabricated metadata.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub enum SessionTitle {
    #[default]
    Unavailable,
    Cleared,
    Established(String),
}

impl SessionTitle {
    /// The current title text, when one is established.
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Established(title) => Some(title),
            Self::Unavailable | Self::Cleared => None,
        }
    }

    /// Whether the recording carried title metadata at all.
    pub fn is_available(&self) -> bool {
        !matches!(self, Self::Unavailable)
    }
}

/// Shared session metadata reduced from recording events.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SessionMetadata {
    pub title: SessionTitle,
}

/// Deterministic native session ID abbreviation: the first eight Unicode
/// scalar values, followed by `…` when the ID is longer. A pure view of the
/// complete ID retained in [`Session::session_id`].
pub fn short_session_id(id: &str) -> String {
    let mut chars = id.chars();
    let prefix: String = chars.by_ref().take(8).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

#[derive(Clone, Default, Serialize)]
pub struct Session {
    pub source: String,
    pub session_id: Option<String>,
    pub thread_id: Option<String>,
    pub metadata: SessionMetadata,
    pub records: Vec<Observation>,
    pub turns: BTreeMap<String, Vec<Observation>>,
    pub diagnostics: Vec<(usize, String)>,
    pub activities: Vec<Activity>,
    #[serde(skip)]
    pub content: BTreeMap<String, Value>,
    #[serde(skip)]
    pub raw_records: BTreeMap<usize, Value>,
}

impl Session {
    // All keys are local to the enclosing source, session and optional thread.
    pub(super) fn item(&mut self, line: usize, role: &str, value: Value) -> Occurrence {
        let mut item = Occurrence {
            line,
            role: role.into(),
            content_id: None,
            evidence: Evidence::Unavailable,
            phase: None,
            status: None,
            reference: None,
        };
        if !value.is_null() {
            let id = digest(&serde_json::to_vec(&value).unwrap());
            self.content.entry(id.clone()).or_insert(value);
            item.content_id = Some(id);
            item.evidence = Evidence::Recorded;
        }
        item
    }
    pub(super) fn activity_id(&self, kind: &Kind, turn: &Option<String>, key: &str) -> String {
        let tuple = serde_json::json!([
            self.source,
            self.session_id,
            self.thread_id,
            turn,
            kind,
            key
        ]);
        digest(&serde_json::to_vec(&tuple).unwrap())
    }

    pub(super) fn activity(
        &mut self,
        kind: Kind,
        turn: Option<String>,
        key: String,
        record: Observation,
    ) -> &mut Activity {
        let id = self.activity_id(&kind, &turn, &key);
        let index = self
            .activities
            .iter()
            .position(|a| a.id == id)
            .unwrap_or_else(|| {
                let round = (kind == Kind::Model).then(Round::default);
                self.activities.push(Activity {
                    id,
                    turn,
                    kind,
                    records: vec![],
                    message_completion: None,
                    links: vec![],
                    details: vec![],
                    gaps: vec![],
                    round,
                });
                self.activities.len() - 1
            });
        let a = &mut self.activities[index];
        a.records.push(record);
        a
    }
    pub fn resolve(&self, id: &str) -> Option<&Activity> {
        self.activities.iter().find(|a| a.id == id)
    }
    pub fn execution(&self) -> impl Iterator<Item = &Activity> {
        self.activities.iter()
    }
    pub fn context(&self, n: usize) -> Option<&Round> {
        self.execution()
            .filter_map(|a| a.round.as_ref())
            .nth(n.checked_sub(1)?)
    }
    fn expand(&self, items: &[Occurrence]) -> Value {
        Value::Array(
            items
                .iter()
                .map(|o| {
                    let content = o.content_id.as_ref().and_then(|id| self.content.get(id));
                    serde_json::json!({"occurrence":o,"content":content})
                })
                .collect(),
        )
    }

    pub fn projection(&self, selected: Option<usize>) -> Option<Value> {
        use serde_json::json;
        let mut view = json!({
            "source":self.source, "session":self.session_id, "thread":self.thread_id,
            "diagnostics":self.diagnostics, "activities":self.activities.len(),
            "rounds":self.execution().filter(|a|a.round.is_some()).count()
        });
        if let Some(n) = selected {
            let r = self.context(n)?;
            let a = self.execution().filter(|a| a.round.is_some()).nth(n - 1)?;
            view["context"] = json!({
                "round":n, "id":a.id, "turn":a.turn, "records":a.records,
                "response_id":r.response_id, "window":r.window, "sampled_through":r.sampled_through, "usage":r.usage, "gaps":r.gaps,
                "inputs":self.expand(&r.inputs), "outputs":self.expand(&r.outputs)
            });
        } else {
            view["records"] = json!(self.records);
            view["turns"] = json!(self.turns);
            let mut n = 0;
            let mut rows = vec![];
            for a in self.execution() {
                let mut row = json!({
                    "id":a.id, "turn":a.turn, "kind":a.kind, "records":a.records,
                    "links":a.links, "gaps":a.gaps, "details":self.expand(&a.details)
                });
                if let Some(r) = &a.round {
                    n += 1;
                    row["round"] = json!(n);
                    row["response_id"] = json!(r.response_id);
                    row["usage"] = json!(r.usage);
                    row["coverage_gaps"] = json!(r.gaps);
                    row["outputs"] = self.expand(&r.outputs);
                }
                rows.push(row);
            }
            view["execution"] = Value::Array(rows);
        }
        Some(view)
    }
}
