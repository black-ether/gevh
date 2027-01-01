//! L5.1: shell-independent live Codex monitoring.
//!
//! Deterministic rollout fixtures in temporary session roots; no Codex process
//! is launched and no terminal is created for Codex recordings.

use super::workspace::Lifecycle;
use super::*;
use crate::pty::PtyTab;
use portable_pty::CommandBuilder;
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

fn turn_aborted(turn: &str) -> String {
    event(json!({"type": "turn_aborted", "turn_id": turn, "reason": "interrupted"}))
}

fn thread_settings(thread: &str) -> String {
    event(json!({"type": "thread_settings_applied", "thread_id": thread}))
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

fn completed_turn(thread: &str, turn: &str, seq: u64) -> String {
    let mut text = task_started(turn);
    text.push_str(&user_message(seq, &format!("{turn}-user"), "hello"));
    text.push_str(&assistant_message(
        seq + 1,
        &format!("{turn}-assistant"),
        "hi",
    ));
    text.push_str(&task_complete(turn));
    let _ = thread;
    text
}

fn codex_recording(thread: &str, session: Option<&str>) -> String {
    let mut text = meta(thread, session);
    text.push_str(&completed_turn(thread, "turn-1", 1));
    text
}

fn live_record_ids(app: &App) -> Vec<SessionId> {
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

fn record_for_thread(app: &App, thread: &str) -> Option<SessionId> {
    app.ws
        .session_entries()
        .into_iter()
        .map(|entry| entry.id)
        .find(|id| {
            app.ws.get(*id).is_some_and(|record| {
                record.live().is_some() && record.native_id().as_deref() == Some(thread)
            })
        })
}

fn following(app: &App, id: SessionId) -> bool {
    app.ws.get(id).is_some_and(|record| {
        record.live().is_some_and(|live| {
            live.state == Lifecycle::Following
                && live.reader.is_some()
                && record.snapshot().is_some()
        })
    })
}

fn link_file(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(from, to)
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(from, to)
    }
}

#[test]
fn discovery_scope_ignores_unrelated_empty_compressed_and_linked_recordings() {
    let root = temp_root("scope");
    let outside = temp_root("scope-outside");
    let outside_target = outside.join("rollout-outside.jsonl");
    std::fs::write(
        &outside_target,
        codex_recording("thread-outside", Some("s-out")),
    )
    .unwrap();

    let history = rollout_path(&root, "2026", "12", "17", "rollout-history.jsonl");
    std::fs::write(&history, codex_recording("thread-history", Some("s-hist"))).unwrap();
    std::fs::write(
        rollout_path(&root, "2026", "12", "17", "other.jsonl"),
        "{}\n",
    )
    .unwrap();
    std::fs::write(
        rollout_path(&root, "2026", "12", "17", "rollout-old.jsonl.zst"),
        b"compressed-bytes",
    )
    .unwrap();
    std::fs::write(
        rollout_path(&root, "2026", "12", "17", "rollout-empty.jsonl"),
        b"",
    )
    .unwrap();
    let shallow = root.join("2026").join("12");
    std::fs::create_dir_all(&shallow).unwrap();
    std::fs::write(shallow.join("rollout-shallow.jsonl"), "{}\n").unwrap();
    let linked = rollout_path(&root, "2026", "12", "17", "rollout-escape.jsonl");
    let link_ok = link_file(&outside_target, &linked).is_ok();

    let mut app = App::new();
    app.watch_codex(root.to_path_buf());
    app.tick();
    assert!(app.ws.codex_watch_error().is_none());
    assert!(
        live_record_ids(&app).is_empty(),
        "historical files are baselined"
    );

    // New files outside the date hierarchy and unrelated names stay ignored.
    std::fs::write(
        root.join("rollout-root.jsonl"),
        codex_recording("thread-root", None),
    )
    .unwrap();
    std::fs::write(
        rollout_path(&root, "2026", "12", "17", "other-new.jsonl"),
        codex_recording("thread-other", None),
    )
    .unwrap();
    std::fs::write(
        rollout_path(&root, "2026", "12", "17", "rollout-new.jsonl.zst"),
        codex_recording("thread-compressed", None),
    )
    .unwrap();
    std::fs::write(
        rollout_path(&root, "2026", "12", "17", "rollout-empty-new.jsonl"),
        b"",
    )
    .unwrap();
    std::fs::write(
        shallow.join("rollout-shallow-new.jsonl"),
        codex_recording("thread-shallow", None),
    )
    .unwrap();
    if link_ok {
        append(
            &outside_target,
            &user_message(9, "outside-late", "late growth through a link"),
        );
    }
    std::thread::sleep(Duration::from_millis(1100));
    app.tick();
    assert!(
        live_record_ids(&app).is_empty(),
        "unrelated, empty, compressed, wrong-depth and linked files are ignored"
    );

    let valid = rollout_path(&root, "2026", "12", "17", "rollout-valid.jsonl");
    std::fs::write(
        &valid,
        codex_recording("thread-valid", Some("session-valid")),
    )
    .unwrap();
    until(&mut app, |app| {
        record_for_thread(app, "thread-valid").is_some_and(|id| following(app, id))
    });
    assert_eq!(
        live_record_ids(&app).len(),
        1,
        "only the valid new recording is registered"
    );
    let id = record_for_thread(&app, "thread-valid").unwrap();
    assert_eq!(
        app.ws
            .get(id)
            .unwrap()
            .recording_path()
            .map(Path::to_path_buf),
        Some(valid.canonicalize().unwrap())
    );
    drop(app);
    cleanup(&root);
    cleanup(&outside);
}

#[test]
fn startup_baseline_defers_resumed_recordings_until_growth() {
    let root = temp_root("baseline");
    let first = rollout_path(&root, "2026", "12", "16", "rollout-first.jsonl");
    let second = rollout_path(&root, "2026", "12", "16", "rollout-second.jsonl");
    std::fs::write(
        &first,
        codex_recording("thread-first", Some("session-shared")),
    )
    .unwrap();
    std::fs::write(
        &second,
        codex_recording("thread-second", Some("session-shared")),
    )
    .unwrap();

    let mut app = App::new();
    app.watch_codex(root.to_path_buf());
    app.tick();
    std::thread::sleep(Duration::from_millis(1100));
    app.tick();
    assert!(
        live_record_ids(&app).is_empty(),
        "startup baseline must not open or import the archive"
    );
    assert_eq!(app.ws.live_reader_count(), 0);

    // Resumed session: the same rollout grows after a gap; its existing prefix
    // is imported before following the new data.
    let resumed = format!(
        "{}{}{}{}{}",
        thread_settings("thread-first"),
        task_started("turn-2"),
        user_message(5, "t2-user", "again"),
        assistant_message(6, "t2-assistant", "resumed"),
        task_complete("turn-2"),
    );
    append(&first, &resumed);
    until(&mut app, |app| {
        record_for_thread(app, "thread-first").is_some_and(|id| {
            following(app, id)
                && app
                    .ws
                    .get(id)
                    .and_then(|record| record.snapshot())
                    .is_some_and(|snapshot| snapshot.turns.len() == 2)
        })
    });
    assert_eq!(
        live_record_ids(&app).len(),
        1,
        "unrelated baselined recordings stay unregistered"
    );
    let id = record_for_thread(&app, "thread-first").unwrap();
    let snapshot = app.ws.get(id).unwrap().snapshot().unwrap();
    assert_eq!(snapshot.thread_id.as_deref(), Some("thread-first"));
    assert_eq!(snapshot.session_id.as_deref(), Some("session-shared"));
    assert_eq!(snapshot.turns.len(), 2, "existing prefix plus resumed turn");

    // Following continues appended data after the resumed prefix.
    append(
        &first,
        &format!(
            "{}{}{}{}",
            task_started("turn-3"),
            user_message(9, "t3-user", "later"),
            assistant_message(10, "t3-assistant", "ok"),
            task_complete("turn-3"),
        ),
    );
    until(&mut app, |app| {
        app.ws
            .get(id)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 3)
    });
    drop(app);
    cleanup(&root);
}

