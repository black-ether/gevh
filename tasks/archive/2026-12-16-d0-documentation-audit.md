# D0 — Documentation audit

- Agent: Coder S
- Started: 2026-12-16T12:16:30+08:00
- Completed: 2026-12-16T12:20:56+08:00

## Report

- Outcome: done. Investigation only; no tracked file changed, moved, committed or pushed. This task record is the only new file.
- What changed: audit report below; no document or code edits.
- How: read AGENTS.md, MAP.md (bd5a5ef and HEAD), PLAN.md, README.md, all `docs/` files and both root audits; diffed MAP/AGENTS/README/PLAN/docs since bd5a5ef; sampled recent task records; checked every Markdown link target and key claims against `src/`.
- Verification: link scan over 16 documents found 14 unresolvable targets (8 PLAN.md -> `tasks/...` that now live in `tasks/archive/`, 1 `docs/R1-RESPONSIBILITY-MAP.md` -> same, 5 SESSION-DATA-AUDIT.md -> `../gev/...` outside this repo); HEAD anchors referenced from docs exist. Source checks: `SessionView.session: Option<SessionId>`, `SessionView.automatic`, `is_active_session`/`is_history_session`/`is_empty_completed_runtime_session`, `h`/`s` tab-menu keys, `TabKind` has no Feedback (label only), `SESSION_WALL_DEBUG_MOUSE` absent, dependency pins match README.
- Left over: Started is the session's first recorded event (12:16:30; exact start not sampled). No cleanup performed by design.

### Main findings

1. R2 baseline. The R2 cleanup is `b312842` ("docs: simplify MAP.md and keep ownership contracts in source comments"), recorded in `tasks/archive/docs-map-responsibility-cleanup-1215-1934.md`. MAP.md is byte-identical at `b312842` and `bd5a5ef` (bd5a5ef only edited that task record). Since `bd5a5ef`, MAP.md changed 22 lines (+11/-11) across 6 commits (`7b767ab`, `d04b13c`, `41cef5f`, `1bb20a4`, `a7c834e`, `a52f764`).
2. MAP.md genuine changes to retain (absent from the current map after a52f764 restored the concise version):
   - Empty Session presentation: `SessionView.session` is `Option<SessionId>`; an unbound view shows "No active sessions" and is adopted by the next live registration. The map still says a view "binds one `SessionId`".
   - Automatic Session-tab provenance (`SessionView.automatic`, window-local, never persisted): created on live registration, pruned on `Ended`/`Disconnected`; manual/rebound views stay. a52f764 deliberately deleted the long paragraph that had been added; add one invariant bullet, not that paragraph.
   - Picker split `s Sessions (N)` (active live) vs `h History (N)` (retained inactive, excluding cleanly completed empty live records).
   - Session tab label = harness prefix (<=5 chars) + `SessionId`.
   Map details that will be outdated or are accumulated detail: header "Verified ... 2026-12-15" (code changed 12-16); the single ~2.3k-char `Workspace` invariant (line 43) mixes ownership with policy names (`default_session`, `playback_session`, `removed_recordings`, cooldown, demo resurrection) and should return to one ownership sentence, with policy left in source comments/SESSION-IMPORT; module rows for `discovery.rs`, `sessions.rs`, `managed.rs`, `tabs.rs` list mechanisms the R2 rule excluded; `docs/` nav still lists the R1 map as current documentation.
3. AGENTS.md after `a6c2471` ("workflow update") dropped the maintainer-controlled MAP.md/PLAN.md rules that a52f764 had just added, and replaced 4cde1a3's 7-bullet documentation discipline with one sentence. Consequences: MAP.md's own header says "Refresh it when boundaries ... change" while AGENTS.md says ask before touching other docs (direct conflict); the current "Documentation" rule is stricter than actual practice (every recent feature prompt asked for doc updates and agents edited README/SESSION-IMPORT/MAP). Other issues:
   - Two task-file naming schemes: step 1 `tasks/current/YYYY-MM-DD-<slug>.md` vs step 2 `<type>-<name>-<MMDD-HHmm>.md`; archive contains both (`2026-12-14-t1.md`, `evl-...`, `feat-...`).
   - Archive timing stated twice (step 1 "Archive when finished"; step 4 "before the closing commit or final report"); investigations also say "Do not commit unless asked", so an archived investigation is untracked by design.
   - Evidence cost: step 4 still says "Add requirement-specific evidence only when necessary", which is subjective; recent records written under the old rule carry Where/Evidence on every item (feat-l4-3a: 38 items, 328 lines, 33 KB, three full reports in one file; feat-filter-empty: 12/12 items; six largest recent records average ~299 lines/26 KB; 50 flat archive records total 766 KB). Most of that text repeats test names already in the report.
   - Report placement is unspecified relative to timestamps (recent files differ: report before vs after Agent/Started/Completed).
   - "Omit inapplicable fields" conflicts with the habit of writing `Binary size: not measured/not applicable` in every record.
