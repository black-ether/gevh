# docs — README and session-import cleanup

- Agent: Coder S
- Started: 2026-12-16T12:35:36+08:00
- Completed: 2026-12-16T12:45:26+08:00

## Report

- Outcome: done.
- What changed: `README.md` 580 -> 119 lines, 41827 -> 11560 bytes; `docs/SESSION-IMPORT.md` 159 -> 111 lines, 30923 -> 18011 bytes. Removed material preserved in `tasks/archive/2026-12-16-d2a-archived-documentation-history.md`.
- How: `README.md` now opens with the maintainer-authored introduction and Direction verbatim, separates implemented capabilities from planned ones, then covers build/run commands, live sessions, recorded playback, interface, keys, settings and doc links. `docs/SESSION-IMPORT.md` was consolidated to usage, discovery/history, managed launches and recording lifecycle, recorded files, interactive inspection, contract, append API, built-in readers and Codex correlation.
- Verification: all Markdown links in both files resolve and referenced anchors exist; inbound anchors used by other docs (`#contract`, `../README.md`) still exist. Claims checked against source: CLI flags (`src/main.rs`), default shortcuts (`src/shortcuts.rs`), settings pages and keys (`src/ui.rs`, `src/app/input_key.rs`, `src/shortcuts.rs`), preference filenames (`src/main.rs`), startup workspace (`src/app/panes.rs:31`), tab menu rows and Shift-click `+` (`src/app/input_mouse.rs`, `src/ui.rs`), `Option<SessionId>` and history filter (`src/app/workspace.rs:1000-1025`), menu `s`/`h` (`src/app/input_key.rs`), tab labels and automatic tabs (`src/app/tabs.rs`, `src/ui.rs`), Detail `Enter` metadata toggle, mode buttons and `--no-osc8`, discovery/adapter behavior (`src/session/gev.rs:155`, `src/app/managed.rs`).
- Left over: none blocking. `SESSION_WALL_DEBUG_MOUSE` and managed-acceptance text were documented behavior with no remaining source support and are archived with that note; the old "Windows sample results" table was dropped because the same counts are recorded in `tasks/archive/2026-12-13-session-foundation/evaluation.md`; discovery timing and reader-scaling numbers are already in archived task records. No screenshots existed in README before this change. No code tests required or run.

Major corrections:
- README: removed prototype-diary sections (BSP/`herdr` comparisons, historical layouts, measurements/CPU history, design post-mortems, emoji terminal notes), implementation inventories and duplicated session-policy text; corrected "Only one recording can be live", the `s`-only picker entry (now `s` sessions / `h` history), the dead `SESSION_WALL_DEBUG_MOUSE`, single-file architecture description, and added current CLI, playback, settings and OSC 8 details.
- SESSION-IMPORT: removed repeated picker/automatic-tab/lifecycle paragraphs, internal stage/function names and retry/cooldown details, the three milestone physical-acceptance checklists and discovery/reader measurement notes; kept usage steps, recording format and sidecar contracts, completion/disconnect rules, append API, contract and reader limitations. Managed `--gev` manual checks were condensed into the attachment check paragraph.

Archival file contents: README prototype notes (architecture notes, layout sketch, herdr BSP notes, shell-tab narrative and costs, block shape/centring/rapid-blink notes, emoji mode notes, OSC 8 link note, measurements and idle CPU tables, "What looked good"/"What did not"/"What would change the design note", emoji width notes, "Not done", text selection, shell interrupt guidance, manual Windows check, demo Q&A detail), plus SESSION-IMPORT's three physical-acceptance checklists, Windows verification measurements, and the pre-condensation managed acceptance list.

## Requirements

- [x] README rewritten as a concise current-product introduction using the maintainer-authored introduction and direction, with implemented vs planned distinguished.
- [x] Outdated claims corrected, historical narratives/benchmarks/duplicates removed, screenshots (none existed) and installation instructions preserved.
- [x] SESSION-IMPORT consolidated; duplicated explanations, single-session restrictions, implementation policies and milestone acceptance checklists removed; usage, formats, limitations and external contracts retained.
- [x] Unique removed material preserved in one archival file; no other docs, code, AGENTS/MAP/PLAN or archived task records changed.
- [x] Links and product claims verified against current source; sizes and corrections reported; local commit only, no push.

## Original prompt (verbatim)

# D2a — Product Documentation Cleanup

Follow the revised AGENTS.md and refer to the D0 documentation audit.

Only README.md and docs/SESSION-IMPORT.md are authorized for modification, besides the task record.

## README.md

Rewrite it as a concise introduction to the current gevh product rather than a prototype development diary.

Cover:

- What gevh is and its principal capabilities.
- Build and quick-start instructions.
- Terminal panes, Execution, Context, Detail, live sessions and recorded playback.
- Essential controls and settings.
- Links to relevant documentation.

Correct outdated claims against current source.

Remove historical development narratives, old design comparisons, obsolete limitations, implementation inventories, benchmark history and duplicated session documentation.

Preserve useful screenshots and existing installation instructions.

## docs/SESSION-IMPORT.md

Consolidate the document around current session discovery, inspection, history, recording import and playback.

Remove duplicated explanations, outdated single-session restrictions, implementation-level policies and milestone-specific acceptance checklists.

Retain necessary usage instructions, supported recording formats, compatibility limitations and essential external recording contracts.

Do not repeat the same detailed explanation in README.md.

## Constraints

Preserve unique historical material removed from either document in a single archival file if it is not already recorded elsewhere.

Do not modify production code, AGENTS.md, MAP.md, PLAN.md or unrelated documentation.

Do not rewrite archived task records.

Verify commands, shortcuts, product claims and links against current source.

Report before/after sizes, major corrections and any material moved into archival storage.

No code test suite required.

Commit locally. Do not push.

## Follow-up prompt (verbatim)

Use the following maintainer-authored product introduction and direction for README.md rather than deriving the product's identity from the current implementation.

---

# gevh

**A terminal workspace for humans and AI agents.**

gevh brings terminals, AI sessions and execution history into a single interactive workspace. Instead of reducing agent activity to a scrolling conversation, gevh makes it possible to inspect how sessions execute, what context they consume and how their activity evolves over time.

Run agents in terminal panes, monitor concurrent sessions, explore their execution and context, inspect individual activities and revisit recorded conversations.

gevh is designed to work across agent harnesses rather than replace them.

### Direction

The long-term goal is a shared workspace where both humans and AI agents can observe and interact with the resources around them.

Terminals, sessions, conversation histories and execution records become independently addressable resources rather than isolated streams of text.

Humans navigate these resources visually. Future native gev integration will allow agents to discover and inspect the same resources programmatically.

The objective is to make agent work observable, navigable and accessible without requiring every piece of information to occupy the model's context.

---

Preserve the meaning of this introduction and direction. Your responsibility is to document current capabilities, installation, usage and limitations accurately, not to redefine the product vision.

Clearly distinguish implemented functionality from planned capabilities.

Continue the existing D2a assignment. Keep the README concise. Do not expand the product direction into an architecture specification or development roadmap.
