//! L5.2: harness-aware Discover catalog, lazy loading, title correlation,
//! deduplication, history retention, inspection and explicit following.

use super::catalog::CatalogTitleSource;
use super::workspace::Lifecycle;
use super::workspace::SessionSource;
use super::*;
use crate::session::Session as Snapshot;
use crate::session::SessionTitle;
use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn temp_root(name: &str) -> crate::temp::TestDir {
    crate::temp::TestDir::new(name)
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

fn wait_loaded(app: &mut App, id: SessionId) -> SessionId {
    until(app, |app| {
        app.ws
            .get(id)
            .is_some_and(|record| record.snapshot().is_some())
    });
    id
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

fn multi_turn_recording(thread: &str, turns: usize) -> String {
    let mut text = meta(thread, None);
    for index in 0..turns {
        text.push_str(&turn(
            thread,
            &format!("turn-{}", index + 1),
            1 + index as u64 * 2,
        ));
    }
    text
}

fn write_index(sessions_root: &Path, lines: &[serde_json::Value]) {
    let index = sessions_root.parent().unwrap().join("session_index.jsonl");
    let body = lines
        .iter()
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    std::fs::write(index, body).unwrap();
}

fn gev_recording(root: &Path, dir: &str, lines: &[serde_json::Value]) -> PathBuf {
    let dir = root.join(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("events.jsonl");
    let body = lines
        .iter()
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    std::fs::write(&path, body).unwrap();
    path
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn gev_fixture_recording(root: &Path, dir: &str) -> PathBuf {
    copy_dir(Path::new("tests/fixtures/gev/direct"), &root.join(dir));
    root.join(dir).join("events.jsonl")
}

fn gev_start(session_id: &str, title: Option<&str>, ts: &str) -> serde_json::Value {
    let mut value = json!({
        "kind": "session_start",
        "session_id": session_id,
        "ts": ts,
    });
    if let Some(title) = title {
        value["title"] = json!(title);
    }
    value
}

fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE), 24);
}

fn ctrl_key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::CONTROL), 24);
}

fn session_tab_ids(app: &App, pane: crate::bsp::PaneId) -> Vec<TabId> {
    app.win
        .tab_strip(pane)
        .into_iter()
        .flat_map(|strip| strip.tabs().iter())
        .filter_map(|tab| match tab.kind() {
            TabKind::Session(_) => Some(tab.id()),
            _ => None,
        })
        .collect()
}

fn open_menu_on_session_tab(app: &mut App) -> crate::bsp::PaneId {
    let pane = app.win.layout.focus();
    let tab_id = app
        .win
        .tab_strip(pane)
        .and_then(TabStrip::active_tab)
        .filter(|tab| matches!(tab.kind(), TabKind::Session(_)))
        .map(Tab::id)
        .or_else(|| session_tab_ids(app, pane).first().copied())
        .expect("a Session tab exists");
    app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
    app.tab_menu_tab = Some(tab_id);
    pane
}

fn open_discover(app: &mut App) {
    open_menu_on_session_tab(app);
    key(app, KeyCode::Char('h'));
    assert!(app.discover_menu.is_some());
}

fn frame_text(app: &mut App, width: u16) -> String {
    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 24)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
    terminal.backend().to_string()
}

fn mouse_click(app: &mut App, x: u16, y: u16) {
    app.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        },
        24,
    );
}

fn recording_id(app: &App, path: &Path) -> Option<SessionId> {
    app.ws.session_for_recording(path)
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
fn sessions_and_discover_are_scoped_to_session_tab_dropdowns() {
    let mut app = App::new();
    let pane = open_menu_on_session_tab(&mut app);
    let menu = frame_text(&mut app, 110);
    assert!(menu.contains("s Sessions (0)"), "{menu}");
    assert!(menu.contains("h Discover"), "{menu}");
    assert!(!menu.contains("h History"), "{menu}");
    assert!(!menu.contains("Recordings"), "{menu}");
    assert!(!menu.contains(" d Detach"), "{menu}");
    assert!(!menu.contains(" t Detached"), "{menu}");
    assert!(!menu.contains(" n Notes"), "{menu}");
    assert!(menu.contains(" 1 Session"), "{menu}");

    // A non-Session tab dropdown keeps general tab operations but hides
    // Sessions and Discover, and their keyboard shortcuts do nothing.
    let detail = app.detail_tab_id(pane).expect("default Detail tab");
    app.tab_menu_tab = Some(detail);
    let detail_menu = frame_text(&mut app, 110);
    assert!(!detail_menu.contains(" d Detach"), "{detail_menu}");
    assert!(!detail_menu.contains(" t Detached"), "{detail_menu}");
    assert!(!detail_menu.contains("s Sessions"), "{detail_menu}");
    assert!(!detail_menu.contains("Discover"), "{detail_menu}");
    key(&mut app, KeyCode::Char('s'));
    assert!(app.session_menu.is_none());
    key(&mut app, KeyCode::Char('h'));
    assert!(app.discover_menu.is_none());
}

#[test]
fn catalogs_load_lazily_cache_and_refresh_explicitly() {
    let base = temp_root("lazy");
    let sessions = base.join("sessions");
    let first = rollout_path(
        &sessions,
        "2026",
        "12",
        "17",
        "rollout-2026-12-17T00-00-00-11111111-1111-1111-1111-111111111111.jsonl",
    );
    std::fs::write(
        &first,
        recording("11111111-1111-1111-1111-111111111111", None),
    )
    .unwrap();
    let gev_root = base.join("gev");
    gev_recording(
        &gev_root,
        "one-aaaa111122223333",
        &[gev_start(
            "aaaa111122223333",
            Some("Gev one"),
            "2026-12-15T00:00:00.000Z",
        )],
    );

    let mut app = App::new();
    app.configure_codex_recordings(sessions.clone());
    app.configure_gev_recordings(vec![gev_root.clone()]);
    let loads = catalog::catalog_loads();

    // Startup, ticks, rendering and opening the tab menu never scan catalogs.
    app.tick();
    let _ = frame_text(&mut app, 120);
    open_menu_on_session_tab(&mut app);
    let menu = frame_text(&mut app, 120);
    assert!(menu.contains("h Discover"));
    app.tick();
    let _ = frame_text(&mut app, 120);
    assert_eq!(
        catalog::catalog_loads(),
        loads,
        "no scan while Discover closed"
    );
    assert_eq!(app.ws.session_entries().len(), 1, "nothing imported");
    assert_eq!(app.ws.live_reader_count(), 0);

    // A file added while Discover is closed is only seen when it opens.
    let late = rollout_path(
        &sessions,
        "2026",
        "12",
        "16",
        "rollout-2026-12-16T00-00-00-22222222-2222-2222-2222-222222222222.jsonl",
    );
    std::fs::write(
        &late,
        recording("22222222-2222-2222-2222-222222222222", None),
    )
    .unwrap();
    app.tick();
    let _ = frame_text(&mut app, 120);
    assert_eq!(catalog::catalog_loads(), loads);

    key(&mut app, KeyCode::Char('h'));
    assert_eq!(catalog::catalog_loads(), loads + 1, "gev loads on open");
    let menu = app.discover_menu.as_ref().unwrap();
    assert_eq!(menu.harness, Harness::Gev);
    assert_eq!(menu.entries().len(), 1);

    // Selecting Codex loads only that harness once, then stays cached.
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.discover_menu.as_ref().unwrap().harness, Harness::Codex);
    assert_eq!(catalog::catalog_loads(), loads + 2);
    assert_eq!(app.discover_menu.as_ref().unwrap().entries().len(), 2);

    // Filtering and navigation operate on the cached entries.
    for c in "2222".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    assert_eq!(app.discover_menu.as_ref().unwrap().matches.len(), 1);
    for _ in 0..5 {
        let _ = frame_text(&mut app, 120);
        app.tick();
    }
    assert_eq!(catalog::catalog_loads(), loads + 2);
    ctrl_key(&mut app, KeyCode::Char('u'));

    key(&mut app, KeyCode::BackTab);
    assert_eq!(app.discover_menu.as_ref().unwrap().harness, Harness::Gev);
    assert_eq!(catalog::catalog_loads(), loads + 2, "cached harness");
    assert_eq!(app.discover_menu.as_ref().unwrap().entries().len(), 1);
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.discover_menu.as_ref().unwrap().harness, Harness::Codex);
    assert_eq!(catalog::catalog_loads(), loads + 2, "cached harness");

    // Explicit refresh reloads the selected harness.
    key(&mut app, KeyCode::F(5));
    assert_eq!(catalog::catalog_loads(), loads + 3);
    assert_eq!(app.discover_menu.as_ref().unwrap().entries().len(), 2);
}

