# feat: edit button in diff view + editor setting

Agent: Hana
Started: 2026-12-19 21:15 +08:00
Completed: 2026-12-19 21:20 +08:00

## Original prompt

> add an edit button in the diff view and let user config which editor to open by a file path in the setting menu. could to set to default which opens whatever default app is configered to open that file on the system or custom where you can set the path of the editor, commit locally

## Requirements

- [x] Edit button in the diff popup header; click (or `e`) opens the diffed file
- [x] Settings menu gains an Editor page: mode Default (system default app for the file) or Custom (user-set editor path)
- [x] Custom editor path editable as text in the settings menu
- [x] Mode + path persist across runs (appearance preferences)
- [x] Deleted/missing file and spawn failures report feedback, no panic
- [x] Tests + live terminal check; commit locally only (no push)

## Decisions without guidance

- New Settings page "Editor" (Tab cycle) rather than crowding Display.
- Saving a non-empty custom path switches mode to Custom automatically.
- Custom path is the program path only (spaces allowed); the file is passed as one argument. No extra-args syntax.
- Default opener: Windows `cmd /C start "" <file>`, macOS `open`, Linux `xdg-open`.

## Report

Outcome: diff popup header gained a `✎ edit` button (click or `e`); new
Settings / Editor page (F12, Tab to last page) with `1` toggling
Default (system app) / Custom and `2` editing the custom editor path as
text (Enter saves and switches to Custom, Esc cancels).

What changed: `EditorMode` + fields on App; pure `editor_command()` in
src/app/changes.rs (Windows `cmd /C start ""`, macOS `open`, Linux
`xdg-open`; custom = program path verbatim, file as one argument);
detached spawn with null stdio; deleted file / empty custom path /
spawn failure surface as feedback, popup stays open. Persisted as
`editor_mode=` / `editor_path=` in appearance preferences. Three
existing settings-navigation tests updated for the extra page.

Verification: 3 new tests (command spelling per platform, settings
edit/cancel/persist round-trip, button click spawns fake editor with
the file path + deleted-file feedback) pass. Full suite 525 pass /
28 fail / 13 ignored after fixing the 3 navigation tests — the 28 are
the pre-existing shell/PTY environment failures, same set as before.
Clippy: only the 2 pre-existing needless_bool warnings. Live tmux:
edit button rendered, Editor page set `/bin/true`, `e` in diff reported
"Opened docs/guide.md in /bin/true". Release binary 4,878,832 bytes
(was 4,861,888; +16,944).

Left over: Windows default-opener and custom .exe spawn unverified
(Jo-side); custom path takes no extra arguments (e.g. `code -g` would
need args support); paste into the path field untested. Committed
locally only, not pushed.