#[test]
fn new_recording_discovery_registers_without_a_shell_and_presents_thread_id() {
    let root = temp_root("new");
    let mut app = App::new();
    app.watch_codex(root.to_path_buf());
    app.tick();
    let thread = "thread-1111-aaaa2222";
    let path = rollout_path(&root, "2026", "12", "17", "rollout-new.jsonl");
    std::fs::write(
        &path,
        codex_recording(thread, Some("session-1111-bbbb3333")),
    )
    .unwrap();
    until(&mut app, |app| {
        record_for_thread(app, thread).is_some_and(|id| following(app, id))
    });
    let id = record_for_thread(&app, thread).unwrap();
    assert_eq!(app.ws.live_reader_count(), 1);
    assert!(
        app.ws.shells.is_empty() && app.ws.missing_shells.is_empty(),
        "no terminal or placeholder is created for Codex"
    );
    let record = app.ws.get(id).unwrap();
    let live = record.live().unwrap();
    assert_eq!(live.shell, None, "no shell ownership is fabricated");
    assert_eq!(
        live.path.as_deref(),
        Some(path.canonicalize().unwrap().as_path())
    );
    assert_eq!(record.native_id().as_deref(), Some(thread));
    assert_eq!(record.tab_label(), format!("codex{id}"));
    let view_bound = app.win.tabs.values().flat_map(|strip| strip.tabs().iter()).any(
        |tab| matches!(tab.kind(), TabKind::Session(view) if app.win.views.get(view).session == Some(id)),
    );
    assert!(view_bound, "registration reuses the automatic Session tab");
    assert_eq!(app.next_wakeup(), Some(Duration::from_millis(50)));

    let summaries = app.ws.session_summaries();
    let summary = summaries
        .iter()
        .find(|entry| entry.id == id)
        .expect("codex session enumerated");
    assert_eq!(summary.harness, "codex");
    assert_eq!(summary.native_id.as_deref(), Some(thread));
    assert_eq!(summary.lifecycle, "following");
    assert_eq!(summary.title, crate::session::SessionTitle::Unavailable);
    assert_eq!(
        summary.repository,
        crate::session::SessionRepository::Unavailable
    );

    // Existing metadata presentation shows the abbreviated thread id and the
    // neutral unavailable title, and labels the live status by harness.
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 24)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    let buffer = terminal.backend().buffer();
    let bottom: String = (0..160).map(|x| buffer[(x, 23)].symbol()).collect();
    assert!(
        bottom.contains(&crate::session::short_session_id(thread)),
        "{bottom}"
    );
    assert!(bottom.contains("Untitled"), "{bottom}");
    assert!(bottom.contains("codex"), "{bottom}");
    assert!(!bottom.contains("gev ·"), "{bottom}");
    drop(app);
    cleanup(&root);
}