#[test]
fn harness_tabs_are_keyboard_and_mouse_accessible() {
    let base = temp_root("tabs");
    let sessions = base.join("sessions");
    let codex = rollout_path(
        &sessions,
        "2026",
        "12",
        "17",
        "rollout-2026-12-17T00-00-00-33333333-3333-3333-3333-333333333333.jsonl",
    );
    std::fs::write(
        &codex,
        recording("33333333-3333-3333-3333-333333333333", None),
    )
    .unwrap();
    write_index(
        &sessions,
        &[json!({"id": "33333333-3333-3333-3333-333333333333", "thread_name": "Codex thread"})],
    );
    let gev_root = base.join("gev");
    gev_recording(
        &gev_root,
        "one-bbbb111122223333",
        &[gev_start(
            "bbbb111122223333",
            Some("Gev thread"),
            "2026-12-14T00:00:00.000Z",
        )],
    );
    let mut app = App::new();
    app.configure_codex_recordings(sessions);
    app.configure_gev_recordings(vec![gev_root]);
    open_discover(&mut app);
    let frame = frame_text(&mut app, 110);
    assert!(frame.contains("Gev thread"), "{frame}");
    assert!(frame.contains("Discover"), "{frame}");
    assert!(frame.contains("Inspect"), "{frame}");
    assert!(frame.contains("Follow"), "{frame}");
    assert!(frame.contains("Refresh"), "{frame}");

    let hits = app.hits.discover.clone().expect("discover hit rects");
    let codex_tab = hits
        .harness_tabs
        .iter()
        .find(|(harness, _)| *harness == Harness::Codex)
        .unwrap()
        .1;
    let gev_tab = hits
        .harness_tabs
        .iter()
        .find(|(harness, _)| *harness == Harness::Gev)
        .unwrap()
        .1;
    mouse_click(&mut app, codex_tab.x + 1, codex_tab.y);
    assert_eq!(app.discover_menu.as_ref().unwrap().harness, Harness::Codex);
    let frame = frame_text(&mut app, 110);
    assert!(frame.contains("Codex thread"), "{frame}");
    assert!(!frame.contains("Gev thread"), "{frame}");

    mouse_click(&mut app, gev_tab.x + 1, gev_tab.y);
    assert_eq!(app.discover_menu.as_ref().unwrap().harness, Harness::Gev);
    key(&mut app, KeyCode::Right);
    assert_eq!(app.discover_menu.as_ref().unwrap().harness, Harness::Codex);
    key(&mut app, KeyCode::Left);
    assert_eq!(app.discover_menu.as_ref().unwrap().harness, Harness::Gev);
}

#[test]
fn codex_index_titles_correlate_by_thread_id_and_stay_distinct_from_recording_metadata() {
    let base = temp_root("codex-titles");
    let sessions = base.join("sessions");
    let uuid_one = "44444444-1111-2222-3333-444444444444";
    let uuid_two = "55555555-1111-2222-3333-555555555555";
    let indexed = rollout_path(
        &sessions,
        "2026",
        "12",
        "17",
        &format!("rollout-2026-12-17T10-00-00-{uuid_one}.jsonl"),
    );
    std::fs::write(&indexed, recording(uuid_one, Some("shared-session"))).unwrap();
    let unindexed = rollout_path(
        &sessions,
        "2026",
        "12",
        "16",
        &format!("rollout-2026-12-16T10-00-00-{uuid_two}.jsonl"),
    );
    std::fs::write(&unindexed, recording(uuid_two, Some("shared-two"))).unwrap();
    let plain = rollout_path(&sessions, "2026", "12", "15", "rollout-plain.jsonl");
    std::fs::write(&plain, recording("plain-thread", None)).unwrap();
    write_index(
        &sessions,
        &[
            json!({"id": uuid_one, "thread_name": "Indexed title"}),
            json!({"id": "rollout-plain.jsonl", "thread_name": "Not authoritative"}),
            json!({"id": uuid_two, "thread_name": ""}),
            json!({"id": uuid_two, "thread_name": null}),
        ],
    );

    let mut app = App::new();
    app.configure_codex_recordings(sessions.clone());
    open_discover(&mut app);
    key(&mut app, KeyCode::Tab);
    let entries = app.discover_menu.as_ref().unwrap().entries();
    assert_eq!(entries.len(), 3);

    let entry = entries
        .iter()
        .find(|entry| entry.path.as_deref() == Some(indexed.canonicalize().unwrap().as_path()))
        .expect("indexed recording listed");
    assert_eq!(entry.native_id, uuid_one);
    assert_eq!(entry.short_id(), &uuid_one[..8]);
    assert_eq!(
        entry.title,
        SessionTitle::Established("Indexed title".into())
    );
    assert_eq!(entry.title_source, CatalogTitleSource::CodexIndex);

    let entry = entries
        .iter()
        .find(|entry| entry.path.as_deref() == Some(unindexed.canonicalize().unwrap().as_path()))
        .unwrap();
    assert_eq!(entry.title, SessionTitle::Unavailable);
    assert_eq!(entry.title_source, CatalogTitleSource::None);
    assert_eq!(entry.display_title(), "Untitled");

    let entry = entries
        .iter()
        .find(|entry| entry.path.as_deref() == Some(plain.canonicalize().unwrap().as_path()))
        .unwrap();
    assert_eq!(
        entry.title,
        SessionTitle::Unavailable,
        "filename fallback never matches an index title"
    );
    assert_eq!(entry.display_title(), "Untitled");

    let frame = frame_text(&mut app, 140);
    assert!(
        frame.contains(&format!("{} · Indexed title", &uuid_one[..8])),
        "{frame}"
    );
    assert!(
        frame.contains(&format!("{} · Untitled", &uuid_two[..8])),
        "{frame}"
    );
    assert!(!frame.contains("2026-12-17"), "dates are not shown in rows");
    assert!(!frame.contains("2026-12-16"), "dates are not shown in rows");
    assert!(!frame.contains(uuid_one), "full ID is not shown in rows");

    // A retained Codex session keeps its recorded metadata title distinct
    // from an index title for the same thread, and deduplicates the disk entry.
    drop(app);
    let mut snapshot: Snapshot = crate::session::import("codex", &indexed).unwrap();
    snapshot.metadata.title = SessionTitle::Established("Recorded metadata".into());
    let mut app = App::new();
    app.configure_codex_recordings(sessions);
    app.ws
        .insert_synthetic(SessionSource::Static(super::workspace::StaticSession {
            snapshot,
        }));
    open_discover(&mut app);
    key(&mut app, KeyCode::Tab);
    let entries = app.discover_menu.as_ref().unwrap().entries();
    let matching: Vec<_> = entries
        .iter()
        .filter(|entry| entry.native_id == uuid_one)
        .collect();
    assert_eq!(matching.len(), 1, "identity deduplication");
    assert_eq!(
        matching[0].title,
        SessionTitle::Established("Recorded metadata".into())
    );
    assert_eq!(
        matching[0].title_source,
        CatalogTitleSource::RecordingMetadata
    );
    drop(app);
    cleanup(&base);
}

