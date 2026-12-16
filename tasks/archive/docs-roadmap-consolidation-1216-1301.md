# docs — roadmap consolidation

- Agent: Coder S
- Started: 2026-12-16T13:01:24+08:00
- Completed: 2026-12-16T13:03:14+08:00

## Report

- Outcome: done.
- What changed: `PLAN.md` replaced by the maintainer-authored roadmap: 108 -> 82 lines, 24266 -> 3311 bytes. New archival file `tasks/archive/2026-12-16-d2b-archived-plan-history.md` (2184 bytes).
- How: used the supplied roadmap verbatim with two factual/verification edits (below); removed the old milestone narratives, obsolete statuses, "Trying the Session walls" usage section, broken `tasks/...` links and duplicated evidence; moved the unique removed notes to the archival file.
- Verification: milestone claims checked against `tasks/archive/`: H-series records (h1-1..h4), L3 (`2026-12-13-l3.md`), R2 (`docs-map-responsibility-cleanup-1215-1934.md`), L4.0 (`evl-l4-0e-acceptance-1215-0005.md`), R1 records, L4.1 (`evl-l4-1g-closeout-1215-2101.md`, ACCEPT WITH NON-BLOCKING OBSERVATIONS), L4.2a/b and L4.3a records (implemented, awaiting evaluation; maintainer provisionally accepted), L4.2 smoke testing per maintainer instruction. `#[ignore]` markers currently 11; no `.github` CI workflow exists; T1 and L3 manual acceptance remain unrecorded as passed. PLAN.md has no Markdown links to break.
- Left over: none blocking. "Benchmark correctness" remains an unresolved maintenance item with no archived task record (kept from the supplied roadmap). D0 task record stays untracked.

Factual corrections and preserved gaps:
- Updated the Current line to show D2b complete: "D0, D1, D2a and D2b complete; D3 remaining."
- Expanded the Deferred maintenance verification bullet to "Remaining verification gaps: Linux shell/PTY and integration-target failures, unrun opt-in tests, pending manual acceptance for T1 and L3, and no cross-platform CI." (preserves the audit gaps without adding milestones).
- Kept L4.1 described as accepted with non-blocking observations and L4.2 as maintainer smoke testing completed, rather than the obsolete "awaiting evaluation" statuses in the old PLAN and task records.

Archival file contents (unique notes not found in `tasks/archive/` or `docs/`): deferred multi-harness line (related-activity navigation, general recording discovery, Claude reader, profile and session discovery, runtime control); L3 future-harness note; Linux integration-target failure note and no-CI coverage note; superseded status notes for T1, L3, L4.2a/b, L4.3a and L4.1a-e.

## Requirements

- [x] PLAN.md replaced with the supplied maintainer-authored roadmap without expanding milestone descriptions.
- [x] Completed milestone statuses verified against archived task records; factual discrepancies corrected.
- [x] Verification gaps and unresolved maintenance items preserved/identified.
- [x] Unique removed material preserved in an archival file; duplicated narratives, obsolete statuses, usage instructions and milestone evidence removed.
- [x] No production code, AGENTS.md, MAP.md, README.md or other documentation changed; reported sizes/corrections; committed locally, not pushed.

## Original prompt (verbatim)

# D2b — Maintainer Roadmap Consolidation

Follow AGENTS.md.

You are explicitly authorized to read and modify PLAN.md for this task.

Replace the existing PLAN.md with the supplied maintainer-authored roadmap.

Verify completed milestone statuses against archived task records. Correct factual discrepancies and identify unresolved maintenance items, but do not redefine development priorities or introduce new milestones.

Preserve unique historical material not already recorded in the task archive. Remove duplicated implementation narratives, obsolete statuses, usage instructions and unnecessary milestone-level evidence from PLAN.md.

Keep PLAN.md concise and forward-looking.

Do not modify production code, AGENTS.md, MAP.md, README.md or other existing documentation.

Report the before/after size and any factual corrections. Commit locally. Do not push.

## Follow-up prompt (verbatim)

Proceed with D2b using the following maintainer-approved replacement for PLAN.md.

---

# gevh — Development Roadmap

## Current

- Documentation consolidation — D0, D1 and D2a complete; D2b and D3 remaining.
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
- Remaining Linux and opt-in verification gaps.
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

---

Use this roadmap without expanding its milestone descriptions.

The maintainer has provisionally accepted L4.2a, L4.2b and L4.3a through direct development discussions and physical smoke testing. Do not interpret missing archival acceptance entries as evidence that development must return to those milestones.

Preserve the verification gaps identified in your audit, but do not turn PLAN.md into another detailed task record.

Continue the original D2b assignment. Commit locally. Do not push.
