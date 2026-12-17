//! L4.3c.2: recorded repository metadata in enumeration and the repository bar.

use super::workspace::{Lifecycle, LiveBinding, SessionSummary, StaticSession};
use super::*;
use crate::bsp::Dir;
use crate::session::{
    Repository, RepositoryFileState, RepositoryFileStatus, Session as Snapshot, SessionRepository,
    SessionTitle,
};
use ratatui::{backend::TestBackend, Terminal};
use std::path::Path;
use std::time::Duration;

fn snapshot(id: &str) -> Snapshot {
    let mut snapshot =
        crate::session::import("gev", Path::new("tests/fixtures/gev/direct/events.jsonl")).unwrap();
    snapshot.session_id = Some(id.to_owned());
    snapshot
}

fn repository(
    name: &str,
    branch: Option<&str>,
    detached: bool,
    head: Option<&str>,
    state: RepositoryFileState,
) -> Repository {
    Repository {
        working_dir: Some(format!("/work/{name}")),
        root: Some(format!("/work/{name}")),
        name: Some(name.to_owned()),
        branch: branch.map(str::to_owned),
        detached,
        head: head.map(str::to_owned),
        file_status: RepositoryFileStatus {
            state,
            staged: matches!(
                state,
                RepositoryFileState::Staged | RepositoryFileState::StagedModified
            ),
            unstaged: matches!(
                state,
                RepositoryFileState::Modified | RepositoryFileState::StagedModified
            ),
            index: matches!(
                state,
                RepositoryFileState::Staged | RepositoryFileState::StagedModified
            )
            .then_some('M'),
            worktree: matches!(
                state,
                RepositoryFileState::Modified | RepositoryFileState::StagedModified
            )
            .then_some('M'),
        },
    }
}

fn snapshot_with(id: &str, title: SessionTitle, repository: SessionRepository) -> Snapshot {
    let mut snapshot = snapshot(id);
    snapshot.metadata.title = title;
    snapshot.metadata.repository = repository;
    snapshot
}

fn static_source(snapshot: Snapshot) -> SessionSource {
    SessionSource::Static(StaticSession { snapshot })
}

fn live_source(shell: u64, state: Lifecycle, snapshot: Snapshot) -> SessionSource {
    let mut binding = LiveBinding::waiting(ShellId(shell), "gev");
    binding.state = state;
    binding.installed = Some(snapshot);
    SessionSource::Live(binding)
}

fn lines(app: &mut App, width: u16, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect()
}

fn bottom_row(app: &mut App, width: u16, height: u16) -> String {
    lines(app, width, height).swap_remove(usize::from(height - 1))
}

fn repository_row(app: &mut App, width: u16, height: u16) -> String {
    lines(app, width, height).swap_remove(usize::from(height - 2))
}

fn frame_text(app: &mut App, width: u16, height: u16) -> String {
    lines(app, width, height).join("\n")
}

