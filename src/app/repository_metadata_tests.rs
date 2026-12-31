//! L4.3c.2: recorded repository metadata in enumeration and the repository bar.

use super::workspace::{Lifecycle, LiveBinding, SessionSummary, StaticSession};
use super::*;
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

fn header_row(app: &mut App, width: u16, height: u16) -> String {
    lines(app, width, height).swap_remove(0)
}

fn bottom_row(app: &mut App, width: u16, height: u16) -> String {
    let mut rows = lines(app, width, height);
    rows.pop().unwrap()
}

#[test]
fn bottom_bar_git_metadata_uses_current_checkout_not_recorded_branch() {
    let recorded_head = "aaaa111122223333444455556666777788889999";
    let actual_head = "bbbb111122223333444455556666777788889999";
    let mut app = App::from_session(snapshot_with(
        "aaaa111122223333",
        SessionTitle::Established("Alpha".into()),
        SessionRepository::Present(repository(
            "alpha",
            Some("main"),
            false,
            Some(recorded_head),
            RepositoryFileState::Clean,
        )),
    ));
    app.git_repository = Some(repository(
        "actual",
        Some("q3-terminal-recording"),
        false,
        Some(actual_head),
        RepositoryFileState::Modified,
    ));
    let bottom = bottom_row(&mut app, 160, 24);
    assert!(
        bottom.contains("q3-terminal-recording · bbbb111"),
        "{bottom}"
    );
    assert!(!bottom.contains("main · aaaa111"), "{bottom}");
    assert!(!bottom.contains("Modified"), "{bottom}");
    assert!(!bottom.contains("actual ·"), "{bottom}");
    let header = header_row(&mut app, 160, 24);
    assert!(!header.contains("q3-terminal-recording"), "{header}");
    let text = frame_text(&mut app, 160, 24);
    assert!(!text.contains("aaaa111"), "{text}");
}

#[test]
fn bottom_bar_git_metadata_is_omitted_when_unavailable_and_keeps_layout() {
    let mut app = App::new();
    app.git_repository = None;
    let _ = frame_text(&mut app, 100, 24);
    let before = app.hits.pane_rects[0].1.height;
    let header = header_row(&mut app, 100, 24);
    assert!(header.contains("CPU"), "{header}");
    let bottom = bottom_row(&mut app, 100, 24);
    assert!(!bottom.contains("q3-terminal-recording"), "{bottom}");
    assert!(!bottom.contains("no commit"), "{bottom}");
    assert!(!bottom.contains("Provider"), "{bottom}");
    assert_eq!(app.hits.pane_rects[0].1.height, before);

    let mut with_git = App::new();
    with_git.git_repository = Some(repository(
        "alpha",
        Some("main"),
        false,
        Some("aaaa111122223333444455556666777788889999"),
        RepositoryFileState::Clean,
    ));
    let _ = frame_text(&mut with_git, 100, 24);
    assert_eq!(with_git.hits.pane_rects[0].1.height, before);
    let header_without_git = header_row(&mut app, 60, 24);
    let header_with_git = header_row(&mut with_git, 60, 24);
    assert_eq!(header_with_git, header_without_git);
}

#[test]
fn bottom_bar_git_metadata_preserves_detached_unborn_and_narrow_widths() {
    let head = "1234567890abcdef1234567890abcdef12345678";
    let mut app = App::new();
    app.git_repository = Some(repository(
        "repo-one",
        None,
        true,
        Some(head),
        RepositoryFileState::Modified,
    ));
    let bottom = bottom_row(&mut app, 140, 24);
    assert!(bottom.contains("detached · 1234567"), "{bottom}");
    assert!(!bottom.contains("repo-one"), "{bottom}");

    app.git_repository = Some(repository(
        "unborn",
        Some("main"),
        false,
        None,
        RepositoryFileState::Unavailable,
    ));
    let bottom = bottom_row(&mut app, 140, 24);
    assert!(bottom.contains("main · no commit"), "{bottom}");

    app.git_repository = Some(repository(
        "a-very-long-repository-name",
        Some("feature/a-very-long-branch-name"),
        false,
        Some(head),
        RepositoryFileState::StagedModified,
    ));
    for width in [140, 100, 80, 60, 40] {
        let bottom = bottom_row(&mut app, width, 24);
        assert!(
            bottom.chars().count() <= usize::from(width),
            "{width}: {bottom}"
        );
        assert!(!bottom.contains(head), "{width}: {bottom}");
    }
}

