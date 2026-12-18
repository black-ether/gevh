//! Fake event data for the prototype.
//!
//! Deliberately dumb: a generated, ordered list of [`Event`]s that the renderer only reads.
//! When the real event model exists, this module is the only thing that gets replaced.
//! No event-model design decisions are made here (see the task note).

use std::path::PathBuf;

/// What kind of work a brick represents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Context,
    Question,
    Answer,
    Exec,
    Shell,
    ReadFile,
    WriteFile,
    Net,
    Think,
    Spawn,
}

impl Kind {
    /// The tile glyph. Deliberately one short character per kind: tiles are 3 cells wide.
    pub fn glyph(self) -> char {
        match self {
            Kind::Context => 'c',
            Kind::Question => '?',
            Kind::Answer => 'a',
            Kind::Exec => 'e',
            Kind::Shell => 's',
            Kind::ReadFile => 'r',
            Kind::WriteFile => 'w',
            Kind::Net => 'n',
            Kind::Think => 't',
            Kind::Spawn => 'p',
        }
    }

    pub fn emoji(self) -> char {
        match self {
            Kind::Context => '📚',
            Kind::Question => '❓',
            Kind::Answer => '💬',
            Kind::Exec => '⚙',
            Kind::Shell => '💻',
            Kind::ReadFile => '📄',
            Kind::WriteFile => '✏',
            Kind::Net => '🌐',
            Kind::Think => '🧠',
            Kind::Spawn => '🧩',
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Context => "context",
            Kind::Question => "question",
            Kind::Answer => "answer",
            Kind::Exec => "exec",
            Kind::Shell => "shell",
            Kind::ReadFile => "read",
            Kind::WriteFile => "write",
            Kind::Net => "net",
            Kind::Think => "think",
            Kind::Spawn => "spawn",
        }
    }
}

/// Read vs write. The wall must distinguish these without relying on color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Io {
    Read,
    Write,
    Both,
}

impl Io {
    pub fn label(self) -> &'static str {
        match self {
            Io::Read => "read",
            Io::Write => "write",
            Io::Both => "read+write",
        }
    }
}

/// The planned end of an event. Running state is derived from the clock, not stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Failed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestionSource {
    Demo,
    User,
}

#[derive(Clone, Debug)]
pub struct Question {
    pub source: QuestionSource,
    pub answer: Answer,
}

#[derive(Clone, Debug)]
pub enum Answer {
    Markdown(String),
    Html(String),
}

/// One fake event. Plain data: gofmt-a-renderer-reads-it.
#[derive(Clone, Debug)]
pub struct Event {
    pub id: u64,
    pub parent: Option<u64>,
    pub kind: Kind,
    pub io: Io,
    pub outcome: Outcome,
    /// Simulated milliseconds since session start at which the brick appears in the Session.
    pub start_ms: u64,
    /// Planned duration in simulated milliseconds (ended when `start_ms + dur_ms` is reached).
    pub dur_ms: u64,
    pub title: String,
    /// Single-character glyph for the tile. One cell in text mode, one emoji in emoji mode.
    pub glyph: char,
    /// Local file this event touched, shown as a clickable `file://` link in the detail pane.
    /// These are real paths on the machine running the demo (temp dir), so a terminal can open them.
    pub file: Option<PathBuf>,
    /// Tokens this event is mocked as having spent. Random, seeded, and not meant to be right:
    /// the point is the threshold, not the accounting.
    pub tokens: u64,
    /// Fake, long output for the detail pane.
    pub output: Vec<String>,
    pub question: Option<Question>,
}