4. Documentation classification:
   - Current product guidance: README.md, docs/SESSION-IMPORT.md, docs/TERMINAL.md, docs/playback/README.md, docs/context-wall/README.md, docs/DURATION-PROFILE.md.
   - Technical reference: docs/SEMANTIC-ACTIVITY.md, docs/ACTIVITY-DURATION.md, docs/MODEL-RESPONSE-TIMING.md.
   - Maintainer planning: PLAN.md (stale), MULTI-HARNESS-AUDIT.md (adapter boundary still relevant to L5).
   - Historical evidence: docs/R1-RESPONSIBILITY-MAP.md, SESSION-DATA-AUDIT.md, MULTI-HARNESS-AUDIT.md, docs/inference-dots/README.md, and the "Before the corrections"/"before G2"/"Earlier milestone" sections inside SEMANTIC-ACTIVITY, ACTIVITY-DURATION, MODEL-RESPONSE-TIMING and context-wall.
5. Outdated claims:
   - README.md:5 "Only one recording can be live" (false since L4.2a); README.md:45 key table missing `h History` and still says `s` lists "registered sessions"; README.md:86 `SESSION_WALL_DEBUG_MOUSE` no longer exists in `src/`; "How it is put together" describes 4 files (`app.rs` as one module) and "ui.rs — drawing only", contradicting MAP.md (ui mutates App presentation fields directly) and the split `app/*` modules.
   - docs/SESSION-IMPORT.md:78 "rejects ambiguous candidates" (register-all now registers every valid candidate); :62 "seen set grows ... consumed or skipped candidate" (old single-winner vocabulary); paragraphs 18-32 append clauses instead of replacing earlier ones, so 26 and 28 both describe the picker, 22/26 overlap, and the file is heavy with internal symbols for product documentation.
   - PLAN.md: "Current" still L4.2a and "Next" L4.2b/L4.3, though L4.2b (`d04b13c`) and L4.3a (`7b767ab`, `41cef5f`, `917b1ab`) are done; L4.1* entries still say "awaiting evaluation" though L4.1 was accepted; "Deferred maintenance" still lists cross-platform PTY reliability and PTY launch-directory collisions although fix records exist in `tasks/archive/`; L4.0-L4.2a entries duplicate task records and link to `tasks/...` paths that are now archived.
6. Duplication: README lines 244-276 restate docs/SESSION-IMPORT 18-32 (live sessions, picker, automatic tabs, playback); README "How it is put together" is a stale subset of MAP.md; PLAN completed entries restate archived task reports; product policy also sits in MAP's Workspace invariant.

### Proposed AGENTS.md changes (grouped)

- Documentation: "Default output is the task record. When the user asks for a doc update, change the single most relevant document and replace outdated text instead of appending. README.md is the product intro; MAP.md is the maintainer's architecture map; PLAN.md is the maintainer's roadmap. Do not modify MAP.md or PLAN.md unless explicitly requested; if code makes them inaccurate, report the affected clause and a proposed correction in the final report. Contracts and rationale live in source comments; history and evidence in task records."
- One naming rule for every new record (including investigations): `tasks/current/<type>-<name>-<MMDD-HHmm>.md`; move to `tasks/archive/` once finished. Investigations: prompt + report only, archived when the report is written, not committed unless asked.
- Record: keep Agent/Started/Completed (system clock, UTC offset; follow-ups add their own pair), verbatim prompts, short checklist. State one fixed order: title, timestamps, report, checklist, verification, prompts.
- Verify and close: "Tick an item only when verified. Record evidence once in a `Verification` block (commands, results, artifact directory). Add per-item `Where:`/`Evidence:` only for an item the grouped block does not cover. Leave unverified items unticked with the reason. Archive finished records before the closing commit; investigations archive after the report."
- Report: keep Outcome/What changed/How/Left over; make Verification a report field pointing at the grouped block; drop the Binary-size field entirely when it does not apply (do not write "not applicable" lines). Keep the bug-fix regression-test rule and commit-without-asking rule unchanged.

### Proposed MAP.md corrections

- Keep: repository table, architecture diagram, dependency direction, ownership invariants (trimmed), module table, support/checks.
- Add two invariant bullets: (a) a `SessionView` binds a `SessionId` or the empty presentation (`None`) adopted by the next registration; (b) automatic tab provenance is window-local on the view, pruned on `Ended`/`Disconnected`, manual/rebound views stay.
- Update `sessions.rs` row (active/history split) and `tabs.rs` row (automatic tab creation/pruning) to one line each; shorten `discovery.rs`/`managed.rs` rows to responsibilities only.
- Trim the `Workspace` invariant to ownership facts (record owns source/snapshot/projection/lifecycle; ids monotonic; missing resolves to nothing); move default/playback/removed-path/cooldown policy to source comments and SESSION-IMPORT.
- Refresh "Verified against the source on 2026-12-16"; drop the R1 map from the current `docs/` list once archived.

