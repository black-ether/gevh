//! Ownership tests: what a session record is, what owns it, and what does not.
//!
//! These prove the L4.1a contract at unit level — a record per construction path,
//! identities that are independent of the presentation, and one current session
//! — without spawning a process unless a test is about the reader.

use super::*;

#[test]
fn every_construction_path_creates_one_valid_record() {
    // The synthetic demo is a record of its own.
    let demo = App::new();
    assert_eq!(demo.session_count(), 1);
    assert!(demo.snapshot().is_none());
    assert!(demo.demo().is_some());
    assert!(demo.playback().is_none());

    // A static import is one record owning the snapshot.
    let imported = App::from_session(crate::session::Session::default());
    assert_eq!(imported.session_count(), 1);
    assert!(imported.snapshot().is_some());
    assert!(imported.demo().is_none());
    assert!(imported.playback().is_none());

    // A recording owns its playback engine and installed snapshot.
    let recorded =
        App::load_recording("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
    assert_eq!(recorded.session_count(), 1);
    assert!(recorded.snapshot().is_some());
    assert!(recorded.demo().is_none());
    assert!(recorded.playback().is_some());
}

#[test]
fn session_ids_are_monotonic_and_never_reused() {
    let mut workspace = Workspace::new();
    let first = workspace.install(SessionSource::Demo(DemoSession::new(Mode::Live)));
    let second = workspace.install(SessionSource::Demo(DemoSession::new(Mode::Live)));
    assert_eq!(first.value(), 0);
    assert_eq!(second.value(), 1);
    // Session identities stay monotonic; a second demo retires the first
    // demo placeholder rather than reusing its identity.
    assert_eq!(workspace.len(), 1);
    assert_ne!(first, second);
}

#[test]
fn every_view_of_the_session_reads_one_projection() {
    use std::path::Path;
    let session = crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let mut app = App::from_session(session);
    app.add_session_tab(0);
    let views: Vec<_> = app.win.views.ids().collect();
    assert_eq!(views.len(), 2, "two Session tabs own two views");
    assert_eq!(app.session_count(), 1, "both views inspect the same record");

    let projection = (app.wall_ids().len(), app.context().count);
    for &id in &views {
        let view = app.win.views.get(id);
        let slots = if view.mode.is_context() {
            projection.1
        } else {
            projection.0
        };
        assert_eq!(view.slots, slots, "a view indexes the shared projection");
    }

    // Replacing the installed snapshot rebuilds one projection; every view
    // reindexes from it rather than keeping a projection of its own.
    let other =
        crate::session::import("gev", Path::new("tests/fixtures/gev/direct/events.jsonl")).unwrap();
    app.install_snapshot(other);
    app.sync_wall();
    let rebuilt = (app.wall_ids().len(), app.context().count);
    assert_ne!(
        projection, rebuilt,
        "the fixtures differ, so the recomputed projection does"
    );
    for &id in &views {
        let view = app.win.views.get(id);
        let slots = if view.mode.is_context() {
            rebuilt.1
        } else {
            rebuilt.0
        };
        assert_eq!(view.slots, slots);
        assert!(
            view.sel.is_none_or(|slot| slot < slots),
            "a rebuilt projection clamps every view's selection"
        );
    }
}

#[test]
fn closing_every_session_view_keeps_the_session_record() {
    use std::path::Path;
    let session = crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let mut app = App::from_session(session);
    assert_eq!(app.win.views.len(), 1);

    app.close_focused_tab();
    assert_eq!(
        app.win.views.len(),
        0,
        "the Session tab took its view with it"
    );
    assert_eq!(app.session_count(), 1, "the record outlives its views");
    assert!(
        app.snapshot().is_some_and(|s| !s.activities.is_empty()),
        "the installed snapshot is still owned and readable"
    );

    // Reopening a Session tab allocates a fresh view over the same record.
    app.set_kind(pane::Kind::Wall);
    assert_eq!(app.win.views.len(), 1);
    assert_eq!(app.session_count(), 1);
    assert_eq!(
        app.win.views.get(app.view().id()).slots,
        app.wall_ids().len()
    );
}

#[test]
fn workspace_owns_terminals_without_window_identities() {
    let mut workspace = Workspace::new();
    let first = workspace.allocate_shell_id();
    workspace.record_missing_shell(
        first,
        std::path::PathBuf::from("missing-one"),
        "unavailable".into(),
    );
    let second = workspace.allocate_shell_id();
    assert_eq!(first, ShellId(0));
    assert_eq!(second, ShellId(1));
    assert_eq!(
        workspace.missing_shell(first).unwrap().path,
        std::path::PathBuf::from("missing-one")
    );
    assert!(workspace.missing_shell(second).is_none());
    workspace.remove_terminal(first);
    assert!(workspace.missing_shell(first).is_none());
    assert_eq!(
        workspace.allocate_shell_id(),
        ShellId(2),
        "ShellId allocation is monotonic and never reused"
    );
}

#[test]
fn session_identity_is_independent_of_view_and_shell_identity() {
    let mut app = App::new();
    let session = app.current_session_id();
    assert_eq!(session.value(), 0);

    // Allocating and dropping Session views does not touch the session identity.
    let view = app.win.views.allocate(session);
    assert_eq!(app.current_session_id(), session);
    app.win.views.remove(view);
    assert_eq!(app.current_session_id(), session);

    // The shell namespace is its own; a session id is never derived from it and
    // allocating one leaves the session identity alone.
    let shell = app.insert_missing_shell(
        0,
        std::path::PathBuf::from("/missing-shell"),
        "no such executable".into(),
    );
    assert_eq!(shell, ShellId(0));
    assert_eq!(app.current_session_id(), session);

    // Installing a new source allocates the next session id, not a view or
    // shell number.
    app.install_snapshot(crate::session::Session::default());
    assert_eq!(app.current_session_id().value(), 1);
    assert_eq!(app.session_count(), 1);
}

/// Write a recording under a fresh launch root and return its directory.
fn recording(name: &str, body: &str) -> (crate::temp::TestDir, std::path::PathBuf) {
    let root = crate::pty::launch_root().unwrap();
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("events.jsonl");
    std::fs::write(&path, body).unwrap();
    (root, path)
}

#[test]
fn the_installed_live_snapshot_survives_reader_teardown() {
    use std::time::{Duration, Instant};
    let mut app = App::new();
    let (root, path) = recording(
        "live-ended",
        "{\"kind\":\"session_start\",\"session_id\":\"live\"}\n{\"kind\":\"session_end\"}\n",
    );
    app.register(ShellId(0), "gev", path);

    let deadline = Instant::now() + Duration::from_secs(8);
    while app.live().is_some_and(|live| live.reader.is_some()) {
        assert!(Instant::now() < deadline, "the reader never finished");
        std::thread::sleep(Duration::from_millis(16));
        app.tick();
    }

    let live = app.live().expect("the record keeps its live source");
    assert_eq!(live.state, super::workspace::Lifecycle::Ended);
    assert_eq!(live.status, "Session ended");
    assert!(live.reader.is_none(), "the reader has been dropped");
    assert_eq!(app.session_count(), 1);

    // The snapshot belongs to the record, not to the reader that produced it.
    let installed = app
        .installed_snapshot()
        .expect("the installed snapshot outlives its reader");
    assert_eq!(installed.session_id.as_deref(), Some("live"));
    assert_eq!(installed.records.len(), 2);
    assert!(std::ptr::eq(
        installed,
        app.snapshot().expect("the session is still readable")
    ));

    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn closing_every_view_keeps_a_live_session_monitored() {
    use std::time::Duration;
    let mut app = App::new();
    let (root, path) = recording(
        "live-open",
        "{\"kind\":\"session_start\",\"session_id\":\"live\"}\n",
    );
    app.register(ShellId(0), "gev", path);

    // The Session tab takes its view; the record and its reader stay.
    app.close_focused_tab();
    assert_eq!(app.win.views.len(), 0);
    assert_eq!(app.session_count(), 1);
    let live = app.live().expect("the session is still live");
    assert_eq!(live.state, super::workspace::Lifecycle::Following);
    assert!(live.reader.is_some(), "monitoring continues without a view");
    assert_eq!(
        app.next_wakeup(),
        Some(Duration::from_millis(50)),
        "the event loop still wakes for the reader"
    );

    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_record_is_the_only_owner_of_session_resources() {
    use std::path::Path;
    let mut app = App::load_recording("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    assert_eq!(app.session_count(), 1);
    let snapshot = app.snapshot().expect("a recording installs its snapshot");
    assert!(std::ptr::eq(
        snapshot,
        app.ws.default_session().installed_snapshot().unwrap()
    ));
    assert!(std::ptr::eq(
        app.playback().unwrap(),
        app.ws.default_session().playback().unwrap()
    ));

    // A second view reads the same record and projection; it owns neither.
    app.add_session_tab(0);
    assert_eq!(app.win.views.len(), 2);
    assert_eq!(app.session_count(), 1);
    assert!(std::ptr::eq(
        app.snapshot().unwrap(),
        app.ws.default_session().installed_snapshot().unwrap()
    ));
    for id in app.win.views.ids().collect::<Vec<_>>() {
        assert_eq!(
            app.win.views.get(id).slots,
            if app.win.views.get(id).mode.is_context() {
                app.context().count
            } else {
                app.wall_ids().len()
            }
        );
    }
}

#[test]
fn registering_a_second_recording_retains_the_first_session() {
    use std::time::{Duration, Instant};
    let mut app = App::new();
    let (root, first) = recording(
        "first-live",
        "{\"kind\":\"session_start\",\"session_id\":\"first\"}\n{\"kind\":\"session_end\"}\n",
    );
    app.register(ShellId(0), "gev", first);
    let first_id = app.current_session_id();
    let wait = |app: &mut App, id: SessionId| {
        let deadline = Instant::now() + Duration::from_secs(8);
        while app
            .ws
            .get(id)
            .and_then(|record| record.live())
            .is_some_and(|live| live.reader.is_some())
        {
            assert!(Instant::now() < deadline, "the reader never finished");
            std::thread::sleep(Duration::from_millis(16));
            app.tick();
        }
    };
    wait(&mut app, first_id);
    assert_eq!(app.session_count(), 1);

    let second = root.join("second-live/events.jsonl");
    std::fs::create_dir_all(second.parent().unwrap()).unwrap();
    std::fs::write(
        &second,
        "{\"kind\":\"session_start\",\"session_id\":\"second\"}\n",
    )
    .unwrap();
    app.register(ShellId(0), "gev", second);
    let second = app.ws.session_entries().last().unwrap().id;
    assert_eq!(app.session_count(), 2, "sequential sessions are retained");
    assert_ne!(
        second, first_id,
        "a new recording is a new session identity"
    );
    assert_eq!(
        app.current_session_id(),
        first_id,
        "a second registration keeps the established default"
    );
    let retained = app
        .ws
        .get(first_id)
        .expect("the first recording is retained");
    assert_eq!(
        retained
            .snapshot()
            .and_then(|snapshot| snapshot.session_id.as_deref()),
        Some("first"),
        "the retained record keeps its own snapshot"
    );
    wait(&mut app, second);
    let current = app.ws.get(second).unwrap();
    assert_eq!(
        current
            .snapshot()
            .and_then(|snapshot| snapshot.session_id.as_deref()),
        Some("second"),
        "the new record holds the newer recording"
    );

    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}
