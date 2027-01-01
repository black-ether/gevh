//! gevh, a visual prototype of the Session.
//!
//! Synthetic demo or a read-only execution snapshot.
//! Run: `cargo run --release` from the crate directory.

use std::io::{self, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyEventKind};
use crossterm::execute;
use ratatui::Terminal;

use gevh::ipc::AppIpc;
use gevh::session::{bundle, discovery};
use gevh::{
    application_data_paths, draw, preference_candidates, save_preferences, seed_workspace_guarded,
    start_metrics, App, Mode, PreferenceKind, SettingsPage,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum TranscriptFormat {
    Markdown,
    Ndjson,
}

#[derive(Default)]
struct TranscriptOptions {
    select: Option<String>,
    only: Option<bundle::Only>,
    format: Option<TranscriptFormat>,
    max_bytes: Option<usize>,
}

impl TranscriptOptions {
    fn is_active(&self) -> bool {
        self.select.is_some()
            || self.only.is_some()
            || self.format.is_some()
            || self.max_bytes.is_some()
    }
}

#[derive(Default)]
struct Options {
    stress: bool,
    gev: Option<PathBuf>,
    no_osc8: bool,
    source: Option<(String, PathBuf)>,
    session_adapter: Option<String>,
    list_sessions: bool,
    sessions_root: Option<PathBuf>,
    limit: Option<usize>,
    watch_codex: bool,
    export_transcript: bool,
    bundle: bool,
    output: Option<PathBuf>,
    headless: bool,
    transcript: TranscriptOptions,
}

impl Options {
    fn parse(args: impl Iterator<Item = std::ffi::OsString>) -> Result<Self, &'static str> {
        let mut options = Self::default();
        let mut args = args.peekable();
        let mut adapter_without_source = None;
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--headless") => options.headless = true,
                Some("--stress" | "-s") => options.stress = true,
                Some("--no-osc8") => options.no_osc8 = true,
                Some("--watch-codex") => options.watch_codex = true,
                Some("--export-transcript") => options.export_transcript = true,
                Some("--bundle") => options.bundle = true,
                Some("--select") if options.transcript.select.is_none() => {
                    options.transcript.select = Some(
                        args.next()
                            .and_then(|arg| arg.into_string().ok())
                            .ok_or("expected --select LIST")?,
                    );
                }
                Some("--only") if options.transcript.only.is_none() => {
                    options.transcript.only =
                        Some(match args.next().as_deref().and_then(|arg| arg.to_str()) {
                            Some("narration") => bundle::Only::Narration,
                            Some("tools") => bundle::Only::Tools,
                            Some("failures") => bundle::Only::Failures,
                            _ => return Err("expected --only narration|tools|failures"),
                        });
                }
                Some("--format") if options.transcript.format.is_none() => {
                    options.transcript.format =
                        Some(match args.next().as_deref().and_then(|arg| arg.to_str()) {
                            Some("markdown") => TranscriptFormat::Markdown,
                            Some("ndjson") => TranscriptFormat::Ndjson,
                            _ => return Err("expected --format markdown|ndjson"),
                        });
                }
                Some("--max-bytes") if options.transcript.max_bytes.is_none() => {
                    options.transcript.max_bytes = Some(
                        args.next()
                            .and_then(|value| value.to_str()?.parse().ok())
                            .ok_or("expected --max-bytes followed by a nonnegative integer")?,
                    );
                }
                Some("--list") => options.list_sessions = true,
                Some("--sessions-root") if options.sessions_root.is_none() => {
                    options.sessions_root =
                        Some(args.next().ok_or("expected --sessions-root DIR")?.into());
                }
                Some("--limit") if options.limit.is_none() => {
                    options.limit = Some(
                        args.next()
                            .and_then(|value| value.to_str()?.parse().ok())
                            .ok_or("expected --limit followed by a nonnegative integer")?,
                    );
                }
                Some("--output" | "-o") if options.output.is_none() => {
                    options.output = Some(args.next().ok_or("expected --output FILE")?.into())
                }
                Some("--gev") if options.gev.is_none() => {
                    options.gev = Some(args.next().ok_or("expected --gev FILE")?.into())
                }
                Some("--session") if options.session_adapter.is_none() => {
                    let adapter = args.next().ok_or("expected --session codex|gev FILE")?;
                    if adapter != "codex" && adapter != "gev" {
                        return Err("unsupported adapter, expected codex or gev");
                    }
                    let adapter = adapter.to_string_lossy().into_owned();
                    if args.peek().is_none_or(|next| {
                        matches!(
                            next.to_str(),
                            Some("--list" | "--sessions-root" | "--limit")
                        )
                    }) {
                        adapter_without_source = Some(adapter.clone());
                    } else {
                        let path = args.next().ok_or("missing session file")?;
                        options.source = Some((adapter.clone(), path.into()));
                    }
                    options.session_adapter = Some(adapter);
                }
                _ => return Err("unexpected argument, see gevh --help"),
            }
        }
        if options.list_sessions {
            if adapter_without_source.is_none() {
                return Err(
                    "--list requires --session gev|codex without a file, directory, or prefix",
                );
            }
            if options.headless
                || options.gev.is_some()
                || options.stress
                || options.watch_codex
                || options.no_osc8
                || options.export_transcript
                || options.bundle
                || options.output.is_some()
                || options.transcript.is_active()
            {
                return Err("unexpected option for --session gev|codex --list");
            }
            return Ok(options);
        }
        if let Some(adapter) = adapter_without_source {
            return Err(if adapter == "codex" {
                "missing Codex session file or prefix"
            } else {
                "missing Gev session file, directory, or prefix"
            });
        }
        if options.limit.is_some() {
            return Err("--limit requires --session gev|codex --list");
        }
        let exporting = options.export_transcript && options.source.is_some();
        if options.sessions_root.is_some() && !exporting {
            return Err("--sessions-root requires session listing or transcript export");
        }
        if options.transcript.is_active() && !exporting {
            return Err("--select, --only, --format, and --max-bytes require transcript export");
        }
        if options.bundle
            && (options.transcript.format.is_some() || options.transcript.max_bytes.is_some())
        {
            return Err("--format and --max-bytes require single-file transcript export");
        }
        if options.headless {
            if options.watch_codex {
                return Err(
                    "--watch-codex cannot be combined with --headless; global Codex monitoring stays off in headless mode",
                );
            }
            if options.stress {
                return Err("--stress cannot be combined with --headless");
            }
            if options.gev.is_some() {
                return Err("--gev cannot be combined with --headless");
            }
            if options.source.is_some() {
                return Err("--session cannot be combined with --headless");
            }
            if options.export_transcript {
                return Err("--export-transcript cannot be combined with --headless");
            }
            if options.output.is_some() {
                return Err("--output cannot be combined with --headless");
            }
            if options.no_osc8 {
                return Err("--no-osc8 cannot be combined with --headless");
            }
        }
        if options.gev.is_some() && (options.stress || options.source.is_some()) {
            return Err("--gev requires a separate workspace");
        }
        if options.stress && options.source.is_some() {
            return Err("--stress cannot be combined with --session");
        }
        if options.export_transcript && options.source.is_none() {
            return Err("--export-transcript requires --session codex|gev FILE");
        }
        if options.output.is_some() && !options.export_transcript {
            return Err("--output requires --export-transcript");
        }
        if options.bundle && (options.source.is_none() || options.output.is_none()) {
            return Err(
                "--bundle requires --session codex|gev FILE --export-transcript --output DIR",
            );
        }
        Ok(options)
    }

    #[cfg(test)]
    fn load(&self) -> io::Result<Option<App>> {
        if self.gev.is_some() {
            return Ok(Some(App::from_session(Default::default())));
        }
        let Some((adapter, path)) = &self.source else {
            return Ok(None);
        };
        if !path.metadata()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a local session file",
            ));
        }
        App::load_recording(adapter, path).map(Some)
    }

    fn is_plain_default(&self) -> bool {
        self.source.is_none()
            && self.gev.is_none()
            && !self.stress
            && !self.no_osc8
            && !self.watch_codex
    }

    fn load_nonblocking(&self) -> io::Result<Option<App>> {
        if self.gev.is_some() {
            return Ok(Some(App::from_session(Default::default())));
        }
        let Some((adapter, path)) = &self.source else {
            return Ok(None);
        };
        if !path.metadata()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a local session file",
            ));
        }
        Ok(Some(App::open_recording(adapter, path)))
    }
}