/// Derived status, computed from the clock. Not stored on the event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Unknown,
    Incomplete,
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl Event {
    pub fn end_ms(&self) -> u64 {
        self.start_ms + self.dur_ms
    }

    pub fn status_at(&self, now_ms: u64) -> Status {
        if now_ms < self.start_ms {
            return Status::Running; // not in the Session yet; treated as just-started
        }
        if now_ms < self.end_ms() {
            Status::Running
        } else {
            match self.outcome {
                Outcome::Completed => Status::Completed,
                Outcome::Failed => Status::Failed,
                Outcome::Cancelled => Status::Cancelled,
            }
        }
    }
}

/// Deterministic LCG so every run of the demo looks the same. No `rand` dependency.
struct Rng(u64);

impl Rng {
    fn next_u32(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) as u32
    }

    fn range(&mut self, lo: u32, hi: u32) -> u32 {
        lo + self.next_u32() % (hi - lo + 1)
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.next_u32() as usize % items.len()]
    }
}

const TITLES: &[(&str, Kind)] = &[
    ("cargo check --workspace", Kind::Exec),
    ("rg -n 'session' src/", Kind::Shell),
    ("read src/ai.rs", Kind::ReadFile),
    ("write src/render.rs", Kind::WriteFile),
    ("fetch docs.rs/ratatui", Kind::Net),
    ("plan edit to gev-editor/src/app.rs", Kind::Think),
    ("spawn reviewer subagent", Kind::Spawn),
    ("write tests/wall.rs", Kind::WriteFile),
    ("cargo fmt --check", Kind::Exec),
    ("git diff --stat", Kind::Shell),
    ("read Cargo.lock", Kind::ReadFile),
    ("upload artifact.tar.zst", Kind::Net),
    ("summarise failing tests", Kind::Think),
    ("spawn test-fixer", Kind::Spawn),
    ("edit note.md", Kind::WriteFile),
    ("cargo test -p gev-editor", Kind::Exec),
    ("read gev/src/event.rs", Kind::ReadFile),
    ("cancel stale build", Kind::Exec),
];

const FILES: &[&str] = &[
    "src/app.rs",
    "src/render.rs",
    "src/ai.rs",
    "src/event.rs",
    "src/wall.rs",
    "Cargo.toml",
    "Cargo.lock",
    "README.md",
    "note.md",
    "tests/wall.rs",
];

fn workspace_slot() -> &'static std::sync::Mutex<Option<PathBuf>> {
    static WORKSPACE_DIR: std::sync::OnceLock<std::sync::Mutex<Option<PathBuf>>> =
        std::sync::OnceLock::new();
    WORKSPACE_DIR.get_or_init(|| std::sync::Mutex::new(None))
}

fn workspace_dir() -> PathBuf {
    let mut slot = workspace_slot()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    slot.get_or_insert_with(|| crate::temp::runtime_path("demo-workspace"))
        .clone()
}

fn seed_files(dir: &std::path::Path) {
    let _ = std::fs::create_dir_all(dir.join("src"));
    let _ = std::fs::create_dir_all(dir.join("tests"));
    for f in FILES {
        let path = dir.join(f);
        if !path.exists() {
            let body = format!(
                "// gevh demo file: {f}\n// Generated by the prototype so the detail pane's\n// file:// link has somewhere real to go.\n"
            );
            let _ = std::fs::write(&path, body);
        }
    }
}

/// A runtime demo workspace removed when dropped.
pub struct DemoWorkspace {
    dir: crate::temp::RuntimeDir,
}

impl DemoWorkspace {
    pub fn path(&self) -> &std::path::Path {
        self.dir.path()
    }
}

impl Drop for DemoWorkspace {
    fn drop(&mut self) {
        let mut slot = workspace_slot()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if slot.as_deref() == Some(self.dir.path()) {
            *slot = None;
        }
    }
}

/// Creates a unique runtime demo workspace and removes it on drop.
pub fn seed_workspace_guarded() -> std::io::Result<DemoWorkspace> {
    let dir = crate::temp::RuntimeDir::try_new("demo-workspace")?;
    {
        let mut slot = workspace_slot()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *slot = Some(dir.path().to_path_buf());
    }
    seed_files(dir.path());
    Ok(DemoWorkspace { dir })
}

