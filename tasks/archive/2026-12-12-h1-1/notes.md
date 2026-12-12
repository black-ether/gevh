- 2026-12-12 [G1]: The initial worktree contained user edits in src/app.rs, src/data.rs, AGENTS.md and .gitignore, plus deletions under docs/. Keep these outside both commits. The repository has no configured remote.
- 2026-12-12 [G2]: Split shells are pane-owned even when hidden behind another tab. Shared shells have no pane owner and remain discoverable through tab enumeration. Closing a shell tab removes its PTY unless another pane still selects it, then remaps subsequent indices when removal occurs. Layout replacement discarded all old selections and close markers without reconciling the PTY list. The fix drops pane-owned PTYs after validation, using the existing child kill and wait path.

- 2026-12-12: User marked this task done and requested archival.
