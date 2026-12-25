//! Managed session launch, attachment registration and live polling.
//!
//! `launch_gev` starts a managed shell and creates its own waiting live record;
//! concurrent launches keep independent waiting records, terminal associations
//! and lifecycles, and registration attaches to the waiting launch owned by the
//! recording's shell without changing its identity. Discovery delegates to
//! `Workspace`'s per-root scan and register-all policy, and `register` hands
//! each candidate to `Workspace::register_live`, binds retired placeholder
//! views and ensures one automatic Session tab. Polling runs every live reader
//! and discovery runs independently of the default inspection session and its
//! snapshots.

use super::workspace::RegisterOutcome;
use super::{pane, App, ShellId};
use crate::{bsp::Dir, pty::PtyTab};
use portable_pty::CommandBuilder;
use std::{
    io,
    path::{Path, PathBuf},
    time::Instant,
};

impl App {
    pub fn launch_gev(&mut self, path: &Path) -> io::Result<()> {
        self.launch_gev_with(path, crate::pty::pane_environment)
    }

    fn launch_gev_with(
        &mut self,
        path: &Path,
        environment: impl FnOnce(&mut CommandBuilder) -> io::Result<Option<PathBuf>>,
    ) -> io::Result<()> {
        if !path.is_file() {
            return Err(io::Error::other("expected an existing file for gev open"));
        }

        let mut command = CommandBuilder::new(if cfg!(windows) { "gev.exe" } else { "gev" });
        command.arg("open");
        command.arg(std::path::absolute(path)?);
        let root = environment(&mut command)?.ok_or_else(|| {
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
        // Each launch owns a fresh waiting record; an existing session is never
        // transformed into a waiting placeholder.
        let (id, placeholders) = self.ws.start_waiting(shell, "gev");
        self.adopt_placeholders(&placeholders, id);
        self.sync_session(id);
        Ok(())
    }

    fn discover(&mut self) -> super::discovery::Selection {
        let scan = self.ws.scan_discovery();
        super::discovery::policy(scan)
    }

    fn scan(&mut self) -> bool {
        if !self.monitor_gev {
            return false;
        }
        let now = Instant::now();
        if !self.ws.discovery_scan_due(now) {
            return false;
        }
        let selection = self.discover();
        let mut changed = false;
        for shell in selection.scanned {
            if !self.ws.pending_retry_for_shell(shell) {
                changed |= self.ws.clear_discovery_error(shell);
            }
        }
        for (shell, message) in selection.errors {
            changed |= self.ws.record_root_error(shell, message);
        }
        for (shell, path) in selection.candidates {
            if !self.ws.candidate_retry_ready(shell, &path, now) {
                continue;
            }
            if self.ws.is_removed_recording(&path) {
                self.ws.mark_candidate_processed(shell, &path);
                let _ = self.ws.clear_discovery_error(shell);
                continue;
            }
            match self.register(shell, "gev", path.clone()) {
                RegisterOutcome::Registered { .. } => {
                    self.ws.mark_candidate_processed(shell, &path);
                    let _ = self.ws.clear_discovery_error(shell);
                    changed = true;
                }
                RegisterOutcome::Duplicate => {
                    self.ws.mark_candidate_processed(shell, &path);
                    changed |= self.ws.clear_discovery_error(shell);
                }
                RegisterOutcome::Failed { message } => {
                    // The candidate stays unseen and retries after the cooldown;
                    // a waiting launch stays waiting until its socket resolves.
                    self.ws.registration_failed(shell, &path, now);
                    changed |= self.ws.record_registration_error(shell, message);
                }
            }
        }
        changed
    }

    pub(super) fn register(
        &mut self,
        shell: ShellId,
        harness: &'static str,
        path: PathBuf,
    ) -> RegisterOutcome {
        self.register_with_shell(Some(shell), harness, path)
    }

    /// Register a live recording that has no terminal association.
    pub(crate) fn register_monitored(
        &mut self,
        harness: &'static str,
        path: PathBuf,
    ) -> RegisterOutcome {
        self.register_with_shell(None, harness, path)
    }

    fn register_with_shell(
        &mut self,
        shell: Option<ShellId>,
        harness: &'static str,
        path: PathBuf,
    ) -> RegisterOutcome {
        let outcome = self.ws.register_live(shell, harness, path);
        match outcome {
            RegisterOutcome::Registered { id, placeholders } => {
                // Demo and the matching waiting-launch placeholder auto-bind to
                // the first real session. Views bound to retained real sessions
                // stay put, and their Detail pins survive.
                self.adopt_placeholders(&placeholders, id);
                self.adopt_empty_session_views(id);
                self.sync_session(id);
                // Successful registration gives the session one tab unless a
                // rebound or existing view already represents it.
                self.ensure_session_tab_for(id);
                RegisterOutcome::Registered { id, placeholders }
            }
            other => other,
        }
    }

    /// Bounded, throttled shell-independent Codex discovery. Each candidate is
    /// offered to registration; removal suppression and canonical-path
    /// deduplication reuse the existing workspace semantics.
    fn scan_codex(&mut self) -> bool {
        if !self.ws.has_codex_watch() {
            return false;
        }
        let now = Instant::now();
        if !self.ws.codex_scan_due(now) {
            return false;
        }
        let candidates = self.ws.scan_codex(now);
        let mut changed = false;
        for candidate in candidates {
            if !self.ws.codex_retry_ready(&candidate.path, now) {
                continue;
            }
            if self.ws.is_removed_recording(&candidate.path) {
                self.ws.codex_seen(&candidate.path, candidate.len);
                continue;
            }
            match self.register_monitored("codex", candidate.path.clone()) {
                RegisterOutcome::Registered { .. } => {
                    self.ws.codex_seen(&candidate.path, candidate.len);
                    changed = true;
                }
                RegisterOutcome::Duplicate => {
                    // A previously inspected snapshot (or imported recording)
                    // for this path must still resume-on-growth like automatic
                    // discovery did before manual inspection existed. Actively
                    // followed or explicitly stopped records stay untouched.
                    if let Some(id) = self.ws.session_for_recording(&candidate.path) {
                        let snapshot_only = self
                            .ws
                            .get(id)
                            .is_some_and(|record| record.live().is_none());
                        if snapshot_only {
                            match self
                                .ws
                                .follow_existing_live(id, candidate.path.clone(), "codex")
                            {
                                Ok(true) => {
                                    self.sync_session(id);
                                    changed = true;
                                }
                                Ok(false) => {}
                                Err(_) => {
                                    self.ws.codex_failed(&candidate.path, now);
                                    continue;
                                }
                            }
                        }
                    }
                    self.ws.codex_seen(&candidate.path, candidate.len);
                }
                RegisterOutcome::Failed { .. } => {
                    self.ws.codex_failed(&candidate.path, now);
                }
            }
        }
        changed
    }

    pub(super) fn poll_managed(&mut self) -> bool {
        let polls = self.ws.poll_live_readers();
        let mut changed = false;
        for (session, polled) in polls {
            if let Some(prepared) = polled.prepared {
                self.install_live_prepared_session(session, prepared);
            }
            changed |= polled.changed;
        }
        changed |= self.scan();
        changed |= self.scan_codex();
        changed |= self.prune_terminal_automatic_tabs();
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::inspection;
    use crate::app::workspace::Lifecycle;
    use crate::app::SessionId;
    use crate::session::gev;
    use crate::session_view::WallMode;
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
        tab.recording_root = Some(root.to_path_buf());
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

    fn append(path: &Path, text: &str) {
        use std::io::Write;
        std::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }

    fn managed_launch_at(app: &mut App, root: PathBuf) -> (SessionId, ShellId) {
        #[cfg(windows)]
        let cmd = {
            let mut c = CommandBuilder::new("cmd.exe");
            c.args(["/d", "/q"]);
            c
        };
        #[cfg(unix)]
        let cmd = CommandBuilder::new("/bin/sh");
        app.attach_gev(cmd, root.to_path_buf()).unwrap();
        let id = app.ws.default_id();
        let shell = app
            .ws
            .get(id)
            .unwrap()
            .live()
            .unwrap()
            .shell
            .expect("managed launch shell");
        (id, shell)
    }

    fn managed_launch(app: &mut App) -> (SessionId, ShellId, crate::temp::TestDir) {
        let root = crate::pty::launch_root().unwrap();
        let (id, shell) = managed_launch_at(app, root.to_path_buf());
        (id, shell, root)
    }

    fn turn_line() -> String {
        "{\"kind\":\"turn_start\",\"question\":\"q\",\"target\":{\"breadcrumb\":\"\",\"kind\":\"document\",\"ranges\":[]},\"ts\":\"2026-12-15T00:00:00.000Z\",\"turn_id\":1}\n".into()
    }

    #[test]
    fn two_concurrent_managed_launches_register_out_of_order_and_preserve_identity() {
        let mut app = App::new();
        app.open_prompt_workspace();
        let (w1, s1, r1) = managed_launch(&mut app);
        let (w2, s2, r2) = managed_launch(&mut app);
        assert_ne!(w1, w2);
        assert_ne!(s1, s2);
        assert_eq!(
            app.session_count(),
            2,
            "each launch has its own waiting record"
        );
        assert_eq!(app.ws.default_session_id(), Some(w2));
        for (id, shell) in [(w1, s1), (w2, s2)] {
            let live = app.ws.get(id).unwrap().live().unwrap();
            assert_eq!(live.state, Lifecycle::Waiting);
            assert_eq!(live.shell, Some(shell));
            assert!(live.path.is_none());
        }
        let view = app.win.views.allocate(w1);
        app.sync_session(w1);
        let before = inspection(&app, view);

        // The second launch's recording registers first.
        let p2 = recording(&r2, "second");
        until(&mut app, |a| {
            a.ws.get(w2).is_some_and(|r| {
                r.live().is_some_and(|l| l.reader.is_some())
                    && r.snapshot()
                        .is_some_and(|snapshot| snapshot.session_id.as_deref() == Some("second"))
            })
        });
        let record2 = app.ws.get(w2).unwrap();
        assert_eq!(record2.live().unwrap().shell, Some(s2));
        assert_eq!(record2.live().unwrap().path.as_deref(), Some(p2.as_path()));
        assert_eq!(
            record2.snapshot().unwrap().session_id.as_deref(),
            Some("second")
        );
        assert_eq!(
            app.ws.get(w1).unwrap().live().unwrap().state,
            Lifecycle::Waiting,
            "registering one launch does not touch the other waiting launch"
        );
        assert_eq!(app.ws.default_session_id(), Some(w2));
        assert_eq!(app.view_session(view), w1);
        assert_eq!(inspection(&app, view), before);

        // The first launch's recording registers afterwards, keeping its identity.
        let p1 = recording(&r1, "first");
        until(&mut app, |a| {
            a.ws.get(w1).is_some_and(|r| {
                r.live().is_some_and(|l| l.reader.is_some())
                    && r.snapshot()
                        .is_some_and(|snapshot| snapshot.session_id.as_deref() == Some("first"))
            })
        });
        let record1 = app.ws.get(w1).unwrap();
        assert_eq!(record1.live().unwrap().shell, Some(s1));
        assert_eq!(record1.live().unwrap().path.as_deref(), Some(p1.as_path()));
        assert_eq!(
            record1.snapshot().unwrap().session_id.as_deref(),
            Some("first")
        );
        assert_eq!(app.view_session(view), w1);
        assert_eq!(
            app.ws.default_session_id(),
            Some(w2),
            "managed registration keeps the established default"
        );
        assert_eq!(app.live_reader_count(), 2);

        // Completing and removing one session leaves the other monitoring.
        append(&p2, "{\"kind\":\"session_end\"}\n");
        until(&mut app, |a| {
            a.ws.get(w2).is_some_and(|r| {
                r.live()
                    .is_some_and(|l| l.state == Lifecycle::Ended && l.reader.is_none())
            })
        });
        assert!(app.remove_session_record(w2));
        assert!(app
            .ws
            .get(w1)
            .unwrap()
            .live()
            .is_some_and(|l| l.state == Lifecycle::Following && l.reader.is_some()));
        append(&p1, &turn_line());
        until(&mut app, |a| {
            a.ws.get(w1)
                .and_then(|r| r.snapshot())
                .is_some_and(|snapshot| snapshot.turns.len() == 1)
        });
        app.terminate_terminal(s1);
        until(&mut app, |a| {
            a.ws.get(w1).is_some_and(|r| {
                r.live()
                    .is_some_and(|l| l.state == Lifecycle::Disconnected && l.reader.is_none())
            })
        });
        drop(app);
        let _ = std::fs::remove_dir_all(r1);
        let _ = std::fs::remove_dir_all(r2);
    }

    #[test]
    fn persistent_managed_launches_stay_isolated_and_survive_terminal_exit() {
        let fixture = crate::pty::launch_root().unwrap();
        let managed = fixture
            .join("home")
            .join(".gev")
            .join("sessions")
            .join("managed");
        let r1 = crate::pty::allocate_managed_launch_root(&managed).unwrap();
        let r2 = crate::pty::allocate_managed_launch_root(&managed).unwrap();
        assert_ne!(r1, r2);
        assert_eq!(r1.parent(), Some(managed.as_path()));
        assert_eq!(r2.parent(), Some(managed.as_path()));

        let mut app = App::new();
        app.open_prompt_workspace();
        let (w1, s1) = managed_launch_at(&mut app, r1.clone());
        let (w2, s2) = managed_launch_at(&mut app, r2.clone());
        assert_ne!(w1, w2);
        assert_ne!(s1, s2);

        let p1 = recording(&r1, "first");
        let p2 = recording(&r2, "second");
        until(&mut app, |a| {
            [(w1, "first"), (w2, "second")].iter().all(|(id, name)| {
                a.ws.get(*id).is_some_and(|record| {
                    record.live().is_some_and(|live| live.reader.is_some())
                        && record
                            .snapshot()
                            .is_some_and(|snapshot| snapshot.session_id.as_deref() == Some(*name))
                })
            })
        });
        assert_eq!(app.live_reader_count(), 2);

        append(&p1, &turn_line());
        until(&mut app, |a| {
            a.ws.get(w1)
                .and_then(|record| record.snapshot())
                .is_some_and(|snapshot| snapshot.turns.len() == 1)
        });
        append(&p2, "{\"kind\":\"session_end\"}\n");
        until(&mut app, |a| {
            a.ws.get(w2).is_some_and(|record| {
                record
                    .live()
                    .is_some_and(|live| live.state == Lifecycle::Ended && live.reader.is_none())
            })
        });

        app.terminate_terminal(s1);
        until(&mut app, |a| {
            a.ws.get(w1).is_some_and(|record| {
                record.live().is_some_and(|live| {
                    live.state == Lifecycle::Disconnected && live.reader.is_none()
                })
            })
        });
        assert!(app
            .ws
            .get(w2)
            .is_some_and(|record| record.snapshot().is_some()));
        drop(app);

        assert!(r1.is_dir(), "terminal exit removed the managed launch root");
        assert!(r2.is_dir(), "managed launch root was not persistent");
        assert!(p1.is_file() && p2.is_file());
        let first = std::fs::read_to_string(&p1).unwrap();
        let second = std::fs::read_to_string(&p2).unwrap();
        assert!(first.contains("\"question\":\"q\""), "{first}");
        assert!(second.contains("session_end"), "{second}");
        let _ = std::fs::remove_dir_all(fixture);
    }

    #[test]
    fn launch_allocation_failure_leaves_no_waiting_session_or_terminal() {
        let mut app = App::new();
        app.open_prompt_workspace();
        let before = app.session_count();
        let error = app
            .launch_gev_with(Path::new("Cargo.toml"), |_| {
                Err(io::Error::other("managed recording storage unavailable"))
            })
            .unwrap_err();
        assert!(error
            .to_string()
            .contains("managed recording storage unavailable"));
        assert_eq!(app.session_count(), before);
        assert!(app.ws.shells.is_empty());
        assert!(app.ws.session_entries().iter().all(|entry| app
            .ws
            .get(entry.id)
            .and_then(|record| record.live())
            .is_none_or(|live| live.state != Lifecycle::Waiting)));
    }

    #[test]
    fn independent_launch_failure_and_termination() {
        let mut app = App::new();
        app.open_prompt_workspace();
        let (w1, s1, r1) = managed_launch(&mut app);
        let (w2, s2, r2) = managed_launch(&mut app);

        // Terminating the second shell before recording resolves only its launch.
        app.terminate_terminal(s2);
        until(&mut app, |a| {
            a.ws.get(w2)
                .is_some_and(|r| r.live().is_some_and(|l| l.state == Lifecycle::Disconnected))
        });
        let status2 = app.ws.get(w2).unwrap().live().unwrap().status.clone();
        assert!(status2.starts_with("Recording error"), "{status2}");
        assert_eq!(
            app.ws.get(w1).unwrap().live().unwrap().state,
            Lifecycle::Waiting
        );
        assert_eq!(app.ws.get(w1).unwrap().live().unwrap().shell, Some(s1));

        // A recoverable registration failure leaves the waiting launch waiting
        // and registers after the cooldown.
        let p1 = recording(&r1, "one");
        app.ws.fail_next_registrations(&p1, 1);
        until(&mut app, |a| {
            a.ws.discovery_error_for(s1)
                .is_some_and(|error| error.contains("injected registration failure"))
        });
        assert_eq!(
            app.ws.get(w1).unwrap().live().unwrap().state,
            Lifecycle::Waiting
        );
        assert_eq!(
            app.ws.get(w1).unwrap().live().unwrap().status,
            "Waiting for recording"
        );
        until(&mut app, |a| {
            a.ws.get(w1).is_some_and(|r| {
                r.live()
                    .is_some_and(|l| l.state == Lifecycle::Following && l.reader.is_some())
                    && r.snapshot()
                        .is_some_and(|snapshot| snapshot.session_id.as_deref() == Some("one"))
            })
        });
        assert_eq!(
            app.ws
                .get(w1)
                .unwrap()
                .snapshot()
                .unwrap()
                .session_id
                .as_deref(),
            Some("one")
        );
        assert_eq!(
            app.ws.get(w2).unwrap().live().unwrap().state,
            Lifecycle::Disconnected
        );

        app.terminate_terminal(s1);
        until(&mut app, |a| {
            a.ws.get(w1).is_some_and(|r| {
                r.live()
                    .is_some_and(|l| l.state == Lifecycle::Disconnected && l.reader.is_none())
            })
        });
        assert!(app.ws.get(w2).is_some());
        drop(app);
        let _ = std::fs::remove_dir_all(r1);
        let _ = std::fs::remove_dir_all(r2);
    }

    #[test]
    fn ordinary_discovery_coexists_with_managed_launch() {
        let mut app = App::new();
        app.open_prompt_workspace();
        let (waiting, waiting_shell, waiting_root) = managed_launch(&mut app);
        let (ordinary_shell, ordinary_root) = ordinary(&mut app);
        recording(&ordinary_root, "ordinary");
        until(&mut app, |a| {
            a.ws.session_entries().iter().any(|entry| {
                a.ws.get(entry.id)
                    .and_then(|record| record.snapshot())
                    .and_then(|snapshot| snapshot.session_id.as_deref())
                    == Some("ordinary")
            })
        });
        let ordinary_id = app
            .ws
            .session_entries()
            .iter()
            .find_map(|entry| {
                (app.ws
                    .get(entry.id)
                    .and_then(|record| record.snapshot())
                    .and_then(|snapshot| snapshot.session_id.as_deref())
                    == Some("ordinary"))
                .then_some(entry.id)
            })
            .unwrap();
        assert_eq!(
            app.ws.get(waiting).unwrap().live().unwrap().state,
            Lifecycle::Waiting
        );
        assert_eq!(
            app.ws.get(waiting).unwrap().live().unwrap().shell,
            Some(waiting_shell)
        );
        assert_eq!(
            app.ws.default_session_id(),
            Some(waiting),
            "ordinary discovery keeps the waiting launch default"
        );
        assert!(app
            .ws
            .get(ordinary_id)
            .unwrap()
            .live()
            .is_some_and(|live| live.state == Lifecycle::Following && live.reader.is_some()));
        assert!(app.ws.get(ordinary_id).unwrap().live().unwrap().shell == Some(ordinary_shell));

        recording(&waiting_root, "managed");
        until(&mut app, |a| {
            a.ws.get(waiting).is_some_and(|r| {
                r.live()
                    .is_some_and(|l| l.reader.is_some() && l.path.is_some())
                    && r.snapshot()
                        .is_some_and(|snapshot| snapshot.session_id.as_deref() == Some("managed"))
            })
        });
        assert_eq!(
            app.ws
                .get(waiting)
                .unwrap()
                .snapshot()
                .unwrap()
                .session_id
                .as_deref(),
            Some("managed")
        );
        assert_eq!(
            app.ws.get(waiting).unwrap().live().unwrap().shell,
            Some(waiting_shell)
        );
        assert!(app
            .ws
            .get(ordinary_id)
            .unwrap()
            .live()
            .is_some_and(|live| live.state == Lifecycle::Following && live.reader.is_some()));
        assert_eq!(app.session_count(), 2);
        assert_eq!(app.live_reader_count(), 2);
        drop(app);
        let _ = std::fs::remove_dir_all(waiting_root);
        let _ = std::fs::remove_dir_all(ordinary_root);
    }

    // Attaching a different live recording replaces the model under every view. Anything
    // that names the old recording's slots goes; the display mode, the brick size and
    // Follow are the view's own preferences and stay.
    //
    // The binding's shell id is only a label here: the reset is what this test is about,
    // so no child process is spawned and the test stays independent of PTY launch.
    #[test]
    fn a_second_registration_keeps_existing_real_session_views_and_positions() {
        use crate::app::DetailId;
        use crate::layout::Size;
        use crate::session_view::WallMode;
        use std::io::Write;
        let mut app = App::new();
        let root = crate::pty::launch_root().unwrap();
        let shell = ShellId(0);
        let first = recording(&root, "first");
        app.register(shell, "gev", first.clone());
        let first_session = app.current_session_id();
        until(&mut app, |a| a.live().is_some_and(|m| m.reader.is_some()));
        // Finish the first recording so its reader releases the binding.
        std::fs::OpenOptions::new()
            .append(true)
            .open(&first)
            .unwrap()
            .write_all(b"{\"kind\":\"session_end\"}\n")
            .unwrap();
        until(&mut app, |a| a.live().is_some_and(|m| m.reader.is_none()));
        assert_eq!(
            app.ws.get(first_session).unwrap().live().unwrap().state,
            Lifecycle::Ended
        );
        // The automatic demo-adopted tab closed at completion; a manual view
        // keeps inspecting the retained history.
        app.add_session_tab(0);
        assert_eq!(
            app.win.views.get(app.view().id()).session,
            Some(first_session)
        );

        // Inspection positions qualified to the retained first session.
        let retained = crate::app::DetailTarget::new(
            first_session,
            DetailId::Imported("retained-activity".into()),
        );
        {
            let view = app.view_mut();
            view.set_mode(WallMode::Context);
            view.size = Size::Large;
            view.left = 6;
            view.context_panned = true;
            view.wall_anchor = Some((retained.clone(), 2));
            view.reveal_mapped = true;
            let execution = view.state_mut(WallMode::Round);
            execution.size = Size::Small;
            execution.sel = Some(0);
            execution.scroll = 9;
            execution.follow = false;
            execution.wall_anchor = Some((retained.clone(), 4));
        }

        let second = recording(&root, "second");
        app.register(shell, "gev", second);

        assert_eq!(app.session_count(), 2, "both recordings are retained");
        assert_eq!(
            app.win.views.get(app.view().id()).session,
            Some(first_session)
        );
        let view = app.view();
        assert_eq!(
            view.mode,
            WallMode::Context,
            "a new session changed the display mode"
        );
        assert_eq!(
            view.size,
            Size::Large,
            "a new session changed the brick size"
        );
        assert_eq!(view.left, 6, "a Context pan was reset by another session");
        assert!(view.context_panned);
        let execution = view.state(WallMode::Round);
        assert_eq!(
            execution.size,
            Size::Small,
            "a new session changed the Execution brick size"
        );
        assert_eq!(
            execution.sel,
            Some(0),
            "a new session changed the Execution selection"
        );
        assert_eq!(
            execution.scroll, 9,
            "a new session changed the Execution scroll"
        );
        assert!(!execution.follow);
        assert_eq!(execution.wall_anchor, Some((retained, 4)));
        assert!(view.wall_anchor.is_some());
        assert!(view.reveal_mapped);
        assert_eq!(
            app.ws.default_session_id(),
            Some(first_session),
            "a second registration does not change the established real default"
        );
        assert!(app.ws.get(first_session).is_some());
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
            .is_some_and(|m| m.state == Lifecycle::Following && m.shell == Some(id)));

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
            .is_some_and(|m| m.state == Lifecycle::Following && m.shell == Some(id)));
        assert!(app.ws.shells.contains_key(&id));

        assert!(app.attach_terminal(id));
        assert!(app.tab_is_open(pane, pane::Kind::Shell(id)));
        assert!(app.detached_terminals().is_empty());
        assert_eq!(app.live().unwrap().shell, Some(id));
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
        tab.recording_root = Some(root.to_path_buf());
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
        let first = app.current_session_id();
        let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
        file.write_all(b"{\"kind\":\"session_end\"").unwrap();
        thread::sleep(Duration::from_millis(400));
        app.tick();
        assert!(app.live().unwrap().state == Lifecycle::Following);
        file.write_all(b"}\n").unwrap();
        until(&mut app, |a| a.live().unwrap().state == Lifecycle::Ended);
        assert!(!app.ws.shells.get_mut(&id).unwrap().exited());
        assert!(app.discover().candidates.is_empty());
        assert_eq!(app.snapshot().unwrap().records.len(), 2);
        recording(&root, "second");
        until(&mut app, |a| {
            a.ws.session_entries().iter().any(|entry| {
                a.ws.get(entry.id)
                    .and_then(|record| record.snapshot())
                    .and_then(|snapshot| snapshot.session_id.as_deref())
                    == Some("second")
            })
        });
        let second = app
            .ws
            .session_entries()
            .iter()
            .find_map(|entry| {
                (app.ws
                    .get(entry.id)
                    .and_then(|record| record.snapshot())
                    .and_then(|snapshot| snapshot.session_id.as_deref())
                    == Some("second"))
                .then_some(entry.id)
            })
            .unwrap();
        until(&mut app, |a| {
            a.ws.get(second)
                .is_some_and(|record| record.live().is_some_and(|live| live.reader.is_some()))
        });
        assert_eq!(
            app.ws.default_session_id(),
            Some(first),
            "a second recording does not change the established default"
        );
        let session = app.current_session_id();
        app.terminate_terminal(id);
        until(&mut app, |a| {
            a.ws.get(second).is_some_and(|record| {
                record.live().is_some_and(|live| {
                    live.state == Lifecycle::Disconnected && live.reader.is_none()
                })
            })
        });
        assert!(app.live().unwrap().state == Lifecycle::Ended);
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
            for (shell, path) in app.discover().candidates {
                app.ws.mark_candidate_processed(shell, &path);
            }
            let start = Instant::now();
            for _ in 0..2000 {
                assert!(app.discover().candidates.is_empty());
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
    fn competing_panes_register_every_recording() {
        let mut app = App::new();
        let (first_shell, a) = ordinary(&mut app);
        let (second_shell, b) = ordinary(&mut app);
        recording(&a, "a");
        recording(&b, "b");
        until(&mut app, |app| app.session_count() == 2);
        assert!(app.ws.discovery_error().is_none());
        let entries = app.ws.session_entries();
        assert_eq!(entries.len(), 2);
        let shells: Vec<ShellId> = entries
            .iter()
            .filter_map(|entry| {
                app.ws
                    .get(entry.id)
                    .and_then(|r| r.live())
                    .and_then(|l| l.shell)
            })
            .collect();
        assert!(shells.contains(&first_shell) && shells.contains(&second_shell));
        assert_eq!(app.live_reader_count(), 2);

        // Two candidates in one root in the same pass both register as well.
        recording(&a, "one");
        recording(&a, "two");
        until(&mut app, |app| app.session_count() == 4);
        assert!(app.ws.discovery_error().is_none());
        assert_eq!(app.live_reader_count(), 4);
        drop(app);
        std::fs::remove_dir_all(a).unwrap();
        std::fs::remove_dir_all(b).unwrap();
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
            app.attach_gev(cmd, root.to_path_buf()).unwrap();
            let waiting = app.ws.default_id();
            for view in app.win.views.ids().collect::<Vec<_>>() {
                app.bind_session_view(view, waiting);
            }
            let id = app.live().unwrap().shell.expect("managed launch shell");
            // No Esc keypress here: the pane already shows the shell, so an
            // Esc would be forwarded straight to the PTY, where a POSIX
            // shell's line editor holds it as a pending meta prefix and
            // consumes the first byte of the next pasted command (measured
            // on Linux/dash: "echo PTY_READY" executed as "cho"). cmd.exe
            // absorbs a lone Esc harmlessly, which hid this on Windows.
            assert_eq!(app.kind(), pane::Kind::Shell(id));
            assert_eq!(app.live().unwrap().state, Lifecycle::Waiting);
            assert_eq!(app.live().unwrap().status, "Waiting for recording");
            let mut term = Terminal::new(TestBackend::new(160, 55)).unwrap();
            term.draw(|f| crate::draw(f, &mut app)).unwrap();
            let rendered = term.backend().to_string();
            // Waiting placeholders have no session metadata for the bottom status.
            assert!(!rendered.contains("Waiting for recording"), "{rendered}");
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
            app.switch_wall_mode_in(app.view().id(), WallMode::Context);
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
            app.switch_wall_mode_in(app.view().id(), WallMode::Round);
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
                    .paste("echo PTY_READY\r")
                    .unwrap();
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
                .paste(if complete { "exit\r" } else { "exit 7\r" })
                .unwrap();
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
        let id = app.live().unwrap().shell.expect("managed launch shell");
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