#[test]
fn concurrent_threads_sharing_a_session_id_stay_distinct() {
    let root = temp_root("threads");
    let shared = "session-shared-0001";
    let a = rollout_path(&root, "2026", "12", "17", "rollout-a.jsonl");
    let b = rollout_path(&root, "2026", "12", "17", "rollout-b.jsonl");
    let mut app = App::new();
    app.watch_codex(root.to_path_buf());
    app.tick();
    std::fs::write(&a, codex_recording("thread-a-1111", Some(shared))).unwrap();
    std::fs::write(&b, codex_recording("thread-b-2222", Some(shared))).unwrap();
    until(&mut app, |app| {
        record_for_thread(app, "thread-a-1111").is_some()
            && record_for_thread(app, "thread-b-2222").is_some()
            && live_record_ids(app).len() == 2
            && live_record_ids(app).iter().all(|id| following(app, *id))
    });
    let id_a = record_for_thread(&app, "thread-a-1111").unwrap();
    let id_b = record_for_thread(&app, "thread-b-2222").unwrap();
    assert_ne!(id_a, id_b);
    for (id, thread) in [(id_a, "thread-a-1111"), (id_b, "thread-b-2222")] {
        let record = app.ws.get(id).unwrap();
        let snapshot = record.snapshot().unwrap();
        assert_eq!(snapshot.session_id.as_deref(), Some(shared));
        assert_eq!(snapshot.thread_id.as_deref(), Some(thread));
        assert_eq!(record.native_id().as_deref(), Some(thread));
        assert_eq!(record.live().unwrap().shell, None);
    }
    let summaries = app.ws.session_summaries();
    let native_ids: std::collections::BTreeSet<_> = summaries
        .iter()
        .filter(|entry| entry.id == id_a || entry.id == id_b)
        .filter_map(|entry| entry.native_id.clone())
        .collect();
    assert_eq!(
        native_ids,
        ["thread-a-1111".to_owned(), "thread-b-2222".to_owned()].into()
    );
    assert_eq!(
        app.ws.get(id_a).unwrap().tab_label(),
        format!("codex{id_a}")
    );
    assert_eq!(
        app.ws.get(id_b).unwrap().tab_label(),
        format!("codex{id_b}")
    );
    assert!(app
        .win
        .views
        .ids()
        .any(|view| app.win.views.get(view).automatic
            && app.win.views.get(view).session == Some(id_b)));

    append(
        &a,
        &format!(
            "{}{}{}{}",
            task_started("turn-2"),
            user_message(5, "a-user", "only a"),
            assistant_message(6, "a-assistant", "a2"),
            task_complete("turn-2"),
        ),
    );
    until(&mut app, |app| {
        app.ws
            .get(id_a)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 2)
    });
    assert_eq!(
        app.ws.get(id_b).unwrap().snapshot().unwrap().turns.len(),
        1,
        "shared session_id does not couple distinct threads"
    );
    drop(app);
    cleanup(&root);
}

#[test]
fn canonical_path_deduplication_holds_without_a_shell() {
    let root = temp_root("dedup");
    let path = rollout_path(&root, "2026", "12", "17", "rollout-dup.jsonl");
    std::fs::write(&path, codex_recording("thread-dup", Some("session-dup"))).unwrap();
    let alias_dir = path.parent().unwrap().join("alias");
    std::fs::create_dir(&alias_dir).unwrap();
    let alias = alias_dir.join("..").join(path.file_name().unwrap());
    let mut app = App::new();
    assert!(matches!(
        app.register_monitored("codex", path.clone()),
        workspace::RegisterOutcome::Registered { .. }
    ));
    let id = app.current_session_id();
    until(&mut app, |app| following(app, id));
    assert!(matches!(
        app.register_monitored("codex", alias),
        workspace::RegisterOutcome::Duplicate
    ));
    assert_eq!(live_record_ids(&app).len(), 1);
    assert_eq!(app.ws.live_reader_count(), 1);
    assert_eq!(app.current_session_id(), id);
    drop(app);
    cleanup(&root);
}

#[test]
fn shell_independent_following_tracks_appends_without_terminals() {
    let root = temp_root("shellfree");
    let path = rollout_path(&root, "2026", "12", "17", "rollout-live.jsonl");
    std::fs::write(&path, codex_recording("thread-live", Some("session-live"))).unwrap();
    let mut app = App::new();
    app.register_monitored("codex", path.clone());
    let id = app.current_session_id();
    until(&mut app, |app| following(app, id));
    assert_eq!(app.ws.get(id).unwrap().live().unwrap().shell, None);
    assert!(app.ws.shells.is_empty() && app.ws.missing_shells.is_empty());
    append(
        &path,
        &format!(
            "{}{}{}",
            task_started("turn-2"),
            user_message(5, "late-user", "live"),
            task_complete("turn-2"),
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
    assert!(app.ws.shells.is_empty());
    drop(app);
    cleanup(&root);
}

#[test]
fn partial_jsonl_writes_wait_for_the_delayed_complete_record() {
    let root = temp_root("partial");
    let path = rollout_path(&root, "2026", "12", "17", "rollout-partial.jsonl");
    let mut initial = meta("thread-partial", Some("session-partial"));
    initial.push_str(&task_started("turn-1"));
    std::fs::write(&path, &initial).unwrap();
    let mut app = App::new();
    app.register_monitored("codex", path.clone());
    let id = app.current_session_id();
    until(&mut app, |app| {
        following(app, id)
            && app
                .ws
                .get(id)
                .and_then(|record| record.snapshot())
                .is_some_and(|snapshot| snapshot.turns.len() == 1)
    });
    let before = {
        let snapshot = app.ws.get(id).unwrap().snapshot().unwrap();
        (
            snapshot.activities.len(),
            snapshot.raw_records.len(),
            snapshot.diagnostics.len(),
        )
    };

    let complete = user_message(2, "partial-user", "split across writes");
    let split = complete.len() / 2;
    append(&path, &complete[..split]);
    std::thread::sleep(Duration::from_millis(280));
    app.tick();
    let during = app.ws.get(id).unwrap().snapshot().unwrap();
    assert_eq!(
        (
            during.activities.len(),
            during.raw_records.len(),
            during.diagnostics.len()
        ),
        before,
        "a partial line is neither ingested nor diagnosed"
    );

    // Delayed completion of the record, followed by a complete one.
    append(&path, &complete[split..]);
    append(&path, &task_complete("turn-1"));
    until(&mut app, |app| {
        app.ws
            .get(id)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| {
                snapshot.activities.len() > before.0
                    && snapshot
                        .turns
                        .get("turn-1")
                        .is_some_and(|rows| rows.len() == 2)
            })
    });
    let snapshot = app.ws.get(id).unwrap().snapshot().unwrap();
    assert!(
        snapshot.diagnostics.is_empty(),
        "{:?}",
        snapshot.diagnostics
    );
    drop(app);
    cleanup(&root);
}

#[test]
fn turn_completion_and_interruption_do_not_end_the_session() {
    let root = temp_root("turns");
    let path = rollout_path(&root, "2026", "12", "17", "rollout-turns.jsonl");
    let mut text = meta("thread-turns", Some("session-turns"));
    text.push_str(&completed_turn("thread-turns", "turn-1", 1));
    text.push_str(&task_started("turn-2"));
    text.push_str(&user_message(5, "t2-user", "interrupt me"));
    text.push_str(&turn_aborted("turn-2"));
    std::fs::write(&path, &text).unwrap();
    let mut app = App::new();
    app.register_monitored("codex", path.clone());
    let id = app.current_session_id();
    until(&mut app, |app| {
        app.ws
            .get(id)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 2)
    });
    let snapshot = app.ws.get(id).unwrap().snapshot().unwrap();
    assert!(snapshot.turns["turn-1"]
        .iter()
        .any(|row| row.event == "task_complete"));
    let aborted = snapshot.turns["turn-2"]
        .iter()
        .find(|row| row.event == "turn_aborted")
        .expect("turn_aborted recorded");
    assert_eq!(aborted.native["reason"], "interrupted");
    let record = app.ws.get(id).unwrap();
    assert_eq!(record.live().unwrap().state, Lifecycle::Following);
    assert!(record.live().unwrap().reader.is_some());
    assert_eq!(record.live().unwrap().status, "Monitoring");
    assert_eq!(record.lifecycle_status(), "following");

    std::thread::sleep(Duration::from_millis(400));
    app.tick();
    assert_eq!(
        app.ws.get(id).unwrap().live().unwrap().state,
        Lifecycle::Following,
        "inactivity is not session termination"
    );
    assert!(app.ws.get(id).unwrap().live().unwrap().reader.is_some());
    assert!(app
        .active_session_entries()
        .iter()
        .any(|entry| entry.id == id));
    assert!(!app
        .history_session_entries()
        .iter()
        .any(|entry| entry.id == id));

    append(
        &path,
        &format!("{}{}", task_started("turn-3"), task_complete("turn-3")),
    );
    until(&mut app, |app| {
        app.ws
            .get(id)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 3)
    });
    assert_eq!(
        app.ws.get(id).unwrap().live().unwrap().state,
        Lifecycle::Following
    );
    drop(app);
    cleanup(&root);
}