/// Creates a throwaway workspace of real files so the detail pane's `file://` links resolve to
/// something a terminal can actually open. Small on purpose (a few hundred bytes each).
///
/// This unguarded helper retains the workspace for callers that need it beyond
/// the call; the interactive demo uses [`seed_workspace_guarded`] so its
/// runtime workspace is cleaned up on exit.
pub fn seed_workspace() -> PathBuf {
    let dir = workspace_dir();
    seed_files(&dir);
    dir
}

fn file_for(kind: Kind, rng: &mut Rng) -> Option<PathBuf> {
    let want_file = matches!(
        kind,
        Kind::ReadFile | Kind::WriteFile | Kind::Exec | Kind::Shell | Kind::Think
    );
    if !want_file || rng.next_u32().is_multiple_of(6) {
        return None;
    }
    Some(workspace_dir().join(rng.pick(FILES)))
}

/// Events costing more than this get the expensive treatment (rapid blink + underline).
pub const EXPENSIVE_TOKENS: u64 = 10_000_000;

/// Mock token spend. Lognormal-ish: most events are cheap, a long tail is absurd.
fn tokens_for(rng: &mut Rng) -> u64 {
    let roll = rng.next_u32() % 100;
    let base: u64 = match roll {
        0..=59 => rng.range(1_000, 900_000) as u64,      // bulk
        60..=86 => rng.range(900_000, 4_000_000) as u64, // chunky
        87..=96 => rng.range(4_000_000, 10_000_000) as u64, // near the line
        _ => rng.range(10_000_000, 80_000_000) as u64,   // over it: ~3 in 100
    };
    base
}

fn io_for(kind: Kind, rng: &mut Rng) -> Io {
    match kind {
        Kind::ReadFile => Io::Read,
        Kind::WriteFile => Io::Write,
        Kind::Net => {
            if rng.next_u32().is_multiple_of(2) {
                Io::Read
            } else {
                Io::Both
            }
        }
        _ => match rng.next_u32() % 3 {
            0 => Io::Read,
            1 => Io::Write,
            _ => Io::Both,
        },
    }
}

fn outcome_for(rng: &mut Rng) -> Outcome {
    match rng.next_u32() % 100 {
        0..=81 => Outcome::Completed,
        82..=92 => Outcome::Failed,
        _ => Outcome::Cancelled,
    }
}

