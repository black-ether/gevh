use super::workspace::{SessionSource, StaticSession};
use super::{pane, App, ShellId};
use crate::{
    bsp::Dir,
    pty::PtyTab,
    session::{
        gev,
        live::{Reader, Update},
    },
};
use portable_pty::CommandBuilder;
use std::{
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(PartialEq)]
enum State {
    Waiting,
    Following,
    Draining,
    Ended,
    Disconnected,
}

pub(crate) struct Binding {
    shell: ShellId,
    pub(super) reader: Option<Reader>,
    harness: &'static str,
    native_id: Option<String>,
    path: Option<PathBuf>,
    state: State,
    pub(crate) status: String,
    start: Instant,
    pub(crate) seconds: u64,
}

impl Binding {
    fn waiting(shell: ShellId, harness: &'static str) -> Self {
        Self {
            shell,
            harness,
            native_id: None,
            path: None,
            reader: None,
            state: State::Waiting,
            status: "Waiting for recording".into(),
            start: Instant::now(),
            seconds: 0,
        }
    }

    // Explicit registration needs no directory resolver.
    fn attach(&mut self, path: PathBuf) -> io::Result<()> {
        if self.path.is_some() {
            return Err(io::Error::other("already attached"));
        }
        let source = path.clone();
        self.reader = Some(Reader::start(self.harness, move || {
            Ok(Some(source.clone()))
        })?);
        self.path = Some(path);
        self.state = State::Following;
        Ok(())
    }
}

impl App {
    pub fn launch_gev(&mut self, path: &Path) -> io::Result<()> {
        if self.managed.is_some()
            || self.playback().is_some()
            || self.installed_snapshot().is_none()
        {
            return Err(io::Error::other("expected a free session workspace"));
        }
        if !path.is_file() {
            return Err(io::Error::other("expected an existing file for gev open"));
        }

        let mut command = CommandBuilder::new(if cfg!(windows) { "gev.exe" } else { "gev" });
        command.arg("open");
        command.arg(std::path::absolute(path)?);
        let root = crate::pty::pane_environment(&mut command)?.ok_or_else(|| {
            io::Error::other("existing gev logging configuration prevents private attachment")
        })?;
        self.attach_gev(command, root)
    }

    fn attach_gev(&mut self, command: CommandBuilder, root: PathBuf) -> io::Result<()> {
        let mut tab = PtyTab::spawn_command(100, 30, Path::new("gev"), command)?;
        tab.recording_root = Some(root);
        let pane = self
            .layout
            .split(self.layout.focus(), Dir::Vertical, 0.4)
            .ok_or_else(|| io::Error::other("cannot split workspace"))?;
        let shell = self.insert_shell(tab, pane);
        self.set_kind_in(pane, pane::Kind::Shell(shell));
        self.layout.set_focus(pane);
        self.managed = Some(Binding::waiting(shell, "gev"));
        Ok(())
    }

    // The PTY event loop already wakes for shell output. Scan only when
    // the workspace is free, considering all panes in the same pass.
    fn discover(&mut self) -> io::Result<Option<(ShellId, PathBuf)>> {
        let waiting = self
            .managed
            .as_ref()
            .filter(|m| m.state == State::Waiting)
            .map(|m| m.shell);
        let mut candidates = Vec::new();
        for (&id, tab) in &mut self.shells {
            if waiting.is_some_and(|owner| owner != id) {
                continue;
            }
            let Some(root) = &tab.recording_root else {
                continue;
            };
            let paths = gev::recordings(root, &tab.seen)?;
            candidates.extend(paths.into_iter().map(|path| (id, path)));
            if tab.exited() {
                tab.recording_root = None;
            }
        }
        for (id, path) in &candidates {
            self.shells.get_mut(id).unwrap().seen.insert(path.clone());
        }
        match candidates.len() {
            0 if waiting
                .is_some_and(|id| self.shells.get(&id).is_none_or(|tab| tab.exit.is_some())) =>
            {
                Err(io::Error::other("exited without recording"))
            }
            0 => Ok(None),
            1 => Ok(candidates.pop()),
            _ => Err(io::Error::other("ambiguous recordings skipped")),
        }
    }