#[test]
fn recording_replacement_and_truncation_disconnect_without_ending() {
    for mode in ["replace", "truncate"] {
        let root = temp_root(mode);
        let path = rollout_path(&root, "2026", "12", "17", "rollout-change.jsonl");
        std::fs::write(
            &path,
            codex_recording("thread-change", Some("session-change")),
        )
        .unwrap();
        let mut app = App::new();
        app.register_monitored("codex", path.clone());
        let id = app.current_session_id();
        until(&mut app, |app| {
            following(app, id)
                && app
                    .ws
                    .get(id)
                    .and_then(|record| record.snapshot())
                    .is_some_and(|snapshot| snapshot.turns.len() == 1)
        });
        let before = app.ws.get(id).unwrap().snapshot().unwrap().turns.len();
        if mode == "replace" {
            std::fs::rename(&path, path.with_extension("old")).unwrap();
            std::fs::write(&path, codex_recording("thread-other", None)).unwrap();
        } else {
            std::fs::write(&path, b"").unwrap();
        }
        let expected = if mode == "replace" {
            "recording replaced"
        } else {
            "recording truncated"
        };
        until(&mut app, |app| {
            app.ws.get(id).is_some_and(|record| {
                record.live().is_some_and(|live| {
                    live.state == Lifecycle::Disconnected
                        && live.reader.is_none()
                        && live
                            .status
                            .starts_with(&format!("Recording error · {expected}"))
                })
            })
        });
        let record = app.ws.get(id).unwrap();
        assert_eq!(record.lifecycle_status(), "disconnected");
        assert_eq!(
            record.snapshot().unwrap().turns.len(),
            before,
            "the snapshot is retained on disconnection"
        );
        assert!(app
            .history_session_entries()
            .iter()
            .any(|entry| entry.id == id));
        assert!(!app
            .active_session_entries()
            .iter()
            .any(|entry| entry.id == id));
        drop(app);
        cleanup(&root);
    }
}

#[test]
fn stop_following_retains_history_and_removal_suppresses_rediscovery() {
    let root = temp_root("stop");
    let mut app = App::new();
    app.watch_codex(root.to_path_buf());
    app.tick();
    let path = rollout_path(&root, "2026", "12", "17", "rollout-stop.jsonl");
    std::fs::write(&path, codex_recording("thread-stop", Some("session-stop"))).unwrap();
    until(&mut app, |app| {
        record_for_thread(app, "thread-stop").is_some_and(|id| following(app, id))
    });
    let id = record_for_thread(&app, "thread-stop").unwrap();
    let before = app.ws.get(id).unwrap().snapshot().unwrap().turns.len();

    // Explicit user stop through the existing session picker `u` action.
    let pane = app.win.layout.focus();
    app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
    app.open_session_menu();
    let index = app
        .active_session_entries()
        .iter()
        .position(|entry| entry.id == id)
        .expect("codex session is active");
    app.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::NONE), 24);
    assert_eq!(index, 0);
    {
        let record = app.ws.get(id).expect("record retained");
        let live = record.live().unwrap();
        assert_eq!(live.state, Lifecycle::Disconnected);
        assert!(live.reader.is_none());
        assert_eq!(live.status, "Stopped following");
        assert_eq!(record.snapshot().unwrap().turns.len(), before);
    }
    assert!(!app
        .active_session_entries()
        .iter()
        .any(|entry| entry.id == id));
    assert!(app
        .history_session_entries()
        .iter()
        .any(|entry| entry.id == id));

    // Monitoring suppression: later growth neither revives nor re-follows it.
    append(
        &path,
        &format!("{}{}", task_started("turn-2"), task_complete("turn-2")),
    );
    std::thread::sleep(Duration::from_millis(1100));
    for _ in 0..4 {
        app.tick();
        std::thread::sleep(Duration::from_millis(20));
    }
    let record = app.ws.get(id).unwrap();
    assert_eq!(record.live().unwrap().state, Lifecycle::Disconnected);
    assert_eq!(record.snapshot().unwrap().turns.len(), before);
    assert_eq!(live_record_ids(&app).len(), 1);

    // Explicit removal suppresses the canonical path from discovery.
    assert!(app.remove_session_record(id));
    assert!(app.ws.get(id).is_none());
    append(
        &path,
        &format!("{}{}", task_started("turn-3"), task_complete("turn-3")),
    );
    std::thread::sleep(Duration::from_millis(1100));
    for _ in 0..4 {
        app.tick();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        live_record_ids(&app).is_empty(),
        "explicitly removed recording is not revived"
    );
    // A distinct new rollout still registers.
    let other = rollout_path(&root, "2026", "12", "18", "rollout-other.jsonl");
    std::fs::write(
        &other,
        codex_recording("thread-other", Some("session-other")),
    )
    .unwrap();
    until(&mut app, |app| {
        record_for_thread(app, "thread-other").is_some_and(|id| following(app, id))
    });
    let other_id = record_for_thread(&app, "thread-other").unwrap();
    // Explicit removal while following also stops and suppresses the path.
    assert!(app.remove_session_record(other_id));
    assert!(app.ws.get(other_id).is_none());
    append(
        &other,
        &format!(
            "{}{}",
            task_started("turn-next"),
            task_complete("turn-next")
        ),
    );
    std::thread::sleep(Duration::from_millis(1100));
    for _ in 0..4 {
        app.tick();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        live_record_ids(&app).is_empty(),
        "removal while following suppresses rediscovery"
    );
    drop(app);
    cleanup(&root);
}

