//! Changes tab state: background git polling, tile selection and the diff
//! popup. Rendering lives in `ui.rs`; git parsing and diff rows in
//! `crate::changes`.

use super::*;
use crate::changes::{
    build_tree, count_lines, extension_of, load_diff, repo_files, snapshot_repo, DiffDocument,
    RepoSnapshot, TreeFile, TreeNode,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::Instant;

/// How often the background thread re-runs `git status`.
const POLL_INTERVAL: Duration = Duration::from_millis(700);
/// How long a newly modified tile keeps its pop highlight.
pub(crate) const POP_DURATION: Duration = Duration::from_millis(900);

pub(crate) struct DiffPopup {
    pub(crate) path: String,
    pub(crate) status: &'static str,
    pub(crate) doc: DiffDocument,
    pub(crate) scroll: usize,
    pub(crate) h_scroll: usize,
}

struct Watch {
    root_tx: Sender<PathBuf>,
    snap_rx: Receiver<RepoSnapshot>,
}

pub(crate) struct ChangesState {
    pub(crate) snapshot: RepoSnapshot,
    /// Selected tile, named by repo-relative path so reordering keeps it.
    pub(crate) selected: Option<String>,
    /// First visible tile row; adjusted by the draw pass.
    pub(crate) scroll_rows: usize,
    /// Grid columns at the last draw, for Up/Down selection movement.
    pub(crate) cols: usize,
    pub(crate) diff: Option<DiffPopup>,
    /// Tile grid size step, 0 (compact) to 3 (extra large); info per tile
    /// grows with the step. Adjusted by the header +/− buttons or +/- keys.
    pub(crate) grid_level: u8,
    /// Diff window shows one unified column instead of side-by-side.
    pub(crate) diff_single: bool,
    /// Panel shows the dsa-style repo tree instead of the tile grid.
    pub(crate) tree_mode: bool,
    /// Filtered tree (modified extensions only), rebuilt on snapshot change
    /// while tree mode is on.
    pub(crate) tree: TreeNode,
    /// Extensions currently shown in the tree, sorted, for the footer.
    pub(crate) tree_extensions: Vec<String>,
    /// Files shown in the tree / files in the repo, for the footer.
    pub(crate) tree_shown: usize,
    pub(crate) tree_total: usize,
    /// First visible tree line; adjusted by the draw pass.
    pub(crate) tree_scroll: usize,
    /// Line-count cache: path -> (size, mtime, count).
    line_cache: HashMap<String, (u64, Option<std::time::SystemTime>, Option<u32>)>,
    /// When each path was first seen modified, for the pop highlight.
    pub(crate) popped: HashMap<String, Instant>,
    watch: Option<Watch>,
    root_sent: Option<PathBuf>,
    applied_once: bool,
    last_sync_poll: Option<Instant>,
}

impl Default for ChangesState {
    fn default() -> Self {
        Self {
            snapshot: RepoSnapshot::default(),
            selected: None,
            scroll_rows: 0,
            cols: 0,
            diff: None,
            grid_level: 1,
            diff_single: false,
            tree_mode: false,
            tree: TreeNode::default(),
            tree_extensions: Vec::new(),
            tree_shown: 0,
            tree_total: 0,
            tree_scroll: 0,
            line_cache: HashMap::new(),
            popped: HashMap::new(),
            watch: None,
            root_sent: None,
            applied_once: false,
            last_sync_poll: None,
        }
    }
}

impl App {
    /// Start the background git poller. Called by the interactive binary;
    /// tests and bench never spawn git unless they ask or open the panel.
    pub fn enable_changes_watch(&mut self) {
        if self.changes.watch.is_some() {
            return;
        }
        let (root_tx, root_rx) = channel::<PathBuf>();
        let (snap_tx, snap_rx) = channel::<RepoSnapshot>();
        std::thread::spawn(move || {
            let mut root: Option<PathBuf> = None;
            let mut last_sent: Option<RepoSnapshot> = None;
            loop {
                match root_rx.recv_timeout(POLL_INTERVAL) {
                    Ok(new_root) => root = Some(new_root),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                let Some(current) = &root else { continue };
                let snapshot = snapshot_repo(current);
                if last_sent.as_ref() != Some(&snapshot) {
                    if snap_tx.send(snapshot.clone()).is_err() {
                        break;
                    }
                    last_sent = Some(snapshot);
                }
            }
        });
        self.changes.watch = Some(Watch { root_tx, snap_rx });
        self.changes.root_sent = None;
    }

    /// Which repository the panel watches: explicit override, then the
    /// inspected session's recorded repository, then the launch directory.
    fn changes_root(&self) -> PathBuf {
        if let Some(dir) = std::env::var_os("GEVH_CHANGES_REPO") {
            if !dir.is_empty() {
                return PathBuf::from(dir);
            }
        }
        if let Some(repository) = self
            .inspected_record()
            .and_then(|record| record.repository().repository().cloned())
        {
            if let Some(root) = repository.root.filter(|root| !root.is_empty()) {
                return PathBuf::from(root);
            }
            if let Some(dir) = repository.working_dir.filter(|dir| !dir.is_empty()) {
                return PathBuf::from(dir);
            }
        }
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    }

    pub(crate) fn changes_watch_enabled(&self) -> bool {
        self.changes.watch.is_some()
    }

    pub(crate) fn changes_count(&self) -> usize {
        self.changes.snapshot.files.len() + self.changes.snapshot.truncated
    }

    fn changes_panel_visible(&self) -> bool {
        self.win
            .tabs
            .keys()
            .any(|&pane| self.kind_in(pane) == pane::Kind::Changes)
    }

    /// Drain the poller (or poll synchronously while the panel is visible
    /// and no watcher runs). Returns whether anything visible changed.
    pub(crate) fn poll_changes(&mut self) -> bool {
        let mut changed = false;
        if self.changes.watch.is_some() {
            let root = self.changes_root();
            if self.changes.root_sent.as_ref() != Some(&root) {
                if let Some(watch) = &self.changes.watch {
                    let _ = watch.root_tx.send(root.clone());
                }
                self.changes.root_sent = Some(root);
            }
            let mut latest = None;
            if let Some(watch) = &self.changes.watch {
                while let Ok(snapshot) = watch.snap_rx.try_recv() {
                    latest = Some(snapshot);
                }
            }
            if let Some(snapshot) = latest {
                changed |= self.apply_changes_snapshot(snapshot);
            }
        } else if self.changes_panel_visible()
            && self
                .changes
                .last_sync_poll
                .is_none_or(|at| at.elapsed() >= POLL_INTERVAL)
        {
            self.changes.last_sync_poll = Some(Instant::now());
            let snapshot = snapshot_repo(&self.changes_root());
            changed |= self.apply_changes_snapshot(snapshot);
        }
        // The pop highlight fades in steps; keep redrawing while it lasts.
        let now = Instant::now();
        self.changes
            .popped
            .retain(|_, at| now.duration_since(*at) < POP_DURATION);
        changed || !self.changes.popped.is_empty()
    }

    pub(crate) fn apply_changes_snapshot(&mut self, snapshot: RepoSnapshot) -> bool {
        if snapshot == self.changes.snapshot && self.changes.applied_once {
            return false;
        }
        let previous = std::mem::replace(&mut self.changes.snapshot, snapshot);
        let first = !self.changes.applied_once;
        self.changes.applied_once = true;
        if !first && previous.error.is_none() && previous.root == self.changes.snapshot.root {
            let known: std::collections::HashSet<&str> = previous
                .files
                .iter()
                .map(|file| file.path.as_str())
                .collect();
            for file in &self.changes.snapshot.files {
                if !known.contains(file.path.as_str()) {
                    self.changes
                        .popped
                        .insert(file.path.clone(), Instant::now());
                }
            }
        }
        // Keep the selection on its file; fall back to the first tile.
        let files = &self.changes.snapshot.files;
        if self
            .changes
            .selected
            .as_ref()
            .is_none_or(|path| !files.iter().any(|file| &file.path == path))
        {
            self.changes.selected = files.first().map(|file| file.path.clone());
        }
        // A diff window open on a file that changed again reloads in place,
        // keeping its scroll position.
        if let Some(popup) = &self.changes.diff {
            let path = popup.path.clone();
            let before = previous.files.iter().find(|file| file.path == path);
            let after = self
                .changes
                .snapshot
                .files
                .iter()
                .find(|file| file.path == path);
            if before != after {
                let root = self.changes.snapshot.root.clone();
                let (doc, status) = match after {
                    Some(file) => (load_diff(&root, file), file.status_label()),
                    None => (DiffDocument::default(), "clean"),
                };
                if let Some(popup) = &mut self.changes.diff {
                    popup.doc = doc;
                    popup.status = status;
                }
            }
        }
        if self.changes.tree_mode {
            self.refresh_changes_tree();
        }
        true
    }

    /// Switch the panel between tile grid and dsa-style tree.
    pub(crate) fn toggle_changes_tree(&mut self) {
        self.changes.tree_mode = !self.changes.tree_mode;
        self.changes.tree_scroll = 0;
        if self.changes.tree_mode {
            self.refresh_changes_tree();
        }
    }

    /// Rebuild the tree: every repo file whose extension appears among the
    /// modified files, modified ones marked. Other extensions are filtered
    /// out entirely.
    pub(crate) fn refresh_changes_tree(&mut self) {
        let snapshot = &self.changes.snapshot;
        if snapshot.error.is_some() || snapshot.root.as_os_str().is_empty() {
            self.changes.tree = TreeNode::default();
            self.changes.tree_extensions = Vec::new();
            self.changes.tree_shown = 0;
            self.changes.tree_total = 0;
            return;
        }
        let root = snapshot.root.clone();
        let mut extensions: Vec<String> = snapshot
            .files
            .iter()
            .map(|file| extension_of(&file.path))
            .collect();
        extensions.sort();
        extensions.dedup();
        let modified: HashMap<String, usize> = snapshot
            .files
            .iter()
            .enumerate()
            .map(|(index, file)| (file.path.clone(), index))
            .collect();
        let modified_paths: Vec<String> = snapshot
            .files
            .iter()
            .map(|file| file.path.clone())
            .collect();
        let mut paths = repo_files(&root);
        let total = paths.len();
        // Modified files always appear, even when git no longer lists them
        // (staged deletions) or the cap cut them off.
        for path in &modified_paths {
            if !paths.contains(path) {
                paths.push(path.clone());
            }
        }
        let mut shown: Vec<TreeFile> = Vec::new();
        for path in paths {
            if !extensions.contains(&extension_of(&path)) {
                continue;
            }
            let lines = self.cached_line_count(&root, &path);
            shown.push(TreeFile {
                modified: modified.get(path.as_str()).copied(),
                path,
                lines,
            });
            if shown.len() >= 3000 {
                break;
            }
        }
        self.changes.tree_shown = shown.len();
        self.changes.tree_total = total;
        self.changes.tree_extensions = extensions;
        self.changes.tree = build_tree(&shown);
    }

    fn cached_line_count(&mut self, root: &std::path::Path, path: &str) -> Option<u32> {
        let full = root.join(path);
        let meta = std::fs::metadata(&full).ok();
        let key = (
            meta.as_ref().map_or(0, |meta| meta.len()),
            meta.and_then(|meta| meta.modified().ok()),
        );
        if let Some(&(size, mtime, count)) = self.changes.line_cache.get(path) {
            if (size, mtime) == key {
                return count;
            }
        }
        let count = count_lines(&full);
        self.changes
            .line_cache
            .insert(path.to_owned(), (key.0, key.1, count));
        count
    }

    pub(crate) fn selected_changes_index(&self) -> Option<usize> {
        let selected = self.changes.selected.as_ref()?;
        self.changes
            .snapshot
            .files
            .iter()
            .position(|file| &file.path == selected)
    }

    pub(crate) fn move_changes_selection(&mut self, delta: isize) {
        if self.changes.tree_mode {
            let mut order = Vec::new();
            self.changes.tree.modified_order(&mut order);
            if order.is_empty() {
                return;
            }
            let current = self
                .changes
                .selected
                .as_ref()
                .and_then(|path| order.iter().position(|entry| entry == path))
                .unwrap_or(0) as isize;
            let next = (current + delta).clamp(0, order.len() as isize - 1) as usize;
            self.changes.selected = Some(order[next].clone());
            return;
        }
        let files = &self.changes.snapshot.files;
        if files.is_empty() {
            return;
        }
        let current = self.selected_changes_index().unwrap_or(0) as isize;
        let next = (current + delta).clamp(0, files.len() as isize - 1) as usize;
        self.changes.selected = Some(files[next].path.clone());
    }

    pub(crate) fn open_changes_diff_at(&mut self, index: usize) {
        let Some(file) = self.changes.snapshot.files.get(index).cloned() else {
            return;
        };
        self.changes.selected = Some(file.path.clone());
        let doc = load_diff(&self.changes.snapshot.root, &file);
        self.changes.diff = Some(DiffPopup {
            path: file.path.clone(),
            status: file.status_label(),
            doc,
            scroll: 0,
            h_scroll: 0,
        });
    }

    /// Step the tile grid size (and with it the info per tile) up or down.
    pub(crate) fn adjust_changes_grid(&mut self, delta: i8) {
        self.changes.grid_level =
            (i16::from(self.changes.grid_level) + i16::from(delta)).clamp(0, 3) as u8;
    }

    pub(crate) fn refresh_changes_now(&mut self) {
        if let Some(watch) = &self.changes.watch {
            // The poller re-runs git on every root message, same root or not.
            let root = self.changes_root();
            let _ = watch.root_tx.send(root.clone());
            self.changes.root_sent = Some(root);
        } else {
            self.changes.last_sync_poll = Some(Instant::now());
            let snapshot = snapshot_repo(&self.changes_root());
            self.apply_changes_snapshot(snapshot);
        }
    }

    /// Open the diffed file in the configured editor (Settings / Editor).
    pub(crate) fn open_diff_in_editor(&mut self) {
        if let Some(popup) = &self.changes.diff {
            let path = popup.path.clone();
            self.open_file_in_editor(&path);
        }
    }

    /// Open a repo-relative file directly in the configured editor
    /// (Settings / Editor): the system default app for the file, or the
    /// custom editor path.
    pub(crate) fn open_file_in_editor(&mut self, path: &str) {
        let file = self.changes.snapshot.root.join(path);
        if !file.exists() {
            self.feedback = Some(format!(
                "Cannot edit {path}: file does not exist (deleted?)"
            ));
            return;
        }
        let (program, args) = match editor_command(
            self.editor_mode,
            &self.editor_path,
            &file,
            std::env::consts::OS,
        ) {
            Ok(command) => command,
            Err(error) => {
                self.feedback = Some(format!("Cannot edit: {error}"));
                return;
            }
        };
        // Detached: the editor outlives the popup and gevh itself, and its
        // stdio must not fight the TUI for the terminal.
        match std::process::Command::new(&program)
            .args(&args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            Ok(_) => {
                self.feedback = Some(match self.editor_mode {
                    EditorMode::Default => format!("Opened {path} in the default app"),
                    EditorMode::Custom => format!("Opened {path} in {}", self.editor_path),
                });
            }
            Err(error) => {
                self.feedback = Some(format!("Cannot open editor {program}: {error}"));
            }
        }
    }

    /// Keys while the diff window is open. Returns true when consumed;
    /// anything else (quit, splits, ...) keeps its global meaning.
    pub(crate) fn handle_diff_key(&mut self, key: KeyEvent) -> bool {
        if key.code == KeyCode::Char('e') {
            self.open_diff_in_editor();
            return true;
        }
        if key.code == KeyCode::Char('v') {
            self.changes.diff_single = !self.changes.diff_single;
            return true;
        }
        let Some(popup) = &mut self.changes.diff else {
            return false;
        };
        let page = 20usize;
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => self.changes.diff = None,
            KeyCode::Down | KeyCode::Char('j') => popup.scroll += 1,
            KeyCode::Up | KeyCode::Char('k') => popup.scroll = popup.scroll.saturating_sub(1),
            KeyCode::PageDown | KeyCode::Char(' ') => popup.scroll += page,
            KeyCode::PageUp => popup.scroll = popup.scroll.saturating_sub(page),
            KeyCode::Home | KeyCode::Char('g') => popup.scroll = 0,
            KeyCode::End | KeyCode::Char('G') => popup.scroll = usize::MAX / 2,
            KeyCode::Right | KeyCode::Char('l') => popup.h_scroll += 8,
            KeyCode::Left | KeyCode::Char('h') => popup.h_scroll = popup.h_scroll.saturating_sub(8),
            _ => return false,
        }
        true
    }

    /// Keys while the Changes panel itself is focused.
    pub(crate) fn handle_changes_key(&mut self, key: KeyEvent) -> bool {
        if key.code == KeyCode::Char('g') {
            self.toggle_changes_tree();
            return true;
        }
        let cols = if self.changes.tree_mode {
            1
        } else {
            self.changes.cols.max(1) as isize
        };
        match key.code {
            KeyCode::Right | KeyCode::Char('l') => self.move_changes_selection(1),
            KeyCode::Left | KeyCode::Char('h') => self.move_changes_selection(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_changes_selection(cols),
            KeyCode::Up | KeyCode::Char('k') => self.move_changes_selection(-cols),
            // Enter and Space open the file directly; click pops its diff.
            KeyCode::Enter | KeyCode::Char(' ') => {
                if let Some(path) = self.changes.selected.clone() {
                    self.open_file_in_editor(&path);
                }
            }
            KeyCode::Char('r') => self.refresh_changes_now(),
            KeyCode::Char('+') | KeyCode::Char('=') => self.adjust_changes_grid(1),
            KeyCode::Char('-') | KeyCode::Char('_') => self.adjust_changes_grid(-1),
            KeyCode::Home => self.move_changes_selection(isize::MIN / 2),
            KeyCode::End => self.move_changes_selection(isize::MAX / 2),
            _ => return false,
        }
        true
    }
}

/// The program + arguments that open `file` for editing. Pure so every
/// platform's default-opener spelling is testable anywhere. `os` is
/// `std::env::consts::OS` ("windows" / "macos" / "linux" / ...).
pub(crate) fn editor_command(
    mode: EditorMode,
    editor_path: &str,
    file: &std::path::Path,
    os: &str,
) -> Result<(String, Vec<String>), String> {
    let file = file.to_string_lossy().into_owned();
    match mode {
        EditorMode::Custom => {
            let program = editor_path.trim();
            if program.is_empty() {
                return Err("custom editor path is empty — set it in Settings / Editor".to_owned());
            }
            // The whole string is the program path (spaces allowed); the
            // file travels as one argument.
            Ok((program.to_owned(), vec![file]))
        }
        EditorMode::Default => Ok(match os {
            // `start` resolves the file association; the empty title keeps a
            // quoted path from being taken as the window title.
            "windows" => (
                "cmd".to_owned(),
                vec!["/C".to_owned(), "start".to_owned(), String::new(), file],
            ),
            "macos" => ("open".to_owned(), vec![file]),
            _ => ("xdg-open".to_owned(), vec![file]),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changes::ChangedFile;

    fn snapshot(paths: &[&str]) -> RepoSnapshot {
        RepoSnapshot {
            root: PathBuf::from("/repo"),
            branch: Some("main".to_owned()),
            files: paths
                .iter()
                .map(|path| ChangedFile {
                    path: (*path).to_owned(),
                    index: ' ',
                    worktree: 'M',
                    ..ChangedFile::default()
                })
                .collect(),
            truncated: 0,
            error: None,
        }
    }

    #[test]
    fn selection_follows_its_file_and_new_files_pop() {
        let mut app = App::new();
        assert!(app.apply_changes_snapshot(snapshot(&["a.rs", "b.rs"])));
        assert_eq!(app.changes.selected.as_deref(), Some("a.rs"));
        assert!(app.changes.popped.is_empty(), "first snapshot does not pop");
        app.move_changes_selection(1);
        assert_eq!(app.changes.selected.as_deref(), Some("b.rs"));
        // Reorder plus a new file: selection stays, the new file pops.
        assert!(app.apply_changes_snapshot(snapshot(&["c.rs", "b.rs", "a.rs"])));
        assert_eq!(app.changes.selected.as_deref(), Some("b.rs"));
        assert!(app.changes.popped.contains_key("c.rs"));
        // Selected file disappears: fall back to the first tile.
        assert!(app.apply_changes_snapshot(snapshot(&["a.rs"])));
        assert_eq!(app.changes.selected.as_deref(), Some("a.rs"));
        // Identical snapshot is not a change.
        assert!(!app.apply_changes_snapshot(snapshot(&["a.rs"])));
    }

    fn frame(app: &mut App, width: u16, height: u16) -> ratatui::buffer::Buffer {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
        terminal.backend().buffer().clone()
    }

    fn frame_text(buffer: &ratatui::buffer::Buffer) -> String {
        let area = buffer.area;
        (area.y..area.bottom())
            .map(|y| {
                (area.x..area.right())
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn panel_tiles_and_diff_popup_render_from_a_real_repo() {
        let root = std::env::temp_dir().join(format!("gevh-changes-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        let git = |args: &[&str]| {
            assert!(std::process::Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(args)
                .output()
                .unwrap()
                .status
                .success());
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);
        std::fs::write(root.join("src/app.rs"), "one\nlet x = 1;\nthree\n").unwrap();
        std::fs::write(root.join("gone.txt"), "bye\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "init"]);
        std::fs::write(root.join("src/app.rs"), "one\nlet x = 2;\nthree\nfour\n").unwrap();
        std::fs::write(root.join("fresh.txt"), "new\n").unwrap();
        std::fs::remove_file(root.join("gone.txt")).unwrap();

        let snapshot = crate::changes::snapshot_repo(&root);
        assert_eq!(snapshot.error, None);
        assert_eq!(snapshot.files.len(), 3, "{snapshot:?}");
        let app_rs = snapshot
            .files
            .iter()
            .find(|file| file.path == "src/app.rs")
            .unwrap();
        assert_eq!((app_rs.additions, app_rs.deletions), (Some(2), Some(1)));

        let mut app = App::new();
        app.apply_changes_snapshot(snapshot);
        app.set_kind(pane::Kind::Changes);
        let buffer = frame(&mut app, 120, 36);
        let text = frame_text(&buffer);
        assert!(text.contains("\u{f044}"), "{text}");
        assert!(text.contains("app.rs"), "{text}");
        assert!(text.contains("fresh.txt"), "{text}");
        assert!(text.contains("gone.txt"), "{text}");
        assert!(text.contains("3 modified"), "{text}");
        // The glyph tiles and the tab badge are orange.
        let orange = ratatui::style::Color::Rgb(255, 149, 0);
        let glyph_cells = buffer
            .content
            .iter()
            .filter(|cell| cell.symbol() == "\u{f044}" && cell.fg == orange)
            .count();
        assert!(glyph_cells >= 3, "orange glyph cells: {glyph_cells}");
        // The untracked fresh.txt tile glyph is green (new file).
        let green = ratatui::style::Color::Rgb(88, 224, 138);
        assert!(
            buffer
                .content
                .iter()
                .any(|cell| cell.symbol() == "\u{f044}" && cell.fg == green),
            "new-file glyph is green"
        );

        // Click pops the side-by-side diff for the selected file
        // (Enter/Space open the file itself; covered by their own test).
        app.changes.selected = Some("src/app.rs".to_owned());
        let index = app.selected_changes_index().unwrap();
        app.open_changes_diff_at(index);
        assert!(app.changes.diff.is_some());
        let buffer = frame(&mut app, 120, 36);
        let text = frame_text(&buffer);
        assert!(text.contains("@@ -1,3 +1,4 @@"), "{text}");
        let changed_row = text
            .lines()
            .find(|line| line.contains("let x = 1;"))
            .expect("old line drawn");
        assert!(
            changed_row.contains("let x = 2;"),
            "old and new share a row: {changed_row}"
        );
        assert!(text.contains("HEAD \u{2192} working tree"), "{text}");

        // Esc closes the window, not the panel.
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), 20);
        assert!(app.changes.diff.is_none());
        assert_eq!(app.kind(), pane::Kind::Changes);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn changes_tab_survives_a_layout_round_trip() {
        let mut app = App::new();
        app.set_kind(pane::Kind::Changes);
        let saved = app.layout_preferences();
        assert!(saved.contains("changes"), "{saved}");
        let mut reopened = App::new();
        reopened.restore_layout(&saved).unwrap();
        assert_eq!(reopened.kind(), pane::Kind::Changes);
        assert_eq!(reopened.layout_preferences(), saved);
    }

    #[test]
    fn grid_level_steps_clamp_and_persist() {
        let mut app = App::new();
        assert_eq!(app.changes.grid_level, 1);
        app.adjust_changes_grid(1);
        app.adjust_changes_grid(1);
        app.adjust_changes_grid(1);
        assert_eq!(app.changes.grid_level, 3);
        app.handle_key(KeyEvent::new(KeyCode::Char('-'), KeyModifiers::NONE), 20);
        // Panel not focused: the key is not ours. Direct adjust still works.
        app.adjust_changes_grid(-1);
        assert_eq!(app.changes.grid_level, 2);
        app.changes.diff_single = true;
        let prefs = app.appearance_preferences();
        assert!(prefs.contains("changes_grid=2\n"), "{prefs}");
        assert!(prefs.contains("changes_diff_single=true\n"), "{prefs}");
        let mut reopened = App::new();
        reopened.restore_appearance(&prefs);
        assert_eq!(reopened.changes.grid_level, 2);
        assert!(reopened.changes.diff_single);
        assert_eq!(reopened.appearance_preferences(), prefs);
    }

    #[test]
    fn grid_levels_change_tile_info_and_buttons_render() {
        let mut snap = snapshot(&["src/app.rs"]);
        snap.files[0].additions = Some(5);
        snap.files[0].deletions = Some(4);
        snap.files[0].size_bytes = Some(2048);
        snap.files[0].modified = Some(std::time::SystemTime::now());
        let mut app = App::new();
        app.apply_changes_snapshot(snap);
        app.set_kind(pane::Kind::Changes);

        app.changes.grid_level = 0;
        let text = frame_text(&frame(&mut app, 120, 36));
        assert!(text.contains("app.rs"), "{text}");
        assert!(text.contains("grid"), "{text}");
        assert!(text.contains('−') && text.contains('+'), "{text}");
        assert!(
            !text.contains("modified  +5"),
            "compact hides status: {text}"
        );

        app.changes.grid_level = 3;
        let text = frame_text(&frame(&mut app, 120, 36));
        assert!(text.contains("src/app.rs"), "{text}");
        assert!(text.contains("modified  +5 −4"), "{text}");
        assert!(text.contains("2.0 KiB"), "{text}");
        assert!(text.contains("just now"), "{text}");
        assert!(text.contains("unstaged: modified"), "{text}");
        // Header buttons are hit-testable.
        assert_eq!(app.hits.changes_grid_buttons.len(), 2);
    }

    #[test]
    fn single_view_stacks_old_and_new_and_toggles_with_v() {
        let mut app = App::new();
        app.apply_changes_snapshot(snapshot(&["a.txt"]));
        app.set_kind(pane::Kind::Changes);
        app.changes.diff = Some(DiffPopup {
            path: "a.txt".to_owned(),
            status: "modified",
            doc: crate::changes::build_diff(
                "a.txt",
                b"one\nold line\nthree\n",
                b"one\nnew line\nthree\n",
            ),
            scroll: 0,
            h_scroll: 0,
        });
        let text = frame_text(&frame(&mut app, 120, 36));
        assert!(
            text.contains("side-by-side") && text.contains("single"),
            "{text}"
        );
        let row = text.lines().find(|l| l.contains("old line")).unwrap();
        assert!(row.contains("new line"), "side-by-side row: {row}");
        assert_eq!(app.hits.diff_view_buttons.len(), 2);

        app.handle_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE), 20);
        assert!(app.changes.diff_single);
        let text = frame_text(&frame(&mut app, 120, 36));
        let row = text.lines().find(|l| l.contains("old line")).unwrap();
        assert!(!row.contains("new line"), "single-view row: {row}");
        assert!(text.contains("new line"), "{text}");
    }

    #[test]
    fn tree_view_filters_extensions_and_colours_modified_green() {
        let root = std::env::temp_dir().join(format!("gevh-tree-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        let git = |args: &[&str]| {
            assert!(std::process::Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(args)
                .output()
                .unwrap()
                .status
                .success());
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);
        std::fs::write(root.join("src/app.rs"), "one\ntwo\n").unwrap();
        std::fs::write(root.join("src/ui.rs"), "a\nb\nc\n").unwrap();
        std::fs::write(root.join("src/style.css"), "x {}\n").unwrap();
        std::fs::write(root.join("notes.md"), "hi\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "init"]);
        std::fs::write(root.join("src/app.rs"), "one\ntwo\nthree\n").unwrap();
        std::fs::write(root.join("src/fresh.rs"), "new\n").unwrap();

        let mut app = App::new();
        app.apply_changes_snapshot(crate::changes::snapshot_repo(&root));
        app.set_kind(pane::Kind::Changes);
        app.handle_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE), 20);
        assert!(app.changes.tree_mode);
        let buffer = frame(&mut app, 120, 36);
        let text = frame_text(&buffer);
        assert!(text.contains("⇄ grid"), "{text}");
        assert!(text.contains("app.rs +1 −0 3L"), "{text}");
        assert!(text.contains("ui.rs 3L"), "{text}");
        assert!(!text.contains("style.css"), "css filtered out: {text}");
        assert!(!text.contains("notes.md"), "md filtered out: {text}");
        assert!(text.contains("showing .rs"), "{text}");
        assert_eq!(app.hits.changes_view_buttons.len(), 1);
        // Modified entry is orange (as in the grid), the new file green,
        // the same-extension neighbour gray.
        assert!(text.contains("fresh.rs"), "{text}");
        let green = ratatui::style::Color::Rgb(88, 224, 138);
        let orange = ratatui::style::Color::Rgb(255, 149, 0);
        assert!(buffer.content.iter().any(|cell| cell.fg == green));
        assert!(buffer.content.iter().any(|cell| cell.fg == orange));
        // Mode persists.
        let prefs = app.appearance_preferences();
        assert!(prefs.contains("changes_tree=true\n"), "{prefs}");
        let mut reopened = App::new();
        reopened.restore_appearance(&prefs);
        assert!(reopened.changes.tree_mode);
        assert_eq!(reopened.appearance_preferences(), prefs);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn editor_command_spells_each_platform_default() {
        let file = std::path::Path::new("C:\\repo\\a b.rs");
        let (program, args) = editor_command(EditorMode::Default, "", file, "windows").unwrap();
        assert_eq!(program, "cmd");
        assert_eq!(args, ["/C", "start", "", "C:\\repo\\a b.rs"]);
        let (program, args) = editor_command(EditorMode::Default, "", file, "macos").unwrap();
        assert_eq!((program.as_str(), args.len()), ("open", 1));
        let (program, _) = editor_command(EditorMode::Default, "", file, "linux").unwrap();
        assert_eq!(program, "xdg-open");
        // Custom: whole string is the program (spaces kept), file is one arg.
        let (program, args) = editor_command(
            EditorMode::Custom,
            "  C:\\Program Files\\Editor\\edit.exe ",
            file,
            "windows",
        )
        .unwrap();
        assert_eq!(program, "C:\\Program Files\\Editor\\edit.exe");
        assert_eq!(args, ["C:\\repo\\a b.rs"]);
        assert!(editor_command(EditorMode::Custom, "  ", file, "linux").is_err());
    }

    #[test]
    fn editor_settings_page_edits_path_and_persists() {
        let mut app = App::new();
        let press = |app: &mut App, code| {
            app.handle_key(KeyEvent::new(code, KeyModifiers::NONE), 24);
        };
        press(&mut app, KeyCode::F(12));
        app.settings_page = SettingsPage::Editor;
        let text = frame_text(&frame(&mut app, 100, 30));
        assert!(text.contains("Settings / Editor"), "{text}");
        assert!(text.contains("Default (system app)"), "{text}");
        assert!(text.contains("(not set)"), "{text}");

        // Type a path with a space and '='; saving switches to Custom.
        press(&mut app, KeyCode::Char('2'));
        for c in "/opt/my editor/edit=v2".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.editor_path, "/opt/my editor/edit=v2");
        assert_eq!(app.editor_mode, EditorMode::Custom);

        // Esc cancels a re-edit without touching the saved path.
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('x'));
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.editor_path, "/opt/my editor/edit=v2");
        assert!(app.settings_open, "Esc cancelled the edit, not settings");

        // 1 toggles back to Default; both fields round-trip.
        press(&mut app, KeyCode::Char('1'));
        assert_eq!(app.editor_mode, EditorMode::Default);
        let prefs = app.appearance_preferences();
        assert!(prefs.contains("editor_mode=default\n"), "{prefs}");
        assert!(
            prefs.contains("editor_path=/opt/my editor/edit=v2\n"),
            "{prefs}"
        );
        let mut reopened = App::new();
        reopened.restore_appearance(&prefs);
        assert_eq!(reopened.editor_mode, EditorMode::Default);
        assert_eq!(reopened.editor_path, "/opt/my editor/edit=v2");
        assert_eq!(reopened.appearance_preferences(), prefs);
    }

    #[test]
    fn diff_edit_button_opens_file_and_deleted_file_reports() {
        let root = std::env::temp_dir().join(format!("gevh-edit-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), "hello\n").unwrap();

        let mut app = App::new();
        let mut snap = snapshot(&["a.txt", "gone.txt"]);
        snap.root = root.clone();
        app.apply_changes_snapshot(snap);
        app.set_kind(pane::Kind::Changes);
        app.changes.diff = Some(DiffPopup {
            path: "a.txt".to_owned(),
            status: "modified",
            doc: crate::changes::build_diff("a.txt", b"hi\n", b"hello\n"),
            scroll: 0,
            h_scroll: 0,
        });
        let text = frame_text(&frame(&mut app, 120, 36));
        assert!(text.contains("✎ edit"), "{text}");
        let button = app.hits.diff_edit_button.expect("edit button drawn");

        // Custom editor = a script that records its argument.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let marker = root.join("opened.txt");
            let script = root.join("fake-editor.sh");
            std::fs::write(
                &script,
                format!("#!/bin/sh\nprintf %s \"$1\" > {}\n", marker.display()),
            )
            .unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            app.editor_mode = EditorMode::Custom;
            app.editor_path = script.to_string_lossy().into_owned();
            app.handle_mouse(
                crossterm::event::MouseEvent {
                    kind: crossterm::event::MouseEventKind::Down(
                        crossterm::event::MouseButton::Left,
                    ),
                    column: button.x + 1,
                    row: button.y,
                    modifiers: KeyModifiers::NONE,
                },
                36,
            );
            assert!(
                app.feedback
                    .as_deref()
                    .is_some_and(|f| f.starts_with("Opened a.txt")),
                "{:?}",
                app.feedback
            );
            for _ in 0..50 {
                if marker.exists() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert_eq!(
                std::fs::read_to_string(&marker).unwrap(),
                root.join("a.txt").to_string_lossy()
            );
        }

        // Deleted file: feedback, no spawn, popup stays.
        app.changes.diff.as_mut().unwrap().path = "gone.txt".to_owned();
        app.handle_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE), 20);
        assert!(
            app.feedback
                .as_deref()
                .is_some_and(|f| f.contains("does not exist")),
            "{:?}",
            app.feedback
        );
        assert!(app.changes.diff.is_some());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn click_pops_diff_and_space_or_enter_open_file_directly() {
        let root = std::env::temp_dir().join(format!("gevh-open-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/app.rs"), "one\n").unwrap();
        std::fs::write(root.join("src/ui.rs"), "two\n").unwrap();
        // The tree lists repo files via git, so make it a repo.
        for args in [&["init", "-q"][..], &["add", "."][..]] {
            assert!(std::process::Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(args)
                .output()
                .unwrap()
                .status
                .success());
        }

        // Fake editor records every file it is asked to open.
        #[cfg(unix)]
        let marker = root.join("opened.log");
        #[cfg(unix)]
        let script = root.join("fake-editor.sh");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(
                &script,
                format!("#!/bin/sh\necho \"$1\" >> {}\n", marker.display()),
            )
            .unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let mut app = App::new();
        let mut snap = snapshot(&["src/app.rs"]);
        snap.root = root.clone();
        app.apply_changes_snapshot(snap);
        app.set_kind(pane::Kind::Changes);
        #[cfg(unix)]
        {
            app.editor_mode = EditorMode::Custom;
            app.editor_path = script.to_string_lossy().into_owned();
        }
        // Windows has no fake-editor script; without this the test would
        // fall back to the Default editor and `cmd /C start` would pop a
        // real "Windows cannot find …" dialog once the temp repo is
        // cleaned up. `where` spawns, exits, and opens nothing.
        #[cfg(not(unix))]
        {
            app.editor_mode = EditorMode::Custom;
            app.editor_path = "where".to_owned();
        }
        let click = |app: &mut App, x: u16, y: u16| {
            app.handle_mouse(
                crossterm::event::MouseEvent {
                    kind: crossterm::event::MouseEventKind::Down(
                        crossterm::event::MouseButton::Left,
                    ),
                    column: x,
                    row: y,
                    modifiers: KeyModifiers::NONE,
                },
                36,
            );
        };

        // Grid: single click pops the diff.
        frame(&mut app, 120, 36);
        let (_, _, tile) = app.hits.changes_tiles[0];
        click(&mut app, tile.x + 1, tile.y + 1);
        assert_eq!(app.changes.selected.as_deref(), Some("src/app.rs"));
        assert!(app.changes.diff.is_some(), "single click pops diff");
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), 20);
        assert!(app.changes.diff.is_none());

        // Space opens the selected file directly; Enter does too.
        app.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE), 20);
        assert!(
            app.feedback
                .as_deref()
                .is_some_and(|f| f.starts_with("Opened src/app.rs")),
            "{:?}",
            app.feedback
        );
        app.feedback = None;
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 20);
        assert!(
            app.feedback
                .as_deref()
                .is_some_and(|f| f.starts_with("Opened src/app.rs")),
            "{:?}",
            app.feedback
        );
        assert!(app.changes.diff.is_none());

        // Tree: the gray same-extension neighbour opens on click
        // (it has no diff to pop).
        app.changes.tree_mode = true;
        app.refresh_changes_tree();
        frame(&mut app, 120, 36);
        let (_, path, rect) = app
            .hits
            .changes_tree_files
            .iter()
            .find(|(_, path, _)| path == "src/ui.rs")
            .cloned()
            .expect("gray neighbour is hit-testable");
        assert_eq!(path, "src/ui.rs");
        app.feedback = None;
        click(&mut app, rect.x + 1, rect.y);
        assert!(
            app.feedback
                .as_deref()
                .is_some_and(|f| f.starts_with("Opened src/ui.rs")),
            "{:?}",
            app.feedback
        );

        #[cfg(unix)]
        {
            for _ in 0..50 {
                if std::fs::read_to_string(&marker).is_ok_and(|log| log.lines().count() >= 3) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let log = std::fs::read_to_string(&marker).unwrap();
            assert_eq!(
                log.lines().collect::<Vec<_>>(),
                [
                    root.join("src/app.rs").to_string_lossy().as_ref(),
                    root.join("src/app.rs").to_string_lossy().as_ref(),
                    root.join("src/ui.rs").to_string_lossy().as_ref(),
                ]
            );
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn grid_movement_clamps() {
        let mut app = App::new();
        app.apply_changes_snapshot(snapshot(&["a", "b", "c", "d", "e"]));
        app.changes.cols = 2;
        app.handle_changes_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(app.changes.selected.as_deref(), Some("c"));
        app.handle_changes_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
        assert_eq!(app.changes.selected.as_deref(), Some("e"));
        app.handle_changes_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert_eq!(app.changes.selected.as_deref(), Some("e"));
    }
}