#[test]
fn gev_titles_resolve_latest_metadata_fallback_and_untitled() {
    let base = temp_root("gev-titles");
    let root = base.join("root");
    let titled = gev_recording(
        &root,
        "one-cccc111122223333",
        &[gev_start(
            "cccc111122223333",
            Some("Gev conversation"),
            "2026-12-15T08:00:00.000Z",
        )],
    );
    gev_recording(
        &root,
        "two-dddd111122223333",
        &[gev_start(
            "dddd111122223333",
            None,
            "2026-12-14T08:00:00.000Z",
        )],
    );
    gev_recording(
        &root,
        "three-eeee111122223333",
        &[
            gev_start("eeee111122223333", None, "2026-12-13T08:00:00.000Z"),
            json!({
                "kind": "metadata_update",
                "session_id": "eeee111122223333",
                "title": "Updated title",
                "ts": "2026-12-13T08:00:01.000Z"
            }),
        ],
    );
    // Later metadata updates are read even after a long event stream, without
    // importing the recording or loading payload sidecars.
    let far = root.join("four-ffff111122223333");
    std::fs::create_dir_all(&far).unwrap();
    let noise = json!({"kind": "noise", "ts": "2026-12-12T00:00:00.000Z"});
    let mut body = format!(
        "{}\n",
        gev_start("ffff111122223333", None, "2026-12-12T00:00:00.000Z")
    );
    for _ in 0..3000 {
        body.push_str(&format!("{noise}\n"));
    }
    body.push_str(&format!(
        "{}\n",
        json!({
            "kind": "metadata_update",
            "session_id": "ffff111122223333",
            "title": "Too far to read",
            "ts": "2026-12-12T00:00:01.000Z"
        })
    ));
    std::fs::write(far.join("events.jsonl"), body).unwrap();

    let mut app = App::new();
    app.configure_gev_recordings(vec![root]);
    open_discover(&mut app);
    assert_eq!(app.discover_menu.as_ref().unwrap().harness, Harness::Gev);
    let entries = app.discover_menu.as_ref().unwrap().entries();
    assert_eq!(entries.len(), 4);
    assert_eq!(app.ws.session_entries().len(), 1, "no history imported");

    let entry = entries
        .iter()
        .find(|entry| entry.path.as_deref() == Some(titled.canonicalize().unwrap().as_path()))
        .unwrap();
    assert_eq!(entry.native_id, "cccc111122223333");
    assert_eq!(entry.short_id(), "cccc1111");
    assert_eq!(
        entry.title,
        SessionTitle::Established("Gev conversation".into())
    );
    assert_eq!(entry.title_source, CatalogTitleSource::RecordingMetadata);
    assert_eq!(entry.date, "2026-12-15");

    let untitled = entries
        .iter()
        .find(|entry| entry.native_id == "dddd111122223333")
        .unwrap();
    assert_eq!(untitled.title, SessionTitle::Unavailable);
    assert_eq!(untitled.display_title(), "Untitled");
    assert_eq!(untitled.title_source, CatalogTitleSource::None);

    let updated = entries
        .iter()
        .find(|entry| entry.native_id == "eeee111122223333")
        .unwrap();
    assert_eq!(
        updated.title,
        SessionTitle::Established("Updated title".into())
    );

    let far = entries
        .iter()
        .find(|entry| entry.native_id == "ffff111122223333")
        .unwrap();
    assert_eq!(
        far.title,
        SessionTitle::Established("Too far to read".into())
    );
    assert_eq!(far.title_source, CatalogTitleSource::RecordingMetadata);
    assert_eq!(far.display_title(), "Too far to read");

    let frame = frame_text(&mut app, 140);
    assert!(
        frame.contains("cccc1111 · Gev conversation · 0 rounds"),
        "{frame}"
    );
    assert!(frame.contains("dddd1111 · Untitled · 0 rounds"), "{frame}");
    assert!(
        frame.contains("eeee1111 · Updated title · 0 rounds"),
        "{frame}"
    );
    assert!(
        frame.contains("ffff1111 · Too far to read · 0 rounds"),
        "{frame}"
    );
    assert!(!frame.contains("2026-12-15"), "dates are not shown in rows");

    // Filtering matches the title, the full native ID (including beyond the
    // first eight characters) and the date.
    for c in "conversation".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    assert_eq!(app.discover_menu.as_ref().unwrap().matches.len(), 1);
    ctrl_key(&mut app, KeyCode::Char('u'));
    for c in "111122223333".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    assert_eq!(
        app.discover_menu.as_ref().unwrap().matches.len(),
        4,
        "full ID tail matches every session"
    );
    ctrl_key(&mut app, KeyCode::Char('u'));
    for c in "2026-12-14".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    assert_eq!(app.discover_menu.as_ref().unwrap().matches.len(), 1);
    assert_eq!(
        app.discover_menu
            .as_ref()
            .unwrap()
            .selected_entry()
            .unwrap()
            .native_id,
        "dddd111122223333"
    );
    drop(app);
    cleanup(&base);
}