fn spawn_rooted_shell(app: &mut App) -> (ShellId, PathBuf) {
    let pane = app.win.layout.focus();
    let mut cmd = CommandBuilder::new(if cfg!(windows) { "cmd.exe" } else { "/bin/sh" });
    cmd.env_remove("GEV_AI_LOG_DIR");
    cmd.env("GEV_CONFIG_DIR", crate::pty::launch_root().unwrap());
    let root = crate::pty::pane_environment(&mut cmd).unwrap().unwrap();
    let mut tab = PtyTab::spawn_command(80, 24, Path::new("shell"), cmd).unwrap();
    tab.recording_root = Some(root.to_path_buf());
    let id = app.insert_shell(tab, pane);
    app.set_kind_in(pane, pane::Kind::Shell(id));
    app.win.layout.set_focus(pane);
    (id, root)
}

fn gev_recording(root: &Path, name: &str) -> PathBuf {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("events.jsonl");
    std::fs::write(
        &path,
        format!("{{\"kind\":\"session_start\",\"session_id\":\"{name}\"}}\n"),
    )
    .unwrap();
    path
}

fn gev_turn(session: &str, turn: u64) -> String {
    format!(
        "{{\"kind\":\"turn_start\",\"question\":\"q{turn}\",\"session_id\":\"{session}\",\"target\":{{\"breadcrumb\":\"\",\"kind\":\"document\",\"ranges\":[]}},\"ts\":\"2026-12-15T00:00:0{turn}.000Z\",\"turn_id\":{turn}}}\n"
    )
}

#[test]
fn concurrent_gev_and_codex_recordings_remain_independently_monitored() {
    let codex_root = temp_root("mixed-codex");
    let mut app = App::new();
    app.watch_codex(codex_root.to_path_buf());
    app.tick();
    let (shell, gev_root) = spawn_rooted_shell(&mut app);
    let gev_path = gev_recording(&gev_root, "gev-mixed");
    let codex_path = rollout_path(&codex_root, "2026", "12", "17", "rollout-mixed.jsonl");
    std::fs::write(&codex_path, meta("thread-mixed", Some("session-mixed"))).unwrap();
    until(&mut app, |app| {
        record_for_thread(app, "thread-mixed").is_some_and(|id| following(app, id))
            && app.ws.session_entries().iter().any(|entry| {
                app.ws
                    .get(entry.id)
                    .and_then(|record| record.snapshot())
                    .and_then(|snapshot| snapshot.session_id.as_deref())
                    == Some("gev-mixed")
                    && app.ws.get(entry.id).is_some_and(|record| {
                        record.live().is_some_and(|live| live.reader.is_some())
                    })
            })
    });
    let codex = record_for_thread(&app, "thread-mixed").unwrap();
    let gev = app
        .ws
        .session_entries()
        .into_iter()
        .map(|entry| entry.id)
        .find(|id| {
            app.ws
                .get(*id)
                .and_then(|record| record.snapshot())
                .and_then(|snapshot| snapshot.session_id.as_deref())
                == Some("gev-mixed")
        })
        .unwrap();
    assert_eq!(
        app.ws.get(codex).unwrap().live().unwrap().shell,
        None,
        "codex remains shell-independent"
    );
    assert_eq!(
        app.ws.get(gev).unwrap().live().unwrap().shell,
        Some(shell),
        "gev keeps its terminal association"
    );
    assert_eq!(app.ws.live_reader_count(), 2);

    append(&gev_path, &gev_turn("gev-mixed", 1));
    until(&mut app, |app| {
        app.ws
            .get(gev)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 1)
    });
    assert_eq!(
        app.ws.get(codex).unwrap().snapshot().unwrap().turns.len(),
        0,
        "gev append does not reach the codex snapshot"
    );

    append(
        &codex_path,
        &format!("{}{}", task_started("turn-c1"), task_complete("turn-c1")),
    );
    until(&mut app, |app| {
        app.ws
            .get(codex)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 1)
    });
    assert_eq!(app.ws.get(gev).unwrap().snapshot().unwrap().turns.len(), 1);

    app.terminate_terminal(shell);
    until(&mut app, |app| {
        app.ws.get(gev).is_some_and(|record| {
            record.live().is_some_and(|live| {
                matches!(live.state, Lifecycle::Draining | Lifecycle::Disconnected)
                    && live.reader.is_none()
            })
        })
    });
    assert_eq!(
        app.ws.get(codex).unwrap().live().unwrap().state,
        Lifecycle::Following
    );
    assert!(app.ws.get(codex).unwrap().live().unwrap().reader.is_some());
    append(
        &codex_path,
        &format!("{}{}", task_started("turn-c2"), task_complete("turn-c2")),
    );
    until(&mut app, |app| {
        app.ws
            .get(codex)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 2)
    });
    drop(app);
    cleanup(&codex_root);
    cleanup(&gev_root);
}

