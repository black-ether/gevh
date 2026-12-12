- 2026-12-12 [G1]: The worktree starts with unrelated edits in app.rs, data.rs, AGENTS.md, .gitignore and docs. Stage feature hunks only. H4 is archived; the feature request names the next task explicitly.
- 2026-12-12 [G1]: The buffer preserves visible wrapping, scroll and glyph composition across all four views. Re-extracting from source would duplicate paragraph layout and PTY clipping. Windows native clipboard APIs and macOS pbcopy would address local desktops only, and Linux would require a display-specific helper such as wl-copy or xclip. OSC 52 can reach the host clipboard, including through remote sessions when forwarding is enabled, with one terminal integration and no platform subprocesses.
- 2026-12-12 [G1]: A live-shell regression showed Ctrl+C was intercepted by the default global quit binding. Give the active live PTY the literal interrupt chord and keep quit behavior for other views and rebound quit keys.

- 2026-12-12: User marked this task done and requested archival.
