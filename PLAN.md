# gevh — Development Roadmap

## Current

- Documentation consolidation — D0, D1, D2a and D2b complete; D3 remaining.
- L4.3a — Automatic session tabs, active/history separation and empty-session filtering implemented.

## Next

### L4.3 — Session metadata

- L4.3b.1 — Authoritative session identity and title metadata in gev.
- L4.3b.2 — Consume and display session metadata in gevh; lightweight session enumeration.
- L4.3c.1 — Capture working directory, repository, branch and HEAD metadata at the source.
- L4.3c.2 — Display repository metadata and improve session status bars.

### L5 — Live Codex integration

- Discover and monitor running Codex sessions.
- Associate recordings with terminal instances where reliable evidence exists.
- Reuse existing session lifecycle, metadata, inspection and history mechanisms.
- Support concurrent monitoring across harnesses.

## Future

### Additional harnesses

- Claude Code and other harness adapters.
- Consistent discovery and metadata across supported harnesses.

### W1 — Persistent workspace server

- Separate workspace resource ownership from the interactive application.
- Keep terminals and session monitoring alive when the interface disconnects.
- Support workspace reconnection.

### W2 — Multiple windows

- Independent window layouts and inspection state.
- Shared workspace resources.
- Explicit terminal attachment and sharing.

### N1 — Native gev harness

- Integrate gev as a native agent runtime within gevh.
- Establish controlled access to workspace resources.
- Preserve compatibility with external agent harnesses.

### N2 — Terminal recording

- Record terminal output and command boundaries.
- Make terminal history independently inspectable.
- Preserve privacy and explicit access boundaries.

### N3 — Workspace-aware context

- Allow agents to discover sessions, terminals and recorded activities.
- Provide targeted resource inspection through progressive disclosure.
- Keep resource enumeration independent of full conversation histories.
- Explore context management informed by observable execution.

## Deferred maintenance

- Cross-platform PTY reliability and launch-directory collisions.
- Remaining verification gaps: Linux shell/PTY and integration-target failures, unrun opt-in tests, pending manual acceptance for T1 and L3, and no cross-platform CI.
- Encapsulation, legacy tab operations and test-only shared-shell cleanup.
- Benchmark correctness.
- Layout presets versus persistent workspace restoration.
- Related-activity navigation.

## Completed

- H-series — Initial terminal, session and inspection architecture.
- Session ingestion, semantic activities, Execution and Context walls, recorded playback.
- L3 — Ordinary gev terminal discovery implemented.
- L4.0 — Independent Session views.
- R1 — Application decomposition.
- L4.1 — Workspace and window ownership separation; accepted with non-blocking observations.
- R2 — Architecture map consolidation.
- L4.2 — Concurrent monitoring and independent session lifecycle; maintainer smoke testing completed.

Implementation history, acceptance decisions, outstanding verification and maintenance evidence remain in `tasks/archive/`.
