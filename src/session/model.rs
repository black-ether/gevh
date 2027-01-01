use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::fmt;
use std::ops::Deref;
use std::sync::{Arc, OnceLock};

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

/// Attribution of a consumption relationship between recorded evidence and a
/// model inference. `Recorded` follows an input occurrence already present in
/// the round's recorded/sampled input list; `Inferred` is derived from
/// recorded execution ownership and accounting boundaries; `Ambiguous` marks
/// evidence that cannot be assigned to one inference without guessing.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsumptionAttribution {
    Recorded,
    Inferred,
    Ambiguous,
}

impl ConsumptionAttribution {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Recorded => "Recorded",
            Self::Inferred => "Inferred",
            Self::Ambiguous => "Ambiguous",
        }
    }
}

impl Evidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Recorded => "Recorded",
            Self::HashVerified => "HashVerified",
            Self::Inferred => "Inferred",
            Self::Unavailable => "Unavailable",
        }
    }
}

/// Shared immutable text for occurrence descriptor fields.
///
/// Cloning shares the existing allocation; no global interning or registry is
/// involved. Equality, ordering, hashing, formatting and JSON serialization
/// match the underlying `str`/`String` values exactly.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SharedStr(Arc<str>);

impl SharedStr {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[cfg(test)]
    pub(crate) fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Default for SharedStr {
    fn default() -> Self {
        Self(Arc::from(""))
    }
}

impl Deref for SharedStr {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for SharedStr {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Borrow<str> for SharedStr {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl From<&str> for SharedStr {
    fn from(value: &str) -> Self {
        Self(Arc::from(value))
    }
}

impl From<String> for SharedStr {
    fn from(value: String) -> Self {
        Self(Arc::from(value))
    }
}

impl From<Arc<str>> for SharedStr {
    fn from(value: Arc<str>) -> Self {
        Self(value)
    }
}

impl fmt::Debug for SharedStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl fmt::Display for SharedStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for SharedStr {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl PartialEq<str> for SharedStr {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for SharedStr {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<String> for SharedStr {
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other.as_str()
    }
}

impl PartialEq<SharedStr> for str {
    fn eq(&self, other: &SharedStr) -> bool {
        self == other.as_str()
    }
}

impl PartialEq<SharedStr> for &str {
    fn eq(&self, other: &SharedStr) -> bool {
        *self == other.as_str()
    }
}

impl PartialEq<SharedStr> for String {
    fn eq(&self, other: &SharedStr) -> bool {
        self.as_str() == other.as_str()
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct Occurrence {
    pub line: usize,
    pub role: SharedStr,
    pub content_id: Option<SharedStr>,
    pub evidence: Evidence,
    pub phase: Option<SharedStr>,
    pub status: Option<SharedStr>,
    pub reference: Option<SharedStr>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) narration: Option<super::narration::Capture>,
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

    /// Resolve an explicit recorded title over an optional recorded user-text
    /// fallback. Empty recorded title metadata does not override the fallback.
    pub fn resolved(&self, fallback: Option<&str>) -> Self {
        match self {
            Self::Established(title) if !title.trim().is_empty() => self.clone(),
            _ => match fallback.filter(|text| !text.trim().is_empty()) {
                Some(text) => Self::Established(text.to_owned()),
                None => self.clone(),
            },
        }
    }

    /// Single-line presentation text, when a non-empty title is available.
    /// The recorded title itself is never modified.
    pub fn normalized_text(&self) -> Option<String> {
        let normalized = single_line_title(self.text()?);
        (!normalized.is_empty()).then_some(normalized)
    }
}

/// Normalize recorded title text for single-line display only: line breaks,
/// tabs and repeated surrounding whitespace collapse to single spaces and the
/// result is trimmed. The original recorded text remains unchanged.
pub fn single_line_title(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() || ch.is_control() {
            pending_space = !out.is_empty();
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out
}

/// Recorded opened-file Git status state reported by the gev adapter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum RepositoryFileState {
    Clean,
    Modified,
    Staged,
    StagedModified,
    Untracked,
    Ignored,
    #[default]
    Unavailable,
}

impl RepositoryFileState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Modified => "modified",
            Self::Staged => "staged",
            Self::StagedModified => "staged_modified",
            Self::Untracked => "untracked",
            Self::Ignored => "ignored",
            Self::Unavailable => "unavailable",
        }
    }

