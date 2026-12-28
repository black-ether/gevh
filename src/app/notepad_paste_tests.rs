//! Q4-P6g.3: Notepad terminal paste routing and safety.

use super::*;
use crate::bsp::Dir;
use crate::pty::PtyTab;
use ratatui::{backend::TestBackend, Terminal};
use serde_json::Value;

fn temp_dir(label: &str) -> crate::temp::TestDir {
    crate::temp::TestDir::new(label)
}

fn decode_bytes(record: &Value) -> Vec<u8> {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let text = record["bytes"].as_str().unwrap();
    let bytes = text.as_bytes();
    let mut output = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let value = |byte: u8| {
            TABLE
                .iter()
                .position(|&candidate| candidate == byte)
                .unwrap() as u32
        };
        let a = value(bytes[i]);
        let b = value(bytes[i + 1]);
        let c = if bytes[i + 2] == b'=' {
            0
        } else {
            value(bytes[i + 2])
        };
        let d = if bytes[i + 3] == b'=' {
            0
        } else {
            value(bytes[i + 3])
        };
        output.push(((a << 2) | (b >> 4)) as u8);
        if bytes[i + 2] != b'=' {
            output.push((((b & 0x0f) << 4) | (c >> 2)) as u8);
        }
        if bytes[i + 3] != b'=' {
            output.push((((c & 0x03) << 6) | d) as u8);
        }
        i += 4;
    }
    output
}

fn inputs(path: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|record| record["kind"] == "input" && record["origin"] != "protocol_reply")
        .map(|record| {
            (
                record["origin"].as_str().unwrap().to_owned(),
                decode_bytes(&record),
            )
        })
        .collect()
}

fn spawn_tab(dir: &std::path::Path) -> PtyTab {
    let (shell, command) = if cfg!(windows) {
        let mut command = portable_pty::CommandBuilder::new("cmd.exe");
        command.args(["/d", "/c", "ping -n 3 127.0.0.1 >nul"]);
        (std::path::PathBuf::from("cmd.exe"), command)
    } else {
        let mut command = portable_pty::CommandBuilder::new("/bin/sh");
        command.args(["-c", "sleep 5"]);
        (std::path::PathBuf::from("/bin/sh"), command)
    };
    PtyTab::spawn_command_with_recording(
        80,
        24,
        &shell,
        command,
        Some(dir.to_path_buf()),
        crate::pty::RecorderOptions::default(),
    )
    .unwrap()
}

fn spawn_tab_in(app: &mut App, dir: &std::path::Path, pane: crate::bsp::PaneId) -> ShellId {
    let tab = spawn_tab(dir);
    let id = app.insert_shell(tab, pane);
    app.set_kind_in(pane, pane::Kind::Shell(id));
    id
}

fn recording_path(app: &App, shell: ShellId) -> std::path::PathBuf {
    app.ws.shells[&shell]
        .recording_path()
        .unwrap()
        .to_path_buf()
}

fn wait_for_input_delivery(app: &App, shell: ShellId) {
    assert!(
        app.ws.shells[&shell].wait_for_input_idle(std::time::Duration::from_secs(5)),
        "accepted notepad paste was not delivered before recording assertion"
    );
}

fn draw_text(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn click(app: &mut App, rect: Rect) {
    app.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x + rect.width / 2,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        },
        30,
    );
}

fn empty_pane(app: &mut App, pane: crate::bsp::PaneId) {
    let tabs: Vec<TabId> = app
        .win
        .tab_strip(pane)
        .map(|strip| strip.tabs().iter().map(|tab| tab.id()).collect())
        .unwrap_or_default();
    for tab in tabs {
        app.remove_tab(pane, tab);
    }
    app.win.layout.set_focus(pane);
}

