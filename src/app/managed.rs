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
    time::{Instant, SystemTime, UNIX_EPOCH},
};

pub(crate) struct Managed {
    shell: ShellId,
    pub(super) reader: Option<Reader>,
    draining: bool,
    pub(crate) status: String,
    start: Instant,
    pub(crate) seconds: u64,
}

fn launch_root() -> io::Result<PathBuf> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("gevh-{}-{stamp}", std::process::id()));
    let builder = &mut std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(builder, 0o700);
    builder.create(&root)?;
    Ok(root)
}

impl App {
    pub fn launch_gev(&mut self, path: &Path) -> io::Result<()> {
        if self.managed.is_some() || self.playback.is_some() || self.imported.is_none() {
            return Err(io::Error::other("expected a free session workspace"));
        }
        if !path.is_file() {
            return Err(io::Error::other("expected an existing file for gev open"));
        }
        let root = launch_root()?;
        let mut command = CommandBuilder::new(if cfg!(windows) { "gev.exe" } else { "gev" });
        command.arg("open");
        command.arg(std::path::absolute(path)?);
        command.env("GEV_AI_LOG_DIR", &root);
        let mut tab = PtyTab::spawn_command(100, 30, Path::new("gev"), command)?;
        let reader = Reader::start("gev", move || gev::recording(&root))?;
        let pane = self
            .layout
            .split(self.layout.focus(), Dir::Vertical, 0.4)
            .ok_or_else(|| io::Error::other("cannot split workspace"))?;
        tab.owner = Some(pane);
        let shell = self.insert_shell(tab);
        self.set_kind_in(pane, pane::Kind::Shell(shell));
        self.layout.set_focus(pane);
        self.managed = Some(Managed {
            shell,
            reader: Some(reader),
            draining: false,
            status: "Waiting for recording".into(),
            start: Instant::now(),
            seconds: 0,
        });
        Ok(())
    }

    pub(super) fn poll_managed(&mut self) -> bool {
        let Some(m) = &mut self.managed else {
            return false;
        };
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
        self.imported = Some(session);
        self.sync_wall();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{thread, time::Duration};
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
                if m.reader.is_none() || (monitor && m.status == "Monitoring") {
                    break;
                }
            }
        };
        thread::sleep(Duration::from_millis(900));
        app.shells.get_mut(&id).unwrap().resize(95, 32);
        app.shells.get_mut(&id).unwrap().write(b"a");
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
        app.shells.get_mut(&id).unwrap().write(b"\x1b");
        thread::sleep(Duration::from_millis(300));
        app.shells.get_mut(&id).unwrap().write(b"q");
        wait(&mut app, false);
        assert_eq!(app.managed.as_ref().unwrap().status, "Session ended");
        assert!(app.managed.as_ref().unwrap().reader.is_none());
    }
}