    pub fn from_recording(value: &str) -> Option<Self> {
        Some(match value {
            "clean" => Self::Clean,
            "modified" => Self::Modified,
            "staged" => Self::Staged,
            "staged_modified" => Self::StagedModified,
            "untracked" => Self::Untracked,
            "ignored" => Self::Ignored,
            "unavailable" => Self::Unavailable,
            _ => return None,
        })
    }

    /// Compact display label shared with the gev repository bar.
    pub fn label(self) -> &'static str {
        match self {
            Self::Clean => "Clean",
            Self::Modified => "Modified",
            Self::Staged => "Staged",
            Self::StagedModified => "Staged+Modified",
            Self::Untracked => "Untracked",
            Self::Ignored => "Ignored",
            Self::Unavailable => "Status unavailable",
        }
    }
}

/// The recorded opened-file Git status. Values come only from the recording;
/// gevh never queries Git to reconstruct or refresh them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RepositoryFileStatus {
    pub state: RepositoryFileState,
    pub staged: bool,
    pub unstaged: bool,
    pub index: Option<char>,
    pub worktree: Option<char>,
}

/// Repository facts recorded for a session, with full paths and commit id.
///
/// Harnesses record different subsets: gev records the root, name, HEAD and
/// opened-file status, while Codex records only branch, commit hash and
/// repository URL at session creation. Fields a harness did not record stay
/// `None` or their default; gevh never fills them from the current repository.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Repository {
    pub working_dir: Option<String>,
    pub root: Option<String>,
    pub name: Option<String>,
    pub branch: Option<String>,
    pub detached: bool,
    pub head: Option<String>,
    pub file_status: RepositoryFileStatus,
}

impl Repository {
    /// The first seven characters of the full HEAD commit id, for presentation.
    pub fn short_head(&self) -> Option<String> {
        self.head
            .as_ref()
            .map(|head| head.chars().take(7).collect())
    }

    /// The branch name, or the detached/unknown marker from the producer.
    pub fn branch_label(&self) -> &str {
        match self.branch.as_deref() {
            Some(branch) => branch,
            None if self.detached => "detached",
            None => "unknown",
        }
    }
}

/// Authoritative repository metadata reported by a recording adapter.
///
/// The three states preserve the recording's meaning: a legacy recording that
/// never wrote repository metadata is [`SessionRepository::Unavailable`], an
/// explicit `null` (unavailable metadata or leaving a repository) is
/// [`SessionRepository::Cleared`], and a recorded object is
/// [`SessionRepository::Present`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub enum SessionRepository {
    #[default]
    Unavailable,
    Cleared,
    Present(Repository),
}

impl SessionRepository {
    pub fn repository(&self) -> Option<&Repository> {
        match self {
            Self::Present(repository) => Some(repository),
            Self::Unavailable | Self::Cleared => None,
        }
    }

    /// Whether an available repository object was recorded.
    pub fn is_available(&self) -> bool {
        matches!(self, Self::Present(_))
    }
}

/// Shared session metadata reduced from recording events.
///
/// `working_dir` is the latest working directory recorded by the harness for
/// the session itself. Harnesses that record it only as part of repository
/// metadata leave this `None` and keep their `Repository::working_dir`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SessionMetadata {
    pub title: SessionTitle,
    pub repository: SessionRepository,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<String>,
}

/// Deterministic native session ID abbreviation: the last eight Unicode
/// scalar values prefixed with `…` when the ID is longer than eight. A pure
/// view of the complete ID retained in [`Session::session_id`].
pub fn short_session_id(id: &str) -> String {
    let count = id.chars().count();
    if count <= 8 {
        id.to_string()
    } else {
        let tail: String = id.chars().skip(count - 8).collect();
        format!("…{tail}")
    }
}

#[derive(Default)]
pub(crate) struct ProjectionCell {
    inner: OnceLock<super::projection::SemanticProjection>,
}