#[test]
fn session_arguments_and_sources() {
    let parse = |s: &str| Options::parse(s.split_whitespace().map(Into::into));
    assert!(parse("").unwrap().load().unwrap().is_none());
    assert!(parse("--watch-codex").unwrap().watch_codex);
    assert!(!parse("").unwrap().watch_codex);
    assert!(parse("--headless").unwrap().headless);
    assert!(!parse("").unwrap().headless);
    for invalid in [
        "--headless --watch-codex",
        "--headless --gev file",
        "--headless --session gev file",
        "--headless --stress",
        "--headless --export-transcript",
        "--headless --session codex tests/fixtures/codex.jsonl --export-transcript",
        "--headless --no-osc8",
        "--gev",
        "--gev file --stress",
        "--gev file --session gev file",
        "--session",
        "--session codex",
        "--session other file",
        "--session gev file --stress",
        "--session gev a --session gev b",
        "--export-transcript",
        "--bundle",
        "--session gev file --export-transcript --bundle",
        "--session codex file --export-transcript --bundle",
        "--session gev file --bundle --output directory",
        "--session codex tests/fixtures/codex.jsonl --output out.md",
        "--session codex tests/fixtures/codex.jsonl --export-transcript --output",
        "--list",
        "--session codex file --list",
        "--session gev file --list",
        "--session gev --list --limit -1",
        "--session gev file --export-transcript --limit 1",
        "--session gev file --sessions-root directory",
    ] {
        assert!(parse(invalid).is_err());
    }
    assert!(
        parse("--session codex tests/fixtures/codex.jsonl --export-transcript --output out.md")
            .unwrap()
            .export_transcript
    );
    assert!(
        parse("--session gev file --export-transcript --bundle --output directory")
            .unwrap()
            .bundle
    );
    assert!(
        parse("--session codex file --export-transcript --bundle --output directory")
            .unwrap()
            .bundle
    );
    assert!(
        parse("--session codex file --export-transcript --sessions-root directory")
            .unwrap()
            .export_transcript
    );
    let codex_list = parse("--session codex --limit 1 --sessions-root directory --list").unwrap();
    assert!(codex_list.list_sessions);
    assert_eq!(codex_list.session_adapter.as_deref(), Some("codex"));
    let list = parse("--session gev --limit 1 --sessions-root directory --list").unwrap();
    assert!(list.list_sessions);
    assert_eq!(list.limit, Some(1));
    assert_eq!(
        list.sessions_root.as_deref(),
        Some(std::path::Path::new("directory"))
    );
    for invalid in [
        "--session gev tests/fixtures",
        "--session codex tests/fixtures/absent.jsonl",
        "--session gev tests/fixtures/codex.jsonl",
        "--session codex Cargo.toml",
    ] {
        assert!(parse(invalid).unwrap().load().is_err());
    }
    for (args, n) in [
        ("--session gev tests/fixtures/gev/direct/events.jsonl", 1),
        ("--no-osc8 --session codex tests/fixtures/codex.jsonl", 169),
    ] {
        assert_eq!(
            parse(args)
                .unwrap()
                .load()
                .unwrap()
                .unwrap()
                .snapshot()
                .unwrap()
                .activities
                .len(),
            n
        );
    }
}

fn terminal_cli_exit(args: &[std::ffi::OsString]) -> Option<i32> {
    match args.first().and_then(|arg| arg.to_str()) {
        Some("terminal") => Some(gevh::ipc::run_terminal_cli(&args[1..])),
        Some("attach") => Some(gevh::ipc::run_attach_cli(&args[1..])),
        _ => None,
    }
}

#[test]
fn attach_help_dispatches_before_tui_setup() {
    let args = ["attach".into(), "--help".into()];
    assert_eq!(terminal_cli_exit(&args), Some(0));
    assert_eq!(terminal_cli_exit(&[]), None);
}

fn cap_transcript(
    mut content: String,
    limit: Option<usize>,
    format: TranscriptFormat,
) -> Result<String, &'static str> {
    let Some(limit) = limit.filter(|&limit| content.len() > limit) else {
        return Ok(content);
    };
    let marker = match format {
        TranscriptFormat::Markdown => "[Transcript truncated]\n",
        TranscriptFormat::Ndjson => "{\"type\":\"truncated\"}\n",
    };
    let space = limit
        .checked_sub(marker.len())
        .ok_or("--max-bytes is too small for the truncation marker")?;
    let mut end = content.floor_char_boundary(space);
    match format {
        TranscriptFormat::Ndjson => end = content[..end].rfind('\n').map_or(0, |index| index + 1),
        TranscriptFormat::Markdown if end > 0 && !content[..end].ends_with('\n') => {
            end = content.floor_char_boundary(space - 1);
        }
        TranscriptFormat::Markdown => {}
    }
    content.truncate(end);
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str(marker);
    Ok(content)
}

