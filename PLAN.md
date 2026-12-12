# Structural consolidation

- H1 — Workspace and shell ownership
  - H1.1 — Implemented. Built-in and saved layout replacements release the old panes’ shells, including when a preset reuses pane IDs. Shared shells stay available, and invalid restores preserve the workspace. Three live-PTY regression tests cover these paths on Windows.
  - H1.2 — Implemented. Monotonic `ShellId` keys in a `BTreeMap` preserve creation order and remove shell index repair from tab and pane closure.
  - H1.3 — Still warranted as a narrower follow-up. Centralize ownership cleanup now split across tab closure, pane closure and layout replacement.
- H2 — Benchmark correctness.
- H3 — Shared library and binary module consolidation.
- H4 — Viewport ownership and rendering side effects.
- H5 — Layout parsing and validation.
- H6 — Modal input routing and tab enumeration.
- H7 — Dead code, minor duplication and documentation cleanup.
