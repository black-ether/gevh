# Structural consolidation

- H1 — Workspace and shell ownership
  - H1.1 — Implemented. Built-in and saved layout replacements release the old panes’ shells, including when a preset reuses pane IDs. Shared shells stay available, and invalid restores preserve the workspace. Three live-PTY regression tests cover these paths on Windows.
  - H1.2 — Evaluate stable identities for positional shell references.
  - H1.3 — Centralize pane and tab ownership mutations and cleanup.
- H2 — Benchmark correctness.
- H3 — Shared library and binary module consolidation.
- H4 — Viewport ownership and rendering side effects.
- H5 — Layout parsing and validation.
- H6 — Modal input routing and tab enumeration.
- H7 — Dead code, minor duplication and documentation cleanup.