#[test]
fn notepad_paste_routes_complete_unsaved_document_to_selected_terminal() {
    let dir = temp_dir("notepad-paste-route");
    let mut app = App::new();
    let left = app.win.layout.focus();
    let right = app.win.layout.split(left, Dir::Horizontal, 0.5).unwrap();
    let notepad_pane = app.win.layout.split(right, Dir::Vertical, 0.5).unwrap();
    app.win.tabs.insert(notepad_pane, TabStrip::new());
    let left_shell = spawn_tab_in(&mut app, dir.path(), left);
    let right_shell = spawn_tab_in(&mut app, dir.path(), right);
    let left_path = recording_path(&app, left_shell);
    let right_path = recording_path(&app, right_shell);
    for shell in [left_shell, right_shell] {
        app.ws.shells.get_mut(&shell).unwrap().feed(b"\x1b[?2004h");
    }

    empty_pane(&mut app, notepad_pane);
    let payload = "  draft\n\tindent\tcafé αβ😀\n\nlast line";
    app.handle_paste(payload);
    app.handle_key(KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE), 30);
    let expected = format!("{payload}!");
    assert_eq!(
        app.focused_notepad_text().as_deref(),
        Some(expected.as_str())
    );
    app.clipboard_copy = Some("keep clipboard".into());

    let destinations = app.notepad_paste_destinations();
    assert_eq!(destinations.len(), 2);
    assert_ne!(destinations[0].label, destinations[1].label);
    assert_eq!(
        destinations
            .iter()
            .filter(
                |destination| destination.shell == left_shell || destination.shell == right_shell
            )
            .count(),
        2
    );
    for destination in &destinations {
        assert_eq!(
            destination.label,
            app.terminal_title(destination.shell).unwrap(),
            "destination labels use each terminal's display name"
        );
    }

    let rendered = draw_text(&mut app, 100, 30);
    assert!(rendered.contains("Paste"), "{rendered}");
    let selector = app
        .hits
        .notepad_paste_selectors
        .iter()
        .find(|(pane, _)| *pane == notepad_pane)
        .map(|(_, rect)| *rect)
        .expect("Notepad destination selector");
    click(&mut app, selector);
    draw_text(&mut app, 100, 30);
    assert!(app.notepad_paste_menu.is_some());
    let row = app
        .hits
        .notepad_paste_menu_rows
        .iter()
        .find(|(_, shell)| *shell == right_shell)
        .map(|(rect, _)| *rect)
        .expect("right terminal in destination list");
    click(&mut app, row);
    assert_eq!(app.notepad_paste_target, Some(right_shell));

    draw_text(&mut app, 100, 30);
    let paste = app
        .hits
        .notepad_paste_buttons
        .iter()
        .find(|(pane, _)| *pane == notepad_pane)
        .map(|(_, rect)| *rect)
        .expect("enabled Paste action");
    click(&mut app, paste);

    assert_eq!(
        app.focused_notepad_text().as_deref(),
        Some(expected.as_str())
    );
    assert_eq!(app.take_clipboard_copy().as_deref(), Some("keep clipboard"));
    wait_for_input_delivery(&app, right_shell);
    drop(app);
    let right_inputs = inputs(&right_path);
    let left_inputs = inputs(&left_path);
    assert!(left_inputs.is_empty(), "{left_inputs:?}");
    assert_eq!(
        right_inputs,
        vec![(
            "paste".into(),
            format!("\x1b[200~{expected}\x1b[201~").into_bytes()
        )]
    );
    assert!(!right_inputs[0].1.contains(&b'\r'));
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn selector_deduplicates_shared_shell_and_routes_by_shell_id() {
    let dir = temp_dir("notepad-paste-shared");
    let mut app = App::new();
    let left = app.win.layout.focus();
    let right = app.win.layout.split(left, Dir::Horizontal, 0.5).unwrap();
    let tab = spawn_tab(dir.path());
    let shared = app.insert_shared_shell(tab);
    let path = recording_path(&app, shared);
    app.ws.shells.get_mut(&shared).unwrap().feed(b"\x1b[?2004h");

    app.add_notepad_tab(left);
    app.handle_paste("shared\n\tbody");
    let destinations = app.notepad_paste_destinations();
    assert_eq!(destinations.len(), 1);
    assert_eq!(destinations[0].shell, shared);
    assert_eq!(destinations[0].label, app.terminal_title(shared).unwrap());
    assert!(app.shell_placed_elsewhere(left, shared));
    assert!(app.win.tab_strip(right).is_some_and(|strip| strip
        .tabs()
        .iter()
        .any(|tab| tab.kind() == TabKind::Shell(shared))));

    app.notepad_paste_target = Some(shared);
    assert!(app.paste_notepad_to_terminal(left));
    wait_for_input_delivery(&app, shared);
    drop(app);
    let recorded = inputs(&path);
    assert_eq!(
        recorded,
        vec![(
            "paste".into(),
            "\x1b[200~shared\n\tbody\x1b[201~".as_bytes().to_vec()
        )]
    );
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn closed_destination_disables_paste_without_redirecting() {
    let dir = temp_dir("notepad-paste-closed");
    let mut app = App::new();
    let left = app.win.layout.focus();
    let right = app.win.layout.split(left, Dir::Horizontal, 0.5).unwrap();
    let selected = spawn_tab_in(&mut app, dir.path(), left);
    let other = spawn_tab_in(&mut app, dir.path(), right);
    let selected_path = recording_path(&app, selected);
    let other_path = recording_path(&app, other);
    for shell in [selected, other] {
        app.ws.shells.get_mut(&shell).unwrap().feed(b"\x1b[?2004h");
    }

    app.add_notepad_tab(right);
    app.handle_paste("chosen\ndestination");
    app.notepad_paste_target = Some(selected);
    assert!(app.paste_notepad_to_terminal(right));

    // PTY delivery is asynchronous (Q4-P7b-C5b): establish that the accepted
    // paste was actually delivered before closing the destination, instead
    // of racing the writer thread against termination, which would cancel
    // the queued operation and leave no input record.
    assert!(
        app.ws.shells[&selected].wait_for_input_idle(std::time::Duration::from_secs(5)),
        "accepted paste was not delivered before the destination closed"
    );

    app.terminate_terminal(selected);
    draw_text(&mut app, 100, 30);
    assert!(app.hits.notepad_paste_buttons.is_empty());
    assert!(app.notepad_paste_target_unavailable());
    assert!(!app.paste_notepad_to_terminal(right));
    assert!(app
        .feedback
        .as_deref()
        .is_some_and(|feedback| feedback.contains("closed")));
    assert_eq!(
        app.focused_notepad_text().as_deref(),
        Some("chosen\ndestination")
    );
    drop(app);
    assert_eq!(
        inputs(&selected_path),
        vec![(
            "paste".into(),
            "\x1b[200~chosen\ndestination\x1b[201~".as_bytes().to_vec()
        )]
    );
    assert!(inputs(&other_path).is_empty());
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn empty_note_disables_paste_and_does_not_write() {
    let dir = temp_dir("notepad-paste-empty");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let shell = spawn_tab_in(&mut app, dir.path(), pane);
    let path = recording_path(&app, shell);
    app.add_notepad_tab(pane);
    app.handle_paste("");
    draw_text(&mut app, 100, 30);
    assert!(app
        .hits
        .notepad_paste_selectors
        .iter()
        .any(|(owner, _)| *owner == pane));
    assert!(app.hits.notepad_paste_buttons.is_empty());
    assert!(!app.paste_notepad_to_terminal(pane));
    assert!(app
        .feedback
        .as_deref()
        .is_some_and(|feedback| feedback.contains("empty")));
    drop(app);
    assert!(inputs(&path).is_empty());
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn notepad_paste_refuses_delimiters_and_control_characters_without_writing() {
    let dir = temp_dir("notepad-paste-unsafe-content");
    let mut app = App::new();
    let left = app.win.layout.focus();
    let right = app.win.layout.split(left, Dir::Horizontal, 0.5).unwrap();
    let shell = spawn_tab_in(&mut app, dir.path(), left);
    let path = recording_path(&app, shell);
    app.ws
        .shells
        .get_mut(&shell)
        .unwrap()
        .feed(b"\x1b[?2004h");
    let cases = [
        (
            "safe\n\x1b[201~\necho SYNTHETIC_COMMAND\n",
            "bracketed-paste delimiter",
        ),
        ("\x1b[200~payload", "bracketed-paste delimiter"),
        ("before\x03after", "U+0003"),
        ("before\x1bafter", "U+001B"),
        ("before\x7fafter", "U+007F"),
        ("before\u{0085}after", "U+0085"),
        ("before\u{009b}201~after", "U+009B"),
    ];
    for (payload, expected) in cases {
        app.add_notepad_tab(right);
        app.handle_paste(payload);
        app.notepad_paste_target = Some(shell);
        assert_eq!(app.focused_notepad_text().as_deref(), Some(payload));
        app.feedback = None;
        assert!(!app.paste_notepad_to_terminal(right), "{payload:?}");
        assert!(
            app.feedback
                .as_deref()
                .is_some_and(|feedback| feedback.contains(expected)),
            "expected {expected:?} in feedback for {payload:?}, got {:?}",
            app.feedback
        );
        assert_eq!(app.focused_notepad_text().as_deref(), Some(payload));
        assert_eq!(app.notepad_paste_target, Some(shell));
    }
    drop(app);
    assert!(inputs(&path).is_empty(), "{:?}", inputs(&path));
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn notepad_paste_refuses_unsafe_content_loaded_from_note_file() {
    let dir = temp_dir("notepad-paste-loaded-unsafe");
    let notes = dir.join("notes");
    std::fs::create_dir_all(&notes).unwrap();
    let mut app = App::new();
    app.configure_notes_directory(notes.clone());
    let left = app.win.layout.focus();
    let right = app.win.layout.split(left, Dir::Horizontal, 0.5).unwrap();
    let shell = spawn_tab_in(&mut app, dir.path(), left);
    let path = recording_path(&app, shell);
    app.ws
        .shells
        .get_mut(&shell)
        .unwrap()
        .feed(b"\x1b[?2004h");
    let cases = [
        (
            "unsafeend",
            "safe\n\x1b[201~\necho SYNTHETIC_COMMAND\n",
            "bracketed-paste delimiter",
        ),
        ("unsafectrl", "prefix\x03suffix\nline", "U+0003"),
        ("unsafedel", "prefix\x7fsuffix", "U+007F"),
        ("unsafec1", "prefix\u{0085}suffix", "U+0085"),
        ("unsafenul", "prefix\x00suffix", "U+0000"),
    ];
    for (stem, content, expected) in cases {
        let id = NoteId::parse(stem).unwrap();
        let file = notes.join(format!("{stem}.txt"));
        std::fs::write(&file, content).unwrap();
        app.open_saved_note(right, id).expect("open saved note");
        assert_eq!(app.focused_notepad_text().as_deref(), Some(content));
        app.notepad_paste_target = Some(shell);
        app.feedback = None;
        assert!(!app.paste_notepad_to_terminal(right), "{stem}");
        assert!(
            app.feedback
                .as_deref()
                .is_some_and(|feedback| feedback.contains(expected)),
            "expected {expected:?} in feedback for {stem}, got {:?}",
            app.feedback
        );
        assert_eq!(app.focused_notepad_text().as_deref(), Some(content));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), content);
    }
    drop(app);
    assert!(inputs(&path).is_empty(), "{:?}", inputs(&path));
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn notepad_paste_preserves_safe_loaded_newlines_and_unicode() {
    let dir = temp_dir("notepad-paste-loaded-safe");
    let notes = dir.join("notes");
    std::fs::create_dir_all(&notes).unwrap();
    let mut app = App::new();
    app.configure_notes_directory(notes.clone());
    let left = app.win.layout.focus();
    let right = app.win.layout.split(left, Dir::Horizontal, 0.5).unwrap();
    let shell = spawn_tab_in(&mut app, dir.path(), left);
    let path = recording_path(&app, shell);
    app.ws
        .shells
        .get_mut(&shell)
        .unwrap()
        .feed(b"\x1b[?2004h");
    let content = "  indented\r\n\tline café αβ😀\rlast\nline";
    let id = NoteId::parse("safenote").unwrap();
    std::fs::write(notes.join("safenote.txt"), content).unwrap();
    app.open_saved_note(right, id).expect("open saved note");
    app.notepad_paste_target = Some(shell);
    assert!(app.paste_notepad_to_terminal(right));
    assert_eq!(app.focused_notepad_text().as_deref(), Some(content));
    wait_for_input_delivery(&app, shell);
    drop(app);
    assert_eq!(
        inputs(&path),
        vec![(
            "paste".into(),
            format!("\x1b[200~{content}\x1b[201~").into_bytes()
        )]
    );
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn multiline_delivery_is_refused_without_bracketed_paste_but_single_line_is_allowed() {
    let dir = temp_dir("notepad-paste-unsafe");
    let mut app = App::new();
    let left = app.win.layout.focus();
    let right = app.win.layout.split(left, Dir::Horizontal, 0.5).unwrap();
    let shell = spawn_tab_in(&mut app, dir.path(), left);
    let path = recording_path(&app, shell);
    app.add_notepad_tab(right);
    app.handle_paste("line1\n\tline2 café");
    app.notepad_paste_target = Some(shell);
    assert!(!app.paste_notepad_to_terminal(right));
    assert!(app
        .feedback
        .as_deref()
        .is_some_and(|feedback| feedback.contains("bracketed paste")));
    assert_eq!(
        app.focused_notepad_text().as_deref(),
        Some("line1\n\tline2 café")
    );

    app.add_notepad_tab(right);
    app.handle_paste("single line café");
    assert!(app.paste_notepad_to_terminal(right));
    wait_for_input_delivery(&app, shell);
    drop(app);
    assert_eq!(
        inputs(&path),
        vec![("paste".into(), "single line café".as_bytes().to_vec())]
    );
    let _ = std::fs::remove_dir_all(dir.path());
}
