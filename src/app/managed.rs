use super::workspace::{Lifecycle, LiveBinding, SessionSource};
use super::{pane, App, ShellId};
use crate::{bsp::Dir, pty::PtyTab, session::gev};
use portable_pty::CommandBuilder;
use std::{
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

impl App {
    pub fn launch_gev(&mut self, path: &Path) -> io::Result<()> {
        if self.live().is_some() || self.playback().is_some() || self.installed_snapshot().is_none()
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
            .win
            .layout
            .split(self.win.layout.focus(), Dir::Vertical, 0.4)
            .ok_or_else(|| io::Error::other("cannot split workspace"))?;
        let shell = self.insert_shell(tab, pane);
        self.set_kind_in(pane, pane::Kind::Shell(shell));
        self.win.layout.set_focus(pane);
        // The session being monitored is the one the record already owns; the
        // launch only replaces its source with a waiting live binding.
        self.ws
            .current_mut()
            .begin_live(LiveBinding::waiting(shell, "gev"));
        Ok(())
    }

    // The PTY event loop already wakes for shell output. Scan only when
    // the workspace is free, considering all panes in the same pass.
    fn discover(&mut self) -> io::Result<Option<(ShellId, PathBuf)>> {
        let waiting = self
            .live()
            .filter(|live| live.state == Lifecycle::Waiting)
            .map(|live| live.shell);
        let mut candidates = Vec::new();
        for (&id, tab) in &mut self.ws.shells {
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
            self.ws
                .shells
                .get_mut(id)
                .unwrap()
                .seen
                .insert(path.clone());
        }
        match candidates.len() {
            0 if waiting
                .is_some_and(|id| self.ws.shells.get(&id).is_none_or(|tab| tab.exit.is_some())) =>
            {
                Err(io::Error::other("exited without recording"))
            }
            0 => Ok(None),
            1 => Ok(candidates.pop()),
            _ => Err(io::Error::other("ambiguous recordings skipped")),
        }
    }

    fn scan(&mut self) -> bool {
        if self.ws.shells.is_empty()
            && !self
                .live()
                .is_some_and(|live| live.state == Lifecycle::Waiting)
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
                if let Some(live) = self.ws.current_mut().live_mut() {
                    if live.status == message {
                        return false;
                    }
                    live.status = message;
                    live.state = Lifecycle::Disconnected;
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

    pub(super) fn register(&mut self, shell: ShellId, harness: &'static str, path: PathBuf) {
        if self
            .live()
            .is_some_and(|live| live.reader.is_some() || live.path.as_ref() == Some(&path))
        {
            return;
        }
        let mut binding = LiveBinding::waiting(shell, harness);
        if let Some(previous) = self.live() {
            binding.adopt_start(previous);
        }
        // The attached recording becomes this session: from the moment of
        // attachment the workspace is in imported mode with an empty snapshot.
        binding.installed = Some(Default::default());
        if let Err(error) = binding.attach(path) {
            binding.state = Lifecycle::Disconnected;
            binding.status = format!("Recording error · {error}");
        }
        self.discovery_error = None;
        // Projection IDs can repeat across recordings. Reset only
        // recording-local state, keeping layout, modes and Live views.
        let old = self.ws.current_id();
        self.clear_text_selection();
        self.context_drag = None;
        {
            // A new recording drops positions of views bound to the replaced
            // session, keeping modes and each view's Follow preference.
            for id in self.win.views.ids().collect::<Vec<_>>() {
                if self.win.views.get(id).session == old {
                    let follow = self.win.views.get(id).follow;
                    self.win.views.get_mut(id).reset_for_replacement(follow);
                }
            }
        }
        for detail in self.win.details.values_mut() {
            if detail
                .pinned
                .as_ref()
                .is_some_and(|target| target.session == old)
            {
                detail.pinned = None;
            }
            if detail
                .viewport
                .event
                .as_ref()
                .is_none_or(|target| target.session == old)
            {
                detail.viewport = Default::default();
            }
        }
        // L4.1a keeps one current session: the live record replaces whatever the
        // workspace held. A fresh record identity belongs to the new session.
        let new = self.ws.install(SessionSource::Live(binding));
        self.rebind_views(old, new);
        self.sync_session(new);
    }

    pub(super) fn poll_managed(&mut self) -> bool {
        let Some(shell) = self.live().map(|live| live.shell) else {
            return self.installed_snapshot().is_none() && self.playback().is_none() && self.scan();
        };
        if self.live().is_some_and(|live| live.reader.is_none()) {
            return self.scan();
        }
        let shell_exited = self.ws.shells.get_mut(&shell).is_none_or(PtyTab::exited);
        let session = self.ws.current_id();
        let polled = self
            .ws
            .get_mut(session)
            .expect("the current record exists")
            .live_mut()
            .expect("the recorded source is live")
            .poll(shell_exited);
        if polled.installed {
            self.sync_session(session);
        }
        polled.changed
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
                app.live().map_or("no binding", |m| &m.status)
            );
            thread::sleep(Duration::from_millis(16));
            app.tick();
        }
    }

    fn ordinary(app: &mut App) -> (ShellId, PathBuf) {
        let pane = app
            .win
            .layout
            .split(app.win.layout.focus(), Dir::Vertical, 0.5)
            .unwrap();
        app.win.layout.set_focus(pane);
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
        until(&mut app, |a| a.live().is_some_and(|m| m.reader.is_some()));
        // Finish the first recording so its reader releases the binding.
        std::fs::OpenOptions::new()
            .append(true)
            .open(&first)
            .unwrap()
            .write_all(b"{\"kind\":\"session_end\"}\n")
            .unwrap();
        until(&mut app, |a| a.live().is_some_and(|m| m.reader.is_none()));

        // A Context inspection position and a saved Execution position, both naming the
        // recording that is about to be detached.
        let stale = crate::app::DetailTarget::new(
            app.current_session_id(),
            DetailId::Imported("stale-activity".into()),
        );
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
    fn monitoring_continues_while_detached_and_after_reattachment() {
        use std::io::Write;
        let mut app = App::new();
        app.open_prompt_workspace();
        let (id, root) = ordinary(&mut app);
        let pane = app.win.layout.focus();
        assert_eq!(app.kind(), pane::Kind::Shell(id));
        let path = recording(&root, "live");
        app.register(id, "gev", path.clone());
        until(&mut app, |a| {
            a.snapshot().is_some_and(|s| s.records.len() == 1)
        });
        assert!(app
            .live()
            .is_some_and(|m| m.state == Lifecycle::Following && m.shell == id));

        assert!(app.detach_active_terminal(pane));
        assert_eq!(app.detached_terminals(), [id]);
        assert!(!app.tab_is_open(pane, pane::Kind::Shell(id)));
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        file.write_all(
            b"{\"kind\":\"turn_start\",\"question\":\"detached\",\"target\":{\"breadcrumb\":\"\",\"kind\":\"document\",\"ranges\":[]},\"ts\":\"2026-12-15T00:00:00.000Z\",\"turn_id\":1}\n",
        )
        .unwrap();
        until(&mut app, |a| {
            a.snapshot().is_some_and(|s| s.turns.len() == 1)
        });
        assert!(app
            .live()
            .is_some_and(|m| m.state == Lifecycle::Following && m.shell == id));
        assert!(app.ws.shells.contains_key(&id));

        assert!(app.attach_terminal(id));
        assert!(app.tab_is_open(pane, pane::Kind::Shell(id)));
        assert!(app.detached_terminals().is_empty());
        assert_eq!(app.live().unwrap().shell, id);
        file.write_all(b"{\"kind\":\"session_end\"}\n").unwrap();
        until(&mut app, |a| {
            a.live().is_some_and(|m| m.state == Lifecycle::Ended)
        });
        assert!(app.snapshot().is_some_and(|s| s.records.len() == 2));
        assert!(app.ws.shells.contains_key(&id));
        assert!(!app.ws.shells.get_mut(&id).unwrap().exited());
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires Python 3 on PATH and a VT-capable native PTY"]
    fn terminal_input_bytes() {
        use crossterm::event::{MouseButton::Left, MouseEvent, MouseEventKind::*};
        use ratatui::{backend::TestBackend, Terminal};
        use std::io::Write;
        let mut app = App::new();
        app.open_prompt_workspace();
        let other = app.win.layout.focus();
        let pane = app.win.layout.split(other, Dir::Horizontal, 0.5).unwrap();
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
        app.win.layout.set_focus(pane);
        until(&mut app, |a| {
            a.ws.shells[&id].screen_snapshot().lines.iter().any(|l| {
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
        assert_eq!(app.ws.shells[&id].screen_snapshot().scrollback, 3);
        mouse(&mut app, Moved, rect.x + 2, rect.y);
        assert_eq!(app.ws.shells[&id].screen_snapshot().scrollback, 3);
        mouse(&mut app, ScrollDown, rect.right(), rect.y);
        assert_eq!(app.ws.shells[&id].screen_snapshot().scrollback, 0);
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
        app.win.layout.set_focus(other);
        mouse(&mut app, ScrollUp, rect.x + 1, rect.y);
        assert_eq!(app.win.layout.focus(), other);
        mouse(&mut app, Down(Left), rect.x, rect.y);
        assert_eq!(app.win.layout.focus(), pane);
        app.win.layout.set_focus(other);
        mouse(&mut app, Drag(Left), 0, rect.y + 1);
        mouse(&mut app, Up(Left), 0, rect.y + 2);
        app.win.layout.set_focus(pane);
        let key = |a: &mut App, code| a.handle_key(KeyEvent::new(code, KeyModifiers::NONE), 20);
        key(&mut app, KeyCode::Up);
        app.handle_paste("foo\nbar");
        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL), 20);
        assert!(!app.confirm_quit);
        key(&mut app, KeyCode::Esc);
        let log = recording(&root, "child");
        until(&mut app, |a| {
            a.live()
                .as_ref()
                .is_some_and(|m| m.state == Lifecycle::Following)
        });
        key(&mut app, KeyCode::Esc);
        std::fs::OpenOptions::new()
            .append(true)
            .open(log)
            .unwrap()
            .write_all(b"{\"kind\":\"session_end\"}\n")
            .unwrap();
        until(&mut app, |a| a.live().unwrap().state == Lifecycle::Ended);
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
        assert!(app.live().is_none());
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
        assert!(app.live().unwrap().state == Lifecycle::Following);
        file.write_all(b"}\n").unwrap();
        until(&mut app, |a| a.live().unwrap().state == Lifecycle::Ended);
        assert!(!app.ws.shells.get_mut(&id).unwrap().exited());
        assert!(app.discover().unwrap().is_none());
        assert_eq!(app.snapshot().unwrap().records.len(), 2);
        recording(&root, "second");
        until(&mut app, |a| {
            a.live().unwrap().native_id.as_deref() == Some("second")
        });
        assert_eq!(app.snapshot().unwrap().records.len(), 1);
        let session = app.current_session_id();
        app.terminate_terminal(id);
        until(&mut app, |a| a.live().unwrap().reader.is_none());
        assert!(app.live().unwrap().state == Lifecycle::Disconnected);
        assert!(app.ws.shells.is_empty());
        assert_eq!(app.current_session_id(), session);
        assert!(app.snapshot().is_some(), "recorded history is preserved");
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
        assert!(app.live().is_none());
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
        assert_eq!(app.live().unwrap().shell, id);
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
        let root = app.ws.shells[&id].recording_root.clone().unwrap();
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
            assert!(app.live().is_none_or(|m| m.reader.is_none()));
            app.ws.shells.get_mut(&id).unwrap().resize(106, 34);
            key(&mut app, KeyCode::Char('a'));
            until(&mut app, |a| {
                a.live()
                    .as_ref()
                    .is_some_and(|m| m.status == "Monitoring" && m.native_id.is_some())
            });
            let m = app.live().unwrap();
            assert_ne!(m.native_id, last);
            last = m.native_id.clone();
            assert_eq!(
                m.path.as_ref().unwrap().parent().unwrap().parent().unwrap(),
                root
            );
            assert_eq!(app.snapshot().unwrap().records[0].event, "session_start");
            app.ws.shells.get_mut(&id).unwrap().resize(95, 32);
            key(&mut app, KeyCode::Esc);
            assert_eq!(app.kind(), pane::Kind::Shell(id));
            thread::sleep(Duration::from_millis(300));
            key(&mut app, KeyCode::Char('q'));
            until(&mut app, |a| a.live().unwrap().state == Lifecycle::Ended);
            assert!(!app.ws.shells.get_mut(&id).unwrap().exited());
            thread::sleep(Duration::from_millis(500));
        }
        key(&mut app, KeyCode::Esc);
        assert_eq!(app.kind(), pane::Kind::Shell(id));
        app.handle_paste("exit");
        key(&mut app, KeyCode::Enter);
        until(&mut app, |a| a.ws.shells[&id].exit.is_some());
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
            let id = app.live().unwrap().shell;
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
                app.ws
                    .shells
                    .get_mut(&id)
                    .unwrap()
                    .paste("echo PTY_READY\r");
                until(&mut app, |a| {
                    a.ws.shells[&id].screen_snapshot().lines.iter().any(|row| {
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
            app.ws
                .shells
                .get_mut(&id)
                .unwrap()
                .paste(if complete { "exit\r" } else { "exit 7\r" });
            until(&mut app, |a| a.live().unwrap().reader.is_none());
            assert_eq!(app.detail_id(detail), Some(first));
            let status = &app.live().unwrap().status;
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
        let id = app.live().unwrap().shell;
        let wait = |app: &mut App, monitor: bool| {
            for _ in 0..200 {
                thread::sleep(Duration::from_millis(30));
                app.tick();
                let m = app.live().unwrap();
                if (m.path.is_some() && m.reader.is_none()) || (monitor && m.status == "Monitoring")
                {
                    break;
                }
            }
        };
        thread::sleep(Duration::from_millis(900));
        app.ws.shells.get_mut(&id).unwrap().resize(95, 32);
        app.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE), 32);
        wait(&mut app, true);
        let m = app.live().unwrap();
        if m.status != "Monitoring" {
            for line in app.ws.shells[&id].screen_snapshot().lines.iter().take(5) {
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
        assert_eq!(app.live().unwrap().status, "Session ended");
        assert!(app.live().unwrap().reader.is_none());
    }
}