#[test]
fn gev_discovery_title_priority_parity_filtering_refresh_and_restart() {
    let base = temp_root("gev-title-priority");
    let root = base.join("root");
    let sid_fallback = "aaaa111122223333";
    let fallback_path = gev_recording(
        &root,
        "one-aaaa111122223333",
        &[
            json!({
                "kind": "session_start",
                "session_id": sid_fallback,
                "title": null,
                "ts": "2026-12-20T08:00:00.000Z"
            }),
            json!({
                "kind": "turn_start",
                "session_id": sid_fallback,
                "turn_id": 1,
                "question": "First user question\nsecond line",
                "ts": "2026-12-20T08:00:00.001Z"
            }),
            json!({
                "kind": "turn_start",
                "session_id": sid_fallback,
                "turn_id": 2,
                "question": "Later question",
                "ts": "2026-12-20T08:00:00.002Z"
            }),
            // The missing request sidecar is never needed for title discovery.
            json!({
                "kind": "request_start",
                "session_id": sid_fallback,
                "turn_id": 1,
                "request_id": 1,
                "payload": "payloads/missing.json",
                "ts": "2026-12-20T08:00:00.003Z"
            }),
        ],
    );
    let sid_payload = "bbbb111122223333";
    let payload_path = gev_recording(
        &root,
        "two-bbbb111122223333",
        &[
            json!({
                "kind": "session_start",
                "session_id": sid_payload,
                "title": null,
                "ts": "2026-12-19T08:00:00.000Z"
            }),
            json!({
                "kind": "request_start",
                "session_id": sid_payload,
                "turn_id": 1,
                "request_id": 1,
                "payload": "payloads/first.json",
                "ts": "2026-12-19T08:00:00.001Z"
            }),
        ],
    );
    let payload_dir = payload_path.parent().unwrap().join("payloads");
    std::fs::create_dir_all(&payload_dir).unwrap();
    std::fs::write(
        payload_dir.join("first.json"),
        row(json!({
            "messages": [
                {"role": "system", "content": ""},
                {"role": "user", "content": "Payload user message"}
            ]
        })),
    )
    .unwrap();
    let sid_explicit = "cccc111122223333";
    let explicit_path = gev_recording(
        &root,
        "three-cccc111122223333",
        &[
            json!({
                "kind": "session_start",
                "session_id": sid_explicit,
                "title": null,
                "ts": "2026-12-18T08:00:00.000Z"
            }),
            json!({
                "kind": "turn_start",
                "session_id": sid_explicit,
                "turn_id": 1,
                "question": "Fallback question",
                "ts": "2026-12-18T08:00:00.001Z"
            }),
            json!({
                "kind": "metadata_update",
                "session_id": sid_explicit,
                "title": "Recorded title",
                "ts": "2026-12-18T08:00:00.002Z"
            }),
        ],
    );
    let sid_updates = "dddd111122223333";
    gev_recording(
        &root,
        "four-dddd111122223333",
        &[
            json!({
                "kind": "session_start",
                "session_id": sid_updates,
                "title": "Start title",
                "ts": "2026-12-17T08:00:00.000Z"
            }),
            json!({
                "kind": "metadata_update",
                "session_id": sid_updates,
                "title": "Earlier update",
                "ts": "2026-12-17T08:00:00.001Z"
            }),
            json!({
                "kind": "metadata_update",
                "session_id": sid_updates,
                "title": "Latest update",
                "ts": "2026-12-17T08:00:00.002Z"
            }),
        ],
    );
    let sid_incomplete = "eeee111122223333";
    let incomplete_dir = root.join("five-eeee111122223333");
    std::fs::create_dir_all(&incomplete_dir).unwrap();
    let incomplete_path = incomplete_dir.join("events.jsonl");
    std::fs::write(
        &incomplete_path,
        format!(
            "{}\n{{\"kind\":\"turn_start\",\"session_id\":\"{sid_incomplete}\",\"question\":\"truncated",
            json!({
                "kind": "session_start",
                "session_id": sid_incomplete,
                "title": null,
                "ts": "2026-12-16T08:00:00.000Z"
            })
        ),
    )
    .unwrap();
    // Empty recordings remain safely ignored.
    let empty = root.join("six-ffff111122223333");
    std::fs::create_dir_all(&empty).unwrap();
    std::fs::write(empty.join("events.jsonl"), "").unwrap();

    let expected_titles = [
        (
            fallback_path.clone(),
            sid_fallback,
            "First user question\nsecond line",
        ),
        (payload_path.clone(), sid_payload, "Payload user message"),
        (explicit_path.clone(), sid_explicit, "Recorded title"),
    ];
    for expect_restart in [false, true] {
        let mut app = App::new();
        app.configure_gev_recordings(vec![root.clone()]);
        open_discover(&mut app);
        let entries = app.discover_menu.as_ref().unwrap().entries();
        assert_eq!(entries.len(), 5);
        assert_eq!(app.ws.session_entries().len(), 1, "nothing imported");
        assert_eq!(app.ws.live_reader_count(), 0);
        assert!(entries.iter().all(|entry| entry.session.is_none()));
        for (path, sid, expected) in &expected_titles {
            let canonical = path.canonicalize().unwrap();
            let entry = entries
                .iter()
                .find(|entry| entry.native_id == *sid)
                .unwrap();
            let expected = if expect_restart && *sid == sid_fallback {
                "Refreshed recorded title"
            } else {
                *expected
            };
            assert_eq!(entry.path.as_deref(), Some(canonical.as_path()));
            assert_eq!(entry.title, SessionTitle::Established(expected.into()));
            // Loaded sessions resolve the same recorded title semantics.
            let imported = crate::session::import("gev", path).unwrap();
            assert_eq!(imported.resolved_title(), entry.title);
            if *sid == sid_fallback && !expect_restart {
                assert_eq!(imported.metadata.title, SessionTitle::Cleared);
                assert_eq!(entry.display_title(), "First user question second line");
                assert_eq!(
                    imported.resolved_title().normalized_text().as_deref(),
                    Some("First user question second line")
                );
            }
        }
        let updates = entries
            .iter()
            .find(|entry| entry.native_id == sid_updates)
            .unwrap();
        assert_eq!(
            updates.title,
            SessionTitle::Established("Latest update".into())
        );
        let incomplete = entries
            .iter()
            .find(|entry| entry.native_id == sid_incomplete)
            .unwrap();
        assert_eq!(incomplete.title.text(), None);
        assert_eq!(incomplete.display_title(), "Untitled");
        assert!(!entries.iter().any(|entry| entry
            .path
            .as_deref()
            .is_some_and(|path| path.starts_with(&empty))));

        if !expect_restart {
            let frame = frame_text(&mut app, 140);
            assert!(frame.contains("First user question second line"), "{frame}");
            assert!(frame.contains("Recorded title"), "{frame}");
            assert!(frame.contains("Latest update"), "{frame}");
            for c in "first user".chars() {
                key(&mut app, KeyCode::Char(c));
            }
            assert_eq!(app.discover_menu.as_ref().unwrap().matches.len(), 1);
            ctrl_key(&mut app, KeyCode::Char('u'));
            for c in "second line".chars() {
                key(&mut app, KeyCode::Char(c));
            }
            assert_eq!(app.discover_menu.as_ref().unwrap().matches.len(), 1);
            ctrl_key(&mut app, KeyCode::Char('u'));
            for c in "recorded title".chars() {
                key(&mut app, KeyCode::Char(c));
            }
            assert_eq!(app.discover_menu.as_ref().unwrap().matches.len(), 1);
            ctrl_key(&mut app, KeyCode::Char('u'));

            // A later metadata update replaces the fallback on refresh.
            append(
                &fallback_path,
                &row(json!({
                    "kind": "metadata_update",
                    "session_id": sid_fallback,
                    "title": "Refreshed recorded title",
                    "ts": "2026-12-20T08:00:01.000Z"
                })),
            );
            key(&mut app, KeyCode::F(5));
            let refreshed = app
                .discover_menu
                .as_ref()
                .unwrap()
                .entries()
                .iter()
                .find(|entry| entry.native_id == sid_fallback)
                .unwrap();
            assert_eq!(
                refreshed.title,
                SessionTitle::Established("Refreshed recorded title".into())
            );
            let imported = crate::session::import("gev", &fallback_path).unwrap();
            assert_eq!(imported.resolved_title(), refreshed.title);
        } else {
            // The refreshed title survived the simulated restart.
            let restarted = entries
                .iter()
                .find(|entry| entry.native_id == sid_fallback)
                .unwrap();
            assert_eq!(
                restarted.title,
                SessionTitle::Established("Refreshed recorded title".into())
            );
        }
        drop(app);
    }
    cleanup(&base);
}

#[test]
fn retained_and_disk_entries_deduplicate_and_removal_is_preserved() {
    let base = temp_root("dedup");
    let root_a = base.join("a");
    let root_b = base.join("b");
    let path = gev_fixture_recording(&root_a, "one");
    gev_fixture_recording(&root_b, "copy");
    let mut app = App::new();
    app.configure_gev_recordings(vec![root_a.clone(), root_b.clone()]);
    open_discover(&mut app);
    let menu = app.discover_menu.as_ref().unwrap();
    assert_eq!(menu.entries().len(), 1, "identity deduplication");
    assert_eq!(menu.selected_entry().unwrap().native_id, "18f087dc052a4ffc");
    assert!(menu.selected_entry().unwrap().session.is_none());

    // Inspect imports the full snapshot only now and binds it as retained.
    key(&mut app, KeyCode::Enter);
    assert!(app.discover_menu.is_none());
    let id = recording_id(&app, &path).expect("inspected recording registered");
    wait_loaded(&mut app, id);
    assert_eq!(
        app.ws.session_entries().len(),
        1,
        "one record replaces demo"
    );
    assert_eq!(app.ws.live_reader_count(), 0);
    assert!(app.ws.shells.is_empty() && app.ws.missing_shells.is_empty());

    // Reopening deduplicates the retained record against both disk entries by
    // canonical path and identity.
    open_discover(&mut app);
    let menu = app.discover_menu.as_ref().unwrap();
    assert_eq!(menu.entries().len(), 1);
    assert_eq!(menu.selected_entry().unwrap().session, Some(id));
    drop(app);
    cleanup(&base);
}

