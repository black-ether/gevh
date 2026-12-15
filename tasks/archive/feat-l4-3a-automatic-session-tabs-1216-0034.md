# L4.3a — Automatic Session Tabs

- Agent: Coder S
- Started: 2026-12-16T00:33:54+08:00
- Completed: 2026-12-16T00:53:44+08:00

## Report

- Outcome: done — implemented, verified locally, committed and pushed to `origin/l4-2a-concurrent-monitoring`; awaiting evaluation.
- What changed: successful live session registration now ensures one Session tab for the new session. Existing demo/waiting placeholder views (including a waiting launch's preserved identity) are reused; otherwise one Session tab is appended to the focused Session-containing pane, else the last-interacted valid Session pane, else an existing Session-containing pane, else the focused pane. The automatic tab never steals focus or changes an active tab, and duplicate registration, polling, rendering and continued ingestion never add or recreate it; closing it removes only its view while monitoring continues. Session tabs now display a compact label derived from `SessionRecord::harness()` (first five characters) and the workspace `SessionId`, e.g. `gev1`, `gev2`, `codex3`, `claud4`; every view of one session shows the same label, and layout persistence still stores only `session`/`session-n` slots, never runtime session ids.
- How: `src/app/workspace.rs` `SessionRecord::tab_label`; `src/app/tabs.rs` `ensure_session_tab_for`, open-view reuse check, pane preference and slot allocation; `src/app/managed.rs` registration hook; `src/ui.rs` dynamic Session tab labels with width-aware collapse and active-extra overflow based on actual label widths; new `src/app/automatic_tabs_tests.rs` (11 regression tests). Updated two obsolete expectations in `src/app/monitoring_tests.rs` and `src/app/retention_tests.rs`: they previously found the manual second view by excluding the first view id, which now returns the automatic registration tab, so they assert the automatic tab for the second session and identify the manual view as the newly allocated one (same coverage, new owner). Docs updated in `README.md`, `docs/SESSION-IMPORT.md` and `MAP.md`.
- Left over: physical acceptance was not performed by the agent; six-step checklist is in `docs/SESSION-IMPORT.md#physical-acceptance-for-automatic-session-tabs`. The 11 existing ignored tests were not changed and were not run. Label prefix rule is the first five characters of the existing harness name (`claude` → `claud`); a removed session's unresolved tab renders `?<SessionId>` because no harness record remains. Bench dump text intentionally changes on the Session tab label (`Session` → `demo0`); diffs against `tasks/archive/l4-2b-final/` show only tab-label/width changes, and new hashes are recorded in `tasks/archive/l4-3a-final/dump-final.sha256`.
- Binary size: `bench.exe` 1,679,872 → 1,680,384 (+512); `gevh.exe` 2,806,784 → 2,815,488 (+8,704); `inspect.exe` 502,784 → 503,808 (+1,024). Measured with `cargo build --release` on Windows; baseline `tasks/archive/l4-2b-final/sizes.txt`.

## Requirements

- [x] Automatically create one Session tab for each newly registered live session, triggered only through successful registration.
  - Where: `src/app/managed.rs` (`App::register` Registered branch), `src/app/tabs.rs` (`ensure_session_tab_for`).
  - Evidence: `cargo test --lib app::automatic_tabs_tests` 11 passed; `first_registration_adopts_demo_view_without_adding_a_tab`, `closed_automatic_tab_is_not_recreated_by_updates_or_duplicate_registration`.
- [x] Reuse an existing demo or waiting-session view that already represents the session; otherwise create one Session tab explicitly bound to the new `SessionId`.
  - Where: `src/app/tabs.rs` (`session_has_open_view`), called after `adopt_placeholders` and `sync_session` in `App::register`.
  - Evidence: `first_registration_adopts_demo_view_without_adding_a_tab`, `waiting_session_registration_adds_no_duplicate_tab`.
- [x] Pane preference: focused Session pane, then last-interacted valid Session pane, then any Session-containing pane; if none exists, append to the focused pane without replacing its active tab. No copies in every pane.
  - Where: `src/app/tabs.rs` (`automatic_tab_pane`, `pane_has_session_tab`), slot = 0 when the pane has no Session tab else max slot + 1.
  - Evidence: `registration_does_not_steal_focus_or_change_active_tabs`, `automatic_tab_prefers_session_panes_and_falls_back_to_the_focused_pane`, `concurrent_registrations_create_distinct_tabs_without_copies_in_other_panes`.
- [x] Do not steal keyboard focus or change an existing active tab.
  - Where: `src/app/tabs.rs` never calls `set_focus`/`activate_tab`; `insert_tab_canonical` only activates an empty strip.
  - Evidence: `registration_does_not_steal_focus_or_change_active_tabs` asserts focus, `session_focus` and active tab kind/id per pane unchanged.
- [x] Waiting session registering under the same identity receives no duplicate tab.
  - Where: `App::register` rebinds/adopts existing views first; waiting identity preserved by `Workspace::register_live`.
  - Evidence: `waiting_session_registration_adds_no_duplicate_tab` (one view, one Session tab, same `SessionId`).
- [x] Compact Session tab labels: harness prefix + workspace `SessionId` (`gev1`, `gev2`, `codex3`, `claud4`); same label for every view of one session; no separate allocator or metadata store.
  - Where: `SessionRecord::tab_label` (`src/app/workspace.rs`), rendered in `src/ui.rs` (`session_tab_label`).
  - Evidence: `session_tab_labels_use_harness_prefix_and_session_id_for_every_view` (gev/codex/claude prefixes and two rendered views of one session), `manual_views_of_one_session_share_label_and_stay_independent`.
- [x] Lifecycle: completed tabs stay; closing closes only its view; continued ingestion and duplicate registration never recreate a closed tab; manual additional views, picker/rebinding, independent view state and Detail behavior preserved; layout persistence compatible with no runtime SessionIds.
  - Where: removal in `App::remove_tab`; ingestion via `sync_session` only; picker unchanged in `src/app/sessions.rs`; persistence unchanged.
  - Evidence: `closing_an_automatic_tab_keeps_monitoring`, `closed_automatic_tab_is_not_recreated_by_updates_or_duplicate_registration`, `manual_views_of_one_session_share_label_and_stay_independent`, `completed_sessions_keep_tabs_and_explicit_removal_leaves_views_unresolved`, `automatic_tabs_persist_as_existing_slots_without_runtime_session_ids`; full suite exit 0.
- [x] Focused regression tests for all nine requested scenarios.
  - Where: `src/app/automatic_tabs_tests.rs` (11 tests) plus updated expectations in `src/app/monitoring_tests.rs`, `src/app/retention_tests.rs`.
  - Evidence: targeted `cargo test --lib app::automatic_tabs_tests` 11 passed; full `cargo test --all-targets` exit 0 (lib 363 passed / 0 failed / 11 ignored, main 4, duration_terminal 1).
- [x] Run targeted checks and one final verification gate.
  - Where: `tasks/archive/l4-3a-final/` (`fmt.log`, `clippy.log`, `test.log`, `build.log`, `test-inventory.txt`, `sizes.txt`, `dump-final.sha256`, dump files).
  - Evidence: `cargo fmt -- --check` exit 0; `cargo clippy --all-targets -- -D warnings` exit 0; `cargo test --all-targets` exit 0; `cargo build --release` exit 0.
- [x] Provide a short physical acceptance checklist.
  - Where: `docs/SESSION-IMPORT.md#physical-acceptance-for-automatic-session-tabs` (6 steps).
  - Evidence: documented; agent did not perform manual interactive run.
- [x] Update MAP.md only if architectural relationships change; archive task record, commit and push, stop at awaiting evaluation.
  - Where: `MAP.md`, `README.md`, `docs/SESSION-IMPORT.md`, task record archived under `tasks/archive/`.
  - Evidence: feature commit `7b767abb8de464115d439d5e85fd56ded748f5ae` ("feat: create automatic session tabs for live sessions") pushed to `origin/l4-2a-concurrent-monitoring` (`b557767..7b767ab`); `git ls-remote origin refs/heads/l4-2a-concurrent-monitoring` confirmed `7b767abb8de464115d439d5e85fd56ded748f5ae`; stop at awaiting evaluation.

## Original prompt (verbatim)

# L4.3a — Automatic Session Tabs

Continue from the completed L4.2b revision (`d04b13c` and its documentation descendants) on `l4-2a-concurrent-monitoring`.

L4.2b is accepted based on reported verification and physical smoke testing.

Follow AGENTS.md.

## Objective

Automatically create an inspection tab for each newly registered live session.

Use the existing SessionRecord, SessionView, TabId and TabStrip architecture. Do not introduce another ownership layer.

## Requirements

### Automatic tab creation

- Reuse an existing demo or waiting-session view when it already represents the newly registered session.
- Otherwise create one Session tab explicitly bound to the new SessionId.
- Append it to an appropriate existing Session-containing pane.
- Prefer the focused Session pane, then the most recently interacted valid Session pane, then an existing Session-containing pane.
- If none exists, append a Session tab to the focused pane without replacing its active tab.
- Do not steal keyboard focus or change an existing active tab.
- Do not create automatic copies in every panel.

Trigger automatic tab creation through successful session registration, not repeated rendering or polling.

A waiting session becoming registered under the same identity must not receive a duplicate tab.

### Compact labels

Display Session tabs using a short harness prefix and workspace SessionId, for example:

- gev1
- gev2
- codex3
- claud4

The numeric suffix identifies the session, not the tab, pane, view or registration position.

Multiple views of the same session display the same short session label.

Keep full session titles, Git metadata and native harness identity presentation for L4.3b and L4.3c.

Do not introduce a separate label allocator or duplicate metadata storage.

### Lifecycle

- Completed sessions keep their tabs.
- Closing a Session tab closes only its view.
- Continued ingestion must not recreate a deliberately closed tab.
- Duplicate registration must not create another automatic tab.
- Explicitly creating additional views of the same session remains supported.
- Preserve the session picker and manual rebinding.
- Preserve independent view modes, selection, scroll, Follow and Detail behavior.

Maintain existing layout persistence compatibility. Do not persist runtime SessionIds.

## Verification

Add focused regression tests for:

- First-session placeholder adoption without duplicate tabs.
- Multiple concurrent registrations producing distinct tabs.
- Stable labels based on session identity.
- No focus theft during registration.
- Waiting-session registration without duplication.
- Closing an automatic tab while monitoring continues.
- No automatic recreation after subsequent recording updates.
- Independent manual views of the same session.
- Session completion and explicit removal.

Run targeted checks and one final verification gate.

Provide a short physical acceptance checklist.

Follow the task recording, commit and archival protocol.

Do not read or modify PLAN.md. Update MAP.md only if architectural relationships change.

Commit and push. Stop at awaiting evaluation.

Out of scope: full session titles, Git metadata, status bar redesign, automatic tab movement, live Codex integration, native gev AI tools and architectural restructuring.