### Recommended task record format

    # <title>
    - Agent:
    - Started: (follow-ups append their own pair)
    - Completed:
    ## Report
    - Outcome / What changed / How / Left over   (Binary size only when applicable)
    ## Verification
    - grouped commands and results, artifact directory
    ## Checklist
    - [x] requirement (no per-item evidence by default)
    - [ ] unverified item - reason
    ## Prompts (verbatim)
    original prompt; follow-up prompts appended with their own Started/Completed

One report per file; a follow-up prompt adds a one-line status, not a second full report. Per-item `Where:`/`Evidence:` only when the grouped Verification block does not cover the item.

### File-by-file decisions

- AGENTS.md — simplify (rewrite per above).
- MAP.md — keep, correct (items above).
- PLAN.md — keep (maintainer), simplify: roadmap headings only; fix archive links; clear stale Current/Next/Deferred items; replace inline milestone narratives with task links.
- README.md — keep, simplify: fix the three stale claims, remove the debug-mouse line, replace "How it is put together" with a pointer to MAP.md, shorten the live-session paragraph to a summary plus link to SESSION-IMPORT; keep keys/settings/demo/design background; move or trim dated Measurements/Idle CPU/"Two dependencies added" history if a shorter design note is wanted.
- MULTI-HARNESS-AUDIT.md — archive (keep adapter-boundary section as reference if L5 starts).
- SESSION-DATA-AUDIT.md — archive (links point outside the repo).
- docs/SESSION-IMPORT.md — keep, consolidate: merge duplicate picker/registration paragraphs, fix stale wording, move internal identifiers to source comments, keep one manual-acceptance section.
- docs/TERMINAL.md — keep as is.
- docs/playback/README.md — keep as is.
- docs/context-wall/README.md — keep, trim "Earlier milestone" historical images.
- docs/DURATION-PROFILE.md — keep as is.
- docs/SEMANTIC-ACTIVITY.md — keep, trim "Before the corrections" section.
- docs/ACTIVITY-DURATION.md — keep, trim "Historical Detail excerpts before G2".
- docs/MODEL-RESPONSE-TIMING.md — keep, trim "Historical Detail examples before G2".
- docs/inference-dots/README.md — archive (accepted visual-acceptance evidence).
- docs/R1-RESPONSIBILITY-MAP.md — archive (historical R1 record; broken link).
- tasks/archive/ — keep unchanged as historical evidence.

### Recommended cleanup order

1. AGENTS.md: restore MAP/PLAN control and documentation discipline, single naming rule, shorter template.
2. MAP.md: apply the two added invariants, trimmed workspace invariant, module-row fixes and date.
3. README.md: fix stale claims, dedupe against SESSION-IMPORT, point to MAP for structure.
4. docs/SESSION-IMPORT.md: consolidate duplicate paragraphs and stale wording; verify each removed contract already exists in source comments.
5. PLAN.md: reset Current/Next/Deferred and fix archive links.
6. Archive the historical documents as one docs change and update inbound links (MAP, PLAN, README as needed).
7. Trim historical sections from the three technical-reference docs and context-wall README.
8. Re-run a link/anchor scan and stale-term grep; no code gates needed.

## Requirements

- [x] Inspect root Markdown, docs/ and a sample of recent task records.
- [x] Locate the exact R2 cleanup revision and compare MAP.md with the current version.
- [x] Review AGENTS.md for redundant, conflicting or expensive requirements.
- [x] Classify remaining documentation and identify duplication, outdated claims, broken references and archival candidates.
- [x] Deliver the report with the requested sections; leave files, code and archive untouched; do not commit or push.

## Original prompt (verbatim)

# D0 — Documentation Audit

Follow AGENTS.md.

We are consolidating gevh documentation before continuing feature development. This is an investigation only.

Inspect the root Markdown files, docs/ and a representative sample of recent task records.

Compare the MAP.md from the original R2 documentation cleanup (locate the exact revision; bd5a5ef is a known post-cleanup baseline) with the current version. Identify genuine architectural changes that must be retained and accumulated implementation details that should be removed.

Review AGENTS.md for redundant, conflicting or unnecessarily expensive requirements, especially per-requirement evidence and task reporting. Propose grouped verification evidence and a shorter task format while preserving verbatim prompts, timestamps, commit discipline and traceability.

Classify the remaining documentation as current product guidance, technical reference, maintainer planning or historical evidence. Identify duplication, outdated claims, broken references and candidates for archival.

Report:

- Main findings.
- Proposed concise AGENTS.md changes.
- Proposed MAP.md corrections.
- Recommended task record format.
- File-by-file keep, simplify, consolidate or archive decisions.
- Recommended cleanup order.

Keep the report concise. Group related findings rather than restating every document's contents.

Do not modify existing documents, production code or archived task records. Do not move or delete files. Do not commit or push.

Stop after delivering the audit report.