fn fake_output(event: &Event, rng: &mut Rng) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(format!(
        "# {} [{} / {}]",
        event.title,
        event.kind.label(),
        event.io.label()
    ));
    if let Some(p) = event.parent {
        lines.push(format!("# parent: event #{p}"));
    }
    if let Some(f) = &event.file {
        lines.push(format!("# file: {}", f.display()));
    }
    lines.push(format!(
        "# tokens: {} (threshold {})",
        event.tokens, EXPENSIVE_TOKENS
    ));

    // A long transcript with a few recognisable sections, so scrolling has somewhere to go and
    // the pane is not 300 identical "compiling" lines.
    let sections = [
        "request",
        "tool calls",
        "context windows read",
        "diff",
        "result",
    ];
    for (si, section) in sections.iter().enumerate() {
        lines.push(String::new());
        lines.push(format!("──── {section} ────"));
        let count = rng.range(12, 55);
        for i in 0..count {
            let line = match (si, rng.next_u32() % 9) {
                (0, _) => format!(
                    "  {i:03}  user: {} — line {i} of a long prompt about {}",
                    ["refactor render", "why is the session slow", "add a tab", "fix the notch"][i as usize % 4],
                    ["ratatui", "crossterm", "layout", "tokens"][(i as usize + si) % 4]
                ),
                (1, 0) => format!(
                    "  {i:03}  → read_file(\"src/render.rs\", offset={}, limit=120)",
                    rng.range(1, 4000)
                ),
                (1, 1) => format!(
                    "  {i:03}  → grep(\"BOARD_BG\", paths=[\"src/\"])  # {} hits",
                    rng.range(1, 40)
                ),
                (1, 2) => format!(
                    "  {i:03}  → bash(\"cargo clippy --release\")  exit=0  {}ms",
                    rng.range(200, 4000)
                ),
                (1, 3) => format!(
                    "  {i:03}  → edit_file(\"src/ui.rs\", {}+{} lines)",
                    rng.range(1, 900),
                    rng.range(1, 60)
                ),
                (1, _) => format!("  {i:03}  ok  stage {} in {}ms", rng.range(1, 12), rng.range(1, 3000)),
                (2, 0) => format!("  {i:03}  ctx  src/ui.rs                {} tokens", rng.range(800, 40000)),
                (2, 1) => format!("  {i:03}  ctx  src/app.rs               {} tokens", rng.range(800, 30000)),
                (2, 2) => format!("  {i:03}  ctx  README.md                {} tokens", rng.range(400, 12000)),
                (2, _) => format!("  {i:03}  ctx  ({} more files omitted)", rng.range(1, 60)),
                (3, 0) => format!("  {i:03} @@ -{a},7 +{b},9 @@ impl Wall", a = rng.range(1, 700), b = rng.range(1, 700)),
                (3, 1) => format!("  {i:03} -    let rect = area;"),
                (3, 2) => format!("  {i:03} +    let rect = window(area, rows);"),
                (3, _) => format!("  {i:03}      {}", "context line that did not change"),
                (_, 0) => format!("  {i:03}  warning: unused variable `wall_rect`"),
                (_, 1) => format!("  {i:03}  a deliberately long output line, so wrapping and truncation both get exercised here, line {i}"),
                (_, 2) => format!(
                    "  {i:03}  {{ \"stage\": {i}, \"ok\": true, \"ms\": {}, \"tokens\": {} }}",
                    rng.range(1, 3000),
                    rng.range(10, 900000)
                ),
                (_, _) => format!("  {i:03}  · {}", ["done", "…", "waiting on tool", "streaming"][i as usize % 4]),
            };
            lines.push(line);
        }
    }

    lines.push(String::new());
    match event.outcome {
        Outcome::Completed => lines.push("process exited with status 0".into()),
        Outcome::Failed => {
            lines.push("error: could not compile `gevh` (bin \"gevh\")".into());
            lines.push("process exited with status 101".into());
        }
        Outcome::Cancelled => lines.push("cancelled by user (SIGINT)".into()),
    }
    lines
}

/// A generated fake session. Events are ordered by arrival time.
pub struct Session {
    pub events: Vec<Event>,
    pub total_ms: u64,
}

impl Session {
    /// A live-looking session: roughly one arrival every 200-800ms, durations 1-9s, so several
    /// bricks are running at once. ~600 events, about 6 minutes of session time.
    pub fn generate_live(seed: u64) -> Self {
        let mut rng = Rng(seed);
        let mut events = vec![Event {
            id: 0,
            parent: None,
            kind: Kind::Context,
            io: Io::Read,
            outcome: Outcome::Completed,
            start_ms: 0,
            dur_ms: 0,
            title: "Gather session context".into(),
            glyph: Kind::Context.glyph(),
            file: None,
            tokens: 0,
            output: vec!["Gathering demo context until a question arrives.".into()],
            question: None,
        }];
        let mut t = 0u64;
        let mut id = 1u64;
        let mut live_parents: Vec<u64> = vec![0];

        while t < 6 * 60 * 1000 {
            t += rng.range(200, 800) as u64;
            let (title, kind) = *rng.pick(TITLES);
            let parent = if !live_parents.is_empty() && rng.next_u32().is_multiple_of(4) {
                Some(*rng.pick(&live_parents))
            } else {
                None
            };
            let mut ev = Event {
                id,
                parent,
                kind,
                io: io_for(kind, &mut rng),
                outcome: outcome_for(&mut rng),
                start_ms: t,
                dur_ms: rng.range(800, 9000) as u64,
                title: title.to_string(),
                glyph: kind.glyph(),
                file: file_for(kind, &mut rng),
                tokens: tokens_for(&mut rng),
                output: Vec::new(),
                question: None,
            };
            ev.output = fake_output(&ev, &mut rng);
            events.push(ev);
            live_parents.push(id);
            if live_parents.len() > 6 {
                live_parents.remove(0);
            }
            id += 1;
        }
        let total_ms = t + 9000;
        events[0].dur_ms = total_ms;
        Self { events, total_ms }
    }

