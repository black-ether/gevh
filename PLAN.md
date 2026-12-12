# Structural consolidation

- H1 — Workspace and shell ownership
  - H1.1 — Implemented. Built-in and saved layout replacements release the old panes’ shells, including when a preset reuses pane IDs. Shared shells stay available, and invalid restores preserve the workspace. Three live-PTY regression tests cover these paths on Windows.
  - H1.2 — Implemented. Monotonic `ShellId` keys in a `BTreeMap` preserve creation order and remove shell index repair from tab and pane closure.
  - H1.3 — Provisionally accepted. Built-in and saved layouts share a reset path, pane closure clears invalid input targets through the same cleanup, and tab closure detaches the closed tab before releasing an unselected shell. Ownership stays in `App` because these operations already coordinate tab and input state there.
- H3 — Accepted. Both binaries use the package library in `src/lib.rs`. Shared inline tests run once in the library, and entry-point responsibilities stay in the binaries.
- H4 — Accepted. Detail tabs follow shared Session selection or pin a live event by ID. Detail and Answer scroll independently per pane, and Session navigation uses the receiving pane’s tile geometry. Independent Session scroll positions are deferred.
- H5 — Layout parsing and validation.
- H6 — Modal input routing and tab enumeration.
- H7 — Dead code, minor duplication and documentation cleanup.
- H2 — Benchmark correctness, deferred until structural consolidation is complete. Preserve the synthetic rendering benchmark and visual fixtures in the meantime.

# Feature development

- Native pane-aware text selection — Implemented for Shell, Detail, Feedback, and Request. Mouse release and Ctrl+C with an active selection copy through OSC 52. The configurable global quit binding applies when no selection is active. Selection is limited to the visible viewport. Terminal-native Shift+drag remains available.

# Multi-harness sessions

- First implementation — Headless gev and Codex import, Execution and round Context implemented. [Contract, fixtures and Windows verification](docs/SESSION-IMPORT.md). Accepted for the documented offline fixtures only. Live observation remains open.
- Incremental ingestion — Implemented in `gevh::session`. Open snapshots, stable IDs, delayed correlation and parent evidence await independent evaluation. See the [append contract](docs/SESSION-IMPORT.md#append-api).
- Deferred — Filesystem monitoring, imported Detail bindings, Claude reader, profile and session discovery, interactive integration and runtime control.