#[test]
#[ignore = "manual Codex discovery cost measurement"]
fn codex_discovery_cost() {
    let root = temp_root("cost");
    let mut files = Vec::new();
    for year in ["2025", "2026"] {
        for month in 1..=12 {
            for day in 1..=5 {
                let path = rollout_path(
                    &root,
                    year,
                    &format!("{month:02}"),
                    &format!("{day:02}"),
                    &format!("rollout-{year}-{month:02}-{day:02}.jsonl"),
                );
                std::fs::write(&path, "{\"type\":\"session_meta\",\"payload\":{}}\n").unwrap();
                files.push(path);
            }
        }
    }
    let mut watch = super::codex_watch::Watch::new(root.to_path_buf());
    let start = Instant::now();
    watch.scan(Instant::now());
    let baseline = start.elapsed();
    let mut now = Instant::now();
    let start = Instant::now();
    let runs = 200u32;
    for _ in 0..runs {
        now += super::codex_watch::SCAN_INTERVAL;
        let _ = watch.scan(now);
    }
    let steady = start.elapsed() / runs;
    eprintln!(
        "codex discovery: files={} baseline={:?} steady={:?} per scan",
        files.len(),
        baseline,
        steady
    );
    cleanup(&root);
}

fn write_title_index(sessions_root: &Path, entries: &[serde_json::Value]) {
    let index = sessions_root.parent().unwrap().join("session_index.jsonl");
    let body = entries
        .iter()
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    std::fs::write(index, body).unwrap();
}

fn buffer_rows(app: &mut App, width: u16, height: u16) -> Vec<String> {
    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
        .collect()
}

#[test]
fn codex_recorded_metadata_reaches_summary_presentation_and_index_title() {
    use crate::session::{RepositoryFileState, SessionRepository, SessionTitle};

    let base = temp_root("metadata");
    let root = base.join("sessions");
    std::fs::create_dir_all(&root).unwrap();
    let uuid = "66666666-1111-2222-3333-666666666666";
    let head = "abcdef1234567890abcdef1234567890abcdef12";
    write_title_index(&root, &[json!({"id": uuid, "thread_name": "Indexed talk"})]);

    let mut app = App::new();
    app.watch_codex(root.to_path_buf());
    app.tick();
    let path = rollout_path(
        &root,
        "2026",
        "12",
        "17",
        &format!("rollout-2026-12-17T00-00-00-{uuid}.jsonl"),
    );
    let mut text = meta_line(json!({
        "id": uuid,
        "session_id": "session-meta",
        "cli_version": "0.177.3",
        "cwd": "/work/alpha",
        "git": {"branch": "main", "commit_hash": head}
    }));
    text.push_str(&completed_turn(uuid, "turn-1", 1));
    std::fs::write(&path, text).unwrap();
    until(&mut app, |app| {
        record_for_thread(app, uuid).is_some_and(|id| following(app, id))
    });
    let id = record_for_thread(&app, uuid).unwrap();

    // Recorded metadata stays recorded: cwd and session-start Git only, with
    // no invented repository root, name, file status or recorded title.
    let record = app.ws.get(id).unwrap();
    assert_eq!(record.title(), SessionTitle::Unavailable);
    assert_eq!(record.native_id().as_deref(), Some(uuid));
    let snapshot = record.snapshot().unwrap();
    assert_eq!(
        snapshot.metadata.working_dir.as_deref(),
        Some("/work/alpha")
    );
    let repository = record.repository().repository().cloned().unwrap();
    assert_eq!(repository.branch.as_deref(), Some("main"));
    assert_eq!(repository.head.as_deref(), Some(head));
    assert_eq!(repository.root, None);
    assert_eq!(repository.name, None);
    assert_eq!(
        repository.file_status.state,
        RepositoryFileState::Unavailable
    );
    assert_eq!(
        snapshot.metadata.title,
        SessionTitle::Unavailable,
        "the index title never rewrites recorded metadata"
    );

    // Summary exposes recorded metadata and the index title separately.
    let summaries = app.ws.session_summaries();
    let summary = summaries.iter().find(|entry| entry.id == id).unwrap();
    assert_eq!(summary.harness, "codex");
    assert_eq!(summary.title, SessionTitle::Unavailable);
    assert_eq!(
        summary.index_title,
        SessionTitle::Established("Indexed talk".into()),
        "the Codex index provides the conversation title"
    );
    assert_eq!(summary.working_dir.as_deref(), Some("/work/alpha"));
    assert_eq!(summary.repository, SessionRepository::Present(repository));

    // Presentation: bottom bar shows the index title; recorded session-start
    // metadata stays on the snapshot instead of replacing live top-bar Git info.
    let rows = buffer_rows(&mut app, 160, 24);
    let bottom = &rows[23];
    assert!(bottom.contains("Indexed talk"), "{bottom}");
    assert!(!bottom.contains("Untitled"), "{bottom}");
    let top = &rows[0];
    assert!(!top.contains("main · abcdef1"), "{top}");
    assert!(!top.contains("at session start"), "{top}");

    // Discover reuses the same index title for the active retained session,
    // keeping the index source distinct from recorded metadata.
    let pane = app.win.layout.focus();
    let tab_id = app
        .win
        .tab_strip(pane)
        .and_then(TabStrip::active_tab)
        .map(Tab::id)
        .expect("an automatic Session tab exists");
    app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
    app.tab_menu_tab = Some(tab_id);
    assert!(app.open_discover_menu());
    app.select_discover_harness(super::Harness::Codex);
    let entries = app.discover_menu.as_ref().unwrap().entries();
    let entry = entries
        .iter()
        .find(|entry| entry.native_id == uuid)
        .expect("active session listed once");
    assert_eq!(
        entry.title,
        SessionTitle::Established("Indexed talk".into())
    );
    assert_eq!(
        entry.title_source,
        super::catalog::CatalogTitleSource::CodexIndex
    );
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.native_id == uuid)
            .count(),
        1,
        "retained record and disk recording deduplicate"
    );

    // The index is the latest title: a rename appears after the next catalog
    // refresh while the recorded metadata title remains unavailable.
    write_title_index(&root, &[json!({"id": uuid, "thread_name": "Renamed talk"})]);
    assert!(app.refresh_discover_menu());
    let entries = app.discover_menu.as_ref().unwrap().entries();
    let entry = entries
        .iter()
        .find(|entry| entry.native_id == uuid)
        .unwrap();
    assert_eq!(
        entry.title,
        SessionTitle::Established("Renamed talk".into())
    );
    let summaries = app.ws.session_summaries();
    let summary = summaries.iter().find(|entry| entry.id == id).unwrap();
    assert_eq!(
        summary.index_title,
        SessionTitle::Established("Renamed talk".into())
    );
    assert_eq!(summary.title, SessionTitle::Unavailable);
    assert_eq!(app.ws.get(id).unwrap().title(), SessionTitle::Unavailable);
    let rows = buffer_rows(&mut app, 160, 24);
    assert!(rows[23].contains("Renamed talk"), "{}", rows[23]);
    drop(app);
    cleanup(&base);
}