#[test]
fn enumeration_includes_repository_metadata_and_availability() {
    let mut ws = Workspace::new();
    let demo = ws.install(SessionSource::Demo(DemoSession::new(Mode::Live)));
    let head = "0123456789abcdef0123456789abcdef01234567";
    let active = ws.insert_synthetic(live_source(
        1,
        Lifecycle::Following,
        snapshot_with(
            "native-active-0001",
            SessionTitle::Established("Active talk".into()),
            SessionRepository::Present(repository(
                "alpha",
                Some("feature/repo"),
                false,
                Some(head),
                RepositoryFileState::Modified,
            )),
        ),
    ));
    let legacy = ws.insert_synthetic(static_source(snapshot_with(
        "legacy0000000001",
        SessionTitle::Unavailable,
        SessionRepository::Unavailable,
    )));
    let cleared = ws.insert_synthetic(static_source(snapshot_with(
        "cleared00000001",
        SessionTitle::Cleared,
        SessionRepository::Cleared,
    )));

    let entries = ws.session_summaries();
    assert!(entries.iter().any(|entry| entry.id == active));
    assert!(entries.iter().any(|entry| entry.id == legacy));
    assert!(entries.iter().any(|entry| entry.id == cleared));

    let summary = |id| {
        entries
            .iter()
            .find(|entry| entry.id == id)
            .unwrap_or_else(|| panic!("session {id} missing from enumeration"))
    };
    let demo_entry: &SessionSummary = summary(demo);
    assert_eq!(demo_entry.repository, SessionRepository::Unavailable);
    assert!(!demo_entry.repository.is_available());

    let active_entry = summary(active);
    assert_eq!(
        active_entry.title,
        SessionTitle::Established("Active talk".into())
    );
    assert_eq!(active_entry.lifecycle, "following");
    let recorded = active_entry
        .repository
        .repository()
        .expect("active repository metadata");
    assert!(active_entry.repository.is_available());
    assert_eq!(active_entry.working_dir.as_deref(), Some("/work/alpha"));
    assert_eq!(active_entry.index_title, SessionTitle::Unavailable);
    assert_eq!(recorded.working_dir.as_deref(), Some("/work/alpha"));
    assert_eq!(recorded.root.as_deref(), Some("/work/alpha"));
    assert_eq!(recorded.name.as_deref(), Some("alpha"));
    assert_eq!(recorded.branch.as_deref(), Some("feature/repo"));
    assert_eq!(recorded.head.as_deref(), Some(head));
    assert!(!recorded.detached);
    assert_eq!(recorded.file_status.state, RepositoryFileState::Modified);
    assert_eq!(recorded.file_status.worktree, Some('M'));
    assert_eq!(recorded.file_status.state, RepositoryFileState::Modified);
    assert_eq!(recorded.file_status.state.label(), "Modified");

    let legacy_entry = summary(legacy);
    assert_eq!(legacy_entry.repository, SessionRepository::Unavailable);
    assert!(!legacy_entry.repository.is_available());
    let cleared_entry = summary(cleared);
    assert_eq!(cleared_entry.repository, SessionRepository::Cleared);
    assert!(!cleared_entry.repository.is_available());
    assert_eq!(cleared_entry.repository.repository(), None);
}

#[test]
fn repository_bar_follows_inspected_session_view_not_latest_registration() {
    let head_a = "aaaa111122223333444455556666777788889999";
    let head_b = "bbbb111122223333444455556666777788889999";
    let head_c = "cccc111122223333444455556666777788889999";
    let mut app = App::from_session(snapshot_with(
        "aaaa111122223333",
        SessionTitle::Established("Alpha".into()),
        SessionRepository::Present(repository(
            "alpha",
            Some("main"),
            false,
            Some(head_a),
            RepositoryFileState::Clean,
        )),
    ));
    let alpha = app.current_session_id();
    let beta = app.ws.insert_synthetic(static_source(snapshot_with(
        "bbbb333344445555",
        SessionTitle::Established("Beta".into()),
        SessionRepository::Present(repository(
            "beta",
            Some("dev"),
            false,
            Some(head_b),
            RepositoryFileState::Modified,
        )),
    )));
    app.sync_session(beta);
    let gamma = app.ws.insert_synthetic(static_source(snapshot_with(
        "cccc555566667777",
        SessionTitle::Established("Gamma".into()),
        SessionRepository::Present(repository(
            "gamma",
            Some("release"),
            false,
            Some(head_c),
            RepositoryFileState::Staged,
        )),
    )));
    app.sync_session(gamma);

    let left = app.win.layout.focus();
    let right = app.win.layout.split(left, Dir::Horizontal, 0.5).unwrap();
    app.set_kind_in(right, pane::Kind::Wall);
    let right_view = app
        .pane_session_view(right)
        .expect("the new pane has a Session view");
    assert!(app.bind_session_view(right_view, beta));
    assert_eq!(app.ws.default_id(), alpha, "the default target stays alpha");

    app.win.layout.set_focus(left);
    let row = repository_row(&mut app, 140, 24);
    assert!(row.contains("alpha · main · aaaa111 · Clean"), "{row}");
    assert!(!row.contains("beta") && !row.contains("gamma"), "{row}");
    let bottom = bottom_row(&mut app, 140, 24);
    assert!(
        bottom.contains("…22223333") && bottom.contains("Alpha"),
        "{bottom}"
    );

    app.win.layout.set_focus(right);
    let row = repository_row(&mut app, 140, 24);
    assert!(row.contains("beta · dev · bbbb111 · Modified"), "{row}");
    assert!(!row.contains("alpha") && !row.contains("gamma"), "{row}");
}