#[test]
fn removal_from_discover_removes_retained_record_and_suppresses_recording() {
    let base = temp_root("remove");
    let root = base.join("root");
    let path = gev_fixture_recording(&root, "one");
    let mut app = App::new();
    app.configure_gev_recordings(vec![root]);
    open_discover(&mut app);
    key(&mut app, KeyCode::Enter);
    let id = recording_id(&app, &path).unwrap();

    open_discover(&mut app);
    let menu = app.discover_menu.as_ref().unwrap();
    assert_eq!(menu.selected_entry().unwrap().session, Some(id));
    key(&mut app, KeyCode::Char('x'));
    assert!(app.ws.get(id).is_none());
    assert!(app.discover_menu.is_some());
    assert_eq!(app.discover_menu.as_ref().unwrap().entries().len(), 0);

    key(&mut app, KeyCode::Esc);
    assert!(app.discover_menu.is_none());
    open_discover(&mut app);
    assert_eq!(
        app.discover_menu.as_ref().unwrap().entries().len(),
        0,
        "explicit removal suppresses rediscovery"
    );
    drop(app);
    cleanup(&base);
}

#[test]
fn desktop_actions_inspect_and_follow_work_from_mouse_buttons() {
    let base = temp_root("actions");
    let sessions = base.join("sessions");
    let path = rollout_path(
        &sessions,
        "2026",
        "12",
        "17",
        "rollout-2026-12-17T00-00-00-66666666-6666-6666-6666-666666666666.jsonl",
    );
    std::fs::write(
        &path,
        recording(
            "66666666-6666-6666-6666-666666666666",
            Some("session-actions"),
        ),
    )
    .unwrap();
    let mut app = App::new();
    app.configure_codex_recordings(sessions);
    open_discover(&mut app);
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.ws.live_reader_count(), 0);
    assert_eq!(app.ws.session_entries().len(), 1, "nothing imported");

    // Click the visible Inspect button.
    let _ = frame_text(&mut app, 120);
    let inspect = app.hits.discover.as_ref().unwrap().inspect.unwrap();
    mouse_click(&mut app, inspect.x + 1, inspect.y);
    let id = recording_id(&app, &path).expect("inspected snapshot registered");
    wait_loaded(&mut app, id);
    let record = app.ws.get(id).unwrap();
    assert!(record.playback().is_some());
    assert!(record.live().is_none());
    assert_eq!(app.ws.live_reader_count(), 0);
    assert!(app.ws.shells.is_empty() && app.ws.missing_shells.is_empty());

    // Reopen, render and click the visible Follow button; the snapshot is
    // upgraded in place and tracks subsequent growth.
    open_discover(&mut app);
    key(&mut app, KeyCode::Tab);
    let _ = frame_text(&mut app, 120);
    let follow = app.hits.discover.as_ref().unwrap().follow.unwrap();
    mouse_click(&mut app, follow.x + 1, follow.y);
    until(&mut app, |app| {
        app.ws.get(id).is_some_and(|record| {
            record.live().is_some_and(|live| {
                live.state == Lifecycle::Following && live.reader.is_some() && live.shell.is_none()
            }) && record
                .snapshot()
                .is_some_and(|snapshot| snapshot.turns.len() == 1)
        })
    });
    assert_eq!(app.ws.session_entries().len(), 1, "no duplicate record");
    assert_eq!(live_records(&app), vec![id]);
    assert_eq!(app.ws.live_reader_count(), 1);
    assert!(app.ws.shells.is_empty() && app.ws.missing_shells.is_empty());

    append(
        &path,
        &format!(
            "{}{}{}",
            task_started("turn-2"),
            user_message(5, "actions-user", "appended"),
            task_complete("turn-2")
        ),
    );
    until(&mut app, |app| {
        app.ws
            .get(id)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 2)
    });
    drop(app);
    cleanup(&base);
}

#[test]
fn retained_history_keeps_inspection_and_following_access() {
    let base = temp_root("retained");
    let sessions = base.join("sessions");
    let path = rollout_path(
        &sessions,
        "2026",
        "12",
        "17",
        "rollout-2026-12-17T00-00-00-77777777-7777-7777-7777-777777777777.jsonl",
    );
    std::fs::write(
        &path,
        recording(
            "77777777-7777-7777-7777-777777777777",
            Some("session-retained"),
        ),
    )
    .unwrap();
    write_index(
        &sessions,
        &[json!({"id": "77777777-7777-7777-7777-777777777777", "thread_name": "Retained title"})],
    );
    let mut app = App::new();
    app.configure_codex_recordings(sessions);
    open_discover(&mut app);
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Enter);
    let id = recording_id(&app, &path).unwrap();
    wait_loaded(&mut app, id);
    assert!(app.ws.get(id).unwrap().live().is_none());

    // Retained history remains reachable through Discover even with the
    // recording removed from disk; it can be inspected again.
    std::fs::remove_file(&path).unwrap();
    open_discover(&mut app);
    key(&mut app, KeyCode::Tab);
    let menu = app.discover_menu.as_ref().unwrap();
    assert_eq!(menu.entries().len(), 1);
    assert_eq!(menu.selected_entry().unwrap().session, Some(id));
    assert_eq!(
        menu.selected_entry().unwrap().display_title(),
        "Retained title"
    );
    assert_eq!(
        menu.selected_entry().unwrap().title_source,
        CatalogTitleSource::CodexIndex
    );
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.ws.session_entries().len(), 1, "reuses retained record");

    open_discover(&mut app);
    key(&mut app, KeyCode::Tab);
    ctrl_key(&mut app, KeyCode::Char('f'));
    // The missing recording file surfaces an error and keeps the retained
    // record intact.
    assert!(app.ws.get(id).is_some());
    assert!(app.discover_menu.as_ref().unwrap().error().is_some());
    drop(app);
    cleanup(&base);
}

#[test]
fn automatic_codex_monitoring_stays_independent_of_discover() {
    let base = temp_root("independent");
    let sessions = base.join("sessions");
    let existing = rollout_path(
        &sessions,
        "2026",
        "12",
        "17",
        "rollout-2026-12-17T00-00-00-88888888-8888-8888-8888-888888888888.jsonl",
    );
    std::fs::write(
        &existing,
        recording(
            "88888888-8888-8888-8888-888888888888",
            Some("session-existing"),
        ),
    )
    .unwrap();
    let mut app = App::new();
    app.watch_codex(sessions.clone());
    app.tick();
    assert_eq!(
        live_records(&app).len(),
        0,
        "startup baseline defers history"
    );

    // Opening and closing Discover does not register or modify the watcher's
    // baseline, and a later new recording is still automatically monitored.
    open_discover(&mut app);
    assert_eq!(live_records(&app).len(), 0);
    assert_eq!(app.ws.live_reader_count(), 0);
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Esc);
    assert!(app.tab_menu.is_none() && app.discover_menu.is_none());

    let fresh = rollout_path(
        &sessions,
        "2026",
        "12",
        "18",
        "rollout-2026-12-18T00-00-00-99999999-9999-9999-9999-999999999999.jsonl",
    );
    std::fs::write(
        &fresh,
        recording(
            "99999999-9999-9999-9999-999999999999",
            Some("session-fresh"),
        ),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    until(&mut app, |app| app.ws.live_reader_count() == 1);
    let fresh_id = recording_id(&app, &fresh).expect("new recording monitored");
    assert!(app.ws.get(fresh_id).unwrap().live().is_some());
    assert!(
        recording_id(&app, &existing).is_none(),
        "startup recording stays unimported"
    );
    drop(app);
    cleanup(&base);
}