    /// Stress data: ~5,000 events, mostly finished, spread over a long session.
    pub fn generate_stress(count: usize) -> Self {
        let mut rng = Rng(0xC0FFEE);
        let mut events = Vec::with_capacity(count);
        let mut t = 0u64;
        for id in 0..count as u64 {
            t += rng.range(30, 140) as u64;
            let (title, kind) = *rng.pick(TITLES);
            let parent = if id > 8 && rng.next_u32().is_multiple_of(5) {
                Some(id - rng.range(1, 8) as u64)
            } else {
                None
            };
            let mut ev = Event {
                id,
                parent,
                kind,
                io: io_for(kind, &mut rng),
                outcome: outcome_for(&mut rng),
                start_ms: t,
                dur_ms: rng.range(200, 4000) as u64,
                title: format!("{title} #{}", id % 97),
                glyph: kind.glyph(),
                file: file_for(kind, &mut rng),
                tokens: tokens_for(&mut rng),
                output: Vec::new(),
                question: None,
            };
            ev.output = fake_output(&ev, &mut rng);
            events.push(ev);
        }
        let total = t + 5000;
        Self {
            events,
            total_ms: total,
        }
    }

    pub fn submit_question(&mut self, now_ms: u64, prompt: String, question: Question) -> usize {
        let arrived = self
            .events
            .partition_point(|event| event.start_ms <= now_ms);
        let mut pending = self.events.split_off(arrived);
        pending.retain(|event| {
            event.parent.is_some_and(|parent| {
                self.events
                    .iter()
                    .any(|request| request.id == parent && request.question.is_some())
            })
        });
        // Stop ambient gathering; earlier requests keep their own scheduled work.
        for event in &mut self.events {
            if event.question.is_none()
                && event.parent.is_none()
                && event.status_at(now_ms) == Status::Running
            {
                event.dur_ms = now_ms - event.start_ms;
                event.outcome = Outcome::Cancelled;
                if event.kind == Kind::Context {
                    event
                        .output
                        .push("Context gathering stopped when the question arrived.".into());
                }
            }
        }
        let id = self
            .events
            .iter()
            .chain(&pending)
            .map(|event| event.id)
            .max()
            .map_or(0, |id| id + 1);
        let mut output = vec![
            match question.source {
                QuestionSource::Demo => "Demo prompt".into(),
                QuestionSource::User => "User prompt".into(),
            },
            prompt.clone(),
            String::new(),
            "Recent context events".into(),
        ];
        let context = self
            .events
            .iter()
            .rev()
            .filter(|event| event.kind != Kind::Answer && event.question.is_none())
            .take(5);
        output.extend(context.map(|event| format!("#{} · {}", event.id, event.title)));
        if output.len() == 4 {
            output.push("No context events have arrived.".into());
        }
        let event = Event {
            id,
            parent: None,
            kind: Kind::Question,
            io: Io::Read,
            outcome: Outcome::Completed,
            start_ms: now_ms,
            dur_ms: 0,
            title: prompt,
            glyph: Kind::Question.glyph(),
            file: None,
            tokens: 0,
            output,
            question: Some(question),
        };
        let mut answer_at = now_ms;
        self.events.push(event);
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(id, |time| time.as_nanos() as u64 ^ id);
        let mut rng = Rng(seed);
        let count = rng.range(9, 15) as u64;
        let mut arrival = now_ms;
        for offset in 1..=count {
            arrival += rng.range(120, 650) as u64;
            let mut context = Event {
                id: id + offset,
                parent: Some(id),
                kind: Kind::Context,
                io: Io::Read,
                outcome: Outcome::Completed,
                start_ms: arrival,
                dur_ms: rng.range(180, 1_100) as u64,
                title: rng.pick(TITLES).0.to_owned(),
                glyph: Kind::Context.glyph(),
                file: file_for(Kind::ReadFile, &mut rng),
                tokens: tokens_for(&mut rng),
                output: Vec::new(),
                question: None,
            };
            answer_at = answer_at.max(context.end_ms());
            context.output = fake_output(&context, &mut rng);
            self.events.push(context);
        }
        self.events[arrived].dur_ms = answer_at - now_ms;
        self.events.extend(pending);
        self.events.push(Event {
            id: id + count + 1,
            parent: Some(id),
            kind: Kind::Answer,
            io: Io::Write,
            outcome: Outcome::Completed,
            start_ms: answer_at,
            dur_ms: 0,
            title: "Model answer".into(),
            glyph: Kind::Answer.glyph(),
            file: None,
            tokens: 0,
            output: vec!["Open [A] to read the model answer.".into()],
            question: None,
        });
        self.events[arrived + 1..].sort_by_key(|event| event.start_ms);
        self.total_ms = self.events.last().unwrap().end_ms();
        arrived
    }
}