fn export_transcript_options(
    adapter: &str,
    path: &std::path::Path,
    options: &Options,
) -> Result<(), Box<dyn std::error::Error>> {
    let view = &options.transcript;
    let slice = bundle::Slice::parse(view.select.as_deref(), view.only)?;
    if let (true, Some(destination)) = (options.bundle, &options.output) {
        let saved = bundle::read_bundle(path, &slice)?.write_new(destination)?;
        println!("wrote {}", saved.display());
        return Ok(());
    }
    let format = view.format.unwrap_or(TranscriptFormat::Markdown);
    let content = match format {
        TranscriptFormat::Ndjson => bundle::read_ndjson(path, &slice)?,
        TranscriptFormat::Markdown if slice.is_active() => bundle::read_markdown(path, &slice)?,
        TranscriptFormat::Markdown => gevh::session::import(adapter, path)?
            .markdown()
            .transcript(),
    };
    let content = cap_transcript(content, view.max_bytes, format)?;
    if let Some(destination) = options
        .output
        .as_deref()
        .filter(|path| *path != std::path::Path::new("-"))
    {
        let saved = gevh::export::write_new_markdown_path(destination, &content)?;
        println!("wrote {} ({} bytes)", saved.display(), content.len());
    } else {
        io::stdout().lock().write_all(content.as_bytes())?;
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if let Some(code) = terminal_cli_exit(&args) {
        if code != 0 {
            std::process::exit(code);
        }
        return Ok(());
    }
    if args
        .iter()
        .any(|a| a == std::ffi::OsStr::new("--help") || a == std::ffi::OsStr::new("-h"))
    {
        println!(
            "gevh — Session prototype\n\n\
             USAGE:\n  cargo run --release              synthetic demo\n  \
             cargo run --release -- --stress  5,000 bricks\n  gevh --gev FILE                 monitor gev open FILE\n  gevh --session codex <rollout.jsonl> [--no-osc8]\n  gevh --session gev <events.jsonl> [--no-osc8]\n  gevh --session codex <rollout.jsonl> --export-transcript [--output FILE]\n  gevh --session gev <events.jsonl> --export-transcript [--output FILE]\n  gevh --watch-codex              force Codex monitoring for this run (CODEX_HOME or ~/.codex/sessions)\n  \
             Alt+G opens the Changes tab (git-modified files + side-by-side diff;\n  \
             GEVH_CHANGES_REPO overrides which repository it watches)\n  gevh --headless                 run a terminal server without a TUI\n  gevh terminal list [--json]     list terminals of running gevh instances\n  gevh terminal capture <selector> [--wait <seconds>] [--json]\n                                  capture a live terminal screen as plain text\n  gevh terminal run <selector> <text> [--wait <seconds>]\n                                  submit text followed by Enter\n  gevh terminal send <selector> <text>\n                                  submit text without an extra Enter\n  gevh terminal key <selector> <key>\n                                  send a keyboard action\n  gevh terminal new [--name <name>] [--cwd <dir>] [--cols <n>] [--rows <n>] [--no-auto-start] [--json] [-- <argv>...]\n                                  create a detached terminal (auto-starts a headless server if none runs)\n  gevh terminal kill <selector> [--json]\n                                  terminate a terminal\n  gevh terminal resize <selector> --cols <n> --rows <n> [--json]\n                                  resize a terminal through the normal PTY/emulator path\n  gevh terminal transcript <selector> [--tail <lines>] [--json]\n                                  render a terminal recording (last 2000 lines default; --tail 0 all; marks truncation)\n  gevh terminal wait <selector> [--pattern <text>] [--timeout <seconds>] [--json]\n                                  wait for terminal exit or visible-screen pattern\n  gevh terminal events [--instance <prefix>]\n                                  stream terminal lifecycle events as NDJSON\n  gevh terminal frames <selector> [--instance <prefix>]\n                                  stream live terminal screen snapshots as NDJSON\n  gevh terminal server stop [<selector>] [--json]\n                                  stop a running gevh instance and its terminals\n\n\
             gevh attach <selector> [--instance <prefix>]\n  \
                                  attach fullscreen (Ctrl+] to detach)\n\n\
             --export-transcript writes a Markdown transcript without starting the TUI.\n\
             Gev transcript export accepts events.jsonl, its directory, or a unique prefix of a session ID or directory name.\n\
             Codex transcript export accepts a rollout file or a unique prefix of a session ID or rollout filename.\n\
             gevh --session gev --list [--sessions-root DIR] [--limit N]\n\
             gevh --session codex --list [--sessions-root DIR] [--limit N]\n\
             Listing and prefix lookup use --sessions-root DIR; default roots are GEV_AI_LOG_DIR or ~/.gev/sessions for Gev,\n\
             and CODEX_HOME/sessions or ~/.codex/sessions for Codex.\n\
             gevh --session gev|codex <file> --export-transcript --bundle --output <dir>\n\
             Transcript exports accept --select LIST (t1,t2-r1,t3-r1..r4,t1-r1-b1,latest,answer,t1-answer)\n\
             and --only narration|tools|failures.\n\
             Single-file exports accept --format markdown|ndjson and --max-bytes N.\n\
             With these options, single-file output defaults to stdout (also --output -).\n\
             --output FILE sets the output path; otherwise a filename is derived from\n\
             the session (harness-title-transcript.md). Existing files are never overwritten.\n\n\
             Then use the keys shown on screen (Ctrl+Shift+Q to quit).\n\n\
             Headless render bench: cargo run --release --bin bench"
        );
        return Ok(());
    }
    let options = Options::parse(args.into_iter())?;
    if options.list_sessions {
        match options.session_adapter.as_deref() {
            Some("codex") => discovery::write_codex_list(
                io::stdout().lock(),
                options.sessions_root.as_deref(),
                options.limit,
            )?,
            _ => discovery::write_list(
                io::stdout().lock(),
                options.sessions_root.as_deref(),
                options.limit,
            )?,
        }
        return Ok(());
    }
    if options.headless {
        return run_headless_process();
    }
    if options.export_transcript {
        let (adapter, path) = options
            .source
            .as_ref()
            .ok_or("--export-transcript requires --session codex|gev FILE")?;
        let resolved;
        let path = if adapter == "gev" {
            resolved = discovery::export_input(path, options.sessions_root.as_deref())?;
            resolved.as_path()
        } else {
            resolved = discovery::codex_export_input(path, options.sessions_root.as_deref())?;
            resolved.as_path()
        };
        if !path.metadata()?.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "expected a local session file",
            )
            .into());
        }
        if options.bundle || options.transcript.is_active() {
            return export_transcript_options(adapter, path, &options);
        }
        let session = gevh::session::import(adapter, path)?;
        let destination = match &options.output {
            Some(path) => path.to_string_lossy().into_owned(),
            None => gevh::export::default_session_export_filename(
                &session,
                gevh::export::SessionExportKind::Transcript,
            ),
        };
        let markdown = session.markdown().transcript();
        let saved = gevh::export::write_new_markdown(&destination, &markdown)?;
        println!("wrote {} ({} bytes)", saved.display(), markdown.len());
        return Ok(());
    }
    if options.is_plain_default() {
        if !std::io::IsTerminal::is_terminal(&io::stdout()) {
            eprintln!("gevh needs a real terminal on stdout; run it directly, not piped.");
            return Ok(());
        }
        let code = gevh::ipc::run_default_workspace();
        if code != 0 {
            std::process::exit(code);
        }
        return Ok(());
    }
    let session = options.load_nonblocking()?;
    let imported = session.is_some();
    // Fail with a sentence rather than a panic when stdout is not a terminal (e.g. piped).
    if !std::io::IsTerminal::is_terminal(&io::stdout()) {
        eprintln!("gevh needs a real terminal on stdout; run it directly, not piped.");
        return Ok(());
    }

    // Standard alt-screen init: raw mode, alternate screen and a panic hook that restores the
    // terminal. (An inline viewport was tried first; it needs a cursor-position query, which is
    // one more thing to go wrong inside multiplexers and test harnesses, for no visual gain.)
    let mut host_input = gevh::host_input::HostInput::new()?;
    execute!(io::stdout(), EnableBracketedPaste,)?;
    host_input.enable_mouse_capture()?;
    let mut terminal = ratatui::init();

    // Only the demo creates example files for clickable links. The guard
    // removes the runtime workspace when the process exits.
    let _demo_workspace = if session.is_none() {
        Some(seed_workspace_guarded()?)
    } else {
        None
    };
    let mut app = if let Some(s) = session { s } else { App::new() };
    let data_paths = match application_data_paths() {
        Ok(paths) => Some(paths),
        Err(error) => {
            eprintln!("gevh: persistent preferences unavailable: {error}");
            None
        }
    };
    if let Some(paths) = data_paths.as_ref() {
        app.configure_notes_directory(paths.notes.clone());
    }
    let preferences = data_paths.as_ref().map(|paths| paths.appearance.clone());
    let shortcut_preferences = data_paths.as_ref().map(|paths| paths.shortcuts.clone());
    let layout_preferences = data_paths
        .as_ref()
        .filter(|_| options.gev.is_none())
        .map(|paths| paths.layout.clone());
    if let (Some(paths), Some(path)) = (data_paths.as_ref(), preferences.as_ref()) {
        let candidates = preference_candidates(paths, PreferenceKind::Appearance);
        match read_preference_candidates(&candidates) {
            Ok(Some((_, saved))) => app.restore_appearance(&saved),
            Ok(None) => {}
            Err(error) => eprintln!(
                "gevh: cannot read appearance preferences {}: {error}",
                path.display()
            ),
        }
    }
    app.osc8 = !options.no_osc8 && !imported;
    if let (Some(paths), Some(path)) = (data_paths.as_ref(), shortcut_preferences.as_ref()) {
        let candidates = preference_candidates(paths, PreferenceKind::Shortcuts);
        match load_shortcut_preferences(path, &candidates, &app.shortcuts.preferences()) {
            Ok(saved) => app.shortcuts.restore_preferences(&saved),
            Err(error) => eprintln!(
                "gevh: cannot read shortcut preferences {}: {error}",
                path.display()
            ),
        }
    }
    if options.stress {
        app.restart_session(Mode::Stress);
    }
    if terminal
        .size()
        .is_ok_and(|size| size.width >= 76 && size.height >= 24)
    {
        app.open_prompt_workspace();
    }
    if let (Some(paths), Some(path)) = (data_paths.as_ref(), layout_preferences.as_ref()) {
        let candidates = preference_candidates(paths, PreferenceKind::Layout);
        restore_workspace_from(&mut app, path, &candidates);
        // Saved terminal tabs are fresh shells; the layout itself never starts processes.
        app.open_restored_terminals();
    }
    if let Some(root) = gevh::codex_sessions_dir() {
        app.configure_codex_startup(root, options.watch_codex);
    } else if options.watch_codex {
        return Err(
            "cannot resolve the Codex sessions directory; set CODEX_HOME or a home directory"
                .into(),
        );
    }

    if let Some(path) = options.gev {
        if let Err(error) = app.launch_gev(&path) {
            host_input.disable_mouse_capture()?;
            execute!(io::stdout(), DisableBracketedPaste)?;
            ratatui::restore();
            return Err(error.into());
        }
    }
    app.enable_changes_watch();
    let mut app_ipc = attach_ipc(&mut app, AppIpc::start);
    let res = run(
        &mut terminal,
        &mut app,
        &mut host_input,
        preferences.as_deref(),
        shortcut_preferences.as_deref(),
        layout_preferences.as_deref(),
        app_ipc.as_mut(),
    );
    if let Some(ipc) = app_ipc.as_mut() {
        ipc.shutdown_with_app(&mut app);
    }
    if let Err(error) = app.flush_all_notes() {
        eprintln!("gevh: cannot save note at shutdown: {error}");
    }

    host_input.disable_mouse_capture()?;
    execute!(io::stdout(), DisableBracketedPaste)?;
    ratatui::restore();
    res
}

mod stop_signal {
    use std::sync::atomic::{AtomicBool, Ordering};

    static REQUESTED: AtomicBool = AtomicBool::new(false);

    pub fn requested() -> bool {
        REQUESTED.load(Ordering::SeqCst)
    }

    #[cfg(unix)]
    mod platform {
        use super::{Ordering, REQUESTED};
        use std::os::raw::c_int;

        extern "C" fn handle(_signal: c_int) {
            REQUESTED.store(true, Ordering::SeqCst);
        }

        extern "C" {
            fn signal(signal: c_int, handler: usize) -> usize;
        }

        pub fn install() {
            // SIGINT (2) and SIGTERM (15) are portable POSIX signal numbers.
            unsafe {
                signal(2, handle as *const () as usize);
                signal(15, handle as *const () as usize);
            }
        }
    }

    #[cfg(windows)]
    mod platform {
        use super::{Ordering, REQUESTED};
        use windows_sys::Win32::System::Console::{
            SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_C_EVENT,
        };

        unsafe extern "system" fn handle(event: u32) -> i32 {
            if event == CTRL_C_EVENT || event == CTRL_BREAK_EVENT {
                REQUESTED.store(true, Ordering::SeqCst);
                1
            } else {
                0
            }
        }

        pub fn install() {
            unsafe {
                let _ = SetConsoleCtrlHandler(Some(handle), 1);
            }
        }
    }

    #[cfg(not(any(unix, windows)))]
    mod platform {
        pub fn install() {}
    }

    pub fn install() {
        platform::install();
    }
}

fn headless_preference_candidates(
    paths: &gevh::ApplicationDataPaths,
    kind: PreferenceKind,
    include_legacy: bool,
) -> Vec<std::path::PathBuf> {
    if include_legacy {
        return preference_candidates(paths, kind);
    }
    vec![match kind {
        PreferenceKind::Appearance => paths.appearance.clone(),
        PreferenceKind::Shortcuts => paths.shortcuts.clone(),
        PreferenceKind::Layout => paths.layout.clone(),
    }]
}