#[test]
fn narrow_widths_keep_essential_controls_and_clicks_inside_popup() {
    let base = temp_root("narrow");
    let sessions = base.join("sessions");
    let path = rollout_path(
        &sessions,
        "2026",
        "12",
        "17",
        "rollout-2026-12-17T00-00-00-aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa.jsonl",
    );
    std::fs::write(
        &path,
        recording("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa", None),
    )
    .unwrap();
    write_index(
        &sessions,
        &[json!({"id": "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa", "thread_name": "Narrow title"})],
    );
    let mut app = App::new();
    app.configure_codex_recordings(sessions);
    open_discover(&mut app);
    key(&mut app, KeyCode::Tab);
    let frame = frame_text(&mut app, 40);
    assert!(frame.contains("Discover"), "{frame}");
    assert!(frame.contains("Codex"), "{frame}");
    assert!(frame.contains("gev"), "{frame}");
    assert!(frame.contains("Inspect"), "{frame}");
    assert!(frame.contains("Follow"), "{frame}");
    assert!(frame.contains("Refresh"), "{frame}");
    assert!(frame.contains("unavailable"), "{frame}");
    assert!(!frame.contains("0 rounds"), "{frame}");
    until(&mut app, |app| {
        app.discover_menu
            .as_ref()
            .unwrap()
            .entries()
            .iter()
            .all(|entry| entry.rounds.is_some())
    });
    let frame = frame_text(&mut app, 40);
    assert!(frame.contains("Narrow tit…"), "{frame}");
    assert!(frame.contains("1 round"), "{frame}");

    let hits = app.hits.discover.clone().unwrap();
    let area = Rect::new(0, 0, 40, 24);
    assert!(area.contains((hits.popup.x, hits.popup.y).into()));
    assert!(hits.popup.right() <= 40);
    assert!(hits.inspect.is_some() && hits.follow.is_some() && hits.refresh.is_some());
    for (_, rect) in &hits.harness_tabs {
        assert!(rect.right() <= hits.popup.right(), "{rect:?}");
    }
}

#[test]
fn large_catalog_stays_bounded_and_interactive() {
    let base = temp_root("large");
    let sessions = base.join("sessions");
    let total = 2000usize;
    for day in 1..=20 {
        for index in 0..total / 20 {
            let path = rollout_path(
                &sessions,
                "2026",
                "12",
                &format!("{day:02}"),
                &format!("rollout-2026-12-{day:02}T00-00-{index:02}.jsonl"),
            );
            std::fs::write(&path, "{\"type\":\"session_meta\",\"payload\":{}}\n").unwrap();
        }
    }
    let mut app = App::new();
    app.configure_codex_recordings(sessions.clone());
    open_menu_on_session_tab(&mut app);
    let loads = catalog::catalog_loads();
    let started = Instant::now();
    key(&mut app, KeyCode::Char('h'));
    key(&mut app, KeyCode::Tab);
    let opened = started.elapsed();
    assert_eq!(app.discover_menu.as_ref().unwrap().entries().len(), total);
    eprintln!("large catalog: entries={total} open={opened:?}");
    assert!(
        opened < Duration::from_secs(5),
        "catalog scan made the app unresponsive: {opened:?}"
    );
    assert_eq!(catalog::catalog_loads(), loads + 2);
    assert_eq!(app.ws.live_reader_count(), 0);
    assert_eq!(app.ws.session_entries().len(), 1);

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
    assert_eq!(app.discover_menu.as_ref().unwrap().selected, 50);
    assert_eq!(catalog::catalog_loads(), loads + 2, "cached interaction");

    // A new file on disk is not rescanned by interaction or ticks; explicit
    // refresh picks it up.
    let extra = rollout_path(&sessions, "2026", "12", "21", "rollout-extra.jsonl");
    std::fs::write(&extra, "{\"type\":\"session_meta\",\"payload\":{}}\n").unwrap();
    app.tick();
    let _ = frame_text(&mut app, 140);
    assert_eq!(app.discover_menu.as_ref().unwrap().entries().len(), total);
    assert_eq!(catalog::catalog_loads(), loads + 2);
    key(&mut app, KeyCode::F(5));
    assert_eq!(catalog::catalog_loads(), loads + 3);
    assert_eq!(
        app.discover_menu.as_ref().unwrap().entries().len(),
        total + 1
    );
    drop(app);
    cleanup(&base);
}

#[test]
fn reopening_discover_refreshes_new_recordings_and_updated_index_titles() {
    let base = temp_root("reopen-codex");
    let sessions = base.join("sessions");
    let uuid_one = "12121212-1111-2222-3333-121212121212";
    let uuid_two = "23232323-1111-2222-3333-232323232323";
    let first = rollout_path(
        &sessions,
        "2026",
        "12",
        "17",
        &format!("rollout-2026-12-17T00-00-00-{uuid_one}.jsonl"),
    );
    std::fs::write(&first, recording(uuid_one, Some("session-one"))).unwrap();
    write_index(
        &sessions,
        &[json!({"id": uuid_one, "thread_name": "Original title"})],
    );

    let mut app = App::new();
    app.configure_codex_recordings(sessions.clone());
    open_discover(&mut app);
    key(&mut app, KeyCode::Tab);
    let loads = catalog::catalog_loads();
    let entries = app.discover_menu.as_ref().unwrap().entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].title,
        SessionTitle::Established("Original title".into())
    );
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Esc);
    assert!(app.discover_menu.is_none() && app.tab_menu.is_none());
    assert_eq!(app.ws.session_entries().len(), 1, "nothing imported");

    // A new recording and a renamed index title while Discover is closed.
    let second = rollout_path(
        &sessions,
        "2026",
        "12",
        "18",
        &format!("rollout-2026-12-18T00-00-00-{uuid_two}.jsonl"),
    );
    std::fs::write(&second, recording(uuid_two, Some("session-two"))).unwrap();
    write_index(
        &sessions,
        &[
            json!({"id": uuid_one, "thread_name": "Renamed title"}),
            json!({"id": uuid_two, "thread_name": "Second title"}),
        ],
    );
    app.tick();
    let _ = frame_text(&mut app, 140);
    app.tick();
    let _ = frame_text(&mut app, 140);
    assert_eq!(
        catalog::catalog_loads(),
        loads,
        "closed Discover never scans the catalog"
    );
    assert_eq!(app.ws.session_entries().len(), 1, "nothing imported");
    assert_eq!(app.ws.live_reader_count(), 0);

    // Reopening loads a fresh selected-harness catalog.
    open_discover(&mut app);
    key(&mut app, KeyCode::Tab);
    assert_eq!(catalog::catalog_loads(), loads + 2);
    let entries = app.discover_menu.as_ref().unwrap().entries();
    assert_eq!(entries.len(), 2, "new recording becomes visible");
    let old = entries.iter().find(|e| e.native_id == uuid_one).unwrap();
    assert_eq!(old.title, SessionTitle::Established("Renamed title".into()));
    assert_eq!(old.title_source, CatalogTitleSource::CodexIndex);
    let new = entries.iter().find(|e| e.native_id == uuid_two).unwrap();
    assert_eq!(new.title, SessionTitle::Established("Second title".into()));
    assert_eq!(new.title_source, CatalogTitleSource::CodexIndex);
    let frame = frame_text(&mut app, 140);
    assert!(frame.contains("Renamed title"), "{frame}");
    assert!(frame.contains("Second title"), "{frame}");
    assert_eq!(app.ws.session_entries().len(), 1);
    assert_eq!(app.ws.live_reader_count(), 0);
    drop(app);
    cleanup(&base);
}