#[test]
fn monitoring_preferences_default_enabled_persist_and_apply_from_settings() {
    let mut app = App::new();
    assert!(app.monitor_gev);
    assert!(app.monitor_codex);
    assert!(app.gev_monitoring_enabled());
    assert!(app.codex_monitoring_enabled());
    let prefs = app.appearance_preferences();
    assert!(prefs.contains("monitor_gev=true\n"), "{prefs}");
    assert!(prefs.contains("monitor_codex=true\n"), "{prefs}");

    app.handle_key(KeyEvent::new(KeyCode::F(12), KeyModifiers::NONE), 24);
    assert!(app.settings_open);
    app.handle_key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE), 24);
    app.handle_key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE), 24);
    app.handle_key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE), 24);
    assert_eq!(app.settings_page, SettingsPage::Monitoring);
    let text = buffer_rows(&mut app, 100, 24).join("\n");
    assert!(text.contains("Settings / Monitoring"), "{text}");
    assert!(text.contains("1 gev monitoring"), "{text}");
    assert!(text.contains("2 Codex monitoring"), "{text}");
    assert!(text.contains("Enabled"), "{text}");

    app.handle_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE), 24);
    app.handle_key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE), 24);
    assert!(!app.monitor_gev);
    assert!(!app.monitor_codex);
    assert!(!app.gev_monitoring_enabled());
    assert!(!app.codex_monitoring_enabled());
    let prefs = app.appearance_preferences();
    assert!(prefs.contains("monitor_gev=false\n"), "{prefs}");
    assert!(prefs.contains("monitor_codex=false\n"), "{prefs}");
    let text = buffer_rows(&mut app, 100, 24).join("\n");
    assert!(!text.contains("Enabled"), "{text}");
    assert!(text.contains("Disabled"), "{text}");

    let mut restored = App::new();
    restored.restore_appearance(&prefs);
    assert!(!restored.monitor_gev);
    assert!(!restored.monitor_codex);
    assert_eq!(restored.appearance_preferences(), prefs);

    restored.settings_open = true;
    restored.settings_page = SettingsPage::Shortcuts;
    restored.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), 24);
    assert_eq!(restored.settings_page, SettingsPage::Display);
}