fn load_headless_preferences(
    app: &mut App,
    paths: Option<&gevh::ApplicationDataPaths>,
    include_legacy: bool,
) {
    let Some(paths) = paths else { return };
    let candidates =
        headless_preference_candidates(paths, PreferenceKind::Appearance, include_legacy);
    match read_preference_candidates(&candidates) {
        Ok(Some((_, saved))) => app.restore_appearance(&saved),
        Ok(None) => {}
        Err(error) => eprintln!("gevh: cannot read appearance preferences: {error}"),
    }
    let candidates =
        headless_preference_candidates(paths, PreferenceKind::Shortcuts, include_legacy);
    match read_preference_candidates(&candidates) {
        Ok(Some((_, saved))) if !saved.trim().is_empty() => {
            app.shortcuts.restore_preferences(&saved);
        }
        Ok(_) => {}
        Err(error) => eprintln!("gevh: cannot read shortcut preferences: {error}"),
    }
    let candidates = headless_preference_candidates(paths, PreferenceKind::Layout, include_legacy);
    match read_preference_candidates(&candidates) {
        Ok(Some((source, saved))) => {
            let is_execution =
                source.file_name().and_then(|name| name.to_str()) == Some("execution-layout.conf");
            let saved = if is_execution {
                normalize_execution_layout(&saved)
            } else {
                saved
            };
            if !saved.trim().is_empty() && app.restore_layout(&saved).is_some() {
                app.open_restored_terminals();
            }
        }
        Ok(None) => {}
        Err(error) => eprintln!("gevh: cannot read layout preferences: {error}"),
    }
}

#[cfg(test)]
fn headless_app_with_data_paths(paths: Option<&gevh::ApplicationDataPaths>) -> App {
    let mut app = App::new();
    app.configure_headless_startup();
    if let Some(paths) = paths {
        app.configure_notes_directory(paths.notes.clone());
    }
    load_headless_preferences(&mut app, paths, false);
    app
}

fn prepare_headless_app() -> (App, Option<gevh::ApplicationDataPaths>) {
    let paths = application_data_paths().ok();
    let mut app = App::new();
    app.configure_headless_startup();
    if let Some(paths) = paths.as_ref() {
        app.configure_notes_directory(paths.notes.clone());
    }
    load_headless_preferences(&mut app, paths.as_ref(), true);
    (app, paths)
}

const PREFERENCE_PERSIST_DEBOUNCE: Duration = Duration::from_millis(400);

struct PreferenceWrite {
    path: PathBuf,
    content: String,
}