#[test]
fn discover_popup_cache_lifetime_refreshes_gev_recordings_only_on_reopen() {
    let base = temp_root("reopen-gev");
    let root = base.join("root");
    gev_recording(
        &root,
        "one-aaaa111122223333",
        &[gev_start(
            "aaaa111122223333",
            Some("Gev one"),
            "2026-12-15T00:00:00.000Z",
        )],
    );
    let mut app = App::new();
    app.configure_gev_recordings(vec![root.clone()]);
    open_discover(&mut app);
    // The default gev tab loads on open.
    let loads = catalog::catalog_loads();
    assert_eq!(app.discover_menu.as_ref().unwrap().harness, Harness::Gev);
    assert_eq!(app.discover_menu.as_ref().unwrap().entries().len(), 1);

    // A new recording while the popup is open stays invisible until it reopens.
    gev_recording(
        &root,
        "two-bbbb111122223333",
        &[gev_start(
            "bbbb111122223333",
            Some("Gev two"),
            "2026-12-16T00:00:00.000Z",
        )],
    );
    for _ in 0..5 {
        app.tick();
        let _ = frame_text(&mut app, 140);
    }
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Up);
    for c in "gev".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    ctrl_key(&mut app, KeyCode::Char('u'));
    assert_eq!(
        catalog::catalog_loads(),
        loads,
        "filtering, navigation and rendering use the popup cache"
    );
    assert_eq!(app.discover_menu.as_ref().unwrap().entries().len(), 1);

    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Esc);
    assert!(app.discover_menu.is_none());
    gev_recording(
        &root,
        "three-cccc111122223333",
        &[gev_start(
            "cccc111122223333",
            Some("Gev three"),
            "2026-12-17T00:00:00.000Z",
        )],
    );
    for _ in 0..5 {
        app.tick();
        let _ = frame_text(&mut app, 140);
    }
    assert_eq!(
        catalog::catalog_loads(),
        loads,
        "no historical catalog scans while Discover is closed"
    );

    open_discover(&mut app);
    assert_eq!(catalog::catalog_loads(), loads + 1);
    let entries = app.discover_menu.as_ref().unwrap().entries();
    assert_eq!(entries.len(), 3, "reopened catalog sees new recordings");
    assert!(entries.iter().any(|e| e.native_id == "bbbb111122223333"));
    assert!(entries.iter().any(|e| e.native_id == "cccc111122223333"));
    assert_eq!(app.ws.session_entries().len(), 1, "nothing imported");
    assert_eq!(app.ws.live_reader_count(), 0);
    drop(app);
    cleanup(&base);
}

#[test]
fn manual_following_remains_available_while_automatic_monitoring_is_disabled() {
    let base = temp_root("manual-follow-off");
    let sessions = base.join("sessions");
    let uuid = "34343434-1111-2222-3333-343434343434";
    let codex_path = rollout_path(
        &sessions,
        "2026",
        "12",
        "17",
        &format!("rollout-2026-12-17T00-00-00-{uuid}.jsonl"),
    );
    std::fs::write(&codex_path, recording(uuid, Some("session-manual"))).unwrap();
    let gev_root = base.join("gev");
    let gev_path = gev_recording(
        &gev_root,
        "one-dddd111122223333",
        &[gev_start(
            "dddd111122223333",
            Some("Manual gev"),
            "2026-12-15T00:00:00.000Z",
        )],
    );
    let mut app = App::new();
    app.configure_codex_recordings(sessions);
    app.configure_gev_recordings(vec![gev_root]);
    app.set_codex_monitoring(false);
    app.set_gev_monitoring(false);
    assert!(!app.codex_monitoring_enabled());
    assert!(!app.gev_monitoring_enabled());

    open_discover(&mut app);
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.discover_menu.as_ref().unwrap().entries().len(), 1);
    ctrl_key(&mut app, KeyCode::Char('f'));
    let codex_id = recording_id(&app, &codex_path).expect("Codex recording followed");
    assert!(app.ws.get(codex_id).unwrap().live().is_some());
    assert!(app
        .ws
        .get(codex_id)
        .unwrap()
        .live()
        .unwrap()
        .reader
        .is_some());

    open_discover(&mut app);
    assert_eq!(app.discover_menu.as_ref().unwrap().harness, Harness::Gev);
    ctrl_key(&mut app, KeyCode::Char('f'));
    let gev_id = recording_id(&app, &gev_path).expect("gev recording followed");
    assert!(app.ws.get(gev_id).unwrap().live().is_some());
    assert!(app.ws.get(gev_id).unwrap().live().unwrap().reader.is_some());
    drop(app);
    cleanup(&base);
}

#[test]
fn discover_popup_is_standalone_gev_first_and_shows_total_rounds() {
    let base = temp_root("popup-rounds");
    let root = base.join("root");
    copy_dir(Path::new("tests/fixtures/gev/need"), &root.join("need"));
    let path = root.join("need").join("events.jsonl");
    let mut app = App::new();
    app.configure_gev_recordings(vec![root]);
    open_discover(&mut app);
    assert!(app.tab_menu.is_none(), "Discover is a standalone popup");
    let menu = app.discover_menu.as_ref().unwrap();
    assert_eq!(menu.harness, Harness::Gev);
    assert_eq!(menu.entries().len(), 1);
    assert_eq!(menu.entries()[0].rounds, Some(2));
    let frame = frame_text(&mut app, 120);
    assert!(frame.contains("2 rounds"), "{frame}");
    let hits = app.hits.discover.clone().expect("discover hit rects");
    assert_eq!(hits.harness_tabs[0].0, Harness::Gev);
    assert_eq!(hits.harness_tabs[1].0, Harness::Codex);
    assert!(hits.harness_tabs[0].1.x < hits.harness_tabs[1].1.x);
    assert_eq!(hits.popup.x, (120 - hits.popup.width) / 2);

    // Inspecting retains the same round total when reopened.
    key(&mut app, KeyCode::Enter);
    let id = recording_id(&app, &path).expect("inspected session registered");
    wait_loaded(&mut app, id);
    open_discover(&mut app);
    let menu = app.discover_menu.as_ref().unwrap();
    assert_eq!(menu.entries().len(), 1);
    assert_eq!(menu.entries()[0].session, Some(id));
    assert_eq!(menu.entries()[0].rounds, Some(2));
    key(&mut app, KeyCode::Esc);
    assert!(app.discover_menu.is_none() && app.tab_menu.is_none());
    drop(app);
    cleanup(&base);
}

#[test]
fn discover_row_delete_button_removes_session_data_for_each_harness() {
    let base = temp_root("row-delete");
    let gev_root = base.join("gev");
    let gev_path = gev_fixture_recording(&gev_root, "one");
    let sessions = base.join("sessions");
    let codex_path = rollout_path(
        &sessions,
        "2026",
        "12",
        "17",
        "rollout-2026-12-17T00-00-00-eeeeeeee-eeee-eeee-eeee-eeeeeeeeeeee.jsonl",
    );
    std::fs::write(
        &codex_path,
        recording("eeeeeeee-eeee-eeee-eeee-eeeeeeeeeeee", None),
    )
    .unwrap();
    let mut app = App::new();
    app.configure_codex_recordings(sessions);
    app.configure_gev_recordings(vec![gev_root]);
    open_discover(&mut app);
    let _ = frame_text(&mut app, 120);
    let delete = app.hits.discover.as_ref().unwrap().delete_buttons[0].1;
    mouse_click(&mut app, delete.x, delete.y);
    assert!(app.discover_menu.is_some());
    assert_eq!(app.discover_menu.as_ref().unwrap().entries().len(), 0);
    assert!(!gev_path.exists(), "gev session data removed");
    assert!(!gev_path.parent().unwrap().exists());

    key(&mut app, KeyCode::Tab);
    let _ = frame_text(&mut app, 120);
    let delete = app.hits.discover.as_ref().unwrap().delete_buttons[0].1;
    mouse_click(&mut app, delete.x, delete.y);
    assert_eq!(app.discover_menu.as_ref().unwrap().entries().len(), 0);
    assert!(!codex_path.exists(), "Codex recording data removed");
    drop(app);
    cleanup(&base);
}

