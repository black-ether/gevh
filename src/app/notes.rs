//! Persistent Notepad document storage, saving and restoration helpers.
//!
//! Notes live as ordinary UTF-8 text files under `<app data>/notes/`, with a
//! stable `<id>.txt` filename derived from the note identity and a small
//! `<id>.meta` key/value sidecar for the human-readable title. These helpers
//! stay deliberately small and do not form a general document framework.

use super::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NOTE_COUNTER: AtomicU64 = AtomicU64::new(0);
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Stable identity of one persistent Notepad document.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct NoteId(String);

impl NoteId {
    pub(crate) fn generate() -> Self {
        let mut seed = Vec::new();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        seed.extend_from_slice(&now.to_le_bytes());
        seed.extend_from_slice(&std::process::id().to_le_bytes());
        seed.extend_from_slice(&NOTE_COUNTER.fetch_add(1, Ordering::Relaxed).to_le_bytes());
        let digest = Sha256::digest(&seed);
        let mut id = String::with_capacity(32);
        for byte in &digest[..16] {
            use std::fmt::Write;
            write!(id, "{byte:02x}").unwrap();
        }
        Self(id)
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        (!text.is_empty()
            && text.len() <= 128
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'))
        .then(|| Self(text.to_owned()))
    }
}

impl std::fmt::Display for NoteId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Persistent per-Notepad-tab configuration stored in the layout.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NoteTabConfig {
    pub(crate) title: String,
    pub(crate) cursor: usize,
    pub(crate) scroll: usize,
}

/// One saved note offered for reopening.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SavedNote {
    pub(crate) id: NoteId,
    pub(crate) title: String,
}

/// Availability of the persisted file represented by a Notepad document.
///
/// This is deliberately separate from the in-memory dirty flag and from the
/// runtime external-conflict state. An existing unreadable or invalid-UTF-8
/// file is never represented as a missing file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NoteAvailability {
    /// Successfully loaded or saved UTF-8 document.
    Loaded,
    /// New document identity with no file written yet.
    New,
    /// Saved document whose file is genuinely absent.
    Missing,
    /// Existing path could not be read.
    Unreadable(String),
    /// Existing file bytes are not valid UTF-8.
    InvalidUtf8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum NoteConflictKind {
    #[default]
    None,
    Modified,
    Deleted,
}

/// Current state of the note file observed during an explicit save or action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NoteDiskContent {
    Missing,
    Text {
        text: String,
        digest: [u8; 32],
    },
    InvalidUtf8 {
        digest: [u8; 32],
    },
    Unreadable(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NoteSaveError {
    Conflict {
        kind: NoteConflictKind,
        disk: NoteDiskContent,
        message: String,
    },
    Unavailable {
        availability: NoteAvailability,
        message: String,
    },
    Io(String),
}

impl NoteSaveError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Conflict { message, .. }
            | Self::Unavailable { message, .. }
            | Self::Io(message) => message,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoteConflictChoice {
    SaveAsNew,
    Overwrite,
    Reload,
    Discard,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoteConflictStage {
    Choose,
    ConfirmOverwrite,
    ConfirmReload,
}

/// Destructive workspace action retained while a conflict is resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NoteConflictAction {
    CloseTab {
        pane: crate::bsp::PaneId,
        tab: TabId,
    },
    ClosePane {
        pane: crate::bsp::PaneId,
    },
    ReplaceTab {
        pane: crate::bsp::PaneId,
        target: TabId,
        destination: ReplacementDestination,
        terminate_original: bool,
    },
    ApplyLayout {
        saved: String,
        presets: Option<Vec<(String, String)>>,
        open_terminals: bool,
    },
    BuiltInLayout(usize),
    Quit,
}

/// Stable note identities explicitly authorized for discard during one
/// pending destructive operation.
pub(crate) type NoteDiscardSet = BTreeSet<NoteId>;

/// Destructive workspace action plus the discard authorizations accumulated
/// for that same pending operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NoteConflictContinuation {
    action: NoteConflictAction,
    discarded: NoteDiscardSet,
}

impl NoteConflictContinuation {
    pub(crate) fn new(action: NoteConflictAction, discarded: &NoteDiscardSet) -> Self {
        Self {
            action,
            discarded: discarded.clone(),
        }
    }

    fn authorize_discard(&mut self, id: NoteId) {
        self.discarded.insert(id);
    }
}

/// Context retained while restoring a preset layout across conflict resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LayoutRestoreContext {
    pub(crate) presets_after: Option<Vec<(String, String)>>,
    pub(crate) open_terminals: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct NoteConflictPrompt {
    pub(crate) tab: TabId,
    pub(crate) stage: NoteConflictStage,
    pub(crate) focus: NoteConflictChoice,
    pub(crate) unavailable: bool,
    pub(crate) conflict_kind: NoteConflictKind,
    pub(crate) expected_disk: NoteDiskContent,
    pub(crate) continuation: Option<NoteConflictContinuation>,
    pub(crate) notice: Option<String>,
    pub(crate) error: Option<String>,
}

impl NoteConflictPrompt {
    pub(crate) fn reload_enabled(&self) -> bool {
        if self.stage != NoteConflictStage::Choose {
            return true;
        }
        if self.unavailable {
            return true;
        }
        matches!(self.expected_disk, NoteDiskContent::Text { .. })
    }

    pub(crate) fn choice_enabled(&self, choice: NoteConflictChoice) -> bool {
        match self.stage {
            NoteConflictStage::Choose => match choice {
                NoteConflictChoice::SaveAsNew => true,
                NoteConflictChoice::Overwrite => !self.unavailable,
                NoteConflictChoice::Reload => self.reload_enabled(),
                NoteConflictChoice::Discard => self.continuation.is_some(),
                NoteConflictChoice::Cancel => true,
            },
            NoteConflictStage::ConfirmOverwrite => {
                matches!(choice, NoteConflictChoice::Overwrite | NoteConflictChoice::Cancel)
            }
            NoteConflictStage::ConfirmReload => {
                matches!(choice, NoteConflictChoice::Reload | NoteConflictChoice::Cancel)
            }
        }
    }

    pub(crate) fn all_choices(&self) -> Vec<NoteConflictChoice> {
        match self.stage {
            NoteConflictStage::Choose => {
                let mut choices = vec![NoteConflictChoice::SaveAsNew];
                if !self.unavailable {
                    choices.push(NoteConflictChoice::Overwrite);
                }
                choices.push(NoteConflictChoice::Reload);
                if self.continuation.is_some() {
                    choices.push(NoteConflictChoice::Discard);
                }
                choices.push(NoteConflictChoice::Cancel);
                choices
            }
            NoteConflictStage::ConfirmOverwrite => {
                vec![NoteConflictChoice::Overwrite, NoteConflictChoice::Cancel]
            }
            NoteConflictStage::ConfirmReload => {
                vec![NoteConflictChoice::Reload, NoteConflictChoice::Cancel]
            }
        }
    }