    fn scan(&mut self) -> bool {
        if self.shells.is_empty()
            && !self
                .managed
                .as_ref()
                .is_some_and(|m| m.state == State::Waiting)
            || Instant::now() < self.next_scan
        {
            return false;
        }
        self.next_scan = Instant::now() + Duration::from_millis(250);
        match self.discover() {
            Ok(None) => return false,
            Ok(Some((shell, path))) => {
                self.register(shell, "gev", path);
            }
            Err(error) => {
                let message = format!("Recording error · {error}");
                if let Some(m) = &mut self.managed {
                    if m.status == message {
                        return false;
                    }
                    m.status = message;
                    m.state = State::Disconnected;
                } else {
                    if self.discovery_error.as_ref() == Some(&message) {
                        return false;
                    }
                    self.discovery_error = Some(message);
                }
            }
        }
        true
    }

    fn register(&mut self, shell: ShellId, harness: &'static str, path: PathBuf) {
        if self
            .managed
            .as_ref()
            .is_some_and(|m| m.reader.is_some() || m.path.as_ref() == Some(&path))
        {
            return;
        }
        let mut binding = Binding::waiting(shell, harness);
        if let Some(previous) = &self.managed {
            if previous.state == State::Waiting && previous.shell == shell {
                binding.start = previous.start;
            }
        }
        if let Err(error) = binding.attach(path) {
            binding.state = State::Disconnected;
            binding.status = format!("Recording error · {error}");
        }
        self.discovery_error = None;
        self.managed = Some(binding);
        // Projection IDs can repeat across recordings. Reset only
        // recording-local state, keeping layout, modes and Live views.
        self.clear_text_selection();
        self.context_drag = None;
        {
            // A new recording drops every view's positions, keeping modes and Follow.
            for id in self.views.ids().collect::<Vec<_>>() {
                let follow = self.views.get(id).follow;
                self.views.get_mut(id).reset_for_replacement(follow);
            }
        }
        for detail in self.details.values_mut() {
            detail.pinned = None;
            detail.viewport = Default::default();
        }
        // The attached recording becomes the workspace's session: a fresh record
        // replaces the previous one, starting from an empty installed snapshot.
        self.ws.install(SessionSource::Static(StaticSession {
            snapshot: Default::default(),
        }));
        self.sync_wall();
    }

    pub(super) fn poll_managed(&mut self) -> bool {
        let Some(m) = &mut self.managed else {
            return self.installed_snapshot().is_none() && self.playback().is_none() && self.scan();
        };
        let Some(reader) = &m.reader else {
            return self.scan();
        };
        if m.state == State::Following && self.shells.get_mut(&m.shell).is_none_or(PtyTab::exited) {
            // Loss of a pane ends observation, never proves harness completion.
            reader.finish();
            m.state = State::Draining;
        }
        let elapsed = m.start.elapsed().as_secs();
        let changed = m.seconds != elapsed;
        m.seconds = elapsed;
        let Some(update) = reader.take() else {
            return changed;
        };
        let session = match update {
            Update::Snapshot(s) => {
                if m.state == State::Following && m.harness == "gev" && gev::ended(&s) {
                    reader.finish();
                    m.state = State::Draining;
                }
                m.status = "Monitoring".into();
                s
            }
            Update::Finished(s, partial) => {
                m.reader = None;
                m.status = if m.harness == "gev"
                    && !partial
                    && gev::ended(&s)
                    && !s
                        .diagnostics
                        .iter()
                        .any(|(_, msg)| msg == "malformed record")
                {
                    m.state = State::Ended;
                    "Session ended"
                } else {
                    m.state = State::Disconnected;
                    "Disconnected · incomplete recording"
                }
                .into();
                s
            }
            Update::Error(error) => {
                m.reader = None;
                m.state = State::Disconnected;
                m.status = format!("Recording error · {error}");
                return true;
            }
        };
        m.native_id.clone_from(&session.session_id);
        self.install_snapshot(session);
        self.sync_wall();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use std::{thread, time::Duration};
    fn until(app: &mut App, ready: impl Fn(&App) -> bool) {
        let start = Instant::now();
        while !ready(app) {
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "{}",
                app.managed.as_ref().map_or("no binding", |m| &m.status)
            );
            thread::sleep(Duration::from_millis(16));
            app.tick();
        }
    }