#[test]
fn discover_shift_arrows_select_multiple_and_delete_key_removes_them() {
    let base = temp_root("multi-delete");
    let root = base.join("root");
    let dirs = [
        ("one-aaaa111122223333", "aaaa111122223333", "2026-12-15"),
        ("two-bbbb111122223333", "bbbb111122223333", "2026-12-14"),
        ("three-cccc111122223333", "cccc111122223333", "2026-12-13"),
    ];
    let paths: Vec<_> = dirs
        .iter()
        .map(|(dir, sid, date)| {
            gev_recording(
                &root,
                dir,
                &[gev_start(sid, Some(sid), &format!("{date}T00:00:00.000Z"))],
            )
        })
        .collect();
    let mut app = App::new();
    app.configure_gev_recordings(vec![root]);
    open_discover(&mut app);
    assert_eq!(app.discover_menu.as_ref().unwrap().entries().len(), 3);
    let shift = |app: &mut App, code: KeyCode| {
        app.handle_key(KeyEvent::new(code, KeyModifiers::SHIFT), 24);
    };
    shift(&mut app, KeyCode::Down);
    shift(&mut app, KeyCode::Down);
    {
        let menu = app.discover_menu.as_ref().unwrap();
        assert_eq!(menu.selected, 2);
        assert_eq!(
            menu.marked.iter().copied().collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
    }
    shift(&mut app, KeyCode::Up);
    {
        let menu = app.discover_menu.as_ref().unwrap();
        assert_eq!(menu.selected, 1);
        assert_eq!(menu.marked.iter().copied().collect::<Vec<_>>(), vec![0, 1]);
    }
    key(&mut app, KeyCode::Delete);
    assert!(app.discover_menu.is_some());
    let menu = app.discover_menu.as_ref().unwrap();
    assert_eq!(menu.entries().len(), 1);
    assert_eq!(menu.entries()[0].native_id, "cccc111122223333");
    assert!(!paths[0].parent().unwrap().exists());
    assert!(!paths[1].parent().unwrap().exists());
    assert!(paths[2].exists());
    drop(app);
    cleanup(&base);
}

#[test]
fn discover_rows_trim_long_titles_and_omit_dates() {
    let base = temp_root("trim-title");
    let root = base.join("root");
    let long = "Very long session title ".repeat(6);
    gev_recording(
        &root,
        "one-1234567890abcdef",
        &[gev_start(
            "1234567890abcdef",
            Some(long.trim()),
            "2026-12-15T00:00:00.000Z",
        )],
    );
    let mut app = App::new();
    app.configure_gev_recordings(vec![root]);
    open_discover(&mut app);
    let frame = frame_text(&mut app, 120);
    assert!(!frame.contains(long.trim()), "{frame}");
    assert!(frame.contains('…'), "{frame}");
    assert!(frame.contains("12345678 · "), "{frame}");
    assert!(frame.contains("· 0 rounds"), "{frame}");
    assert!(!frame.contains("2026-12-15"), "{frame}");
    drop(app);
    cleanup(&base);
}

#[test]
fn codex_round_counts_load_in_background_cache_and_invalidate_on_change() {
    let base = temp_root("codex-rounds-bg");
    let sessions = base.join("sessions");
    let uuid = "56565656-1111-2222-3333-565656565656";
    let path = rollout_path(
        &sessions,
        "2026",
        "12",
        "17",
        &format!("rollout-2026-12-17T00-00-00-{uuid}.jsonl"),
    );
    std::fs::write(&path, multi_turn_recording(uuid, 2)).unwrap();

    let mut app = App::new();
    app.configure_codex_recordings(sessions);
    open_discover(&mut app);
    key(&mut app, KeyCode::Tab);
    let menu = app.discover_menu.as_ref().unwrap();
    assert_eq!(menu.entries().len(), 1);
    assert_eq!(
        menu.entries()[0].rounds,
        None,
        "rows render immediately with unavailable counts"
    );
    let frame = frame_text(&mut app, 120);
    assert!(frame.contains("unavailable"), "{frame}");
    assert!(!frame.contains("0 rounds"), "{frame}");

    // Let the background count complete while Discover is closed.
    key(&mut app, KeyCode::Esc);
    assert!(app.discover_menu.is_none());
    until(&mut app, |app| !app.loading_busy());
    app.tick();

    // Reopening and switching harnesses reuses the cached completed count.
    open_discover(&mut app);
    key(&mut app, KeyCode::Tab);
    let menu = app.discover_menu.as_ref().unwrap();
    assert_eq!(menu.entries()[0].rounds, Some(2));
    let frame = frame_text(&mut app, 120);
    assert!(frame.contains("2 rounds"), "{frame}");

    // Explicit refresh sees a changed recording, invalidates its cached count,
    // renders unavailable immediately, then counts the new revision.
    append(&path, &turn(uuid, "turn-3", 5));
    key(&mut app, KeyCode::F(5));
    assert_eq!(
        app.discover_menu.as_ref().unwrap().entries()[0].rounds,
        None
    );
    let frame = frame_text(&mut app, 120);
    assert!(frame.contains("unavailable"), "{frame}");
    assert!(!frame.contains("2 rounds"), "{frame}");
    until(&mut app, |app| {
        app.discover_menu.as_ref().unwrap().entries()[0].rounds == Some(3)
    });
    let frame = frame_text(&mut app, 120);
    assert!(frame.contains("3 rounds"), "{frame}");

    // Reopening after another change also invalidates the cached count.
    append(&path, &turn(uuid, "turn-4", 7));
    key(&mut app, KeyCode::Esc);
    open_discover(&mut app);
    key(&mut app, KeyCode::Tab);
    assert_eq!(
        app.discover_menu.as_ref().unwrap().entries()[0].rounds,
        None
    );
    until(&mut app, |app| {
        app.discover_menu.as_ref().unwrap().entries()[0].rounds == Some(4)
    });
    drop(app);
    cleanup(&base);
}

#[test]
fn retained_sessions_reuse_built_counts_without_synchronous_projection() {
    let base = temp_root("retained-rounds");
    let root = base.join("root");
    copy_dir(Path::new("tests/fixtures/gev/need"), &root.join("need"));
    let path = root.join("need").join("events.jsonl");
    let snapshot: Snapshot = crate::session::import("gev", &path).unwrap();
    assert!(
        !snapshot.has_semantic_projection(),
        "fixture starts without a semantic projection"
    );
    let mut app = App::new();
    app.configure_gev_recordings(vec![root]);
    app.ws
        .insert_synthetic(SessionSource::Static(super::workspace::StaticSession {
            snapshot,
        }));
    let id = recording_id(&app, &path).unwrap();
    app.ws
        .get_mut(id)
        .unwrap()
        .installed_snapshot_mut()
        .unwrap()
        .invalidate_semantic_projection();
    open_discover(&mut app);
    let menu = app.discover_menu.as_ref().unwrap();
    assert_eq!(menu.entries()[0].session, Some(id));
    assert_eq!(
        menu.entries()[0].rounds,
        None,
        "catalog loading does not trigger synchronous projection"
    );
    assert!(!app
        .ws
        .get(id)
        .unwrap()
        .snapshot()
        .unwrap()
        .has_semantic_projection());
    let frame = frame_text(&mut app, 120);
    assert!(frame.contains("unavailable"), "{frame}");
    assert!(!frame.contains("0 rounds"), "{frame}");

    // Once the projection is available, reopening reuses its count directly.
    let count = app
        .ws
        .get(id)
        .unwrap()
        .snapshot()
        .unwrap()
        .access()
        .info()
        .round_count;
    assert_eq!(count, 2);
    key(&mut app, KeyCode::Esc);
    open_discover(&mut app);
    let menu = app.discover_menu.as_ref().unwrap();
    assert_eq!(menu.entries()[0].rounds, Some(2));
    let frame = frame_text(&mut app, 120);
    assert!(frame.contains("2 rounds"), "{frame}");
    drop(app);
    cleanup(&base);
}