    pub(crate) fn available_choices(&self) -> Vec<NoteConflictChoice> {
        self.all_choices()
            .into_iter()
            .filter(|choice| self.choice_enabled(*choice))
            .collect()
    }
}

/// Result of loading a note file from disk.
#[derive(Clone, Debug)]
pub(crate) struct LoadedNote {
    pub(crate) title: Option<String>,
    pub(crate) text: String,
    pub(crate) saved_digest: Option<[u8; 32]>,
    pub(crate) disk_digest: Option<[u8; 32]>,
    pub(crate) missing: bool,
    pub(crate) availability: NoteAvailability,
    pub(crate) load_error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct NoteMenu {
    pub(crate) selected: usize,
}

pub(crate) struct NoteRename {
    pub(crate) tab: TabId,
    pub(crate) input: PromptInput,
    pub(crate) error: Option<String>,
}

pub(crate) fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

pub(crate) fn text_digest(text: &str) -> [u8; 32] {
    digest(text.as_bytes())
}

fn note_path(dir: &Path, id: &NoteId) -> PathBuf {
    dir.join(format!("{}.txt", id.as_str()))
}

fn meta_path(dir: &Path, id: &NoteId) -> PathBuf {
    dir.join(format!("{}.meta", id.as_str()))
}

fn escape_title(title: &str) -> String {
    let mut out = String::new();
    for character in title.chars() {
        match character {
            '%' => out.push_str("%25"),
            '\n' => out.push_str("%0A"),
            '\r' => out.push_str("%0D"),
            '\t' => out.push_str("%09"),
            c if c.is_control() => {
                for byte in c.to_string().bytes() {
                    use std::fmt::Write;
                    write!(out, "%{byte:02X}").unwrap();
                }
            }
            c => out.push(c),
        }
    }
    out
}

fn unescape_title(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(index) = rest.find('%') {
        out.push_str(&rest[..index]);
        let Some(code) = rest
            .get(index + 1..index + 3)
            .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        else {
            out.push_str(&rest[index..index + 1]);
            rest = &rest[index + 1..];
            continue;
        };
        out.push(char::from(code));
        rest = &rest[index + 3..];
    }
    out.push_str(rest);
    out
}

/// Replace a file via a same-directory temporary file and rename, matching the
/// existing preferences writer while preserving exact bytes.
fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let suffix = format!(
        "{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let mut temporary = path.as_os_str().to_os_string();
    temporary.push(format!(".tmp-{suffix}"));
    let temporary = PathBuf::from(temporary);
    std::fs::write(&temporary, bytes)?;
    match std::fs::rename(&temporary, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_file(&temporary);
            Err(error)
        }
    }
}

pub(crate) fn write_meta(dir: &Path, id: &NoteId, title: &str) -> io::Result<()> {
    let body = format!("title={}\n", escape_title(title));
    write_atomic(&meta_path(dir, id), body.as_bytes())
}

pub(crate) fn read_title(dir: &Path, id: &NoteId) -> Option<String> {
    let text = std::fs::read_to_string(meta_path(dir, id)).ok()?;
    text.lines().find_map(|line| {
        line.strip_prefix("title=")
            .map(|value| unescape_title(value.trim_end_matches('\r')))
    })
}