impl Clone for ProjectionCell {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl ProjectionCell {
    fn get_or_init(
        &self,
        build: impl FnOnce() -> super::projection::SemanticProjection,
    ) -> &super::projection::SemanticProjection {
        self.inner.get_or_init(build)
    }
}

#[derive(Default, Serialize)]
pub struct Session {
    pub source: String,
    pub session_id: Option<String>,
    pub thread_id: Option<String>,
    pub metadata: SessionMetadata,
    pub records: Vec<Observation>,
    pub turns: BTreeMap<String, Vec<Observation>>,
    pub diagnostics: Vec<(usize, String)>,
    pub activities: Vec<Arc<Activity>>,
    #[serde(skip)]
    pub content: BTreeMap<String, Arc<Value>>,
    #[serde(skip)]
    pub raw_records: BTreeMap<usize, Arc<Value>>,
    #[serde(skip)]
    pub(crate) semantic_projection: ProjectionCell,
    /// First recorded non-empty user question or message, used only as a
    /// fallback display title when no explicit title is established. It never
    /// modifies the recorded content or metadata title state.
    #[serde(skip)]
    pub(crate) title_fallback: Option<String>,
}

impl Clone for Session {
    fn clone(&self) -> Self {
        // A new snapshot revision never inherits a projection built from
        // another revision's relationships.
        Self {
            source: self.source.clone(),
            session_id: self.session_id.clone(),
            thread_id: self.thread_id.clone(),
            metadata: self.metadata.clone(),
            records: self.records.clone(),
            turns: self.turns.clone(),
            diagnostics: self.diagnostics.clone(),
            activities: self.activities.clone(),
            content: self.content.clone(),
            raw_records: self.raw_records.clone(),
            semantic_projection: ProjectionCell::default(),
            title_fallback: self.title_fallback.clone(),
        }
    }
}

impl Session {
    /// Shared semantic projection for this installed snapshot revision.
    /// Built once, lazily, when semantic access is first needed.
    pub(crate) fn semantic_projection(&self) -> &super::projection::SemanticProjection {
        self.semantic_projection
            .get_or_init(|| super::projection::build(self))
    }

    /// Called by the ingestor before/after mutating a reusable session. The
    /// cached projection belongs to the prior revision only.
    pub(crate) fn invalidate_semantic_projection(&mut self) {
        self.semantic_projection = ProjectionCell::default();
    }

    pub(crate) fn content_value(&self, id: &str) -> Option<&Value> {
        self.content.get(id).map(Arc::as_ref)
    }

    pub(crate) fn raw_record_value(&self, line: usize) -> Option<&Value> {
        self.raw_records.get(&line).map(Arc::as_ref)
    }

    /// Round total from the semantic projection only if it is already built
    /// for this snapshot revision; never triggers synchronous projection.
    pub(crate) fn semantic_round_count_if_built(&self) -> Option<usize> {
        self.semantic_projection
            .inner
            .get()
            .map(|projection| projection.rounds.len())
    }

    #[cfg(test)]
    pub(crate) fn has_semantic_projection(&self) -> bool {
        self.semantic_projection.inner.get().is_some()
    }

    /// The recorded harness-native identity used for presentation and
    /// enumeration. Codex records a thread id separately from its session id;
    /// older recordings without one fall back to the recorded session id. No
    /// identifier is invented when both are absent.
    pub fn native_id(&self) -> Option<&str> {
        self.thread_id.as_deref().or(self.session_id.as_deref())
    }