#[test]
fn switching_session_tabs_in_one_pane_updates_repository_bar() {
    let mut app = App::from_session(snapshot_with(
        "aaaa111122223333",
        SessionTitle::Established("Alpha".into()),
        SessionRepository::Present(repository(
            "alpha",
            Some("main"),
            false,
            Some("aaaa111122223333444455556666777788889999"),
            RepositoryFileState::Clean,
        )),
    ));
    let alpha = app.current_session_id();
    let beta = app.ws.insert_synthetic(static_source(snapshot_with(
        "bbbb333344445555",
        SessionTitle::Established("Beta".into()),
        SessionRepository::Present(repository(
            "beta",
            Some("dev"),
            false,
            Some("bbbb111122223333444455556666777788889999"),
            RepositoryFileState::Modified,
        )),
    )));
    app.sync_session(beta);
    let pane = app.win.layout.focus();
    let views_before: Vec<SessionViewId> = app.win.views.ids().collect();
    app.add_session_tab(pane);
    let beta_view = app
        .win
        .views
        .ids()
        .find(|id| !views_before.contains(id))
        .expect("a second Session tab owns a new view");
    assert!(app.bind_session_view(beta_view, beta));
    let row = repository_row(&mut app, 140, 24);
    assert!(row.contains("beta · dev · bbbb111 · Modified"), "{row}");
    assert!(!row.contains("alpha"), "{row}");

    let first_tab = app
        .win
        .tab_strip(pane)
        .unwrap()
        .tabs()
        .iter()
        .find(|tab| matches!(tab.kind(), TabKind::Session(_)) && tab.session_slot() == 0)
        .map(|tab| tab.id())
        .expect("the pane keeps its first Session tab");
    assert!(app.activate_tab(pane, first_tab));
    let row = repository_row(&mut app, 140, 24);
    assert!(row.contains("alpha · main · aaaa111 · Clean"), "{row}");
    assert!(!row.contains("beta"), "{row}");
    assert_eq!(app.view_session(beta_view), beta);
    assert_eq!(app.view_session(app.view_id(pane, Some(0)).unwrap()), alpha);
}

#[test]
fn repository_bar_omitted_without_available_metadata_and_reclaimed_on_clear() {
    let mut app = App::new();
    let _ = frame_text(&mut app, 80, 24);
    assert!(!app.repo_bar_shown());
    let baseline_height = app.hits.pane_rects[0].1.height;

    for source in [SessionRepository::Unavailable, SessionRepository::Cleared] {
        let mut app = App::from_session(snapshot_with(
            "aaaa111122223333",
            SessionTitle::Established("Alpha".into()),
            source,
        ));
        let text = frame_text(&mut app, 80, 24);
        assert!(!app.repo_bar_shown(), "{text}");
        assert_eq!(app.hits.pane_rects[0].1.height, baseline_height);
    }

    let mut app = App::from_session(snapshot_with(
        "aaaa111122223333",
        SessionTitle::Established("Alpha".into()),
        SessionRepository::Present(repository(
            "alpha",
            Some("main"),
            false,
            Some("aaaa111122223333444455556666777788889999"),
            RepositoryFileState::Clean,
        )),
    ));
    let row = repository_row(&mut app, 80, 24);
    assert!(row.contains("alpha · main · aaaa111 · Clean"), "{row}");
    assert_eq!(app.hits.pane_rects[0].1.height, baseline_height - 1);

    let cleared = snapshot_with(
        "aaaa111122223333",
        SessionTitle::Established("Alpha".into()),
        SessionRepository::Cleared,
    );
    let id = app.ws.default_id();
    app.ws.get_mut(id).unwrap().install_snapshot(cleared);
    let text = frame_text(&mut app, 80, 24);
    assert!(!text.contains("alpha · main"), "{text}");
    assert_eq!(app.hits.pane_rects[0].1.height, baseline_height);
}