struct PreferenceWriter {
    sender: Option<std::sync::mpsc::Sender<PreferenceWrite>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl PreferenceWriter {
    fn start() -> io::Result<Self> {
        let (sender, receiver) = std::sync::mpsc::channel::<PreferenceWrite>();
        let handle = std::thread::Builder::new()
            .name("gevh-preferences".into())
            .spawn(move || {
                let mut last_error = None;
                while let Ok(write) = receiver.recv() {
                    save_preferences_reported(&write.path, &write.content, &mut last_error);
                }
            })?;
        Ok(Self {
            sender: Some(sender),
            handle: Some(handle),
        })
    }

    fn send(&self, writes: Vec<PreferenceWrite>) {
        let Some(sender) = self.sender.as_ref() else {
            return;
        };
        for write in writes {
            let _ = sender.send(write);
        }
    }

    fn finish(mut self) {
        drop(self.sender.take());
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[derive(Default)]
struct PreferenceSnapshot {
    appearance: Option<String>,
    shortcuts: Option<String>,
    layout: Option<String>,
    writer: Option<PreferenceWriter>,
}

impl PreferenceSnapshot {
    fn capture(app: &App, paths: Option<&gevh::ApplicationDataPaths>) -> Self {
        if paths.is_none() {
            return Self::default();
        }
        Self {
            appearance: Some(app.appearance_preferences()),
            shortcuts: Some(app.shortcuts.preferences()),
            layout: Some(app.layout_preferences()),
            writer: None,
        }
    }

    /// Capture changed preference text against the last captured baseline.
    /// Called on the app thread only when debounce expires or on shutdown; the
    /// actual file I/O is handed to the worker thread.
    fn changed_writes(
        &mut self,
        app: &App,
        paths: Option<&gevh::ApplicationDataPaths>,
        quitting_layout: Option<&str>,
    ) -> Vec<PreferenceWrite> {
        let Some(paths) = paths else {
            return Vec::new();
        };
        let mut writes = Vec::new();
        let appearance = app.appearance_preferences();
        if self.appearance.as_deref() != Some(appearance.as_str()) {
            writes.push(PreferenceWrite {
                path: paths.appearance.clone(),
                content: appearance.clone(),
            });
            self.appearance = Some(appearance);
        }
        let shortcuts = app.shortcuts.preferences();
        if self.shortcuts.as_deref() != Some(shortcuts.as_str()) {
            writes.push(PreferenceWrite {
                path: paths.shortcuts.clone(),
                content: shortcuts.clone(),
            });
            self.shortcuts = Some(shortcuts);
        }
        let layout = quitting_layout
            .map(str::to_owned)
            .unwrap_or_else(|| app.layout_preferences());
        if self.layout.as_deref() != Some(layout.as_str()) {
            writes.push(PreferenceWrite {
                path: paths.layout.clone(),
                content: layout.clone(),
            });
            self.layout = Some(layout);
        }
        writes
    }

    #[cfg(test)]
    fn persist(
        &mut self,
        app: &App,
        paths: Option<&gevh::ApplicationDataPaths>,
        quitting_layout: Option<&str>,
        last_error: &mut Option<String>,
    ) {
        let writes = self.changed_writes(app, paths, quitting_layout);
        for write in writes {
            save_preferences_reported(&write.path, &write.content, last_error);
        }
    }

    fn persist_async(
        &mut self,
        app: &App,
        paths: Option<&gevh::ApplicationDataPaths>,
        quitting_layout: Option<&str>,
    ) {
        let writes = self.changed_writes(app, paths, quitting_layout);
        if writes.is_empty() {
            return;
        }
        if self.writer.is_none() {
            match PreferenceWriter::start() {
                Ok(writer) => self.writer = Some(writer),
                Err(error) => {
                    eprintln!("gevh: cannot start preference writer: {error}");
                    let mut last_error = None;
                    for write in writes {
                        save_preferences_reported(&write.path, &write.content, &mut last_error);
                    }
                    return;
                }
            }
        }
        if let Some(writer) = &self.writer {
            writer.send(writes);
        }
    }

    /// Drain background writes and save any final changes synchronously so the
    /// headless process cannot exit between a debounce and its disk write.
    fn flush(
        &mut self,
        app: &App,
        paths: Option<&gevh::ApplicationDataPaths>,
        quitting_layout: Option<&str>,
        last_error: &mut Option<String>,
    ) {
        let writes = self.changed_writes(app, paths, quitting_layout);
        if let Some(writer) = self.writer.take() {
            writer.finish();
        }
        for write in writes {
            save_preferences_reported(&write.path, &write.content, last_error);
        }
    }
}

#[derive(Default)]
struct PersistDebounce {
    deadline: Option<Instant>,
}

impl PersistDebounce {
    fn mark_dirty(&mut self, now: Instant) {
        self.deadline = Some(now + PREFERENCE_PERSIST_DEBOUNCE);
    }

    fn wait(&self, now: Instant) -> Option<Duration> {
        self.deadline
            .map(|deadline| deadline.saturating_duration_since(now))
    }

    fn ready(&self, now: Instant) -> bool {
        self.deadline.is_some_and(|deadline| now >= deadline)
    }

    fn clear(&mut self) {
        self.deadline = None;
    }
}

fn run_headless<E: Fn() -> bool>(
    app: &mut App,
    app_ipc: &mut AppIpc,
    stop: E,
    paths: Option<&gevh::ApplicationDataPaths>,
    snapshots: &mut PreferenceSnapshot,
    last_save_error: &mut Option<String>,
) {
    let samples = start_metrics();
    let refresh_interval = Duration::from_millis(250);
    let mut next_refresh = Instant::now();
    let mut dirty = false;
    let mut preferences = PersistDebounce::default();
    while !app.quit && !stop() {
        let now = Instant::now();
        if now >= next_refresh {
            next_refresh = now + refresh_interval;
            if let Ok(sample) = samples.try_recv() {
                if app.system_metrics != sample {
                    app.system_metrics = sample;
                    dirty = true;
                }
            }
        }
        let report = app_ipc.dispatch_pending(app);
        let mut preferences_changed = report.handled > 0;
        if app.quit || stop() {
            break;
        }
        let ticked = app.tick();
        preferences_changed |= ticked;
        dirty |= ticked || report.handled > 0;
        let workspace = app_ipc.render_workspace(app, dirty);
        dirty = false;
        preferences_changed |= workspace.handled_input;
        app_ipc.publish_terminal_frames(app);
        let now = Instant::now();
        if preferences_changed {
            preferences.mark_dirty(now);
        }
        if preferences.ready(now) {
            preferences.clear();
            snapshots.persist_async(app, paths, None);
        }
        if app.quit || stop() {
            break;
        }
        let poll_for = if report.saturated || workspace.more_pending {
            Duration::ZERO
        } else {
            let ipc_poll = app_ipc.poll_interval();
            let mut wake = app
                .next_wakeup()
                .map_or(ipc_poll, |wakeup| wakeup.min(ipc_poll));
            if let Some(wait) = preferences.wait(now) {
                wake = wake.min(wait);
            }
            wake.min(next_refresh.saturating_duration_since(Instant::now()))
        };
        if !poll_for.is_zero() {
            app_ipc.wait_for_runtime_activity(poll_for);
        }
    }
    let shutdown_layout = app_ipc.take_shutdown_layout();
    snapshots.flush(app, paths, shutdown_layout.as_deref(), last_save_error);
}

fn run_headless_process() -> Result<(), Box<dyn std::error::Error>> {
    let (mut app, paths) = prepare_headless_app();
    app.enable_changes_watch();
    let mut snapshots = PreferenceSnapshot::capture(&app, paths.as_ref());
    let mut last_save_error = None;
    let mut app_ipc = AppIpc::start_headless()?;
    println!("gevh headless instance {}", app_ipc.instance_id());
    io::stdout().flush()?;
    stop_signal::install();
    run_headless(
        &mut app,
        &mut app_ipc,
        stop_signal::requested,
        paths.as_ref(),
        &mut snapshots,
        &mut last_save_error,
    );
    app_ipc.shutdown_with_app(&mut app);
    if let Err(error) = app.flush_all_notes() {
        eprintln!("gevh: cannot save note at shutdown: {error}");
    }
    Ok(())
}

fn read_preference_candidates(
    candidates: &[std::path::PathBuf],
) -> io::Result<Option<(std::path::PathBuf, String)>> {
    for path in candidates {
        match std::fs::read_to_string(path) {
            Ok(saved) => return Ok(Some((path.clone(), saved))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!("{}: {error}", path.display()),
                ))
            }
        }
    }
    Ok(None)
}

fn create_or_read_preference(path: &std::path::Path, defaults: &str) -> io::Result<String> {
    std::fs::create_dir_all(path.parent().expect("preferences path has a parent"))?;
    match std::fs::File::create_new(path) {
        Ok(mut file) => {
            file.write_all(defaults.as_bytes())?;
            Ok(defaults.to_owned())
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            std::fs::read_to_string(path)
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
fn load_or_create_preferences(path: &std::path::Path, defaults: &str) -> io::Result<String> {
    match std::fs::read_to_string(path) {
        Ok(saved) if saved.trim().is_empty() => {
            save_preferences(path, defaults)?;
            Ok(defaults.to_owned())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            create_or_read_preference(path, defaults)
        }
        result => result,
    }
}

fn load_shortcut_preferences(
    current: &std::path::Path,
    candidates: &[std::path::PathBuf],
    defaults: &str,
) -> io::Result<String> {
    match std::fs::read_to_string(current) {
        Ok(saved) if saved.trim().is_empty() => {
            save_preferences(current, defaults)?;
            Ok(defaults.to_owned())
        }
        Ok(saved) => Ok(saved),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match read_preference_candidates(candidates)? {
                Some((_, saved)) if !saved.trim().is_empty() => Ok(saved),
                Some(_) | None => create_or_read_preference(current, defaults),
            }
        }
        Err(error) => Err(error),
    }
}

fn normalize_execution_layout(legacy: &str) -> String {
    // The old imported writer always marked both demo-only tabs closed.
    legacy
        .replace("\r\n", "\n")
        .replace("|answer,system\n", "|\n")
        .replace(",answer,system\n", "\n")
}

#[cfg(test)]
fn restore_workspace(app: &mut App, path: &std::path::Path) {
    let legacy = path.with_file_name("execution-layout.conf");
    restore_workspace_from(app, path, &[path.to_path_buf(), legacy]);
}

fn restore_workspace_from(
    app: &mut App,
    path: &std::path::Path,
    candidates: &[std::path::PathBuf],
) {
    let saved = match read_preference_candidates(candidates) {
        Ok(saved) => saved,
        Err(error) => {
            eprintln!("gevh: cannot read layout preferences: {error}");
            return;
        }
    };
    match saved {
        Some((source, text)) if source == path => {
            if text.trim().is_empty() {
                let defaults = app.layout_preferences();
                if let Err(error) = save_preferences(path, &defaults) {
                    eprintln!(
                        "gevh: cannot save layout preferences {}: {error}",
                        path.display()
                    );
                }
                app.restore_layout(&defaults);
            } else {
                app.restore_layout(&text);
            }
        }
        Some((source, text)) => {
            let is_execution =
                source.file_name().and_then(|name| name.to_str()) == Some("execution-layout.conf");
            if is_execution {
                // Prefer the shared workspace. Never overwrite or remove the old imported file.
                let normalized = normalize_execution_layout(&text);
                app.restore_layout(&normalized);
                let seeded = app.layout_preferences();
                match create_or_read_preference(path, &seeded) {
                    Ok(saved) => {
                        app.restore_layout(&saved);
                    }
                    Err(error) => eprintln!(
                        "gevh: cannot save layout preferences {}: {error}",
                        path.display()
                    ),
                }
            } else if text.trim().is_empty() {
                let defaults = app.layout_preferences();
                match create_or_read_preference(path, &defaults) {
                    Ok(saved) => {
                        app.restore_layout(&saved);
                    }
                    Err(error) => eprintln!(
                        "gevh: cannot save layout preferences {}: {error}",
                        path.display()
                    ),
                }
            } else {
                app.restore_layout(&text);
            }
        }
        None => {
            let defaults = app.layout_preferences();
            match create_or_read_preference(path, &defaults) {
                Ok(saved) => {
                    app.restore_layout(&saved);
                }
                Err(error) => eprintln!(
                    "gevh: cannot save layout preferences {}: {error}",
                    path.display()
                ),
            }
        }
    }
}

#[cfg(test)]
#[test]
fn legacy_layout_only_seeds_a_missing_shared_workspace() -> io::Result<()> {
    let dir = gevh::temp::TestDir::new("layout-upgrade");
    let path = dir.join("layout.conf");
    let legacy = dir.join("execution-layout.conf");
    let mut app = App::from_session(gevh::session::Session::default());
    app.open_prompt_workspace();
    let expected = app.layout_preferences();
    let old = expected.replace("||\n", "||answer,system\n");
    std::fs::write(&legacy, &old)?;
    let mut demo = App::new();
    restore_workspace(&mut demo, &path);
    assert_eq!(demo.layout_preferences(), expected);
    assert_eq!(std::fs::read_to_string(&path)?, expected);
    let shared = App::new().layout_preferences();
    std::fs::write(&path, &shared)?;
    restore_workspace(&mut app, &path);
    assert_eq!(app.layout_preferences(), shared);
    assert_eq!(std::fs::read_to_string(&legacy)?, old);
    drop(dir);
    Ok(())
}

#[cfg(test)]
#[test]
fn first_launch_creates_the_shortcut_file_and_later_launches_preserve_it() -> io::Result<()> {
    let directory = gevh::temp::TestDir::new("first-launch");
    let path = directory.join("shortcuts.conf");
    let defaults = App::new().shortcuts.preferences();
    assert!(defaults.contains("Ctrl+Shift+q = Ctrl+Shift+q\n"));
    assert_eq!(load_or_create_preferences(&path, &defaults)?, defaults);
    assert_eq!(std::fs::read_to_string(&path)?, defaults);
    std::fs::write(&path, "")?;
    assert_eq!(load_or_create_preferences(&path, &defaults)?, defaults);
    assert_eq!(std::fs::read_to_string(&path)?, defaults);
    std::fs::write(&path, "Ctrl+Shift+q = F6\n")?;
    assert_eq!(
        load_or_create_preferences(&path, &defaults)?,
        "Ctrl+Shift+q = F6\n"
    );
    drop(directory);
    Ok(())
}

#[cfg(test)]
mod preference_fallback_tests {
    use super::*;
    use std::path::Path;

    fn temp_base(label: &str) -> gevh::temp::TestDir {
        gevh::temp::TestDir::new(label)
    }

    #[test]
    fn appearance_prefers_new_location_and_preserves_existing_settings() -> io::Result<()> {
        let base = temp_base("appearance");
        let new_dir = base.join("home").join(".gev").join("gevh");
        let legacy_dir = base.join("appdata").join("gevh");
        let gev_pro_dir = base.join("appdata").join("gev-pro");
        std::fs::create_dir_all(&new_dir)?;
        std::fs::create_dir_all(&legacy_dir)?;
        std::fs::create_dir_all(&gev_pro_dir)?;
        let new_path = new_dir.join("appearance.conf");
        let legacy_path = legacy_dir.join("appearance.conf");
        let gev_pro_path = gev_pro_dir.join("appearance.conf");

        let mut legacy_app = App::new();
        legacy_app.show_top_bar = false;
        legacy_app.show_timeline = false;
        legacy_app.show_shortcut_hints = false;
        legacy_app.monitor_gev = false;
        legacy_app.monitor_codex = false;
        let legacy_settings = legacy_app.appearance_preferences();
        std::fs::write(&legacy_path, &legacy_settings)?;
        let candidates = vec![new_path.clone(), legacy_path.clone(), gev_pro_path.clone()];
        let (source, loaded) = read_preference_candidates(&candidates)?.unwrap();
        assert_eq!(source, legacy_path);
        assert_eq!(loaded, legacy_settings);
        assert!(
            !new_path.exists(),
            "reading a legacy file must not create or overwrite the new one"
        );
        let mut restored = App::new();
        restored.restore_appearance(&loaded);
        assert_eq!(restored.appearance_preferences(), legacy_settings);

        // gev-pro remains the last fallback when the older gevh directory is absent.
        std::fs::remove_file(&legacy_path)?;
        std::fs::write(&gev_pro_path, &legacy_settings)?;
        let (source, loaded) = read_preference_candidates(&candidates)?.unwrap();
        assert_eq!(source, gev_pro_path);
        assert_eq!(loaded, legacy_settings);

        // A new-location file always wins; later saves only touch the new location.
        let mut new_app = App::new();
        new_app.show_top_bar = true;
        new_app.show_timeline = true;
        new_app.show_bottom_bar = false;
        new_app.monitor_gev = true;
        let new_settings = new_app.appearance_preferences();
        save_preferences(&new_path, &new_settings)?;
        let (source, loaded) = read_preference_candidates(&candidates)?.unwrap();
        assert_eq!(source, new_path);
        assert_eq!(loaded, new_settings);
        assert_eq!(std::fs::read_to_string(&gev_pro_path)?, legacy_settings);
        std::fs::write(&legacy_path, &legacy_settings)?;
        let (source, loaded) = read_preference_candidates(&candidates)?.unwrap();
        assert_eq!(
            source, new_path,
            "legacy must never overwrite the new location"
        );
        assert_eq!(loaded, new_settings);
        let _ = std::fs::remove_dir_all(base);
        Ok(())
    }

    #[test]
    fn shortcut_fallback_reads_legacy_and_later_saves_use_new_location() -> io::Result<()> {
        let base = temp_base("shortcuts");
        let new_path = base.join("home/.gev/gevh/shortcuts.conf");
        let legacy_path = base.join("appdata/gevh/shortcuts.conf");
        std::fs::create_dir_all(legacy_path.parent().unwrap())?;
        let defaults = App::new().shortcuts.preferences();
        let legacy = defaults.replace("Ctrl+Shift+q = Ctrl+Shift+q\n", "Ctrl+Shift+q = F6\n");
        assert_ne!(legacy, defaults);
        std::fs::write(&legacy_path, &legacy)?;
        let candidates = vec![new_path.clone(), legacy_path.clone()];
        let loaded = load_shortcut_preferences(&new_path, &candidates, &defaults)?;
        assert_eq!(loaded, legacy);
        assert!(!new_path.exists());
        let mut app = App::new();
        app.shortcuts.restore_preferences(&loaded);
        assert!(app.shortcuts.preferences().contains("Ctrl+Shift+q = F6\n"));

        save_preferences(&new_path, &defaults)?;
        assert_eq!(std::fs::read_to_string(&legacy_path)?, legacy);
        let loaded = load_shortcut_preferences(&new_path, &candidates, &defaults)?;
        assert_eq!(
            loaded, defaults,
            "the new location is preferred on later launches"
        );
        assert_eq!(std::fs::read_to_string(&legacy_path)?, legacy);
        let _ = std::fs::remove_dir_all(base);
        Ok(())
    }

    #[test]
    fn layout_fallback_preserves_settings_and_does_not_overwrite_new_or_legacy() -> io::Result<()> {
        let base = temp_base("layout");
        let new_path = base.join("home/.gev/gevh/layout.conf");
        let legacy_dir = base.join("appdata/gevh");
        let legacy_path = legacy_dir.join("layout.conf");
        let execution_path = legacy_dir.join("execution-layout.conf");
        std::fs::create_dir_all(&legacy_dir)?;
        let mut legacy_app = App::new();
        legacy_app.open_prompt_workspace();
        legacy_app.split_focused_layout(gevh::Dir::Horizontal, 0.5);
        let legacy_layout = legacy_app.layout_preferences();
        std::fs::write(&legacy_path, &legacy_layout)?;
        let candidates = vec![
            new_path.clone(),
            legacy_path.clone(),
            execution_path.clone(),
        ];
        let mut restored = App::new();
        restore_workspace_from(&mut restored, &new_path, &candidates);
        assert_eq!(restored.layout_preferences(), legacy_layout);
        assert!(!new_path.exists());

        let mut new_app = App::new();
        new_app.split_focused_layout(gevh::Dir::Vertical, 0.4);
        let new_layout = new_app.layout_preferences();
        save_preferences(&new_path, &new_layout)?;
        let mut preferred = App::new();
        restore_workspace_from(&mut preferred, &new_path, &candidates);
        assert_eq!(preferred.layout_preferences(), new_layout);
        assert_eq!(std::fs::read_to_string(&legacy_path)?, legacy_layout);

        // Simulating a legacy layout next to a new file cannot overwrite the new file.
        std::fs::write(&legacy_path, &legacy_layout)?;
        let mut preferred = App::new();
        restore_workspace_from(&mut preferred, &new_path, &candidates);
        assert_eq!(preferred.layout_preferences(), new_layout);
        assert_eq!(std::fs::read_to_string(&new_path)?, new_layout);
        let _ = std::fs::remove_dir_all(base);
        Ok(())
    }

    #[test]
    fn explicit_paths_and_unwritable_destinations_are_explicit() -> io::Result<()> {
        let base = temp_base("destinations");
        let explicit = base.join("custom").join("appearance.conf");
        save_preferences(&explicit, "theme=Ocean\n")?;
        assert_eq!(std::fs::read_to_string(&explicit)?, "theme=Ocean\n");

        let blocker = base.join("not-a-directory");
        std::fs::write(&blocker, b"blocker")?;
        let blocked = blocker.join("appearance.conf");
        assert!(save_preferences(&blocked, "theme=Ocean\n").is_err());
        let directory_instead_of_file = base.join("directory-as-file");
        std::fs::create_dir(&directory_instead_of_file)?;
        assert!(read_preference_candidates(&[directory_instead_of_file]).is_err());
        assert!(!Path::new(&base.join("home")).exists());
        let _ = std::fs::remove_dir_all(base);
        Ok(())
    }
}

// Limit time away from redraw, playback and PTY updates during sustained input.
const WHEEL_BATCH: usize = 32;

/// Share a frame only between queued wheels. Each gets its own hit test and
/// current child modes. Preserve the first other event for the normal loop.
fn dispatch_mouse(
    first: event::MouseEvent,
    mut handle: impl FnMut(event::MouseEvent),
    mut read_ready: impl FnMut() -> io::Result<Option<Event>>,
) -> io::Result<Option<Event>> {
    handle(first);
    use event::MouseEventKind::{ScrollDown, ScrollUp};
    if matches!(first.kind, ScrollUp | ScrollDown) {
        for _ in 1..WHEEL_BATCH {
            match read_ready()? {
                Some(Event::Mouse(m)) if matches!(m.kind, ScrollUp | ScrollDown) => handle(m),
                other => return Ok(other),
            }
        }
    }
    Ok(None)
}

#[test]
fn wheel_bursts_preserve_coordinates_order_and_frame_boundaries() {
    use event::MouseEventKind::{Moved, ScrollDown, ScrollUp};
    let mouse = |kind, column| event::MouseEvent {
        kind,
        column,
        row: 8,
        modifiers: event::KeyModifiers::NONE,
    };
    let first = mouse(ScrollUp, 2);
    let second = mouse(ScrollDown, 80);
    for stop in [
        Event::Resize(100, 30),
        Event::Mouse(mouse(Moved, 9)),
        Event::Paste(String::new()),
    ] {
        let mut queue = [Event::Mouse(second), stop.clone(), Event::Mouse(first)].into_iter();
        let mut seen = Vec::new();
        let pending = dispatch_mouse(first, |m| seen.push(m), || Ok(queue.next())).unwrap();
        assert_eq!(seen, [first, second]);
        assert_eq!(pending, Some(stop));
        assert_eq!(queue.next(), Some(Event::Mouse(first)));
    }
    let mut count = 0;
    let mut queue = std::iter::repeat_n(Event::Mouse(first), WHEEL_BATCH);
    assert_eq!(
        dispatch_mouse(first, |_| count += 1, || Ok(queue.next())).unwrap(),
        None
    );
    assert_eq!(count, WHEEL_BATCH);
    assert_eq!(queue.len(), 1);
}

#[test]
fn ipc_startup_failure_preserves_interactive_state_and_reports_feedback() {
    let mut app = App::new();
    let ipc = attach_ipc(&mut app, || {
        Err(gevh::ipc::ServerError::Io(io::Error::other(
            "injected IPC startup failure",
        )))
    });
    assert!(ipc.is_none());
    assert!(
        app.feedback_message()
            .is_some_and(|message| message.contains("Terminal access unavailable")),
        "startup failure must be exposed through existing feedback"
    );
    app.pump_shells();
    let _ = app.tick();
    assert!(
        !app.quit,
        "IPC failure must preserve normal interactive operation"
    );
}

#[test]
fn shutdown_cleanup_does_not_overwrite_the_saved_shell_layout() {
    let mut app = App::new();
    app.split_focused(gevh::Dir::Horizontal);
    let before = app.layout_preferences();
    assert!(before.contains("terminal"), "pre-quit layout: {before}");
    app.confirm_quit = true;
    app.handle_key(
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('y'),
            crossterm::event::KeyModifiers::NONE,
        ),
        20,
    );
    assert!(app.quit);
    assert!(
        !app.layout_preferences().contains("terminal"),
        "shutdown cleanup removes runtime shell tabs"
    );
    let saved = layout_to_persist(&app, Some(&before), app.quit);
    assert_eq!(saved, before);
    let mut reopened = App::new();
    reopened.restore_layout(&saved).unwrap();
    assert!(
        reopened.layout_preferences().contains("terminal"),
        "the persisted layout still has the shell tab"
    );
}

#[test]
fn headless_startup_loads_persisted_appearance_shortcuts_and_layout() -> io::Result<()> {
    let base = gevh::temp::TestDir::new("headless-persisted-state");
    let root = base.path().join("home").join(".gev").join("gevh");
    let paths = gevh::ApplicationDataPaths {
        root: root.clone(),
        appearance: root.join("appearance.conf"),
        shortcuts: root.join("shortcuts.conf"),
        layout: root.join("layout.conf"),
        notes: root.join("notes"),
        terminal_recordings: root.join("terminal-recordings"),
    };
    std::fs::create_dir_all(&paths.root)?;
    let mut expected = App::new();
    expected.configure_headless_startup();
    expected.restore_appearance("top=false\nhints=false\ntheme=Ocean\n");
    expected
        .shortcuts
        .restore_preferences("Ctrl+Shift+q = F6\n");
    expected.open_prompt_workspace();
    let mut preset = App::new();
    preset.split_focused_layout(gevh::Dir::Horizontal, 0.5);
    expected
        .layout_presets
        .push(("Custom".into(), preset.layout_preferences()));
    std::fs::write(&paths.appearance, expected.appearance_preferences())?;
    std::fs::write(&paths.shortcuts, expected.shortcuts.preferences())?;
    std::fs::write(&paths.layout, expected.layout_preferences())?;

    let loaded = headless_app_with_data_paths(Some(&paths));
    assert_eq!(
        loaded.appearance_preferences(),
        expected.appearance_preferences()
    );
    assert_eq!(
        loaded.shortcuts.preferences(),
        expected.shortcuts.preferences()
    );
    assert_eq!(loaded.layout_preferences(), expected.layout_preferences());
    drop(base);
    Ok(())
}

#[test]
fn headless_changes_persist_to_the_same_preference_stores() -> io::Result<()> {
    let base = gevh::temp::TestDir::new("headless-persist-changes");
    let root = base.path().join("home").join(".gev").join("gevh");
    let paths = gevh::ApplicationDataPaths {
        root: root.clone(),
        appearance: root.join("appearance.conf"),
        shortcuts: root.join("shortcuts.conf"),
        layout: root.join("layout.conf"),
        notes: root.join("notes"),
        terminal_recordings: root.join("terminal-recordings"),
    };
    let mut app = headless_app_with_data_paths(Some(&paths));
    let mut snapshots = PreferenceSnapshot::capture(&app, Some(&paths));
    let mut last_error = None;
    app.restore_appearance("top=false\nhints=false\ntheme=Ocean\n");
    app.shortcuts.restore_preferences("Ctrl+Shift+q = F6\n");
    app.split_focused_layout(gevh::Dir::Horizontal, 0.4);
    let mut preset = App::new();
    preset.open_prompt_workspace();
    app.layout_presets
        .push(("Custom".into(), preset.layout_preferences()));
    snapshots.persist(&app, Some(&paths), None, &mut last_error);
    assert!(last_error.is_none());
    assert_eq!(
        std::fs::read_to_string(&paths.appearance)?,
        app.appearance_preferences()
    );
    assert_eq!(
        std::fs::read_to_string(&paths.shortcuts)?,
        app.shortcuts.preferences()
    );
    assert_eq!(
        std::fs::read_to_string(&paths.layout)?,
        app.layout_preferences()
    );

    let loaded = headless_app_with_data_paths(Some(&paths));
    assert_eq!(
        loaded.appearance_preferences(),
        app.appearance_preferences()
    );
    assert_eq!(loaded.shortcuts.preferences(), app.shortcuts.preferences());
    assert_eq!(loaded.layout_preferences(), app.layout_preferences());
    drop(base);
    Ok(())
}

#[test]
fn preference_debounce_resets_until_quiet_and_fires_once() {
    let base = Instant::now();
    let mut debounce = PersistDebounce::default();
    assert!(!debounce.ready(base));
    assert_eq!(debounce.wait(base), None);

    debounce.mark_dirty(base);
    assert_eq!(debounce.wait(base), Some(PREFERENCE_PERSIST_DEBOUNCE));
    assert!(!debounce.ready(base + PREFERENCE_PERSIST_DEBOUNCE - Duration::from_millis(1)));

    let later = base + Duration::from_millis(100);
    debounce.mark_dirty(later);
    assert!(!debounce.ready(base + PREFERENCE_PERSIST_DEBOUNCE));
    assert!(debounce.ready(later + PREFERENCE_PERSIST_DEBOUNCE));

    debounce.clear();
    assert!(!debounce.ready(later + PREFERENCE_PERSIST_DEBOUNCE));
}

#[test]
fn headless_async_flush_persists_latest_state_and_quit_layout() -> io::Result<()> {
    let base = gevh::temp::TestDir::new("headless-async-persist");
    let root = base.path().join("home").join(".gev").join("gevh");
    let paths = gevh::ApplicationDataPaths {
        root: root.clone(),
        appearance: root.join("appearance.conf"),
        shortcuts: root.join("shortcuts.conf"),
        layout: root.join("layout.conf"),
        notes: root.join("notes"),
        terminal_recordings: root.join("terminal-recordings"),
    };
    let mut app = headless_app_with_data_paths(Some(&paths));
    let mut snapshots = PreferenceSnapshot::capture(&app, Some(&paths));
    let mut last_error = None;

    snapshots.persist_async(&app, Some(&paths), None);
    assert!(
        !paths.appearance.exists() && !paths.layout.exists(),
        "an unchanged baseline must not write preference files"
    );

    app.restore_appearance("top=false\nhints=false\ntheme=Ocean\n");
    app.split_focused_layout(gevh::Dir::Horizontal, 0.4);
    snapshots.persist_async(&app, Some(&paths), None);
    let expected_appearance = app.appearance_preferences();
    let expected_layout = app.layout_preferences();
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if std::fs::read_to_string(&paths.appearance).ok().as_deref()
            == Some(expected_appearance.as_str())
            && std::fs::read_to_string(&paths.layout).ok().as_deref()
                == Some(expected_layout.as_str())
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "background preference write stalled"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    // A later change followed by quit cleanup must still preserve the
    // pre-quit layout and the final appearance state.
    let preserved_layout = app.layout_preferences();
    app.split_focused_layout(gevh::Dir::Vertical, 0.5);
    app.restore_appearance("top=true\nhints=true\ntheme=Ocean\n");
    snapshots.flush(
        &app,
        Some(&paths),
        Some(preserved_layout.as_str()),
        &mut last_error,
    );
    assert!(last_error.is_none());
    assert_eq!(
        std::fs::read_to_string(&paths.appearance)?,
        app.appearance_preferences()
    );
    assert_eq!(std::fs::read_to_string(&paths.layout)?, preserved_layout);

    let loaded = headless_app_with_data_paths(Some(&paths));
    assert_eq!(
        loaded.appearance_preferences(),
        app.appearance_preferences()
    );
    assert_eq!(loaded.layout_preferences(), preserved_layout);
    drop(base);
    Ok(())
}

#[test]
fn headless_startup_has_zero_terminals_and_no_layout_demo_or_codex_side_effects() {
    let base = gevh::temp::TestDir::new("headless-startup");
    let root = base.path().join("home").join(".gev").join("gevh");
    let paths = gevh::ApplicationDataPaths {
        root: root.clone(),
        appearance: root.join("appearance.conf"),
        shortcuts: root.join("shortcuts.conf"),
        layout: root.join("layout.conf"),
        notes: root.join("notes"),
        terminal_recordings: root.join("terminal-recordings"),
    };
    let mut app = headless_app_with_data_paths(Some(&paths));
    assert!(app.list_terminals().is_empty());
    assert!(!app.has_terminals());
    assert!(app.monitor_gev, "terminal-owned monitoring stays on");
    assert!(!app.monitor_codex, "global Codex monitoring stays off");
    assert!(app.next_wakeup().is_none());
    assert!(
        !paths.root.exists(),
        "headless startup must not seed demo, layout or preference files"
    );
    assert!(app.flush_all_notes().is_ok());
    let _ = std::fs::remove_dir_all(base.path());
}

#[test]
fn watch_codex_flag_overrides_saved_preference_without_rewriting_it() {
    let root = gevh::temp::TestDir::new("watch-flag");
    let mut app = gevh::App::new();
    app.restore_appearance("monitor_codex=false\n");
    assert!(!app.monitor_codex);
    app.configure_codex_startup(root.to_path_buf(), true);
    assert!(
        !app.monitor_codex,
        "--watch-codex does not change the saved preference"
    );
    assert!(app
        .appearance_preferences()
        .contains("monitor_codex=false\n"));
    assert_eq!(app.next_wakeup(), Some(Duration::from_millis(250)));

    let mut disabled = gevh::App::new();
    disabled.restore_appearance("monitor_codex=false\n");
    disabled.configure_codex_startup(root.to_path_buf(), false);
    assert!(
        disabled.next_wakeup().is_none(),
        "disabled startup starts no watcher"
    );

    let mut default = gevh::App::new();
    default.configure_codex_startup(root.to_path_buf(), false);
    assert!(default.monitor_codex);
    assert_eq!(default.next_wakeup(), Some(Duration::from_millis(250)));
    let _ = std::fs::remove_dir_all(root);
}

fn save_preferences_reported(
    path: &std::path::Path,
    settings: &str,
    last_error: &mut Option<String>,
) -> bool {
    match save_preferences(path, settings) {
        Ok(()) => {
            *last_error = None;
            true
        }
        Err(error) => {
            let message = format!("gevh: cannot save preferences {}: {error}", path.display());
            if last_error.as_deref() != Some(message.as_str()) {
                eprintln!("{message}");
                *last_error = Some(message);
            }
            false
        }
    }
}

/// Layout text to save after an input event. Once the event has accepted
/// application quit, shell cleanup may already have removed runtime tabs, so
/// the pre-event snapshot is the configuration the user actually had.
fn layout_to_persist(app: &App, before_event: Option<&str>, quitting: bool) -> String {
    if quitting {
        before_event
            .map(str::to_owned)
            .unwrap_or_else(|| app.layout_preferences())
    } else {
        app.layout_preferences()
    }
}

fn attach_ipc(
    app: &mut App,
    start: impl FnOnce() -> Result<AppIpc, gevh::ipc::ServerError>,
) -> Option<AppIpc> {
    match start() {
        Ok(ipc) => Some(ipc),
        Err(error) => {
            let message = format!("Terminal access unavailable · {error}");
            eprintln!("gevh: {message}");
            app.show_feedback(message);
            None
        }
    }
}

fn run<B: ratatui::backend::Backend + io::Write>(
    terminal: &mut Terminal<B>,
    app: &mut App,
    input: &mut gevh::host_input::HostInput,
    preferences: Option<&std::path::Path>,
    shortcut_preferences: Option<&std::path::Path>,
    layout_preferences: Option<&std::path::Path>,
    mut app_ipc: Option<&mut AppIpc>,
) -> Result<(), Box<dyn std::error::Error>>
where
    B::Error: std::error::Error + 'static,
{
    let samples = start_metrics();
    let refresh_interval = Duration::from_millis(250);
    let mut next_refresh = Instant::now();
    // How often to look for pty output while a real shell tab is open.
    let poll_real = Duration::from_millis(16);
    // Draw only when something actually changed. A real pty makes the loop poll every 16 ms; if we
    // painted unconditionally, that would be ~60 full frames a second forever, which floods the
    // host terminal and makes the hardware cursor appear to stutter. Same rule the idle wall
    // already followed, applied to the whole loop.
    let mut dirty = true;
    let mut pending = None;
    let mut saved_appearance = preferences.map(|_| app.appearance_preferences());
    let mut saved_layout = layout_preferences.map(|_| app.layout_preferences());
    let mut last_save_error: Option<String> = None;
    while !app.quit {
        let now = Instant::now();
        if now >= next_refresh {
            next_refresh = now + refresh_interval;
            if let Ok(sample) = samples.try_recv() {
                dirty |= app.system_metrics != sample;
                app.system_metrics = sample;
            }
        }
        let mut ipc_more_pending = false;
        if let Some(ipc) = app_ipc.as_deref_mut() {
            let report = ipc.dispatch_pending(app);
            ipc_more_pending = report.saturated;
            dirty |= report.handled > 0;
        }
        if dirty {
            terminal.draw(|f| draw(f, app))?;
            dirty = false;
            if let Some(text) = app.take_selection_copy() {
                let _ = gevh::host_input::copy_to_clipboard(terminal.backend_mut(), text);
            }
            if let Some(text) = app.take_markdown_copy() {
                let _ = gevh::host_input::copy_to_clipboard(terminal.backend_mut(), &text);
            }
            if let Some(text) = app.take_clipboard_copy() {
                let _ = gevh::host_input::copy_to_clipboard(terminal.backend_mut(), &text);
            }
            // ratatui strips escape sequences from cells. Attach the hyperlink after drawing.
            if app.osc8 {
                for link in &app.hits.file_links {
                    write!(
                        terminal.backend_mut(),
                        "\x1b[{};{}H\x1b]8;;{}\x1b\\{}\x1b]8;;\x1b\\",
                        link.rect.y + 1,
                        link.rect.x + 1,
                        link.url,
                        link.text
                    )?;
                    ratatui::backend::Backend::flush(terminal.backend_mut())?;
                }
            }
        }

        // A real PTY can produce output at any moment, so poll it between scheduled updates.
        let until_refresh = next_refresh.saturating_duration_since(Instant::now());
        let poll_for = app
            .next_wakeup()
            .unwrap_or(until_refresh)
            .min(until_refresh);
        let poll_for = if !app.has_terminals() {
            poll_for
        } else {
            poll_for.min(poll_real)
        };
        let poll_for = match app_ipc.as_deref() {
            Some(ipc) => poll_for.min(ipc.poll_interval()),
            None => poll_for,
        };
        let poll_for = if ipc_more_pending {
            Duration::ZERO
        } else {
            poll_for
        };
        let input_ready = pending.is_some() || input.poll(poll_for)?;
        if let Some(notice) = input.take_notice() {
            app.show_feedback(notice);
            dirty = true;
        }
        // Imported clicks must refer to the frame the user saw, even if a
        // new record would move a tile or change the Live file link.
        let defer_tick = input_ready && app.snapshot().is_some();
        if !defer_tick {
            dirty |= app.tick();
            if let Some(ipc) = app_ipc.as_deref_mut() {
                ipc.publish_terminal_frames(app);
            }
        }
        if input_ready {
            let ev = match pending.take() {
                Some(ev) => ev,
                None => input.read()?,
            };
            if let Some(notice) = input.take_notice() {
                app.show_feedback(notice);
                dirty = true;
            }
            // A quit key terminates shells as part of shutdown. Keep the layout
            // from before that cleanup so the final save cannot erase the tabs.
            let layout_before_event = layout_preferences.map(|_| app.layout_preferences());
            // Save divider changes on mouse release, and skip events that only move the pointer.
            let check_layout = match &ev {
                Event::Key(key) => key.kind == KeyEventKind::Press,
                Event::Mouse(mouse) => !matches!(
                    mouse.kind,
                    event::MouseEventKind::Moved | event::MouseEventKind::Drag(_)
                ),
                Event::Paste(_) => true,
                _ => false,
            };
            let h = app.hits.wall.height.max(1);
            match ev {
                Event::Key(k) if k.kind == KeyEventKind::Press => {
                    let shortcuts_before = shortcut_preferences
                        .filter(|_| {
                            app.settings_open && app.settings_page == SettingsPage::Shortcuts
                        })
                        .map(|path| (path, app.shortcuts.preferences()));
                    app.handle_key(k, h);
                    if let Some((path, before)) = shortcuts_before {
                        let after = app.shortcuts.preferences();
                        if before != after {
                            save_preferences_reported(path, &after, &mut last_save_error);
                        }
                    }
                    dirty = true;
                }
                Event::Mouse(m) => {
                    // Mouse events do not always change something that `tick` can see: grabbing a
                    // divider mutates the layout tree, and a move with no drag changes nothing at
                    // all. Repaint for presses/drags/resizes, ignore bare movement.
                    let structural = !matches!(m.kind, event::MouseEventKind::Moved);
                    pending = dispatch_mouse(
                        m,
                        |m| {
                            app.handle_mouse(m, h);
                        },
                        || {
                            if input.poll(Duration::ZERO)? {
                                input.read().map(Some)
                            } else {
                                Ok(None)
                            }
                        },
                    )?;
                    dirty |= structural;
                }
                Event::Paste(text) => {
                    app.handle_paste(&text);
                    dirty = true;
                }
                Event::Resize(_, _) => {
                    app.clear_rendered_selection();
                    app.hits = Default::default();
                    app.invalidate_wall_geometry(); // force re-flow
                    dirty = true;
                }
                _ => {}
            }
            if app.take_detach_request() {
                app.quit = true;
            }
            if let (true, Some(path), Some(saved)) =
                (check_layout, preferences, &mut saved_appearance)
            {
                let current = app.appearance_preferences();
                if current != *saved
                    && save_preferences_reported(path, &current, &mut last_save_error)
                {
                    *saved = current;
                }
            }
            if let (true, Some(path), Some(saved)) =
                (check_layout, layout_preferences, &mut saved_layout)
            {
                let current = layout_to_persist(app, layout_before_event.as_deref(), app.quit);
                if current != *saved
                    && save_preferences_reported(path, &current, &mut last_save_error)
                {
                    *saved = current;
                }
            }
            let _ = io::stdout().flush();
        }
        if defer_tick {
            dirty |= app.tick();
            if let Some(ipc) = app_ipc.as_deref_mut() {
                ipc.publish_terminal_frames(app);
            }
        }
    }
    Ok(())
}