#[test]
fn codex_startup_monitoring_defaults_enabled_and_watch_flag_overrides_without_saving() {
    let root = temp_root("startup-pref");
    let history = rollout_path(&root, "2026", "12", "17", "rollout-history.jsonl");
    std::fs::write(
        &history,
        codex_recording("thread-history", Some("session-history")),
    )
    .unwrap();

    let mut default_app = App::new();
    default_app.configure_codex_startup(root.to_path_buf(), false);
    assert!(default_app.monitor_codex);
    assert!(default_app.codex_monitoring_enabled());
    assert!(default_app.ws.has_codex_watch());

    // Saved preference disabled: normal startup configures the catalog only.
    let mut disabled = App::new();
    disabled.restore_appearance("monitor_codex=false\n");
    disabled.configure_codex_startup(root.to_path_buf(), false);
    assert!(!disabled.monitor_codex);
    assert!(!disabled.codex_monitoring_enabled());
    assert!(!disabled.ws.has_codex_watch());
    assert_eq!(disabled.ws.codex_catalog_root(), Some(root.as_path()));
    let fresh = rollout_path(&root, "2026", "12", "18", "rollout-fresh.jsonl");
    std::fs::write(
        &fresh,
        codex_recording("thread-fresh", Some("session-fresh")),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    for _ in 0..5 {
        disabled.tick();
    }
    assert_eq!(
        live_record_ids(&disabled).len(),
        0,
        "disabled startup does not monitor"
    );

    // --watch-codex forces monitoring for this run without rewriting the preference.
    let mut app = App::new();
    app.restore_appearance("monitor_codex=false\n");
    app.configure_codex_startup(root.to_path_buf(), true);
    assert!(!app.monitor_codex, "saved preference is unchanged");
    assert!(app.codex_monitoring_enabled());
    assert!(app.ws.has_codex_watch());
    let prefs = app.appearance_preferences();
    assert!(prefs.contains("monitor_codex=false\n"), "{prefs}");
    app.tick();
    std::thread::sleep(Duration::from_millis(1100));
    app.tick();
    assert_eq!(
        live_record_ids(&app).len(),
        0,
        "startup baselines the existing archive"
    );
    let later = rollout_path(&root, "2026", "12", "19", "rollout-later.jsonl");
    std::fs::write(
        &later,
        codex_recording("thread-later", Some("session-later")),
    )
    .unwrap();
    until(&mut app, |app| {
        record_for_thread(app, "thread-later").is_some_and(|id| following(app, id))
    });
    assert!(record_for_thread(&app, "thread-later").is_some());
    assert!(record_for_thread(&app, "thread-history").is_none());
    assert!(record_for_thread(&app, "thread-fresh").is_none());
    drop(default_app);
    drop(disabled);
    drop(app);
    cleanup(&root);
}

#[test]
fn disabling_codex_monitoring_stops_new_discovery_and_keeps_existing_readers() {
    let root = temp_root("toggle");
    let mut app = App::new();
    app.watch_codex(root.to_path_buf());
    app.tick();
    let first_thread = "thread-first-toggle";
    let first = rollout_path(&root, "2026", "12", "17", "rollout-first.jsonl");
    std::fs::write(&first, codex_recording(first_thread, Some("session-first"))).unwrap();
    until(&mut app, |app| {
        record_for_thread(app, first_thread).is_some_and(|id| following(app, id))
    });
    let first_id = record_for_thread(&app, first_thread).unwrap();

    app.set_codex_monitoring(false);
    assert!(!app.monitor_codex);
    assert!(!app.codex_monitoring_enabled());
    assert!(!app.ws.has_codex_watch());
    assert_eq!(app.ws.codex_catalog_root(), Some(root.as_path()));

    // Existing reader keeps following appends with monitoring disabled.
    append(
        &first,
        &format!(
            "{}{}{}{}",
            task_started("turn-2"),
            user_message(5, "t2-user", "again"),
            assistant_message(6, "t2-assistant", "resumed"),
            task_complete("turn-2"),
        ),
    );
    until(&mut app, |app| {
        app.ws
            .get(first_id)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 2)
    });
    assert_eq!(
        app.ws.get(first_id).unwrap().live().unwrap().state,
        Lifecycle::Following
    );

    // A new recording created while disabled is not discovered.
    let second_thread = "thread-second-toggle";
    let second = rollout_path(&root, "2026", "12", "18", "rollout-second.jsonl");
    std::fs::write(
        &second,
        codex_recording(second_thread, Some("session-second")),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    for _ in 0..5 {
        app.tick();
    }
    assert!(record_for_thread(&app, second_thread).is_none());
    assert_eq!(app.ws.live_reader_count(), 1);

    // Re-enabling starts a fresh watcher that baselines current recordings.
    app.set_codex_monitoring(true);
    assert!(app.monitor_codex);
    assert!(app.codex_monitoring_enabled());
    assert!(app.ws.has_codex_watch());
    app.tick();
    std::thread::sleep(Duration::from_millis(1100));
    app.tick();
    assert!(
        record_for_thread(&app, second_thread).is_none(),
        "re-enable baselines the archive"
    );
    let third_thread = "thread-third-toggle";
    let third = rollout_path(&root, "2026", "12", "19", "rollout-third.jsonl");
    std::fs::write(&third, codex_recording(third_thread, Some("session-third"))).unwrap();
    until(&mut app, |app| {
        record_for_thread(app, third_thread).is_some_and(|id| following(app, id))
    });
    assert!(record_for_thread(&app, second_thread).is_none());
    assert!(
        app.ws.get(first_id).is_some(),
        "retained session is unaffected by the toggle"
    );
    drop(app);
    cleanup(&root);
}

#[test]
fn closing_final_external_session_tab_does_not_kill_harness_or_rebind_on_discovery() {
    let root = temp_root("close-final-external");
    let mut app = App::new();
    app.watch_codex(root.to_path_buf());
    app.tick();
    let path = rollout_path(&root, "2026", "12", "17", "rollout-close.jsonl");
    std::fs::write(
        &path,
        codex_recording("thread-close", Some("session-close")),
    )
    .unwrap();
    until(&mut app, |app| {
        record_for_thread(app, "thread-close").is_some_and(|id| following(app, id))
    });
    let id = record_for_thread(&app, "thread-close").unwrap();
    let pane = app.win.layout.focus();
    for kind in [
        pane::Kind::Detail,
        pane::Kind::Answer,
        pane::Kind::System,
        pane::Kind::Changes,
    ] {
        if let Some(tab) = app.tab_id_for_kind(pane, kind) {
            app.remove_tab(pane, tab);
        }
    }
    let view = app.pane_session_view(pane).unwrap();
    assert_eq!(app.view_session(view), id);
    app.win.layout.set_focus(pane);
    app.set_kind_in(pane, pane::Kind::Wall);
    assert!(app.can_close_focused_tab());
    app.close_focused_tab();
    assert_eq!(app.win.layout.pane_count(), 1);
    assert!(!app.quit && !app.confirm_quit);
    assert!(app.win.tab_strip(pane).unwrap().tabs().is_empty());
    assert_eq!(app.kind_in(pane), pane::Kind::Empty);
    assert!(!app.win.views.contains(view));
    // Q4-P7b-C2 superseded the old remove-on-close expectation: closing the
    // final Session view purges dependents but always retains the workspace
    // record (see fix-q4-p7b-c2-1223-1631.md and close_tests). The record is
    // therefore still present and not marked removed; what must not happen
    // is the harness being killed or a fresh tab/binding appearing.
    assert!(
        app.ws.get(id).is_some(),
        "closing the final view retains the session record"
    );
    assert!(!app.ws.is_removed_recording(&path));

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 24)).unwrap();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let text: String = (0..24)
        .map(|y| {
            (0..100)
                .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("No active sessions"), "{text}");

    // The external rollout keeps growing; closing the view does not terminate it
    // and automatic discovery must not immediately recreate the closed session.
    append(
        &path,
        &format!("{}{}", task_started("turn-2"), task_complete("turn-2")),
    );
    std::thread::sleep(Duration::from_millis(1100));
    for _ in 0..4 {
        app.tick();
        std::thread::sleep(Duration::from_millis(20));
    }
    // Discovery does not rebind: the retained record keeps its identity and
    // no new tab is created for it.
    assert_eq!(record_for_thread(&app, "thread-close"), Some(id));
    assert!(app.win.tab_strip(pane).unwrap().tabs().is_empty());
    assert_eq!(app.kind_in(pane), pane::Kind::Empty);
    assert!(std::fs::metadata(&path).unwrap().len() > 0);
    drop(app);
    cleanup(&root);
}
