# docs — workflow and architecture map cleanup

- Agent: Coder S
- Started: 2026-12-16T12:27:52+08:00
- Completed: 2026-12-16T12:33:13+08:00

## Report

- Outcome: done.
- What changed: `AGENTS.md` consolidated (63 -> 58 lines, 3237 -> 3267 bytes); `MAP.md` rewritten from the `b312842` concise baseline with corrected relationships (115 lines, 12575 -> 11439 bytes; `b312842` was 10764 bytes).
- How: compared `MAP.md` against `b312842` and current source; kept the architecture-first structure and trimmed accumulated policy, field names and sequences. `AGENTS.md`: one naming rule, MAP/PLAN permission rules, prompt/timestamps/commit/archival rules stated once, investigation flow, grouped evidence, single report per file, inapplicable fields omitted.
- Verification: non-test `src/` modules and every backticked path in MAP checked for coverage/existence (none missing); `cargo metadata` reports binaries gevh, bench, inspect; source checks: `SessionView.session: Option<SessionId>` (`src/session_view.rs:55`), `ensure_session_tab_for` called on successful registration (`src/app/managed.rs:113-124`), `automatic` absent from `persist.rs` and `SessionRecord`, independent monitoring/default/playback comments (`src/app/workspace.rs:594-596`), `open_session_menu`/`open_history_menu` (`src/app/sessions.rs:32,40`), `discovery::scan`/`policy`/`register_live`, `ShellId` in `src/app.rs:95`, direct `app` field writes in `src/ui.rs` (e.g. `app.hits`), workspace `DetailId`/`Mode` import (`src/app/workspace.rs:31`), no runtime `gev-editor`/`gev-ai` calls, no `[workspace]` in Cargo.toml.
- Left over: the "pins copied from gev-editor" statement is kept from the baseline and is not verifiable from this repo. MAP intentionally omits empty-view adoption, history filtering, layout-preset replacement policy, tab placement priorities, lifecycle pruning and label formatting. Out-of-scope stale claims from D0 (README, SESSION-IMPORT, PLAN, broken links) left unchanged. No production changes or test suite run.

Important MAP corrections:
- Header is maintainer-controlled and dated 2026-12-16; no instruction to refresh on change.
- `SessionView` binds a `SessionId` or the empty presentation; live registration gives each new session a Session tab; provenance is window-local and not saved.
- Discovery described as scan / selection policy / registration (removed per-root and register-all detail).
- Workspace invariant keeps ownership, independent live monitoring, `default_session` inspection targeting and `playback_session` transport; removed retention/promotion policy, `removed_recordings`, cooldown, picker pause rule. Managed launch ownership kept as one sentence.
- Terminal invariant drops closing/detaching policy and `pending_shells`; terminal ownership and explicit placement kept.
- Removed layout-preset replacement policy. Module rows simplified; `sessions.rs` now active/history picker, `tabs.rs` includes automatic Session tab creation, `managed.rs` independent launches, `discovery.rs` selection policy, `workspace.rs` drops retention/discovery field list.

## Requirements

- [x] AGENTS.md consolidated per the listed decisions, with no repeated rules or elaborate documentation policy.
- [x] MAP.md restored from `b312842` with outdated relationships corrected; retained/removed content per instructions.
- [x] Architectural claims checked against current source.
- [x] Sizes, corrections and unresolved inaccuracies reported.
- [x] No production, test, documentation or historical changes beyond AGENTS.md, MAP.md and this record; local commit only, no push.

## Original prompt (verbatim)

# D1 — Workflow and Architecture Map Cleanup

Follow the current AGENTS.md.

Use the completed D0 documentation audit as reference.

Only AGENTS.md and MAP.md are authorized for modification, besides the task record.

## AGENTS.md

Consolidate the existing workflow without adding another elaborate documentation policy.

Preserve permission boundaries, regression tests, incremental commits, verbatim prompts, timestamps and task archival.

Apply these decisions:

- Only update task records by default. Ask before modifying other documentation unless explicitly requested.
- MAP.md may be consulted for navigation but must not be modified without explicit permission. Report material inaccuracies instead.
- PLAN.md must not be read or modified unless explicitly requested.
- Use one naming convention for all new task records: `tasks/current/<type>-<name>-<MMDD-HHmm>.md`.
- Keep one concise current report per task file.
- Record implementation locations and verification results once, preferably in the report.
- Do not require separate Where/Evidence entries for every checklist item.
- Keep checklists concise. Plan or log major implementation steps only when needed for coordination, checkpointing or incremental commits.
- Preserve original prompts and scope-changing follow-ups verbatim.
- Archive finished tasks, including investigations. Investigations need only the prompt, timestamps and report; do not commit them unless requested.
- Omit inapplicable report fields entirely, including binary size.
- Do not repeat rules across sections.

## MAP.md

Use `b312842`, the original R2 cleanup revision, as the comparison baseline.

Restore its concise architecture-first approach while correcting genuinely outdated relationships.

Retain:

- Repository structure and dependency direction.
- Workspace and WindowState ownership boundaries.
- Independent session monitoring, default inspection and playback targeting.
- Independent managed session ownership.
- SessionView binding to a session or an empty presentation.
- Module navigation and major responsibilities.

Remove accumulated implementation policies, field inventories, tab placement priorities, lifecycle conditions, picker shortcuts, retry rules, label formatting and historical development details.

Describe responsibilities, not implementation sequences.

Do not transfer removed paragraphs wholesale into source comments or other documentation.

Correct the MAP header so it does not instruct agents to update the file without permission.

## Verification

Compare both documents before and after. Check architectural claims against current source.

Report file sizes, the important corrections and any unresolved inaccuracies.

No production changes, full test suite, historical task rewrites or other documentation changes.

Commit the cleanup locally. Do not push.

Stop after reporting.