    fn ordinary(app: &mut App) -> (ShellId, PathBuf) {
        let pane = app
            .layout
            .split(app.layout.focus(), Dir::Vertical, 0.5)
            .unwrap();
        app.layout.set_focus(pane);
        let mut cmd = CommandBuilder::new(if cfg!(windows) { "cmd.exe" } else { "/bin/sh" });
        cmd.env_remove("GEV_AI_LOG_DIR");
        cmd.env("GEV_CONFIG_DIR", crate::pty::launch_root().unwrap());
        let root = crate::pty::pane_environment(&mut cmd).unwrap().unwrap();
        let mut tab = PtyTab::spawn_command(90, 30, Path::new("shell"), cmd).unwrap();
        tab.recording_root = Some(root.clone());
        let id = app.insert_shell(tab, pane);
        app.set_kind(pane::Kind::Shell(id));
        (id, root)
    }

    fn recording(root: &Path, name: &str) -> PathBuf {
        let dir = root.join(name);
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("events.jsonl");
        std::fs::write(
            &path,
            format!("{{\"kind\":\"session_start\",\"session_id\":\"{name}\"}}\n"),
        )
        .unwrap();
        path
    }

    // Attaching a different live recording replaces the model under every view. Anything
    // that names the old recording's slots goes; the display mode, the brick size and
    // Follow are the view's own preferences and stay.
    //
    // The binding's shell id is only a label here: the reset is what this test is about,
    // so no child process is spawned and the test stays independent of PTY launch.
    #[test]
    fn attaching_a_different_recording_drops_positions_that_name_the_old_one() {
        use crate::app::DetailId;
        use crate::layout::Size;
        use crate::session_view::SavedWall;
        use std::io::Write;
        let mut app = App::new();
        let root = crate::pty::launch_root().unwrap();
        let shell = ShellId(0);
        let first = recording(&root, "first");
        app.register(shell, "gev", first.clone());
        until(&mut app, |a| {
            a.managed.as_ref().is_some_and(|m| m.reader.is_some())
        });
        // Finish the first recording so its reader releases the binding.
        std::fs::OpenOptions::new()
            .append(true)
            .open(&first)
            .unwrap()
            .write_all(b"{\"kind\":\"session_end\"}\n")
            .unwrap();
        until(&mut app, |a| {
            a.managed.as_ref().is_some_and(|m| m.reader.is_none())
        });

        // A Context inspection position and a saved Execution position, both naming the
        // recording that is about to be detached.
        let stale = DetailId::Imported("stale-activity".into());
        {
            let view = app.view_mut();
            view.in_context = true;
            view.size = Size::Large;
            view.left = 6;
            view.context_panned = true;
            view.other_wall = Some(SavedWall {
                selected: Some(stale.clone()),
                anchor: Some((stale.clone(), 4)),
                scroll: 9,
                follow: false,
            });
            view.wall_anchor = Some((stale, 2));
            view.reveal_mapped = true;
        }

        let second = recording(&root, "second");
        app.register(shell, "gev", second);

        let view = app.view();
        assert!(view.in_context, "the replacement changed the display mode");
        assert_eq!(
            view.size,
            Size::Large,
            "the replacement changed the brick size"
        );
        assert_eq!(view.left, 0, "a Context pan survived the replacement");
        assert!(!view.context_panned);
        assert!(
            view.other_wall.is_none(),
            "a saved mode position survived the replacement"
        );
        assert!(view.wall_anchor.is_none());
        assert!(!view.reveal_mapped);
    }

