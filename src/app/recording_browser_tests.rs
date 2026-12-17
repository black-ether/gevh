//! L5.1b: on-demand Codex recording catalog, browser selection, snapshot
//! inspection and explicit live following.
//!
//! Deterministic rollout fixtures under temporary trusted roots. No Codex
//! process is launched and no terminal is created for Codex recordings.

use super::workspace::Lifecycle;
use super::*;
use crate::session::Session as Snapshot;
use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn temp_root(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gevh-codex-browser-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn cleanup(root: &Path) {
    let _ = std::fs::remove_dir_all(root);
}

fn until(app: &mut App, ready: impl Fn(&App) -> bool) {
    let start = Instant::now();
    while !ready(app) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "condition timed out"
        );
        std::thread::sleep(Duration::from_millis(16));
        app.tick();
    }
}

fn append(path: &Path, text: &str) {
    std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
}

fn rollout_path(root: &Path, year: &str, month: &str, day: &str, name: &str) -> PathBuf {
    let dir = root.join(year).join(month).join(day);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn row(value: serde_json::Value) -> String {
    format!("{value}\n")
}

fn meta_line(payload: serde_json::Value) -> String {
    row(json!({
        "type": "session_meta",
        "ordinal": 0,
        "timestamp": "2026-12-17T00:00:00.000Z",
        "payload": payload
    }))
}

fn meta(thread: &str, session: Option<&str>) -> String {
    let mut payload = json!({"id": thread, "cli_version": "0.177.3"});
    if let Some(session) = session {
        payload["session_id"] = json!(session);
    }
    meta_line(payload)
}

fn event(payload: serde_json::Value) -> String {
    row(json!({
        "type": "event_msg",
        "timestamp": "2026-12-17T00:00:01.000Z",
        "payload": payload
    }))
}

fn task_started(turn: &str) -> String {
    event(json!({"type": "task_started", "turn_id": turn}))
}

fn task_complete(turn: &str) -> String {
    event(json!({"type": "task_complete", "turn_id": turn}))
}

fn response_item(seq: u64, sampled: u64, payload: serde_json::Value) -> String {
    row(json!({
        "type": "response_item",
        "timestamp": "2026-12-17T00:00:02.000Z",
        "metadata": {
            "history_sequence": seq,
            "sampled_through_sequence": sampled
        },
        "payload": payload
    }))
}

fn user_message(seq: u64, id: &str, text: &str) -> String {
    response_item(
        seq,
        seq.saturating_sub(1),
        json!({
            "type": "message",
            "role": "user",
            "id": id,
            "content": [{"type": "input_text", "text": text}]
        }),
    )
}

fn assistant_message(seq: u64, id: &str, text: &str) -> String {
    response_item(
        seq,
        seq.saturating_sub(1),
        json!({
            "type": "message",
            "role": "assistant",
            "id": id,
            "content": [{"type": "output_text", "text": text}]
        }),
    )
}

fn turn(thread: &str, turn: &str, seq: u64) -> String {
    let mut text = task_started(turn);
    text.push_str(&user_message(
        seq,
        &format!("{thread}-{turn}-user"),
        "hello",
    ));
    text.push_str(&assistant_message(
        seq + 1,
        &format!("{thread}-{turn}-assistant"),
        "hi",
    ));
    text.push_str(&task_complete(turn));
    text
}

fn recording(thread: &str, session: Option<&str>) -> String {
    let mut text = meta(thread, session);
    text.push_str(&turn(thread, "turn-1", 1));
    text
}

fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE), 24);
}

fn ctrl_key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::CONTROL), 24);
}

fn open_browser(app: &mut App) {
    let pane = app.win.layout.focus();
    app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
    key(app, KeyCode::Char('h'));
    assert!(app.session_menu.as_ref().is_some_and(|menu| menu.history));
    key(app, KeyCode::Char('r'));
    assert!(app.recording_menu.is_some());
}

fn recording_id(app: &App, path: &Path) -> Option<SessionId> {
    app.ws.session_for_recording(path)
}

fn frame_text(app: &mut App, width: u16) -> String {
    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 24)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
    terminal.backend().to_string()
}