#[test]
fn repository_bar_setting_persists_and_reclaims_row() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    let snapshot = snapshot_with(
        "aaaa111122223333",
        SessionTitle::Established("Alpha".into()),
        SessionRepository::Present(repository(
            "alpha",
            Some("main"),
            false,
            Some("aaaa111122223333444455556666777788889999"),
            RepositoryFileState::Clean,
        )),
    );
    let mut app = App::from_session(snapshot.clone());
    let row = repository_row(&mut app, 100, 24);
    assert!(row.contains("alpha · main · aaaa111 · Clean"), "{row}");
    let shown_height = app.hits.pane_rects[0].1.height;
    assert!(app.show_repository_bar, "default is shown with metadata");

    let press = |app: &mut App, code| {
        app.handle_key(KeyEvent::new(code, KeyModifiers::NONE), 24);
    };
    press(&mut app, KeyCode::F(12));
    press(&mut app, KeyCode::Tab);
    assert!(app.settings_page == SettingsPage::Display);
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    assert!(terminal.backend().to_string().contains("5 Repository bar"));
    press(&mut app, KeyCode::Char('5'));
    assert!(!app.show_repository_bar);
    press(&mut app, KeyCode::Esc);

    let text = frame_text(&mut app, 100, 24);
    assert!(!text.contains("alpha · main"), "{text}");
    assert_eq!(app.hits.pane_rects[0].1.height, shown_height + 1);
    let bottom = bottom_row(&mut app, 100, 24);
    assert!(
        bottom.contains("Provider:") && bottom.starts_with(" text "),
        "{bottom}"
    );
    let prefs = app.appearance_preferences();
    assert!(prefs.contains("repository=false\n"), "{prefs}");

    let mut restored = App::from_session(snapshot);
    restored.restore_appearance(&prefs);
    assert!(!restored.show_repository_bar);
    let text = frame_text(&mut restored, 100, 24);
    assert!(!text.contains("alpha · main"), "{text}");
    assert_eq!(restored.hits.pane_rects[0].1.height, shown_height + 1);

    restored.settings_open = true;
    restored.settings_page = SettingsPage::Display;
    restored.handle_key(KeyEvent::new(KeyCode::Char('5'), KeyModifiers::NONE), 24);
    assert!(restored.show_repository_bar);
    let row = repository_row(&mut restored, 100, 24);
    assert!(row.contains("alpha · main · aaaa111 · Clean"), "{row}");
    assert_eq!(restored.hits.pane_rects[0].1.height, shown_height);
    assert!(restored
        .appearance_preferences()
        .contains("repository=true\n"));
}