    #[test]
    #[ignore = "requires Python 3 on PATH and a VT-capable native PTY"]
    fn terminal_input_bytes() {
        use crossterm::event::{MouseButton::Left, MouseEvent, MouseEventKind::*};
        use ratatui::{backend::TestBackend, Terminal};
        use std::io::Write;
        let mut app = App::new();
        app.open_prompt_workspace();
        let other = app.layout.focus();
        let pane = app.layout.split(other, Dir::Horizontal, 0.5).unwrap();
        let root = crate::pty::launch_root().unwrap();
        let path = root.join("bytes");
        let mut cmd = CommandBuilder::new(if cfg!(windows) {
            "python.exe"
        } else {
            "python3"
        });
        cmd.args([
            "-c",
            r#"import sys,os
if os.name=='nt':
 import ctypes
 k=ctypes.windll.kernel32
 assert k.SetConsoleMode(k.GetStdHandle(-10),512)
 assert k.SetConsoleMode(k.GetStdHandle(-11),7)
else:
 import tty
 tty.setraw(0)
with open(sys.argv[1],'wb',buffering=0) as out:
 print('\x1b[?1003h\x1b[?1006h\x1b[?2004h\x1b[?1h'+'READY\n'*60,flush=True)
 while True:
  data=os.read(0,1024)
  if not data:break
  out.write(data)
"#,
        ]);
        cmd.arg(&path);
        let mut tab = PtyTab::spawn_command(100, 30, Path::new("python"), cmd).unwrap();
        tab.recording_root = Some(root.clone());
        let id = app.insert_shell(tab, pane);
        app.set_kind_in(pane, pane::Kind::Shell(id));
        app.layout.set_focus(pane);
        until(&mut app, |a| {
            a.shells[&id].screen_snapshot().lines.iter().any(|l| {
                l.iter()
                    .map(|c| c.text.as_str())
                    .collect::<String>()
                    .contains("READY")
            })
        });
        let mut term = Terminal::new(TestBackend::new(150, 40)).unwrap();
        term.draw(|f| crate::draw(f, &mut app)).unwrap();
        let rect = app
            .hits
            .text_areas
            .iter()
            .find(|a| a.pane == pane)
            .unwrap()
            .rect;
        let mouse = |a: &mut App, kind, x, y| {
            a.handle_mouse(
                MouseEvent {
                    kind,
                    column: x,
                    row: y,
                    modifiers: KeyModifiers::NONE,
                },
                20,
            )
        };
        // Scrolling the gutter then passing over the content must not lose history.
        mouse(&mut app, ScrollUp, rect.right(), rect.y);
        assert_eq!(app.shells[&id].screen_snapshot().scrollback, 3);
        mouse(&mut app, Moved, rect.x + 2, rect.y);
        assert_eq!(app.shells[&id].screen_snapshot().scrollback, 3);
        mouse(&mut app, ScrollDown, rect.right(), rect.y);
        assert_eq!(app.shells[&id].screen_snapshot().scrollback, 0);
        // Neither chrome nor a selection override should write a single byte.
        mouse(&mut app, ScrollDown, rect.x, rect.y - 1);
        for (kind, x) in [(Down(Left), 0), (Drag(Left), 4), (Up(Left), 4)] {
            app.handle_mouse(
                MouseEvent {
                    kind,
                    column: rect.x + x,
                    row: rect.y,
                    modifiers: KeyModifiers::SHIFT,
                },
                20,
            );
            term.draw(|f| crate::draw(f, &mut app)).unwrap();
        }
        assert_eq!(app.take_selection_copy(), Some("READY"));
        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL), 20);
        assert_eq!(app.take_selection_copy(), Some("READY"));
        app.layout.set_focus(other);
        mouse(&mut app, ScrollUp, rect.x + 1, rect.y);
        assert_eq!(app.layout.focus(), other);
        mouse(&mut app, Down(Left), rect.x, rect.y);
        assert_eq!(app.layout.focus(), pane);
        app.layout.set_focus(other);
        mouse(&mut app, Drag(Left), 0, rect.y + 1);
        mouse(&mut app, Up(Left), 0, rect.y + 2);
        app.layout.set_focus(pane);
        let key = |a: &mut App, code| a.handle_key(KeyEvent::new(code, KeyModifiers::NONE), 20);
        key(&mut app, KeyCode::Up);
        app.handle_paste("foo\nbar");
        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL), 20);
        assert!(!app.confirm_quit);
        key(&mut app, KeyCode::Esc);
        let log = recording(&root, "child");
        until(&mut app, |a| {
            a.managed
                .as_ref()
                .is_some_and(|m| m.state == State::Following)
        });
        key(&mut app, KeyCode::Esc);
        std::fs::OpenOptions::new()
            .append(true)
            .open(log)
            .unwrap()
            .write_all(b"{\"kind\":\"session_end\"}\n")
            .unwrap();
        until(&mut app, |a| {
            a.managed.as_ref().unwrap().state == State::Ended
        });
        key(&mut app, KeyCode::Esc);
        key(&mut app, KeyCode::Char('z'));
        let expected=b"\x1b[<35;3;1M\x1b[<64;2;1M\x1b[<0;1;1M\x1b[<32;1;2M\x1b[<0;1;3m\x1bOA\x1b[200~foo\nbar\x1b[201~\x03\x1b\x1b\x1bz";
        for _ in 0..100 {
            if std::fs::read(&path).unwrap().ends_with(b"z") {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(std::fs::read(&path).unwrap(), expected);
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sequential_and_disconnected() {
        use std::io::Write;
        let mut app = App::new();
        app.open_prompt_workspace();
        let (id, root) = ordinary(&mut app);
        app.tick();
        assert!(app.managed.is_none());
        let path = recording(&root, "first");
        until(&mut app, |a| {
            a.snapshot().is_some_and(|s| s.records.len() == 1)
        });
        app.register(id, "gev", path.clone());
        assert_eq!(app.snapshot().unwrap().records.len(), 1);
        let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
        file.write_all(b"{\"kind\":\"session_end\"").unwrap();
        thread::sleep(Duration::from_millis(400));
        app.tick();
        assert!(app.managed.as_ref().unwrap().state == State::Following);
        file.write_all(b"}\n").unwrap();
        until(&mut app, |a| {
            a.managed.as_ref().unwrap().state == State::Ended
        });
        assert!(!app.shells.get_mut(&id).unwrap().exited());
        assert!(app.discover().unwrap().is_none());
        assert_eq!(app.snapshot().unwrap().records.len(), 2);
        recording(&root, "second");
        until(&mut app, |a| {
            a.managed.as_ref().unwrap().native_id.as_deref() == Some("second")
        });
        assert_eq!(app.snapshot().unwrap().records.len(), 1);
        app.close_focused_pane();
        until(&mut app, |a| a.managed.as_ref().unwrap().reader.is_none());
        assert!(app.managed.unwrap().state == State::Disconnected);
        assert!(app.shells.is_empty());
    }

    #[test]
    #[ignore = "release directory polling cost"]
    fn discovery_cost() {
        let mut app = App::new();
        let (_, root) = ordinary(&mut app);
        for count in [0, 10] {
            for i in 0..count {
                recording(&root, &i.to_string());
            }
            let _ = app.discover();
            let start = Instant::now();
            for _ in 0..2000 {
                assert!(app.discover().unwrap().is_none());
            }
            eprintln!("{count} seen, {:?} per scan", start.elapsed() / 2000);
        }
    }

    #[test]
    fn discovery_boundary() {
        let root = crate::pty::launch_root().unwrap();
        let seen = Default::default();
        let child = root.join("child");
        std::fs::create_dir(&child).unwrap();
        recording(&child, "nested");
        std::fs::write(root.join("events.jsonl"), "{}").unwrap();
        let file = child.join("events.jsonl");
        std::fs::write(&file, "").unwrap();
        assert!(gev::recordings(&root, &seen).unwrap().is_empty());
        std::fs::write(&file, "{}\n").unwrap();
        assert_eq!(gev::recordings(&root, &seen).unwrap(), vec![file]);
        let invalid = root.join("invalid/events.jsonl");
        std::fs::create_dir_all(invalid).unwrap();
        assert!(gev::recordings(&root, &seen).is_err());
    }

    #[test]
    fn competing_panes() {
        let mut app = App::new();
        let (id, a) = ordinary(&mut app);
        let (_, b) = ordinary(&mut app);
        recording(&a, "a");
        recording(&b, "b");
        app.tick();
        assert!(app.discovery_error.as_ref().unwrap().contains("ambiguous"));
        assert!(app.managed.is_none());
        assert!(app.discover().unwrap().is_none());
        recording(&a, "one");
        recording(&a, "two");
        assert!(app.discover().is_err());
        recording(&a, "active");
        until(&mut app, |a| {
            a.snapshot().is_some_and(|s| s.records.len() == 1)
        });
        recording(&b, "other");
        thread::sleep(Duration::from_millis(350));
        app.tick();
        assert_eq!(app.managed.as_ref().unwrap().shell, id);
        assert_eq!(
            app.snapshot().unwrap().session_id.as_deref(),
            Some("active")
        );
    }

    #[test]
    #[ignore = "requires installed gev with environment-enabled editor"]
    fn installed_gev_ordinary() {
        let mut app = App::new();
        app.open_prompt_workspace();
        app.split_focused(Dir::Vertical);
        let id = app.focused_shell_id();
        let root = app.shells[&id].recording_root.clone().unwrap();
        let key = |app: &mut App, code| app.handle_key(KeyEvent::new(code, KeyModifiers::NONE), 32);
        let mut last = None;
        thread::sleep(Duration::from_millis(1500));
        for _ in 0..2 {
            for c in "gev open Cargo.toml".chars() {
                key(&mut app, KeyCode::Char(c));
            }
            key(&mut app, KeyCode::Enter);
            thread::sleep(Duration::from_millis(1200));
            app.tick();
            assert!(app.managed.as_ref().is_none_or(|m| m.reader.is_none()));
            app.shells.get_mut(&id).unwrap().resize(106, 34);
            key(&mut app, KeyCode::Char('a'));
            until(&mut app, |a| {
                a.managed
                    .as_ref()
                    .is_some_and(|m| m.status == "Monitoring" && m.native_id.is_some())
            });
            let m = app.managed.as_ref().unwrap();
            assert_ne!(m.native_id, last);
            last = m.native_id.clone();
            assert_eq!(
                m.path.as_ref().unwrap().parent().unwrap().parent().unwrap(),
                root
            );
            assert_eq!(app.snapshot().unwrap().records[0].event, "session_start");
            app.shells.get_mut(&id).unwrap().resize(95, 32);
            key(&mut app, KeyCode::Esc);
            assert_eq!(app.kind(), pane::Kind::Shell(id));
            thread::sleep(Duration::from_millis(300));
            key(&mut app, KeyCode::Char('q'));
            until(&mut app, |a| {
                a.managed.as_ref().unwrap().state == State::Ended
            });
            assert!(!app.shells.get_mut(&id).unwrap().exited());
            thread::sleep(Duration::from_millis(500));
        }
        key(&mut app, KeyCode::Esc);
        assert_eq!(app.kind(), pane::Kind::Shell(id));
        app.handle_paste("exit");
        key(&mut app, KeyCode::Enter);
        until(&mut app, |a| a.shells[&id].exit.is_some());
    }

    #[test]
    fn growing_pty() {
        use ratatui::{backend::TestBackend, Terminal};
        use std::{fs, io::Write};
        for complete in [true, false] {
            let mut app = App::from_session(Default::default());
            app.open_prompt_workspace();
            let root = crate::pty::launch_root().unwrap();
            let dir = root.join("child");
            #[cfg(windows)]
            let cmd = {
                let mut c = CommandBuilder::new("cmd.exe");
                c.args(["/d", "/q"]);
                c
            };
            #[cfg(unix)]
            let cmd = CommandBuilder::new("/bin/sh");
            app.attach_gev(cmd, root).unwrap();
            let id = app.managed.as_ref().unwrap().shell;
            app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), 32);
            assert_eq!(app.kind(), pane::Kind::Shell(id));
            let mut term = Terminal::new(TestBackend::new(160, 55)).unwrap();
            term.draw(|f| crate::draw(f, &mut app)).unwrap();
            assert!(term.backend().to_string().contains("Waiting for recording"));
            assert!(app.hits.timeline_track.is_none() && app.hits.playback_buttons.is_empty());
            let detail = app.hits.live_buttons[0].0;
            app.toggle_live(detail);
            let base = Path::new("tests/fixtures/gev/direct");
            let log = fs::read_to_string(base.join("events.jsonl")).unwrap();
            let split = log.find("{\"duration_ms\"").unwrap();
            fs::create_dir_all(dir.join("payloads")).unwrap();
            for name in ["t1-r1-request.json", "t1-r1-response.json"] {
                fs::copy(
                    base.join("payloads").join(name),
                    dir.join("payloads").join(name),
                )
                .unwrap();
            }
            let path = dir.join("events.jsonl");
            let mut file = fs::File::create(&path).unwrap();
            file.write_all(&log.as_bytes()[..split]).unwrap();
            until(&mut app, |a| a.wall_ids().len() == 1);
            let first = app.detail_id(detail).unwrap();
            app.toggle_detail_pin(detail);
            app.toggle_wall();
            assert_eq!(app.context().rows.len(), 1);
            assert_eq!(app.context().count, 3);
            let selected = app.view().sel;
            let started = Instant::now();
            file.write_all(
                log[split..]
                    .split_inclusive('\n')
                    .next()
                    .unwrap()
                    .as_bytes(),
            )
            .unwrap();
            until(&mut app, |a| {
                a.snapshot().unwrap().activities[0].records.len() == 2
            });
            eprintln!("result observed in {:?}", started.elapsed());
            assert_eq!(app.view().sel, selected);
            assert_eq!(app.detail_id(detail), Some(first.clone()));
            assert_eq!(
                app.snapshot()
                    .unwrap()
                    .semantic()
                    .next()
                    .unwrap()
                    .duration()
                    .unwrap()
                    .0,
                Duration::from_millis(3)
            );
            term.draw(|f| crate::draw(f, &mut app)).unwrap();
            assert!(term.backend().to_string().contains("Observed"));
            app.toggle_wall();
            if complete {
                let suffix = log[split..].split_once('\n').unwrap().1;
                file.write_all(suffix.as_bytes()).unwrap();
            } else {
                let burst = "{\"kind\":\"turn_start\",\"turn_id\":1}\n".repeat(5000);
                let start = Instant::now();
                file.write_all(burst.as_bytes()).unwrap();
                app.shells.get_mut(&id).unwrap().paste("echo PTY_READY\r");
                until(&mut app, |a| {
                    a.shells[&id].screen_snapshot().lines.iter().any(|row| {
                        row.iter()
                            .map(|c| c.text.as_str())
                            .collect::<String>()
                            .trim()
                            == "PTY_READY"
                    })
                });
                eprintln!("PTY response {:?}", start.elapsed());
                until(&mut app, |a| {
                    a.snapshot().unwrap().raw_records.len() == 5004
                });
                eprintln!("{} burst bytes observed {:?}", burst.len(), start.elapsed());
                file.write_all(b"{").unwrap();
            }
            app.shells
                .get_mut(&id)
                .unwrap()
                .paste(if complete { "exit\r" } else { "exit 7\r" });
            until(&mut app, |a| a.managed.as_ref().unwrap().reader.is_none());
            assert_eq!(app.detail_id(detail), Some(first));
            let status = &app.managed.as_ref().unwrap().status;
            if complete {
                assert_eq!(status, "Session ended");
                let expected = crate::session::import("gev", &path).unwrap();
                assert_eq!(
                    serde_json::to_value(app.snapshot().unwrap()).unwrap(),
                    serde_json::to_value(expected).unwrap()
                );
            } else {
                assert!(status.starts_with("Disconnected"))
            }
        }
    }

    #[test]
    #[ignore = "requires installed gev with environment-enabled editor"]
    fn installed_gev() {
        let mut app = App::from_session(Default::default());
        app.open_prompt_workspace();
        app.launch_gev(Path::new("Cargo.toml")).unwrap();
        let id = app.managed.as_ref().unwrap().shell;
        let wait = |app: &mut App, monitor: bool| {
            for _ in 0..200 {
                thread::sleep(Duration::from_millis(30));
                app.tick();
                let m = app.managed.as_ref().unwrap();
                if (m.path.is_some() && m.reader.is_none()) || (monitor && m.status == "Monitoring")
                {
                    break;
                }
            }
        };
        thread::sleep(Duration::from_millis(900));
        app.shells.get_mut(&id).unwrap().resize(95, 32);
        app.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE), 32);
        wait(&mut app, true);
        let m = app.managed.as_ref().unwrap();
        if m.status != "Monitoring" {
            for line in app.shells[&id].screen_snapshot().lines.iter().take(5) {
                eprintln!(
                    "{}",
                    line.iter()
                        .map(|cell| cell.text.as_str())
                        .collect::<String>()
                );
            }
        }
        assert_eq!(m.status, "Monitoring");
        assert_eq!(app.snapshot().unwrap().records[0].event, "session_start");
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), 32);
        thread::sleep(Duration::from_millis(300));
        app.handle_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE), 32);
        wait(&mut app, false);
        assert_eq!(app.managed.as_ref().unwrap().status, "Session ended");
        assert!(app.managed.as_ref().unwrap().reader.is_none());
    }
}