#[test]
fn catalog_lists_existing_recordings_metadata_and_filters_from_history() {
    let root = temp_root("catalog");
    let uuid = "11111111-2222-3333-4444-555555555555";
    let dated = rollout_path(
        &root,
        "2026",
        "12",
        "17",
        &format!("rollout-2026-12-17T15-46-02-{uuid}.jsonl"),
    );
    std::fs::write(&dated, recording("thread-dated", Some("session-dated"))).unwrap();
    let plain = rollout_path(&root, "2026", "12", "16", "rollout-plain.jsonl");
    std::fs::write(&plain, recording("thread-plain", Some("session-plain"))).unwrap();
    // Ineligible entries stay out of the catalog.
    std::fs::write(
        rollout_path(&root, "2026", "12", "16", "other.jsonl"),
        "{}\n",
    )
    .unwrap();
    std::fs::write(
        rollout_path(&root, "2026", "12", "16", "rollout-compressed.jsonl.zst"),
        b"z",
    )
    .unwrap();
    std::fs::write(
        rollout_path(&root, "2026", "12", "16", "rollout-empty.jsonl"),
        b"",
    )
    .unwrap();

    let mut app = App::new();
    app.watch_codex(root.clone());
    app.tick();
    assert_eq!(
        live_records(&app).len(),
        0,
        "startup baselines without importing existing recordings"
    );
    assert_eq!(app.ws.live_reader_count(), 0);

    open_browser(&mut app);
    let menu = app.recording_menu.as_ref().unwrap();
    assert_eq!(menu.entries.len(), 2);
    assert_eq!(menu.entries[0].date, "2026-12-17");
    assert_eq!(menu.entries[0].identity, uuid);
    assert_eq!(
        menu.entries[0].filename,
        format!("rollout-2026-12-17T15-46-02-{uuid}.jsonl")
    );
    assert_eq!(menu.entries[1].date, "2026-12-16");
    assert_eq!(menu.entries[1].identity, "rollout-plain.jsonl");
    assert_eq!(menu.entries[1].filename, "rollout-plain.jsonl");

    // Case-insensitive filtering matches identity, date and filename fallback.
    for c in "PLAIN".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    let menu = app.recording_menu.as_ref().unwrap();
    assert_eq!(menu.filter, "PLAIN");
    assert_eq!(menu.matches.len(), 1);
    assert_eq!(
        menu.selected_entry().unwrap().path,
        plain.canonicalize().unwrap()
    );

    let frame = frame_text(&mut app, 140);
    assert!(frame.contains("Recordings (1)"), "{frame}");
    assert!(frame.contains("2026-12-16"), "{frame}");
    assert!(frame.contains("rollout-plain.jsonl"), "{frame}");

    ctrl_key(&mut app, KeyCode::Char('u'));
    for c in "555555".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    assert_eq!(app.recording_menu.as_ref().unwrap().matches.len(), 1);
    assert_eq!(
        app.recording_menu
            .as_ref()
            .unwrap()
            .selected_entry()
            .unwrap()
            .path,
        dated.canonicalize().unwrap()
    );
    assert_eq!(
        app.recording_menu
            .as_ref()
            .unwrap()
            .selected_entry()
            .unwrap()
            .identity,
        uuid
    );

    // Selection never imported anything on its own.
    assert_eq!(app.ws.session_entries().len(), 1, "only the demo remains");
    assert_eq!(app.ws.live_reader_count(), 0);
    assert!(app.ws.shells.is_empty() && app.ws.missing_shells.is_empty());

    // Esc returns to History; a second Esc closes the picker.
    key(&mut app, KeyCode::Esc);
    assert!(app.recording_menu.is_none());
    assert!(app.session_menu.as_ref().is_some_and(|menu| menu.history));
    key(&mut app, KeyCode::Esc);
    assert!(app.session_menu.is_none());
    drop(app);
    cleanup(&root);
}

fn live_records(app: &App) -> Vec<SessionId> {
    app.ws
        .session_entries()
        .into_iter()
        .map(|entry| entry.id)
        .filter(|id| {
            app.ws
                .get(*id)
                .is_some_and(|record| record.live().is_some())
        })
        .collect()
}