#[test]
fn recorded_playback_and_seeking_update_repository_bar() {
    let repo = |name: &str,
                branch: Option<&str>,
                detached: bool,
                head: Option<&str>,
                state: &str| {
        serde_json::json!({
            "working_dir": format!("/work/{name}"),
            "root": format!("/work/{name}"),
            "name": name,
            "branch": branch,
            "detached": detached,
            "head": head,
            "file_status": {
                "state": state,
                "staged": state == "staged_modified",
                "unstaged": state == "modified" || state == "staged_modified",
                "index": if state == "staged_modified" { serde_json::json!("M") } else { serde_json::Value::Null },
                "worktree": if state == "modified" || state == "staged_modified" { serde_json::json!("M") } else { serde_json::Value::Null },
            },
        })
    };
    let rows = [
        serde_json::json!({"kind":"session_start","session_id":"repo-ui","ts":"2026-12-17T00:00:00.000Z","repository":repo("alpha", Some("main"), false, Some("aaaa111122223333444455556666777788889999"), "clean")}),
        serde_json::json!({"kind":"turn_start","session_id":"repo-ui","ts":"2026-12-17T00:00:01.000Z","turn_id":1}),
        serde_json::json!({"kind":"request_start","session_id":"repo-ui","ts":"2026-12-17T00:00:02.000Z","request_id":1,"turn_id":1,"payload":"payloads/missing.json"}),
        serde_json::json!({"kind":"repository_update","session_id":"repo-ui","ts":"2026-12-17T00:00:03.000Z","repository":repo("beta", Some("dev"), false, Some("bbbb111122223333444455556666777788889999"), "modified")}),
        serde_json::json!({"kind":"repository_update","session_id":"repo-ui","ts":"2026-12-17T00:00:04.000Z","repository":null}),
        serde_json::json!({"kind":"repository_update","session_id":"repo-ui","ts":"2026-12-17T00:00:05.000Z","repository":repo("gamma", None, true, Some("cccc111122223333444455556666777788889999"), "staged_modified")}),
        serde_json::json!({"kind":"session_end","session_id":"repo-ui","ts":"2026-12-17T00:00:06.000Z"}),
    ];
    let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
    let dir = std::env::temp_dir().join(format!(
        "gevh-repo-ui-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("events.jsonl");
    std::fs::write(&path, &text).unwrap();

    let mut app = App::load_recording("gev", &path).unwrap();
    let row = repository_row(&mut app, 140, 24);
    assert!(
        row.contains("gamma · detached · cccc111 · Staged+Modified"),
        "{row}"
    );
    let with_repo_height = app.hits.pane_rects[0].1.height;

    app.seek(Duration::ZERO);
    let row = repository_row(&mut app, 140, 24);
    assert!(row.contains("alpha · main · aaaa111 · Clean"), "{row}");
    let full = app
        .ws
        .default_session()
        .repository()
        .repository()
        .unwrap()
        .clone();
    assert_eq!(
        full.head.as_deref(),
        Some("aaaa111122223333444455556666777788889999"),
        "full commit id stays internal"
    );

    app.seek(Duration::from_millis(3500));
    let row = repository_row(&mut app, 140, 24);
    assert!(row.contains("beta · dev · bbbb111 · Modified"), "{row}");

    app.seek(Duration::from_millis(4000));
    let text = frame_text(&mut app, 140, 24);
    assert!(!text.contains("gamma ·"), "{text}");
    assert!(!text.contains("beta · dev"), "{text}");
    assert_eq!(
        app.ws.default_session().repository(),
        SessionRepository::Cleared
    );
    assert_eq!(app.hits.pane_rects[0].1.height, with_repo_height + 1);

    app.seek(Duration::from_millis(5500));
    let row = repository_row(&mut app, 140, 24);
    assert!(
        row.contains("gamma · detached · cccc111 · Staged+Modified"),
        "{row}"
    );
    assert_eq!(app.hits.pane_rects[0].1.height, with_repo_height);

    app.seek(Duration::from_millis(1500));
    let row = repository_row(&mut app, 140, 24);
    assert!(row.contains("alpha · main · aaaa111 · Clean"), "{row}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn detached_head_missing_commit_and_narrow_width_repository_bar() {
    let head = "1234567890abcdef1234567890abcdef12345678";
    let detached = repository(
        "repo-one",
        None,
        true,
        Some(head),
        RepositoryFileState::Modified,
    );
    let mut app = App::from_session(snapshot_with(
        "aaaa111122223333",
        SessionTitle::Established("Alpha".into()),
        SessionRepository::Present(detached),
    ));
    let row = repository_row(&mut app, 120, 24);
    assert!(
        row.contains("repo-one · detached · 1234567 · Modified"),
        "{row}"
    );
    assert_eq!(
        app.snapshot()
            .unwrap()
            .metadata
            .repository
            .repository()
            .unwrap()
            .head
            .as_deref(),
        Some(head)
    );

    let mut app = App::from_session(snapshot_with(
        "aaaa111122223333",
        SessionTitle::Established("Alpha".into()),
        SessionRepository::Present(repository(
            "unborn",
            Some("main"),
            false,
            None,
            RepositoryFileState::Unavailable,
        )),
    ));
    let row = repository_row(&mut app, 120, 24);
    assert!(
        row.contains("unborn · main · no commit · Status unavailable"),
        "{row}"
    );

    let long = repository(
        "a-very-long-repository-name",
        Some("feature/a-very-long-branch-name"),
        false,
        Some(head),
        RepositoryFileState::StagedModified,
    );
    let mut app = App::from_session(snapshot_with(
        "aaaa111122223333",
        SessionTitle::Established("Alpha".into()),
        SessionRepository::Present(long),
    ));
    for width in [120, 80, 60, 40] {
        let row = repository_row(&mut app, width, 24);
        assert_eq!(row.chars().count(), usize::from(width), "{width}: {row}");
        assert!(!row.contains(head), "{width}: {row}");
        if width == 40 {
            assert!(row.contains('…'), "{width}: {row}");
        }
    }
    let snapshot = app.snapshot().unwrap();
    let recorded = snapshot.metadata.repository.repository().unwrap();
    assert_eq!(
        recorded.name.as_deref(),
        Some("a-very-long-repository-name")
    );
    assert_eq!(
        recorded.root.as_deref(),
        Some("/work/a-very-long-repository-name")
    );
    assert_eq!(recorded.head.as_deref(), Some(head));
    assert_eq!(
        recorded.file_status.state,
        RepositoryFileState::StagedModified
    );
    assert_eq!(recorded.file_status.state.label(), "Staged+Modified");
}
