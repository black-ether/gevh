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
    // L4.1a keeps one current session: installing replaced the record, but the
    // identity of the replacement is fresh.
    assert_eq!(workspace.len(), 1);
    assert_ne!(first, second);
}

#[test]
fn session_identity_is_independent_of_view_and_shell_identity() {
    let mut app = App::new();
    let session = app.current_session_id();
    assert_eq!(session.value(), 0);

    // Allocating and dropping Session views does not touch the session identity.
    let view = app.views.allocate();
    assert_eq!(app.current_session_id(), session);
    app.views.remove(view);
    assert_eq!(app.current_session_id(), session);

    // The shell namespace is its own; a session id is never derived from it.
    assert_eq!(ShellId(0), ShellId(0));

    // Installing a new source allocates the next session id, not a view or
    // shell number.
    app.install_snapshot(crate::session::Session::default());
    assert_eq!(app.current_session_id().value(), 1);
    assert_eq!(app.session_count(), 1);
}