pub(crate) fn probe_note_file(dir: Option<&Path>, id: &NoteId) -> NoteDiskContent {
    let Some(dir) = dir else {
        return NoteDiskContent::Unreadable("notes storage unavailable".into());
    };
    match std::fs::read(note_path(dir, id)) {
        Ok(bytes) => {
            let digest = digest(&bytes);
            match String::from_utf8(bytes) {
                Ok(text) => NoteDiskContent::Text { text, digest },
                Err(_) => NoteDiskContent::InvalidUtf8 { digest },
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => NoteDiskContent::Missing,
        Err(error) => NoteDiskContent::Unreadable(error.to_string()),
    }
}

pub(crate) fn load_note(dir: Option<&Path>, id: &NoteId) -> LoadedNote {
    let title = dir.and_then(|dir| read_title(dir, id));
    let Some(dir) = dir else {
        return LoadedNote {
            title,
            text: String::new(),
            saved_digest: None,
            disk_digest: None,
            missing: false,
            availability: NoteAvailability::Unreadable("notes storage unavailable".into()),
            load_error: Some("notes storage unavailable".into()),
        };
    };
    let path = note_path(dir, id);
    match std::fs::read(&path) {
        Ok(bytes) => {
            let digest = digest(&bytes);
            match String::from_utf8(bytes) {
                Ok(text) => LoadedNote {
                    title,
                    text,
                    saved_digest: Some(digest),
                    disk_digest: Some(digest),
                    missing: false,
                    availability: NoteAvailability::Loaded,
                    load_error: None,
                },
                Err(_) => LoadedNote {
                    title,
                    text: String::new(),
                    saved_digest: None,
                    disk_digest: None,
                    missing: false,
                    availability: NoteAvailability::InvalidUtf8,
                    load_error: Some("note file is not valid UTF-8".into()),
                },
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => LoadedNote {
            title,
            text: String::new(),
            saved_digest: None,
            disk_digest: None,
            missing: true,
            availability: NoteAvailability::Missing,
            load_error: Some("note file is missing".into()),
        },
        Err(error) => LoadedNote {
            title,
            text: String::new(),
            saved_digest: None,
            disk_digest: None,
            missing: false,
            availability: NoteAvailability::Unreadable(format!("cannot read note file: {error}")),
            load_error: Some(format!("cannot read note file: {error}")),
        },
    }
}

pub(crate) fn list_saved_notes(dir: Option<&Path>) -> Vec<SavedNote> {
    let Some(dir) = dir else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut notes = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("txt") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let Some(id) = NoteId::parse(stem) else {
            continue;
        };
        let title = read_title(dir, &id).unwrap_or_else(|| "Notepad".to_owned());
        notes.push(SavedNote { id, title });
    }
    notes.sort_by(|a, b| {
        a.title
            .to_ascii_lowercase()
            .cmp(&b.title.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    notes
}

fn conflict_kind_for(baseline: Option<[u8; 32]>, disk: &NoteDiskContent) -> Option<NoteConflictKind> {
    match (baseline, disk) {
        (Some(base), NoteDiskContent::Text { digest, .. }) if *digest == base => None,
        (Some(_), NoteDiskContent::Missing) => Some(NoteConflictKind::Deleted),
        (Some(_), NoteDiskContent::Text { .. }) => Some(NoteConflictKind::Modified),
        (Some(_), NoteDiskContent::InvalidUtf8 { .. }) => Some(NoteConflictKind::Modified),
        (None, NoteDiskContent::Missing) => None,
        (None, NoteDiskContent::Text { .. }) => Some(NoteConflictKind::Modified),
        (None, NoteDiskContent::InvalidUtf8 { .. }) => Some(NoteConflictKind::Modified),
        (_, NoteDiskContent::Unreadable(_)) => None,
    }
}

pub(crate) const NOTE_UNAVAILABLE_FEEDBACK: &str =
    "Note file unavailable · Ctrl+S to retry load or save as new note";

impl App {
    /// Configure the persistent notes directory. Callers pass
    /// `<app data>/notes`; tests pass an isolated temporary directory.
    pub fn configure_notes_directory(&mut self, dir: std::path::PathBuf) {
        self.notes_directory = Some(dir);
    }

    pub(crate) fn saved_notes(&self) -> Vec<SavedNote> {
        list_saved_notes(self.notes_directory.as_deref())
    }

    pub(crate) fn notepad_tab_title(&self, tab: TabId) -> Option<&str> {
        self.win
            .notepads
            .get(&tab)
            .map(|doc| doc.document().title.as_str())
    }

    pub(crate) fn schedule_after_change(&mut self, tab: TabId) {
        let Some(doc) = self.win.notepads.get_mut(&tab) else {
            return;
        };
        let due = (!doc.is_transient() && doc.is_dirty())
            .then(|| Instant::now() + Duration::from_millis(AUTOSAVE_DELAY_MS));
        doc.document_mut().pending_save_at = due;
    }

    /// Save one note immediately. Returns `Ok(true)` when bytes or metadata
    /// were written, `Ok(false)` for a clean/transient note with nothing to do.
    pub(crate) fn save_note_tab(
        &mut self,
        tab: TabId,
        force: bool,
    ) -> Result<bool, NoteSaveError> {
        let Some(doc) = self.win.notepads.get(&tab) else {
            return Ok(false);
        };
        if doc.is_transient() {
            return Ok(false);
        }
        let id = doc.document().id.clone().expect("persistent note has id");
        let dirty = doc.is_dirty();
        if !force && !dirty {
            if let Some(doc) = self.win.notepads.get_mut(&tab) {
                doc.document_mut().pending_save_at = None;
            }
            return Ok(false);
        }
        let availability = doc.document().availability.clone();
        if matches!(
            availability,
            NoteAvailability::Unreadable(_) | NoteAvailability::InvalidUtf8
        ) {
            if let Some(doc) = self.win.notepads.get_mut(&tab) {
                doc.document_mut().pending_save_at = None;
            }
            let message = match &availability {
                NoteAvailability::InvalidUtf8 => "note file is not valid UTF-8".to_owned(),
                NoteAvailability::Unreadable(error) => {
                    format!("note file is unreadable: {error}")
                }
                _ => "note file is unavailable".to_owned(),
            };
            return Err(NoteSaveError::Unavailable {
                availability,
                message,
            });
        }
        if matches!(availability, NoteAvailability::Missing) && !dirty && doc.text().is_empty()
        {
            if let Some(doc) = self.win.notepads.get_mut(&tab) {
                doc.document_mut().pending_save_at = None;
            }
            return Err(NoteSaveError::Unavailable {
                availability: NoteAvailability::Missing,
                message: "note file is missing".into(),
            });
        }
        let Some(dir) = self.notes_directory.clone() else {
            let message = "Notes storage unavailable".to_owned();
            self.record_note_failure(tab, message.clone(), false);
            return Err(NoteSaveError::Io(message));
        };
        let title = self
            .win
            .notepads
            .get(&tab)
            .map(|doc| doc.document().title.clone())
            .unwrap_or_default();
        let text = self
            .win
            .notepads
            .get(&tab)
            .map(|doc| doc.text().to_owned())
            .unwrap_or_default();
        let baseline = if matches!(availability, NoteAvailability::Loaded) {
            self.win
                .notepads
                .get(&tab)
                .and_then(|doc| doc.document().disk_digest)
        } else {
            None
        };
        let disk = probe_note_file(Some(&dir), &id);
        if let NoteDiskContent::Unreadable(error) = &disk {
            let message = format!("Cannot inspect note file: {error}");
            self.record_note_failure(tab, message.clone(), false);
            return Err(NoteSaveError::Io(message));
        }
        if let Some(kind) = conflict_kind_for(baseline, &disk) {
            let message = match kind {
                NoteConflictKind::Deleted => "External deletion detected · note not saved",
                _ => "External change detected · note not saved",
            }
            .to_owned();
            if let Some(doc) = self.win.notepads.get_mut(&tab) {
                let document = doc.document_mut();
                document.conflict = true;
                document.conflict_kind = kind;
                document.missing = matches!(kind, NoteConflictKind::Deleted)
                    || matches!(document.availability, NoteAvailability::Missing);
                document.pending_save_at = None;
                document.save_error = Some(message.clone());
            }
            self.feedback = Some(match kind {
                NoteConflictKind::Deleted => {
                    format!("Cannot save note · external deletion detected ({title})")
                }
                _ => format!("Cannot save note · external change detected ({title})"),
            });
            return Err(NoteSaveError::Conflict {
                kind,
                disk,
                message,
            });
        }
        // The file still matches the recorded baseline. Any stale conflict
        // indication is cleared before an ordinary write attempt.
        if let Some(doc) = self.win.notepads.get_mut(&tab) {
            let document = doc.document_mut();
            document.conflict = false;
            document.conflict_kind = NoteConflictKind::None;
            document.pending_save_at = None;
        }
        // Write metadata first: if it fails, the content file is untouched and
        // a retry sees the same baseline. The content write is atomic.
        if let Err(error) = write_meta(&dir, &id, &title) {
            let message = format!("Cannot save note metadata: {error}");
            self.record_note_failure(tab, message.clone(), false);
            return Err(NoteSaveError::Io(message));
        }
        if let Err(error) = write_atomic(&note_path(&dir, &id), text.as_bytes()) {
            let message = format!("Cannot save note file: {error}");
            self.record_note_failure(tab, message.clone(), false);
            return Err(NoteSaveError::Io(message));
        }
        let digest = text_digest(&text);
        if let Some(doc) = self.win.notepads.get_mut(&tab) {
            let document = doc.document_mut();
            document.saved_digest = Some(digest);
            document.disk_digest = Some(digest);
            document.availability = NoteAvailability::Loaded;
            document.conflict = false;
            document.conflict_kind = NoteConflictKind::None;
            document.missing = false;
            document.load_error = None;
            document.save_error = None;
            document.pending_save_at = None;
            doc.refresh_dirty();
        }
        Ok(true)
    }

    fn record_note_failure(&mut self, tab: TabId, message: String, conflict: bool) {
        if let Some(doc) = self.win.notepads.get_mut(&tab) {
            let document = doc.document_mut();
            document.pending_save_at = None;
            document.save_error = Some(message.clone());
            if conflict {
                document.conflict = true;
            }
        }
        let title = self
            .win
            .notepads
            .get(&tab)
            .map(|doc| doc.document().title.clone())
            .unwrap_or_else(|| "Notepad".into());
        self.feedback = Some(format!("Cannot save note ({title}) · {message}"));
    }

    pub(crate) fn flush_note_tab_checked(
        &mut self,
        tab: TabId,
    ) -> Result<bool, NoteSaveError> {
        self.save_note_tab(tab, false)
    }

    fn note_discard_authorized(&self, tab: TabId, discarded: &NoteDiscardSet) -> bool {
        self.win
            .notepads
            .get(&tab)
            .and_then(|doc| doc.note_id())
            .is_some_and(|id| discarded.contains(id))
    }

    pub(crate) fn flush_note_tab_checked_exempt(
        &mut self,
        tab: TabId,
        discarded: &NoteDiscardSet,
    ) -> Result<bool, NoteSaveError> {
        if self.note_discard_authorized(tab, discarded) {
            // Authorization only exempts this document from saving for the
            // pending operation; its dirty state and editor content remain
            // untouched until the operation itself completes.
            return Ok(false);
        }
        self.flush_note_tab_checked(tab)
    }

    #[allow(dead_code)]
    pub(crate) fn flush_note_tab(&mut self, tab: TabId) -> bool {
        self.flush_note_tab_checked(tab).is_ok()
    }

    pub(crate) fn flush_pane_notes_checked(
        &mut self,
        pane: crate::bsp::PaneId,
    ) -> Result<(), (TabId, NoteSaveError)> {
        self.flush_pane_notes_checked_with(pane, &NoteDiscardSet::new())
    }

    pub(crate) fn flush_pane_notes_checked_with(
        &mut self,
        pane: crate::bsp::PaneId,
        discarded: &NoteDiscardSet,
    ) -> Result<(), (TabId, NoteSaveError)> {
        let tabs: Vec<TabId> = self
            .win
            .tab_strip(pane)
            .into_iter()
            .flat_map(|strip| strip.tabs().iter())
            .filter(|tab| tab.kind() == TabKind::Notepad)
            .map(|tab| tab.id())
            .collect();
        let mut failure = None;
        for tab in tabs {
            if let Err(error) = self.flush_note_tab_checked_exempt(tab, discarded) {
                failure.get_or_insert((tab, error));
            }
        }
        failure.map_or(Ok(()), Err)
    }

    #[allow(dead_code)]
    pub(crate) fn flush_pane_notes(&mut self, pane: crate::bsp::PaneId) -> bool {
        self.flush_pane_notes_checked(pane).is_ok()
    }

    pub(crate) fn flush_all_notes_checked(&mut self) -> Result<(), (TabId, NoteSaveError)> {
        self.flush_all_notes_checked_with(&NoteDiscardSet::new())
    }

    pub(crate) fn flush_all_notes_checked_with(
        &mut self,
        discarded: &NoteDiscardSet,
    ) -> Result<(), (TabId, NoteSaveError)> {
        let mut tabs: Vec<TabId> = self.win.notepads.keys().copied().collect();
        tabs.sort();
        let mut failure = None;
        for tab in tabs {
            if let Err(error) = self.flush_note_tab_checked_exempt(tab, discarded) {
                failure.get_or_insert((tab, error));
            }
        }
        failure.map_or(Ok(()), Err)
    }

    pub fn flush_all_notes(&mut self) -> Result<(), String> {
        self.flush_all_notes_checked()
            .map_err(|(_, error)| error.message().to_owned())
    }

    pub(crate) fn explicit_save_note_tab(&mut self, tab: TabId) {
        match self.save_note_tab(tab, true) {
            Ok(true) => self.feedback = Some("Note saved".into()),
            Ok(false) => {}
            Err(NoteSaveError::Conflict { kind, disk, .. }) => {
                self.open_note_conflict(tab, kind, disk, None);
            }
            Err(NoteSaveError::Unavailable { availability, .. }) => {
                self.open_note_unavailable(tab, availability, None);
            }
            Err(NoteSaveError::Io(_)) => {}
        }
    }

    /// Save any notes whose debounce timer is due, and report whether visible
    /// state changed (so the redraw loop wakes up).
    pub(crate) fn autosave_notes(&mut self, now: Instant) -> bool {
        let due: Vec<TabId> = self
            .win
            .notepads
            .iter()
            .filter_map(|(&tab, doc)| {
                doc.document()
                    .pending_save_at
                    .is_some_and(|at| at <= now)
                    .then_some(tab)
            })
            .collect();
        let mut changed = false;
        for tab in due {
            match self.save_note_tab(tab, false) {
                Ok(written) => changed |= written,
                Err(_) => changed = true,
            }
        }
        changed
    }

    pub(crate) fn open_note_conflict(
        &mut self,
        tab: TabId,
        kind: NoteConflictKind,
        disk: NoteDiskContent,
        continuation: Option<NoteConflictContinuation>,
    ) {
        self.note_conflict = Some(NoteConflictPrompt {
            tab,
            stage: NoteConflictStage::Choose,
            focus: NoteConflictChoice::Cancel,
            unavailable: false,
            conflict_kind: kind,
            expected_disk: disk,
            continuation,
            notice: None,
            error: None,
        });
    }

    pub(crate) fn open_note_unavailable(
        &mut self,
        tab: TabId,
        availability: NoteAvailability,
        continuation: Option<NoteConflictContinuation>,
    ) {
        let expected_disk = match availability {
            NoteAvailability::Missing => NoteDiskContent::Missing,
            NoteAvailability::InvalidUtf8 => NoteDiskContent::InvalidUtf8 { digest: [0; 32] },
            NoteAvailability::Unreadable(error) => NoteDiskContent::Unreadable(error),
            _ => NoteDiskContent::Missing,
        };
        self.note_conflict = Some(NoteConflictPrompt {
            tab,
            stage: NoteConflictStage::Choose,
            focus: NoteConflictChoice::Cancel,
            unavailable: true,
            conflict_kind: NoteConflictKind::None,
            expected_disk,
            continuation,
            notice: None,
            error: None,
        });
    }

    pub(crate) fn handle_note_conflict_key(&mut self, key: KeyEvent) -> bool {
        let Some(prompt) = self.note_conflict.as_ref() else {
            return false;
        };
        let stage = prompt.stage;
        match stage {
            NoteConflictStage::Choose => match (key.code, key.modifiers) {
                (KeyCode::Esc, KeyModifiers::NONE) => self.cancel_note_conflict(),
                (KeyCode::Left | KeyCode::BackTab | KeyCode::Up, _) => {
                    self.move_note_conflict_focus(false)
                }
                (
                    KeyCode::Right | KeyCode::Tab | KeyCode::Down,
                    _,
                ) => self.move_note_conflict_focus(true),
                (KeyCode::Enter, KeyModifiers::NONE) => {
                    let focus = self
                        .note_conflict
                        .as_ref()
                        .map_or(NoteConflictChoice::Cancel, |prompt| prompt.focus);
                    self.activate_note_conflict_choice(focus);
                }
                (KeyCode::Char(character), KeyModifiers::NONE) => {
                    let choice = match character.to_ascii_lowercase() {
                        's' => Some(NoteConflictChoice::SaveAsNew),
                        'o' => Some(NoteConflictChoice::Overwrite),
                        'r' => Some(NoteConflictChoice::Reload),
                        'd' => Some(NoteConflictChoice::Discard),
                        'n' => Some(NoteConflictChoice::Cancel),
                        _ => None,
                    };
                    if let Some(choice) = choice.filter(|choice| {
                        self.note_conflict
                            .as_ref()
                            .is_some_and(|prompt| prompt.choice_enabled(*choice))
                    }) {
                        self.activate_note_conflict_choice(choice);
                    }
                }
                _ => {}
            },
            NoteConflictStage::ConfirmOverwrite | NoteConflictStage::ConfirmReload => {
                match (key.code, key.modifiers) {
                    (
                        KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N'),
                        KeyModifiers::NONE,
                    ) => self.cancel_note_conflict(),
                    (KeyCode::Char('y') | KeyCode::Char('Y'), KeyModifiers::NONE) => {
                        if stage == NoteConflictStage::ConfirmOverwrite {
                            self.confirm_note_overwrite();
                        } else {
                            self.confirm_note_reload();
                        }
                    }
                    (
                        KeyCode::Left
                        | KeyCode::BackTab
                        | KeyCode::Right
                        | KeyCode::Tab
                        | KeyCode::Up
                        | KeyCode::Down,
                        _,
                    ) => self.move_note_conflict_focus(true),
                    (KeyCode::Enter, KeyModifiers::NONE) => {
                        let focus = self
                            .note_conflict
                            .as_ref()
                            .map_or(NoteConflictChoice::Cancel, |prompt| prompt.focus);
                        match focus {
                            NoteConflictChoice::Overwrite
                                if stage == NoteConflictStage::ConfirmOverwrite =>
                            {
                                self.confirm_note_overwrite()
                            }
                            NoteConflictChoice::Reload
                                if stage == NoteConflictStage::ConfirmReload =>
                            {
                                self.confirm_note_reload()
                            }
                            NoteConflictChoice::Cancel => self.cancel_note_conflict(),
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
        }
        true
    }

    pub(crate) fn handle_note_conflict_mouse(&mut self, m: MouseEvent) -> bool {
        if self.note_conflict.is_none() {
            return false;
        }
        if m.kind == MouseEventKind::Down(MouseButton::Left) {
            let point = (m.column, m.row).into();
            if let Some(&(choice, _)) = self
                .hits
                .note_conflict_buttons
                .iter()
                .find(|(_, rect)| rect.contains(point))
            {
                self.activate_note_conflict_choice(choice);
            }
        }
        true
    }

    fn move_note_conflict_focus(&mut self, forward: bool) {
        let Some(prompt) = self.note_conflict.as_mut() else {
            return;
        };
        let choices = prompt.available_choices();
        if choices.is_empty() {
            return;
        }
        let index = choices
            .iter()
            .position(|choice| *choice == prompt.focus)
            .unwrap_or(if forward { choices.len() - 1 } else { 0 });
        let next = if forward {
            (index + 1) % choices.len()
        } else {
            (index + choices.len() - 1) % choices.len()
        };
        prompt.focus = choices[next];
    }

    fn activate_note_conflict_choice(&mut self, choice: NoteConflictChoice) {
        let Some(prompt) = self.note_conflict.as_ref() else {
            return;
        };
        if !prompt.choice_enabled(choice) {
            return;
        }
        let stage = prompt.stage;
        if stage == NoteConflictStage::ConfirmOverwrite {
            match choice {
                NoteConflictChoice::Overwrite => self.confirm_note_overwrite(),
                NoteConflictChoice::Cancel => self.cancel_note_conflict(),
                _ => {}
            }
            return;
        }
        if stage == NoteConflictStage::ConfirmReload {
            match choice {
                NoteConflictChoice::Reload => self.confirm_note_reload(),
                NoteConflictChoice::Cancel => self.cancel_note_conflict(),
                _ => {}
            }
            return;
        }
        match choice {
            NoteConflictChoice::Cancel => self.cancel_note_conflict(),
            NoteConflictChoice::Discard => self.discard_note_conflict(),
            NoteConflictChoice::SaveAsNew => self.save_note_as_new_from_prompt(),
            NoteConflictChoice::Overwrite => {
                let Some(prompt) = self.note_conflict.clone() else {
                    return;
                };
                let Some(doc) = self.win.notepads.get(&prompt.tab) else {
                    self.cancel_note_conflict();
                    return;
                };
                let Some(id) = doc.document().id.clone() else {
                    self.cancel_note_conflict();
                    return;
                };
                let probe = probe_note_file(self.notes_directory.as_deref(), &id);
                if let NoteDiskContent::Unreadable(error) = &probe {
                    if let Some(prompt) = self.note_conflict.as_mut() {
                        prompt.error = Some(format!("Cannot inspect note file: {error}"));
                        prompt.focus = NoteConflictChoice::Cancel;
                    }
                    return;
                }
                if probe != prompt.expected_disk {
                    let kind = if matches!(probe, NoteDiskContent::Missing) {
                        NoteConflictKind::Deleted
                    } else {
                        NoteConflictKind::Modified
                    };
                    self.update_conflict_after_disk_change(prompt.tab, kind);
                    if let Some(active) = self.note_conflict.as_mut() {
                        active.expected_disk = probe;
                        active.conflict_kind = kind;
                        active.stage = NoteConflictStage::Choose;
                        active.focus = NoteConflictChoice::Cancel;
                        active.notice =
                            Some("Note file changed again · review and choose again".into());
                        active.error = None;
                    }
                    return;
                }
                if let Some(prompt) = self.note_conflict.as_mut() {
                    prompt.stage = NoteConflictStage::ConfirmOverwrite;
                    prompt.focus = NoteConflictChoice::Cancel;
                    prompt.notice = None;
                    prompt.error = None;
                }
            }
            NoteConflictChoice::Reload => {
                let unavailable = self
                    .note_conflict
                    .as_ref()
                    .is_some_and(|prompt| prompt.unavailable);
                if unavailable {
                    self.confirm_note_reload();
                } else if let Some(prompt) = self.note_conflict.as_mut() {
                    prompt.stage = NoteConflictStage::ConfirmReload;
                    prompt.focus = NoteConflictChoice::Cancel;
                    prompt.notice = None;
                    prompt.error = None;
                }
            }
        }
    }

    pub(crate) fn cancel_note_conflict(&mut self) {
        let Some(prompt) = self.note_conflict.take() else {
            return;
        };
        match prompt.continuation.map(|continuation| continuation.action) {
            Some(NoteConflictAction::CloseTab { .. })
            | Some(NoteConflictAction::ClosePane { .. }) => {
                self.pending_discard = None;
            }
            Some(NoteConflictAction::Quit) => {
                self.confirm_quit = false;
                self.quit_after_save_failure = false;
                self.pending_discard = None;
            }
            _ => {}
        }
    }

    fn update_conflict_after_disk_change(&mut self, tab: TabId, kind: NoteConflictKind) {
        let message = match kind {
            NoteConflictKind::Deleted => "External deletion detected · note not saved",
            _ => "External change detected · note not saved",
        };
        if let Some(doc) = self.win.notepads.get_mut(&tab) {
            let document = doc.document_mut();
            document.conflict = true;
            document.conflict_kind = kind;
            document.missing = matches!(kind, NoteConflictKind::Deleted)
                || matches!(document.availability, NoteAvailability::Missing);
            document.pending_save_at = None;
            document.save_error = Some(message.into());
        }
    }

    fn save_note_as_new_from_prompt(&mut self) {
        let Some(mut prompt) = self.note_conflict.take() else {
            return;
        };
        let Some(doc) = self.win.notepads.get(&prompt.tab) else {
            return;
        };
        let title = doc.document().title.clone();
        let text = doc.text().to_owned();
        let new_title = format!("{title} (copy)");
        let new_id = NoteId::generate();
        let Some(dir) = self.notes_directory.clone() else {
            let message = "Cannot save as new note: notes storage unavailable".to_owned();
            if let Some(doc) = self.win.notepads.get_mut(&prompt.tab) {
                doc.document_mut().save_error = Some(message.clone());
            }
            self.feedback = Some(message.clone());
            prompt.error = Some(message);
            prompt.stage = NoteConflictStage::Choose;
            prompt.focus = NoteConflictChoice::Cancel;
            self.note_conflict = Some(prompt);
            return;
        };
        let result = write_meta(&dir, &new_id, &new_title)
            .and_then(|_| write_atomic(&note_path(&dir, &new_id), text.as_bytes()));
        if let Err(error) = result {
            let _ = std::fs::remove_file(meta_path(&dir, &new_id));
            let message = format!("Cannot save as new note: {error}");
            if let Some(doc) = self.win.notepads.get_mut(&prompt.tab) {
                doc.document_mut().save_error = Some(message.clone());
            }
            self.feedback = Some(message.clone());
            prompt.error = Some(message);
            prompt.stage = NoteConflictStage::Choose;
            prompt.focus = NoteConflictChoice::Cancel;
            self.note_conflict = Some(prompt);
            return;
        }
        let digest = text_digest(&text);
        if let Some(doc) = self.win.notepads.get_mut(&prompt.tab) {
            let document = doc.document_mut();
            document.id = Some(new_id);
            document.title = new_title.clone();
            document.saved_digest = Some(digest);
            document.disk_digest = Some(digest);
            document.availability = NoteAvailability::Loaded;
            document.conflict = false;
            document.conflict_kind = NoteConflictKind::None;
            document.missing = false;
            document.load_error = None;
            document.save_error = None;
            document.pending_save_at = None;
            doc.refresh_dirty();
        }
        self.feedback = Some(format!("Saved as new note · {new_title}"));
        self.resume_note_conflict_continuation(prompt.continuation);
    }

    fn confirm_note_overwrite(&mut self) {
        let Some(mut prompt) = self.note_conflict.take() else {
            return;
        };
        let Some(doc) = self.win.notepads.get(&prompt.tab) else {
            return;
        };
        let Some(id) = doc.document().id.clone() else {
            return;
        };
        let title = doc.document().title.clone();
        let text = doc.text().to_owned();
        let dir = self.notes_directory.clone();
        let probe = probe_note_file(dir.as_deref(), &id);
        if let NoteDiskContent::Unreadable(error) = &probe {
            let message = format!("Cannot inspect note file: {error}");
            if let Some(doc) = self.win.notepads.get_mut(&prompt.tab) {
                doc.document_mut().pending_save_at = None;
                doc.document_mut().save_error = Some(message.clone());
            }
            self.feedback = Some(format!("Cannot save note · {message}"));
            prompt.error = Some(message);
            prompt.stage = NoteConflictStage::Choose;
            prompt.focus = NoteConflictChoice::Cancel;
            self.note_conflict = Some(prompt);
            return;
        }
        if probe != prompt.expected_disk {
            let kind = if matches!(probe, NoteDiskContent::Missing) {
                NoteConflictKind::Deleted
            } else {
                NoteConflictKind::Modified
            };
            self.update_conflict_after_disk_change(prompt.tab, kind);
            prompt.expected_disk = probe;
            prompt.conflict_kind = kind;
            prompt.stage = NoteConflictStage::Choose;
            prompt.focus = NoteConflictChoice::Cancel;
            prompt.notice = Some("Note file changed again · review and choose again".into());
            prompt.error = None;
            self.note_conflict = Some(prompt);
            return;
        }
        let Some(dir) = dir else {
            let message = "Notes storage unavailable".to_owned();
            if let Some(doc) = self.win.notepads.get_mut(&prompt.tab) {
                doc.document_mut().save_error = Some(message.clone());
            }
            self.feedback = Some(format!("Cannot save note · {message}"));
            prompt.error = Some(message);
            prompt.stage = NoteConflictStage::Choose;
            prompt.focus = NoteConflictChoice::Cancel;
            self.note_conflict = Some(prompt);
            return;
        };
        if let Err(error) = write_meta(&dir, &id, &title) {
            let message = format!("Cannot save note metadata: {error}");
            if let Some(doc) = self.win.notepads.get_mut(&prompt.tab) {
                doc.document_mut().pending_save_at = None;
                doc.document_mut().save_error = Some(message.clone());
            }
            self.feedback = Some(format!("Cannot save note · {message}"));
            prompt.error = Some(message);
            prompt.stage = NoteConflictStage::Choose;
            prompt.focus = NoteConflictChoice::Cancel;
            self.note_conflict = Some(prompt);
            return;
        }
        if let Err(error) = write_atomic(&note_path(&dir, &id), text.as_bytes()) {
            let message = format!("Cannot save note file: {error}");
            if let Some(doc) = self.win.notepads.get_mut(&prompt.tab) {
                doc.document_mut().pending_save_at = None;
                doc.document_mut().save_error = Some(message.clone());
            }
            self.feedback = Some(format!("Cannot save note · {message}"));
            prompt.error = Some(message);
            prompt.stage = NoteConflictStage::Choose;
            prompt.focus = NoteConflictChoice::Cancel;
            self.note_conflict = Some(prompt);
            return;
        }
        let digest = text_digest(&text);
        if let Some(doc) = self.win.notepads.get_mut(&prompt.tab) {
            let document = doc.document_mut();
            document.saved_digest = Some(digest);
            document.disk_digest = Some(digest);
            document.availability = NoteAvailability::Loaded;
            document.conflict = false;
            document.conflict_kind = NoteConflictKind::None;
            document.missing = false;
            document.load_error = None;
            document.save_error = None;
            document.pending_save_at = None;
            doc.refresh_dirty();
        }
        self.feedback = Some("Note saved · external file overwritten".into());
        self.resume_note_conflict_continuation(prompt.continuation);
    }

    fn confirm_note_reload(&mut self) {
        let Some(mut prompt) = self.note_conflict.take() else {
            return;
        };
        let Some(doc) = self.win.notepads.get(&prompt.tab) else {
            return;
        };
        let Some(id) = doc.document().id.clone() else {
            return;
        };
        let unavailable = prompt.unavailable;
        let probe = probe_note_file(self.notes_directory.as_deref(), &id);
        match probe {
            NoteDiskContent::Text { text, digest } => {
                if let Some(doc) = self.win.notepads.get_mut(&prompt.tab) {
                    doc.apply_disk_reload(text, digest);
                }
                self.feedback = Some(if unavailable {
                    "Note loaded from disk".into()
                } else {
                    "Note reloaded from disk".into()
                });
                self.resume_note_conflict_continuation(prompt.continuation);
            }
            NoteDiskContent::Missing => {
                if unavailable {
                    if let Some(doc) = self.win.notepads.get_mut(&prompt.tab) {
                        doc.apply_disk_missing();
                    }
                    self.feedback =
                        Some("Note file is missing · edit to create it or save as a new note".into());
                    self.resume_note_conflict_continuation(prompt.continuation);
                } else {
                    self.update_conflict_after_disk_change(
                        prompt.tab,
                        NoteConflictKind::Deleted,
                    );
                    prompt.expected_disk = NoteDiskContent::Missing;
                    prompt.conflict_kind = NoteConflictKind::Deleted;
                    prompt.stage = NoteConflictStage::Choose;
                    prompt.focus = NoteConflictChoice::Cancel;
                    prompt.notice = None;
                    prompt.error = Some("Cannot reload · note file is missing".into());
                    self.note_conflict = Some(prompt);
                }
            }
            NoteDiskContent::InvalidUtf8 { digest } => {
                if unavailable {
                    if let Some(doc) = self.win.notepads.get_mut(&prompt.tab) {
                        let document = doc.document_mut();
                        document.availability = NoteAvailability::InvalidUtf8;
                        document.missing = false;
                        document.load_error = Some("note file is not valid UTF-8".into());
                        document.pending_save_at = None;
                        document.save_error = None;
                    }
                    prompt.stage = NoteConflictStage::Choose;
                    prompt.focus = NoteConflictChoice::Cancel;
                    prompt.notice = None;
                    prompt.error = Some("Still unavailable · note file is not valid UTF-8".into());
                    self.note_conflict = Some(prompt);
                } else {
                    self.update_conflict_after_disk_change(
                        prompt.tab,
                        NoteConflictKind::Modified,
                    );
                    prompt.expected_disk = NoteDiskContent::InvalidUtf8 { digest };
                    prompt.conflict_kind = NoteConflictKind::Modified;
                    prompt.stage = NoteConflictStage::Choose;
                    prompt.focus = NoteConflictChoice::Cancel;
                    prompt.notice = None;
                    prompt.error =
                        Some("Cannot reload · note file is not valid UTF-8".into());
                    self.note_conflict = Some(prompt);
                }
            }
            NoteDiskContent::Unreadable(error) => {
                if unavailable {
                    if let Some(doc) = self.win.notepads.get_mut(&prompt.tab) {
                        let document = doc.document_mut();
                        document.availability =
                            NoteAvailability::Unreadable(format!("cannot read note file: {error}"));
                        document.missing = false;
                        document.load_error =
                            Some(format!("cannot read note file: {error}"));
                        document.pending_save_at = None;
                        document.save_error = None;
                    }
                    prompt.stage = NoteConflictStage::Choose;
                    prompt.focus = NoteConflictChoice::Cancel;
                    prompt.notice = None;
                    prompt.error =
                        Some(format!("Still unavailable · cannot read note file: {error}"));
                    self.note_conflict = Some(prompt);
                } else {
                    prompt.stage = NoteConflictStage::Choose;
                    prompt.focus = NoteConflictChoice::Cancel;
                    prompt.notice = None;
                    prompt.error =
                        Some(format!("Cannot reload · cannot read note file: {error}"));
                    self.note_conflict = Some(prompt);
                }
            }
        }
    }

    fn discard_note_conflict(&mut self) {
        let Some(prompt) = self.note_conflict.take() else {
            return;
        };
        let Some(id) = self
            .win
            .notepads
            .get(&prompt.tab)
            .and_then(|doc| doc.note_id().cloned())
        else {
            self.note_conflict = Some(prompt);
            self.cancel_note_conflict();
            return;
        };
        let Some(mut continuation) = prompt.continuation else {
            return;
        };
        continuation.authorize_discard(id);
        self.resume_note_conflict_continuation(Some(continuation));
    }

    fn resume_note_conflict_continuation(
        &mut self,
        continuation: Option<NoteConflictContinuation>,
    ) {
        let Some(NoteConflictContinuation { action, discarded }) = continuation else {
            return;
        };
        match action {
            NoteConflictAction::CloseTab { pane, tab } => {
                self.pending_discard = None;
                self.close_tab_requested_with(pane, tab, &discarded);
            }
            NoteConflictAction::ClosePane { pane } => {
                self.pending_discard = None;
                self.close_pane_requested_with(pane, &discarded);
            }
            NoteConflictAction::ReplaceTab {
                pane,
                target,
                destination,
                terminate_original,
            } => {
                let Some(kind) = self
                    .win
                    .tab_strip(pane)
                    .and_then(|strip| strip.tab(target))
                    .map(|tab| tab.kind())
                else {
                    return;
                };
                if let Err(error) = self.apply_tab_replacement_with(
                    pane,
                    target,
                    kind,
                    destination,
                    terminate_original,
                    &discarded,
                ) {
                    if self.feedback.is_none() {
                        self.feedback = Some(format!("Cannot replace tab · {error}"));
                    }
                }
            }
            NoteConflictAction::ApplyLayout {
                saved,
                presets,
                open_terminals,
            } => {
                let context = LayoutRestoreContext {
                    presets_after: presets,
                    open_terminals,
                };
                let _ = self.restore_layout_inner(&saved, &discarded, Some(context));
            }
            NoteConflictAction::BuiltInLayout(index) => {
                self.choose_layout_with(index, &discarded)
            }
            NoteConflictAction::Quit => self.accept_quit_confirmation_with(&discarded),
        }
    }

    pub(crate) fn next_note_wakeup(&self) -> Option<Duration> {
        let now = Instant::now();
        self.win
            .notepads
            .values()
            .filter_map(|doc| doc.document().pending_save_at)
            .min()
            .map(|at| at.saturating_duration_since(now))
    }

    pub(crate) fn note_menu_len(&self) -> usize {
        self.saved_notes().len() + 1
    }

    /// Find an already-open Notepad tab for this note identity.
    pub(super) fn open_note_tab(&self, id: &NoteId) -> Option<(crate::bsp::PaneId, TabId)> {
        self.win.tabs.iter().find_map(|(&owner, strip)| {
            strip.tabs().iter().find_map(|tab| {
                (tab.kind() == TabKind::Notepad
                    && self
                        .win
                        .notepads
                        .get(&tab.id())
                        .and_then(|doc| doc.note_id())
                        == Some(id))
                .then_some((owner, tab.id()))
            })
        })
    }

    pub(crate) fn open_saved_note(
        &mut self,
        pane: crate::bsp::PaneId,
        id: NoteId,
    ) -> Option<TabId> {
        // Reuse an already-open authoritative document instead of creating a
        // second editable copy.
        if let Some((owner, tab)) = self.open_note_tab(&id) {
            self.win.layout.set_focus(owner);
            self.activate_tab(owner, tab);
            self.close_tab_menu();
            return Some(tab);
        }
        if let (Some((pane, _)), Some(target)) = (self.tab_menu, self.tab_menu_target_tab()) {
            return match self.begin_tab_replacement(
                pane,
                target,
                ReplacementDestination::SavedNote(id),
            ) {
                Ok(tab) => tab,
                Err(error) => {
                    self.report_tab_replacement_error(error);
                    None
                }
            };
        }
        let loaded = load_note(self.notes_directory.as_deref(), &id);
        let title = loaded.title.clone().unwrap_or_else(|| "Notepad".to_owned());
        let mut doc = NotepadDoc::from_loaded(id.clone(), title.clone(), loaded);
        let load_feedback = doc.availability_feedback(&title);
        doc.clamp_cursor();
        self.ensure_strip(pane);
        if let Some(message) = load_feedback {
            self.feedback = Some(message);
        }
        self.win.layout.set_focus(pane);
        let tab_id = self.win.allocate_tab_id();
        let tab = Tab::new(tab_id, TabKind::Notepad);
        if let Some(strip) = self.win.tab_strip_mut(pane) {
            super::tabs::insert_tab_canonical(strip, tab);
            strip.activate(tab_id);
        }
        self.win.notepads.insert(tab_id, doc);
        self.win.empty_notepads.remove(&pane);
        self.close_tab_menu();
        Some(tab_id)
    }

    /// Create a fresh persistent note in the clicked tab's position.
    pub(crate) fn replace_clicked_with_new_note(
        &mut self,
        pane: crate::bsp::PaneId,
        target: Tab,
    ) -> Option<TabId> {
        match self.begin_tab_replacement(pane, target, ReplacementDestination::NewNote) {
            Ok(tab) => tab,
            Err(error) => {
                self.report_tab_replacement_error(error);
                None
            }
        }
    }

    pub(crate) fn open_note_menu(&mut self) {
        if self.tab_menu.is_none() {
            return;
        }
        self.shell_menu = None;
        self.detached_menu = None;
        self.session_menu = None;
        self.discover_menu = None;
        self.note_menu = Some(NoteMenu::default());
    }

    /// Unified Notepad picker: index 0 creates a new note, later indices
    /// select saved notes in the existing display order.
    pub(crate) fn choose_note_menu(&mut self, index: usize) {
        let Some((pane, _)) = self.tab_menu else {
            self.note_menu = None;
            return;
        };
        let target = self.tab_menu_target_tab();
        self.note_menu = None;
        if index == 0 {
            if let Some(target) = target {
                if self.replace_clicked_with_new_note(pane, target).is_none() {
                    self.close_tab_menu();
                }
            } else {
                self.add_notepad_tab(pane);
                self.close_tab_menu();
            }
            return;
        }
        let notes = self.saved_notes();
        let Some(note) = notes.get(index - 1) else {
            self.close_tab_menu();
            return;
        };
        self.open_saved_note(pane, note.id.clone());
    }

    pub(crate) fn begin_note_rename(&mut self, tab: TabId) {
        let Some(doc) = self.win.notepads.get(&tab) else {
            return;
        };
        if doc.is_transient() {
            return;
        }
        let title = doc.document().title.clone();
        self.note_rename = Some(NoteRename {
            tab,
            input: PromptInput {
                text: title.chars().collect(),
                cursor: title.chars().count(),
            },
            error: None,
        });
        self.close_tab_menu();
    }

    pub(crate) fn rename_note_tab(&mut self, tab: TabId, title: String) -> Result<(), String> {
        let Some(doc) = self.win.notepads.get_mut(&tab) else {
            return Err("note is no longer open".into());
        };
        if doc.is_transient() {
            return Err("blank fallback has no document identity".into());
        }
        doc.document_mut().title = title.clone();
        let id = doc.document().id.clone().expect("persistent note has id");
        if let Some(dir) = self.notes_directory.clone() {
            if let Err(error) = write_meta(&dir, &id, &title) {
                let message = format!("Cannot save note title: {error}");
                if let Some(doc) = self.win.notepads.get_mut(&tab) {
                    doc.document_mut().save_error = Some(message.clone());
                }
                self.feedback = Some(format!("Cannot save note title · {message}"));
                return Err(message);
            }
        }
        if let Some(doc) = self.win.notepads.get_mut(&tab) {
            doc.document_mut().save_error = None;
        }
        Ok(())
    }

    pub(crate) fn submit_note_rename(&mut self) {
        let Some(mut prompt) = self.note_rename.take() else {
            return;
        };
        let title = prompt.input.text.iter().collect::<String>().trim().to_owned();
        if title.is_empty() {
            prompt.error = Some("Enter a note title.".into());
            self.note_rename = Some(prompt);
            return;
        }
        if let Err(error) = self.rename_note_tab(prompt.tab, title) {
            prompt.error = Some(error);
            self.note_rename = Some(prompt);
        }
    }

    pub(crate) fn cancel_note_rename(&mut self) {
        self.note_rename = None;
    }

}

pub(crate) const AUTOSAVE_DELAY_MS: u64 = 750;
