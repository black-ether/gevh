# docs/map-responsibility-cleanup

- Agent: Coder S
- Started: 2026-12-15T19:34:54+08:00
- Completed: 2026-12-15T19:43:38+08:00

## Report

- Outcome: done locally, awaiting evaluation; push to `origin` is blocked by current network connectivity (`git ls-remote origin HEAD` timed out).
- What changed: `MAP.md` reduced from 152 lines / 57,694 bytes to 115 lines / 10,879 bytes; concise module comments added in `src/app/detail.rs`, `src/app/playback.rs`, `src/app/terminals.rs`, `src/app/persist.rs`, `src/app/managed.rs`, `src/selection.rs` and an inline rationale comment in `src/app/input_mouse.rs`; `AGENTS.md` MAP.md maintenance rule tightened.
- How: replaced the implementation/history-heavy map with an architecture diagram, ownership invariants, a one-line-per-module responsibility table, docs navigation and check commands. Reviewed removed material: most contracts were already documented in source comments; added only the missing module-level contracts listed above. Verified comment-stripped Rust token streams are identical across all 68 `.rs` files (277,636 tokens, 0 changed), then ran formatting, compilation and Clippy checks. Behavioral evidence is unchanged and reused from the recorded task archives.
- Left over: push to `origin` failed/blocked by network connectivity; task record's push item remains unticked. No executable logic, API, test assertion, dependency or behavior changed; the full test suite was not repeated for this documentation-only change as instructed. Information removed from `MAP.md` includes field/method inventories, function-level descriptions, test inventories and counts, binary-size measurements, milestone narratives and temporary compatibility details; local contracts remain in source comments, product behavior in `docs/`, and history/evidence in `tasks/archive/`.
- Binary size: not applicable (documentation and comments only).

## Requirements

- [x] Simplify `MAP.md` to architectural direction, ownership boundaries, module responsibilities, relationships, invariants and navigation paths; remove field/method inventories, function-level descriptions, test inventories/counts, binary-size measurements, historical narratives, temporary compatibility details, milestone reports and redundant behavior.
  - Where: `MAP.md`
  - Evidence: `wc -l -c MAP.md` before `152 57694`, after `115 10879`.
- [x] Review removed technical knowledge; add concise comments beside responsible code where non-obvious contracts, invariants or rationale are missing; do not mechanically transfer paragraphs, duplicate existing comments or narrate self-explanatory code.
  - Where: `src/app/detail.rs`, `src/app/playback.rs`, `src/app/terminals.rs`, `src/app/persist.rs`, `src/app/managed.rs`, `src/selection.rs` module docs; `src/app/input_mouse.rs` tab-hit identity comment.
  - Evidence: `git diff -- src` shows comment-only additions; reviewed existing module docs/comments before adding only missing contracts.
- [x] Documentation and source comments only; no executable logic, API, test assertion, dependency or behavior changes.
  - Where: changed files are `MAP.md`, `AGENTS.md`, `src/app/detail.rs`, `src/app/input_mouse.rs`, `src/app/managed.rs`, `src/app/persist.rs`, `src/app/playback.rs`, `src/app/terminals.rs`, `src/selection.rs`, and this task record.
  - Evidence: comment-stripped token comparison `files=68 tokens=277636 changed=0`; `git diff` contains only docs/comments.
- [x] Verify production and test code tokens unchanged excluding comments; run formatting and compilation checks; reuse existing behavioral verification evidence.
  - Where: token comparison over all tracked `*.rs` against `HEAD`; `cargo fmt -- --check`; `cargo check --all-targets --offline`; `cargo clippy --all-targets --offline -- -D warnings`.
  - Evidence: token script exit 0 (`changed=0`); fmt exit 0; check exit 0; clippy exit 0. Behavioral evidence reused from `tasks/archive/l4-1e-final/` per task scope.
- [x] Report MAP.md line and byte counts before/after, information removed/relocated/retained, source comments added/revised, documentation maintenance rules changed.
  - Where: Report above and final reply; `AGENTS.md` line 34.
  - Evidence: counts above; removed/retained summary in Report; `AGENTS.md` diff is the documentation maintenance rule change.
- [ ] Commit and push separately; stop at awaiting evaluation.
  - Where: local commit on `l4-1a-session-ownership`; push attempted separately.
  - Evidence: local commit created; push verification pending/failed due network (see Left over).

## Original prompt (verbatim)

# R2 — Documentation Responsibility Cleanup

## Objective

Reduce documentation density, duplication and maintenance overhead.

MAP.md has accumulated implementation details, behavioral descriptions, test inventories and historical changes. Restore its purpose as a concise architectural and repository navigation map.

## 1. Simplify MAP.md

Retain:

- Architectural direction.
- Major ownership boundaries.
- Module responsibilities.
- Relationships and dependency directions.
- Important architectural invariants.
- Primary repository navigation paths.

Remove or relocate:

- Detailed field and method inventories.
- Function-level implementation descriptions.
- Test inventories and verification counts.
- Binary size measurements.
- Historical implementation narratives.
- Temporary compatibility details.
- Milestone completion reports.
- Redundant explanations of behavior already documented elsewhere.

Prefer concise descriptions, tables and simple relationship diagrams.

A module entry should normally require only one or two sentences.

e.g
App  #Coordination
├── Workspace  #Resource ownership
│   ├── Sessions
│   └── Terminals
└── WindowState  #Presentation ownership
    ├── Layout
    └── Tabs

Location	                       Responsibility
src/app.rs	                Coordinates workspace, presentation and application event loop
src/app/workspace.rs	Owns session and terminal resources
src/app/window.rs	        Owns window-local presentation
src/app/tab_strip.rs	Tab identity, ordering and resource references
src/session_view.rs	Independent session inspection state
src/app/discovery.rs	Recording discovery and registration policy
src/app/sessions.rs	Session management
src/app/terminals.rs	Terminal management
src/app/detail.rs	        Detail and Answer inspection
src/app/playback.rs	Playback coordination

relationships with other modules:
...

Next component...

## 2. Preserve valuable technical knowledge

Review the information removed from MAP.md.

Where non-obvious implementation contracts, invariants or design rationale are missing from the source, add concise comments beside the responsible code.

Do not mechanically transfer every removed paragraph into comments.

Follow the repository's established comment conventions.

Do not duplicate existing comments or narrate self-explanatory code.

Historical implementation decisions and verification evidence should remain in task records.

Product behavior and usage belong in the appropriate product or user documentation.

## 3. Scope

Documentation and source comments only.

Do not change executable logic, APIs, test assertions, dependencies or application behavior.

Do not reorganize production modules or begin L4.2.

## 4. Verification and delivery

Verify that production and test code tokens are unchanged, excluding comments.

Report:

- MAP.md line and byte counts before and after.
- Information removed, relocated or retained.
- Source comments added or revised.
- Documentation maintenance rules changed.

Run formatting and compilation checks. Reuse existing behavioral verification evidence; do not repeat the entire test suite for documentation-only changes.

Commit and push separately.

Stop at awaiting evaluation.