    /// Effective presentation title: the explicit recorded title state, or the
    /// first recorded user question/message when no explicit title is
    /// established. The underlying recorded metadata stays unchanged.
    pub fn resolved_title(&self) -> SessionTitle {
        self.metadata
            .title
            .resolved(self.title_fallback.as_deref())
    }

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
            self.content
                .entry(id.clone())
                .or_insert_with(|| Arc::new(value));
            item.content_id = Some(id.into());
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
                self.activities.push(Arc::new(Activity {
                    id,
                    turn,
                    kind,
                    records: vec![],
                    message_completion: None,
                    links: vec![],
                    details: vec![],
                    gaps: vec![],
                    round,
                }));
                self.activities.len() - 1
            });
        let a = self.activity_mut(index);
        a.records.push(record);
        a
    }
    pub(crate) fn activity_mut(&mut self, index: usize) -> &mut Activity {
        Arc::make_mut(&mut self.activities[index])
    }
    pub fn resolve(&self, id: &str) -> Option<&Activity> {
        self.activities.iter().find(|a| a.id == id).map(Arc::as_ref)
    }
    pub(crate) fn resolved(&self, id: &str) -> Option<&Activity> {
        let index = self.semantic_projection().activity_index(id)?;
        self.activities.get(index).map(Arc::as_ref)
    }
    pub fn execution(&self) -> impl Iterator<Item = &Activity> {
        self.activities.iter().map(Arc::as_ref)
    }
    /// Activities in chronological Execution order.
    ///
    /// The reducer can observe an item on the same line before creating its
    /// linked model activity. That insertion tie is resolved first. A shell
    /// command uses its recorded item start when present, so a completion
    /// event recorded late still stays with the invocation that started it.
    /// Activities without timing evidence keep source order.
    pub fn execution_order(&self) -> Vec<&Activity> {
        fn parent(link: &Link) -> Option<&str> {
            match link {
                Link::Parent { parent, .. } => Some(parent),
                Link::RequestedBy(id) => Some(id),
                _ => None,
            }
        }
        fn clock(raw: &str) -> Option<u64> {
            if let Ok(ms) = raw.parse::<i64>() {
                return u64::try_from(ms).ok();
            }
            let ts =
                time::OffsetDateTime::parse(raw, &time::format_description::well_known::Rfc3339)
                    .ok()?;
            u64::try_from(ts.unix_timestamp_nanos() / 1_000_000).ok()
        }
        let anchor = |a: &Activity| -> Option<u64> {
            if a.kind == Kind::Command {
                if let Some(ms) = a
                    .records
                    .iter()
                    .find_map(|r| r.native.get("started_at_ms").and_then(Value::as_u64))
                {
                    return Some(ms);
                }
            }
            a.records
                .iter()
                .filter_map(|r| r.observed_at.as_deref().and_then(clock))
                .min()
        };
        let mut order = Vec::with_capacity(self.activities.len());
        for row in self
            .activities
            .chunk_by(|a, b| a.records[0].line == b.records[0].line)
        {
            let start = order.len();
            for activity in row {
                order.push(activity.as_ref());
            }
            if let Some(model) = row.iter().position(|a| a.round.is_some()) {
                if let Some(child) = row[..model].iter().position(|a| {
                    a.links
                        .iter()
                        .filter_map(parent)
                        .any(|id| id == row[model].id)
                }) {
                    order[start + child..=start + model].rotate_right(1);
                }
            }
        }
        let anchors: Vec<Option<u64>> = order.iter().copied().map(anchor).collect();
        let mut timed: Vec<(u64, usize, &Activity)> = Vec::new();
        for (index, activity) in order.iter().copied().enumerate() {
            if activity.kind != Kind::Command {
                continue;
            }
            let Some(mut key) = anchors[index] else {
                continue;
            };
            // A child cannot precede its own tool invocation when clocks differ.
            if let Some(parent_key) = activity.links.iter().filter_map(parent).find_map(|id| {
                order
                    .iter()
                    .position(|candidate| candidate.id == id)
                    .and_then(|parent_index| anchors[parent_index])
            }) {
                key = key.max(parent_key);
            }
            timed.push((key, index, activity));
        }
        let timed_indices: std::collections::BTreeSet<usize> =
            timed.iter().map(|(_, index, _)| *index).collect();
        if timed.is_empty() {
            return order;
        }
        timed.sort_by_key(|(key, index, _)| (*key, *index));
        let base: Vec<&Activity> = order
            .iter()
            .enumerate()
            .filter_map(|(index, activity)| (!timed_indices.contains(&index)).then_some(*activity))
            .collect();
        let mut result = Vec::with_capacity(order.len());
        let mut base_index = 0usize;
        let mut timed_index = 0usize;
        while base_index < base.len() || timed_index < timed.len() {
            let take_timed = if timed_index < timed.len() && base_index < base.len() {
                let (key, ..) = timed[timed_index];
                anchor(base[base_index]).is_some_and(|base_key| key < base_key)
            } else {
                timed_index < timed.len()
            };
            if take_timed {
                result.push(timed[timed_index].2);
                timed_index += 1;
            } else {
                result.push(base[base_index]);
                base_index += 1;
            }
        }
        result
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
                    let content = o
                        .content_id
                        .as_deref()
                        .and_then(|id| self.content_value(id));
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