#[test]
fn snapshot_inspection_imports_selected_recording_without_growth_or_reader() {
    let root = temp_root("snapshot");
    let path = rollout_path(&root, "2026", "12", "17", "rollout-snapshot.jsonl");
    std::fs::write(
        &path,
        recording("thread-snapshot", Some("session-snapshot")),
    )
    .unwrap();
    let mut app = App::new();
    app.watch_codex(root.clone());
    app.tick();
    open_browser(&mut app);
    key(&mut app, KeyCode::Enter);

    assert!(app.recording_menu.is_none() && app.tab_menu.is_none());
    let id = recording_id(&app, &path).expect("selected recording registered");
    let record = app.ws.get(id).unwrap();
    assert!(
        record.playback().is_some(),
        "snapshot reuses recorded playback"
    );
    assert!(
        record.live().is_none(),
        "snapshot inspection starts no reader"
    );
    let snapshot: &Snapshot = record.snapshot().unwrap();
    assert_eq!(snapshot.turns.len(), 1);
    assert!(!snapshot.activities.is_empty());
    assert_eq!(
        record.recording_path().map(Path::to_path_buf),
        Some(path.canonicalize().unwrap())
    );
    assert_eq!(record.native_id().as_deref(), Some("thread-snapshot"));
    let view = app
        .win
        .views
        .ids()
        .find(|view| app.win.views.get(*view).session == Some(id))
        .expect("a Session view inspects the snapshot");
    assert!(!app.win.views.get(view).automatic);
    assert_eq!(app.ws.playback_id(), Some(id));
    assert_eq!(app.ws.live_reader_count(), 0);
    assert!(app.ws.shells.is_empty() && app.ws.missing_shells.is_empty());

    // No growth and no second discovery pass changes the inspected snapshot.
    std::thread::sleep(Duration::from_millis(1100));
    app.tick();
    assert!(app.ws.get(id).unwrap().live().is_none());
    assert_eq!(live_records(&app).len(), 0);
    assert_eq!(app.ws.get(id).unwrap().snapshot().unwrap().turns.len(), 1);
    drop(app);
    cleanup(&root);
}

#[test]
fn explicit_following_imports_existing_prefix_and_tracks_growth() {
    let root = temp_root("follow");
    let path = rollout_path(&root, "2026", "12", "17", "rollout-follow.jsonl");
    std::fs::write(&path, recording("thread-follow", Some("session-follow"))).unwrap();
    let mut app = App::new();
    app.watch_codex(root.clone());
    app.tick();
    open_browser(&mut app);
    ctrl_key(&mut app, KeyCode::Char('f'));

    let id = recording_id(&app, &path).expect("followed recording registered");
    until(&mut app, |app| {
        app.ws.get(id).is_some_and(|record| {
            record.live().is_some_and(|live| {
                live.state == Lifecycle::Following && live.reader.is_some() && live.shell.is_none()
            }) && record
                .snapshot()
                .is_some_and(|snapshot| snapshot.turns.len() == 1)
        })
    });
    assert!(app.ws.shells.is_empty() && app.ws.missing_shells.is_empty());
    assert_eq!(app.ws.live_reader_count(), 1);

    append(
        &path,
        &format!(
            "{}{}{}",
            task_started("turn-2"),
            user_message(5, "follow-user", "appended"),
            task_complete("turn-2")
        ),
    );
    until(&mut app, |app| {
        app.ws
            .get(id)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 2)
    });
    let record = app.ws.get(id).unwrap();
    assert_eq!(record.live().unwrap().state, Lifecycle::Following);
    assert!(record.live().unwrap().reader.is_some());
    assert_eq!(
        live_records(&app),
        vec![id],
        "following creates no duplicate record"
    );
    drop(app);
    cleanup(&root);
}

#[test]
fn duplicate_prevention_switch_and_snapshot_promotion() {
    let root = temp_root("duplicate");
    let first = rollout_path(&root, "2026", "12", "17", "rollout-first.jsonl");
    let second = rollout_path(&root, "2026", "12", "16", "rollout-second.jsonl");
    std::fs::write(&first, recording("thread-first", Some("session-first"))).unwrap();
    std::fs::write(&second, recording("thread-second", Some("session-second"))).unwrap();
    let mut app = App::new();
    app.watch_codex(root.clone());
    app.tick();

    open_browser(&mut app);
    key(&mut app, KeyCode::Enter);
    let first_id = recording_id(&app, &first).unwrap();
    let baseline = app.ws.session_entries().len();

    // Selecting the same recording again reuses the record without re-import.
    open_browser(&mut app);
    key(&mut app, KeyCode::Enter);
    assert_eq!(recording_id(&app, &first), Some(first_id));
    assert_eq!(app.ws.session_entries().len(), baseline);
    assert_eq!(live_records(&app).len(), 0);

    // Switching to another recording binds the view and switches playback.
    open_browser(&mut app);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    let second_id = recording_id(&app, &second).unwrap();
    assert_ne!(first_id, second_id);
    assert_eq!(app.ws.session_entries().len(), baseline + 1);
    let bound = app
        .win
        .views
        .ids()
        .find(|view| app.win.views.get(*view).session == Some(second_id))
        .unwrap();
    assert!(!app.win.views.get(bound).automatic);
    assert_eq!(app.ws.playback_id(), Some(second_id));
    assert!(!app.ws.get(first_id).unwrap().playback().unwrap().playing());
    assert_eq!(app.ws.live_reader_count(), 0);

    // Explicitly following an already inspected snapshot upgrades it in place.
    open_browser(&mut app);
    ctrl_key(&mut app, KeyCode::Char('f'));
    until(&mut app, |app| {
        app.ws.get(first_id).is_some_and(|record| {
            record
                .live()
                .is_some_and(|live| live.state == Lifecycle::Following && live.reader.is_some())
                && record
                    .snapshot()
                    .is_some_and(|snapshot| snapshot.turns.len() == 1)
        })
    });
    assert_eq!(recording_id(&app, &first), Some(first_id));
    assert_eq!(
        app.ws.session_entries().len(),
        baseline + 1,
        "promotion preserves the existing SessionId"
    );
    assert_eq!(app.ws.live_reader_count(), 1);
    append(
        &first,
        &format!("{}{}", task_started("turn-2"), task_complete("turn-2")),
    );
    until(&mut app, |app| {
        app.ws
            .get(first_id)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 2)
    });
    assert_eq!(live_records(&app), vec![first_id]);
    drop(app);
    cleanup(&root);
}