#[test]
fn recorded_playback_metadata_remains_internal_when_bottom_bar_is_live() {
    let repo = |name: &str, branch: Option<&str>, detached: bool, head: Option<&str>| {
        serde_json::json!({
            "working_dir": format!("/work/{name}"),
            "root": format!("/work/{name}"),
            "name": name,
            "branch": branch,
            "detached": detached,
            "head": head,
            "file_status": {"state": "clean"},
        })
    };
    let rows = [
        serde_json::json!({"kind":"session_start","session_id":"repo-ui","ts":"2026-12-17T00:00:00.000Z","repository":repo("alpha", Some("main"), false, Some("aaaa111122223333444455556666777788889999"))}),
        serde_json::json!({"kind":"turn_start","session_id":"repo-ui","ts":"2026-12-17T00:00:01.000Z","turn_id":1}),
        serde_json::json!({"kind":"request_start","session_id":"repo-ui","ts":"2026-12-17T00:00:02.000Z","request_id":1,"turn_id":1,"payload":"payloads/missing.json"}),
        serde_json::json!({"kind":"repository_update","session_id":"repo-ui","ts":"2026-12-17T00:00:03.000Z","repository":repo("beta", Some("dev"), false, Some("bbbb111122223333444455556666777788889999"))}),
        serde_json::json!({"kind":"repository_update","session_id":"repo-ui","ts":"2026-12-17T00:00:04.000Z","repository":null}),
        serde_json::json!({"kind":"repository_update","session_id":"repo-ui","ts":"2026-12-17T00:00:05.000Z","repository":repo("gamma", None, true, Some("cccc111122223333444455556666777788889999"))}),
        serde_json::json!({"kind":"session_end","session_id":"repo-ui","ts":"2026-12-17T00:00:06.000Z"}),
    ];
    let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
    let dir = crate::temp::TestDir::new("repo-ui");
    let path = dir.join("events.jsonl");
    std::fs::write(&path, &text).unwrap();

    let mut app = App::load_recording("gev", &path).unwrap();
    app.git_repository = Some(repository(
        "actual",
        Some("live-branch"),
        false,
        Some("dddd111122223333444455556666777788889999"),
        RepositoryFileState::Clean,
    ));
    let bottom = bottom_row(&mut app, 140, 24);
    assert!(bottom.contains("live-branch · dddd111"), "{bottom}");
    app.seek(Duration::ZERO);
    assert_eq!(
        app.ws
            .default_session()
            .repository()
            .repository()
            .unwrap()
            .branch
            .as_deref(),
        Some("main")
    );
    let bottom = bottom_row(&mut app, 140, 24);
    assert!(bottom.contains("live-branch · dddd111"), "{bottom}");
    assert!(!bottom.contains("alpha"), "{bottom}");

    app.seek(Duration::from_millis(3500));
    let recorded = app
        .ws
        .default_session()
        .repository()
        .repository()
        .unwrap()
        .clone();
    assert_eq!(recorded.name.as_deref(), Some("beta"));
    assert_eq!(recorded.branch.as_deref(), Some("dev"));
    app.seek(Duration::from_millis(4000));
    assert_eq!(
        app.ws.default_session().repository(),
        SessionRepository::Cleared
    );
    let bottom = bottom_row(&mut app, 140, 24);
    assert!(bottom.contains("live-branch · dddd111"), "{bottom}");
    app.seek(Duration::from_millis(5500));
    let recorded = app
        .ws
        .default_session()
        .repository()
        .repository()
        .unwrap()
        .clone();
    assert_eq!(recorded.branch, None);
    assert!(recorded.detached);
    assert_eq!(
        recorded.head.as_deref(),
        Some("cccc111122223333444455556666777788889999")
    );
    let _ = std::fs::remove_dir_all(dir);
}
