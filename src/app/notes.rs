//! Persistent Notepad document storage, saving and restoration helpers.
//!
//! Notes live as ordinary UTF-8 text files under `<app data>/notes/`, with a
//! stable `<id>.txt` filename derived from the note identity and a small
//! `<id>.meta` key/value sidecar for the human-readable title. These helpers
//! stay deliberately small and do not form a general document framework.

use super::*;
use sha2::{Digest, Sha256};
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

/// Result of loading a note file from disk.
#[derive(Clone, Debug)]
pub(crate) struct LoadedNote {
    pub(crate) title: Option<String>,
    pub(crate) text: String,
    pub(crate) saved_digest: Option<[u8; 32]>,
    pub(crate) disk_digest: Option<[u8; 32]>,
    pub(crate) missing: bool,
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

pub(crate) fn load_note(dir: Option<&Path>, id: &NoteId) -> LoadedNote {
    let title = dir.and_then(|dir| read_title(dir, id));
    let Some(dir) = dir else {
        return LoadedNote {
            title,
            text: String::new(),
            saved_digest: None,
            disk_digest: None,
            missing: true,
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
                    load_error: None,
                },
                Err(_) => LoadedNote {
                    title,
                    text: String::new(),
                    saved_digest: None,
                    disk_digest: None,
                    missing: true,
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
            load_error: Some("note file is missing".into()),
        },
        Err(error) => LoadedNote {
            title,
            text: String::new(),
            saved_digest: None,
            disk_digest: None,
            missing: true,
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

fn current_file_digest(dir: &Path, id: &NoteId) -> io::Result<Option<[u8; 32]>> {
    match std::fs::read(note_path(dir, id)) {
        Ok(bytes) => Ok(Some(digest(&bytes))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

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
    pub(crate) fn save_note_tab(&mut self, tab: TabId, force: bool) -> Result<bool, String> {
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
        if doc.document().missing && !dirty && doc.text().is_empty() {
            let message = "note file is missing or unreadable".to_owned();
            self.feedback = Some(format!("Cannot save note · {message}"));
            return Err(message);
        }
        let Some(dir) = self.notes_directory.clone() else {
            self.record_note_failure(tab, "notes storage unavailable".into(), false);
            return Err("Notes storage unavailable".into());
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
        let baseline = self
            .win
            .notepads
            .get(&tab)
            .and_then(|doc| doc.document().disk_digest);
        let disk = match current_file_digest(&dir, &id) {
            Ok(disk) => disk,
            Err(error) => {
                let message = format!("Cannot inspect note file: {error}");
                self.record_note_failure(tab, message.clone(), false);
                return Err(message);
            }
        };
        if disk != baseline {
            let message = "External change detected · note not saved".to_owned();
            if let Some(doc) = self.win.notepads.get_mut(&tab) {
                let document = doc.document_mut();
                document.conflict = true;
                document.pending_save_at = None;
                document.save_error = Some(message.clone());
            }
            self.feedback = Some(format!("Cannot save note · external change detected ({title})"));
            return Err(message);
        }
        // Write metadata first: if it fails, the content file is untouched and
        // a retry sees the same baseline. The content write is atomic.
        if let Err(error) = write_meta(&dir, &id, &title) {
            let message = format!("Cannot save note metadata: {error}");
            self.record_note_failure(tab, message.clone(), false);
            return Err(message);
        }
        if let Err(error) = write_atomic(&note_path(&dir, &id), text.as_bytes()) {
            let message = format!("Cannot save note file: {error}");
            self.record_note_failure(tab, message.clone(), false);
            return Err(message);
        }
        let digest = text_digest(&text);
        if let Some(doc) = self.win.notepads.get_mut(&tab) {
            let document = doc.document_mut();
            document.saved_digest = Some(digest);
            document.disk_digest = Some(digest);
            document.conflict = false;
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

    pub(crate) fn flush_note_tab(&mut self, tab: TabId) -> bool {
        match self.save_note_tab(tab, false) {
            Ok(_) => true,
            Err(_) => false,
        }
    }

    pub(crate) fn flush_pane_notes(&mut self, pane: crate::bsp::PaneId) -> bool {
        let tabs: Vec<TabId> = self
            .win
            .tab_strip(pane)
            .into_iter()
            .flat_map(|strip| strip.tabs().iter())
            .filter(|tab| tab.kind() == TabKind::Notepad)
            .map(|tab| tab.id())
            .collect();
        let mut ok = true;
        for tab in tabs {
            if !self.flush_note_tab(tab) {
                ok = false;
            }
        }
        ok
    }

    pub fn flush_all_notes(&mut self) -> Result<(), String> {
        let mut tabs: Vec<TabId> = self.win.notepads.keys().copied().collect();
        tabs.sort();
        let mut failure = None;
        for tab in tabs {
            if let Err(error) = self.save_note_tab(tab, false) {
                failure.get_or_insert(error);
            }
        }
        failure.map_or(Ok(()), Err)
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

    pub(crate) fn open_saved_note(
        &mut self,
        pane: crate::bsp::PaneId,
        id: NoteId,
    ) -> Option<TabId> {
        // Reuse an already-open authoritative document instead of creating a
        // second editable copy.
        let existing = self.win.tabs.iter().find_map(|(&owner, strip)| {
            strip.tabs().iter().find_map(|tab| {
                (tab.kind() == TabKind::Notepad
                    && self
                        .win
                        .notepads
                        .get(&tab.id())
                        .and_then(|doc| doc.note_id())
                        == Some(&id))
                .then_some((owner, tab.id()))
            })
        });
        if let Some((owner, tab)) = existing {
            self.win.layout.set_focus(owner);
            self.activate_tab(owner, tab);
            self.close_tab_menu();
            return Some(tab);
        }
        let loaded = load_note(self.notes_directory.as_deref(), &id);
        let title = loaded.title.clone().unwrap_or_else(|| "Notepad".to_owned());
        let mut doc = NotepadDoc::from_loaded(id.clone(), title, loaded);
        let missing = doc.document().missing;
        let doc_title = doc.document().title.clone();
        doc.clamp_cursor();
        if let (Some((pane, _)), Some(target)) = (self.tab_menu, self.tab_menu_target_tab()) {
            let Some(index) = self.prepare_tab_replacement(pane, target) else {
                self.close_tab_menu();
                return None;
            };
            let tab_id = self.win.allocate_tab_id();
            let tab = Tab::new(tab_id, TabKind::Notepad);
            self.win.layout.set_focus(pane);
            let inserted = self.commit_tab_replacement(pane, target, index, tab)?;
            self.win.notepads.insert(inserted, doc);
            self.win.empty_notepads.remove(&pane);
            if missing {
                self.feedback = Some(format!("Note file missing or unreadable · {doc_title}"));
            }
            return Some(inserted);
        }
        self.ensure_strip(pane);
        if missing {
            self.feedback = Some(format!("Note file missing or unreadable · {doc_title}"));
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
        let index = self.prepare_tab_replacement(pane, target)?;
        let tab_id = self.win.allocate_tab_id();
        let tab = Tab::new(tab_id, TabKind::Notepad);
        self.win.layout.set_focus(pane);
        let inserted = self.commit_tab_replacement(pane, target, index, tab)?;
        self.win.notepads.insert(
            inserted,
            NotepadDoc::new_persistent(NoteId::generate(), "Notepad".to_owned()),
        );
        self.win.empty_notepads.remove(&pane);
        Some(inserted)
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