#[test]
fn automatic_resume_on_growth_promotes_a_previously_inspected_snapshot() {
    let root = temp_root("resume");
    let path = rollout_path(&root, "2026", "12", "16", "rollout-resume.jsonl");
    std::fs::write(&path, recording("thread-resume", Some("session-resume"))).unwrap();
    let mut app = App::new();
    app.watch_codex(root.clone());
    app.tick();
    open_browser(&mut app);
    key(&mut app, KeyCode::Enter);
    let id = recording_id(&app, &path).unwrap();
    assert!(app.ws.get(id).unwrap().live().is_none());

    // Growth of an existing recording is automatic resume: it must follow
    // even though the same path was manually inspected first.
    append(
        &path,
        &format!(
            "{}{}{}{}",
            event(json!({"type": "thread_settings_applied", "thread_id": "thread-resume"})),
            task_started("turn-2"),
            user_message(5, "resume-user", "resumed"),
            task_complete("turn-2")
        ),
    );
    until(&mut app, |app| {
        app.ws.get(id).is_some_and(|record| {
            record
                .live()
                .is_some_and(|live| live.state == Lifecycle::Following && live.reader.is_some())
                && record
                    .snapshot()
                    .is_some_and(|snapshot| snapshot.turns.len() == 2)
        })
    });
    assert_eq!(recording_id(&app, &path), Some(id));
    assert_eq!(live_records(&app), vec![id]);
    assert_eq!(app.ws.live_reader_count(), 1);
    drop(app);
    cleanup(&root);
}

#[test]
fn large_catalog_stays_bounded_and_interactive() {
    let root = temp_root("large");
    let total = 2000usize;
    for day in 1..=20 {
        for index in 0..total / 20 {
            let path = rollout_path(
                &root,
                "2026",
                "12",
                &format!("{day:02}"),
                &format!("rollout-2026-12-{day:02}T00-00-{index:02}.jsonl"),
            );
            std::fs::write(&path, "{\"type\":\"session_meta\",\"payload\":{}}\n").unwrap();
        }
    }
    let mut app = App::new();
    app.configure_codex_recordings(root.clone());
    let pane = app.win.layout.focus();
    app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
    key(&mut app, KeyCode::Char('h'));

    let started = Instant::now();
    key(&mut app, KeyCode::Char('r'));
    let opened = started.elapsed();
    assert_eq!(app.recording_menu.as_ref().unwrap().entries.len(), total);
    eprintln!("large catalog: entries={total} open={opened:?}");
    assert!(
        opened < Duration::from_secs(5),
        "catalog scan made the app unresponsive: {opened:?}"
    );
    assert_eq!(app.ws.live_reader_count(), 0);

    let started = Instant::now();
    for _ in 0..50 {
        key(&mut app, KeyCode::Down);
    }
    for _ in 0..5 {
        let _ = frame_text(&mut app, 140);
    }
    let interactive = started.elapsed();
    eprintln!("large catalog: 50 selections + 5 frames={interactive:?}");
    assert!(
        interactive < Duration::from_secs(3),
        "large catalog interaction was unresponsive: {interactive:?}"
    );
    assert_eq!(app.recording_menu.as_ref().unwrap().selected, 50);

    // A new file on disk is not rescanned by interaction or ticks.
    let extra = rollout_path(&root, "2026", "12", "21", "rollout-extra.jsonl");
    std::fs::write(&extra, "{\"type\":\"session_meta\",\"payload\":{}}\n").unwrap();
    app.tick();
    assert_eq!(app.recording_menu.as_ref().unwrap().entries.len(), total);
    drop(app);
    cleanup(&root);
}