#[cfg(test)]
pub fn demo_question(seed: u64) -> (&'static str, Answer) {
    match Rng(seed).range(0, 3) {
        0 => (
            "Why does the Session stay fast as events accumulate?",
            Answer::Markdown("## What gets rendered\n\nOnly the **visible rows** are drawn.\n\n- The Session keeps older events available.\n- Scrolling changes which rows are drawn.".into()),
        ),
        1 => (
            "Why does the Session use small bricks?",
            Answer::Html("<h2>Reading the Session</h2><p>Each brick shows its <strong>kind</strong> and <em>state</em>.</p><ul><li>Select a brick to inspect its context.</li><li>A question brick also points to an answer.</li></ul>".into()),
        ),
        2 => (
            "What happens when I resize a pane?",
            Answer::Html("<h2>Resizing a pane</h2><p>The Session reflows to the <strong>new width</strong>.</p><blockquote>Keep the answer visible while inspecting other events.</blockquote>".into()),
        ),
        _ => (
            "How can I follow new work while reading an answer?",
            Answer::Markdown("## Keep both views open\n\nUse a split with **Session** beside **[A]**.\n\nPress `G` in the Session to follow the newest bricks.".into()),
        ),
    }
}

pub fn prototype_answer() -> Answer {
    Answer::Markdown("## Prompt received\n\nYour question is now a **brick in the Session**. A connected model's response will appear here.\n\n> Open D to inspect the context that accompanied the prompt.".into())
}

#[cfg(test)]
mod demo_workspace_tests {
    use super::*;

    #[test]
    fn guarded_demo_workspace_uses_runtime_root_and_cleans_up_on_drop() {
        let workspace = seed_workspace_guarded().unwrap();
        let path = workspace.path().to_path_buf();
        assert!(
            path.starts_with(crate::temp::runtime_root()),
            "{path:?} not under runtime root"
        );
        assert!(path.join("src").join("app.rs").is_file());
        assert!(path.join("tests").join("wall.rs").is_file());
        assert!(workspace_dir().starts_with(crate::temp::runtime_root()));
        drop(workspace);
        assert!(!path.exists(), "guarded demo workspace is removed on drop");
    }
}
