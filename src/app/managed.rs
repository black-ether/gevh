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

pub(crate) struct Managed {
    shell: ShellId,
    pub(super) reader: Option<Reader>,
    harness: &'static str,
    native_id: Option<String>,
    path: Option<PathBuf>,
    draining: bool,
    next_scan: Instant,
    pub(crate) status: String,
    start: Instant,
    pub(crate) seconds: u64,
}

impl Managed {
    fn waiting(shell: ShellId, harness: &'static str) -> Self {
        Self {
            shell,
            harness,
            native_id: None,
            path: None,
            reader: None,
            draining: false,
            next_scan: Instant::now(),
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
        Ok(())
    }
}

impl App {
    pub(super) fn managed_input(&self) -> bool {
        self.managed.as_ref().is_some_and(|m| {
            self.kind() == pane::Kind::Shell(m.shell)
                && self
                    .shells
                    .get(&m.shell)
                    .is_some_and(|tab| tab.exit.is_none())
        })
    }

    pub fn launch_gev(&mut self, path: &Path) -> io::Result<()> {
        if self.managed.is_some() || self.playback.is_some() || self.imported.is_none() {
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
        tab.owner = Some(pane);
        let shell = self.insert_shell(tab);
        self.set_kind_in(pane, pane::Kind::Shell(shell));
        self.layout.set_focus(pane);
        self.managed = Some(Managed::waiting(shell, "gev"));
        Ok(())
    }

    pub(super) fn poll_managed(&mut self) -> bool {
        let Some(m) = &mut self.managed else {
            return false;
        };
        if m.path.is_none() && m.status == "Waiting for recording" && Instant::now() >= m.next_scan
        {
            m.next_scan = Instant::now() + Duration::from_millis(250);
            let result = match self.shells.get_mut(&m.shell) {
                Some(tab) => match gev::recording(tab.recording_root.as_ref().unwrap()) {
                    Ok(Some(path)) => m.attach(path),
                    Ok(None) if !tab.exited() => return false,
                    Ok(None) => Err(io::Error::other("exited without recording")),
                    Err(e) => Err(e),
                },
                None => Err(io::Error::other("pane closed")),
            };
            if let Err(e) = result {
                m.status = format!("Recording error · {e}");
                return true;
            }
        }
        let Some(reader) = &m.reader else {
            return false;
        };
        if !m.draining && self.shells.get_mut(&m.shell).is_none_or(PtyTab::exited) {
            reader.finish();
            m.draining = true;
        }
        let elapsed = m.start.elapsed().as_secs();
        let changed = m.seconds != elapsed;
        m.seconds = elapsed;
        let Some(update) = reader.take() else {
            return changed;
        };
        let session = match update {
            Update::Snapshot(s) => {
                m.status = if gev::ended(&s) {
                    "Session ended"
                } else {
                    "Monitoring"
                }
                .into();
                s
            }
            Update::Finished(s, partial) => {
                m.reader = None;
                m.status = if !partial
                    && gev::ended(&s)
                    && !s
                        .diagnostics
                        .iter()
                        .any(|(_, msg)| msg == "malformed record")
                {
                    "Session ended"
                } else {
                    "Disconnected · incomplete recording"
                }
                .into();
                s
            }
            Update::Error(error) => {
                m.reader = None;
                m.status = format!("Recording error · {error}");
                return true;
            }
        };
        m.native_id.clone_from(&session.session_id);
        self.imported = Some(session);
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
                app.managed.as_ref().unwrap().status
            );
            thread::sleep(Duration::from_millis(16));
            app.tick();
        }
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
            until(&mut app, |a| a.wall_ids.len() == 1);
            let first = app.detail_id(detail).unwrap();
            app.toggle_detail_pin(detail);
            app.toggle_wall();
            assert_eq!(app.context.rows.len(), 1);
            assert_eq!(app.context.count, 3);
            let selected = app.sel;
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
            assert_eq!(app.sel, selected);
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
                app.shells.get_mut(&id).unwrap().write(b"echo PTY_READY\r");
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
                .write(if complete { b"exit\r" } else { b"exit 7\r" });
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
