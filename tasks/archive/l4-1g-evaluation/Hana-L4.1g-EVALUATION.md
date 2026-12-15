# L4.1g — Independent Architectural Evaluation

Repository: black-ether/gevh, branch `l4-1a-session-ownership`
Evaluation revision: `a861922` (verified branch tip at evaluation time)
Accepted pre-L4.1 baseline: `5bb511a` (verified ancestor; 28 commits)
Date: 2026-12-15 CST. No production code modified, no merge, no L4.2.
Building/testing approved by Jo after an execution-risk flag on the fetched content.

Evidence: three independent legs — architecture/ownership + MAP.md
(`leg-a-architecture.md`), product behavior with 9 adversarial probe tests
in a separate copy (`leg-b-product.md`, probes in `leg-b-gevh/`), L4.2
readiness + future architecture (`leg-c-l42-future.md`). Key claims
re-verified against source by the coordinator. Suite at `a861922`
(`SHELL=/bin/bash TERM=xterm-256color`, home-disk TMPDIR): 328 upstream
passes, 3 failures, 10 ignored; all 3 failures reproduce identically at
baseline `5bb511a` in this VM, so no L4.1 regression. The repo has no CI
workflow, so there is no CI record at this revision; Windows behaviour
was not exercised.

## Executive verdict

**ACCEPT WITH NON-BLOCKING OBSERVATIONS**

The ownership split is real, not a rename. Baseline `App`'s flat singular
slots (`managed: Option<Binding>`, `imported`, one playback, shared
projection, derived `kinds`/`session_tabs`/`closed_tabs`/`view_ids` maps)
are gone; `App` is now `ws: Workspace` + `win: WindowState` +
preferences/transient state (`src/app.rs:254-314`). All nine product
scenarios pass, including adversarial probes beyond the existing tests.
L4.2 concurrent monitoring needs no further ownership refactor — but it
is more than lifting one guard, and the in-source comments claiming
otherwise should not be trusted as the L4.2 plan.

No blocking defects. The observations below are ordered by consequence;
the first two are product-semantics decisions Jo should consciously
accept, the third is the one correction worth making before or soon
after merge.

## 1. Architecture and ownership

Verified sound:

- **Workspace owns resources, presentation-free.** Session registry +
  terminal map (`src/app/workspace.rs:110-128`); no pane/tab/view type
  named. Detachment is derived from absence of strip placement, not a
  second collection (`src/app/terminals.rs:228-238`).
- **WindowState owns presentation only.** Layout, explicit tab strips,
  views, Detail/Answer state keyed by `TabId` (`src/app/window.rs:31-63`);
  sessions named only by `SessionId`. Extracting WindowState (the earlier
  design kept window state on `App`) is a sound deviation, arguably better.
- **SessionRecord is the authoritative owner.** `SessionSource::{Demo,
  Static, Recorded, Live}` makes incompatible combinations
  unrepresentable; snapshot, reader, playback and projection live once
  per record (`workspace.rs:565-577,853-918`). No per-view
  snapshot/projection copies exist; views hold mode/selection/scroll only.
- **Identities stable and correctly scoped.** `SessionId`, `ShellId`,
  `TabId`, `SessionViewId` all monotonic, never reused; recording path is
  the dedup key, native harness id is evidence only. Detail targets are
  session-qualified and resolve with no monitored fallback
  (`src/app/detail.rs:31-40,169-183`).
- **Explicit strips are the stored model** (ordered tabs + active id,
  invariants enforced, `src/app/tab_strip.rs:197-317`); the baseline
  derived maps are deleted. Layout replacement and pane close detach
  terminals to the recoverable pool; detach/attach reuse the original
  `ShellId`/process.
- **Discovery is cleanly staged** scan → policy → register
  (`src/app/discovery.rs`). No statics/globals.

Non-blocking findings:

- **A1. `monitored`/`current` remains a global-session policy hub.**
  New tabs and restored layouts bind to monitored; playback transport,
  timeline, wakeup, `launch_gev` and `poll_managed` act only on
  monitored (`workspace.rs:339-351`; `tabs.rs:219,321,351`;
  `playback.rs:39,70,151`; `managed.rs:24-58,110-133`). Coherent as
  explicit L4.1 single-active policy — views, pins and picker do not use
  it — but it is the main residual coupling and the largest L4.2 item.
- **A2. Monitored removal falls back across sessions.** Removing the
  monitored session reassigns `monitored` to the newest remaining
  record, or resurrects a demo if none remains (`workspace.rs:285-307`,
  coordinator-verified). Views/pins correctly stay unresolved, but new
  tabs then bind to a session the user did not choose, and "remove the
  last session" yields a demo rather than an empty workspace. Product
  decision; MAP.md does not mention it.
- **A3. Legacy `pane::Kind` still addresses tabs operationally**
  (~119 non-test call sites; first-match lookup, kind-based cycling,
  unstored effective-tab fallback in `tabs.rs`). Strips are authoritative
  for storage, not quite for display/operation. Compatibility shim doing
  its job; will fight multi-session tab creation in L4.2.
- **A4. Test-only shared-shell model in production Workspace**
  (`workspace.rs:123-126` + branches in tabs/persist/panes/terminals).
  Carefully fenced, but every placement/lifetime path carries a second
  lifecycle rule for a model only tests create. Cleanup candidate.
- **A5/A6. Boundaries conventional, not encapsulated** (`pub(crate)`
  maps mutated directly, `use super::*`, Workspace naming
  `DetailId`/`Mode`, wall logic on the record); smaller derived-state
  items (view slot cache, stored `discovery.enabled`, `pending_shells`
  split across the boundary, discovery state on `PtyTab`, discontinuous
  waiting-launch identity — placeholder retirement allocates a new
  `SessionId` while `launch_gev` mutates in place keeping its id).

## 2. Product behavior

All nine scenarios PASS, with probe evidence beyond existing tests:

- **Multiple independent views** — divergent mode/selection/scroll,
  shared authoritative projection (pointer-equal). Qualifications:
  playback clock is record-shared (views diverge in inspection, not
  position); seeking to an empty prefix collapses manual selections
  while pins wait for exact identity. Pre-existing intended behaviour.
- **Retained sequential sessions** — independent inspection, canonical-
  path dedup, existing views never rebound. Caveat: a recording that
  appears while a reader is active is refused `Busy` and, because
  discovery marks candidates seen before registration
  (`discovery.rs:58-62`), permanently skipped rather than deferred.
  Agreed L4.1 policy; L4.2 inherits it knowingly.
- **Historical inspection during live monitoring** — probe: historical
  view state and Detail target byte-identical while live turns ingest.
  No yank.
- **Detail pins survive new registrations** — including pin taken on a
  live session, through its end and a subsequent registration.
  Placeholder (demo/waiting) pins cleared on first real registration —
  correct, they named a session that never existed.
- **Explicit removal, no cross-session fallback** — probe removing the
  monitored live session: view/pin stay unresolved, reader dropped,
  re-registering the same path gets a new id and old references do not
  resurrect. The monitored-pointer fallback (A2) is the one exception,
  and it misattributes nothing.
- **Terminal detachment/recovery/termination** — process, output and
  scrollback survive detach/reattach under the same identity; detached
  processes accept input; explicit termination removes only the target.
  Sharp edge, deliberate and tested: closing a terminal *tab* terminates
  the process, while pane close and layout replacement detach.
- **Layout replacement** — displaced terminals detached and recoverable,
  including during live monitoring (reader and monitored session
  untouched, session ends cleanly after).
- **Monitoring independent of views** — probe: with zero Session views
  open, appended turns are actually ingested and wakeup stays 50 ms.
- **Playback and layout persistence** — pass, with the one real
  discrepancy below.

**Top observation — layout/preset application destroys per-view session
bindings and Detail pins in the same run.** `restore_layout` binds every
restored Session tab to monitored (`src/app/persist.rs:391`,
coordinator-verified) and `replace_layout` drops all views/details
(`persist.rs:474-490`); the layout format has no session-binding field.
Probe: two views, one inspecting historical `SessionId(1)`, both rebound
to live `SessionId(2)` after preset application, pins gone — while the
displaced terminals in the same operation are carefully recoverable.
No data loss or misattribution, and the picker can rebind, so not
blocking; but it will surprise exactly the multi-session user L4.1 is
for. Recommend fixing before or soon after merge (preserve bindings/pins
for surviving slots), or at minimum documenting that presets reset
inspection. Retention/detached terminals are run-scoped; relaunch keeps
only layout shape — expected, but "retained until explicitly removed"
should be read as "or the app exits".

## 3. L4.2 readiness

**Ready without another ownership refactor — zero architectural
blockers.** Registry, canonical-path dedup, thread-per-session readers
(coalescing latest-wins slots, no shared receiver), per-session
poll/projection sync are genuinely instance-shaped.

But the source comments' claim that L4.2 lifts "the single-reader
restriction" in one place (`workspace.rs:245-247`, `managed.rs:6-8`)
understates it. The single-active assumption survives in six-plus
separate gates, all ordinary L4.2 work, none requiring re-ownership:

1. **`poll_managed` is the real gate** (`managed.rs:110-134`,
   coordinator-verified): monitored live-with-reader ⇒ poll only, never
   scan; recorded/static monitored ⇒ no discovery at all. Deleting the
   Busy check alone would silently not enable concurrency. Restructure
   to scan-and-poll unconditionally first.
2. **Waiting-launch identity** (sharpest): `attach_gev` mutates the
   *current* record into a waiting binding (`managed.rs:40-57`) and
   registration retires *all* waiting placeholders and rebinds their
   views (`workspace.rs:224-238`). Two concurrent managed launches
   would cannibalize each other. Fixable within current ownership
   (fresh record per launch, shell-scoped retirement), or explicitly
   defer if L4.2 is ordinary-panes-only — state the scoping decision.
3. Seen-marking before registration (failed registrations lost
   forever), waiting-shell scan restriction starving other panes,
   `discovery.enabled` derived from monitored kind, scan error aborting
   all roots (`discovery.rs:52` — one bad root starves later shells),
   errors routed to monitored/global, wakeup keyed on monitored reader
   (`app.rs:1387-1391`, masked today by 16 ms terminal polling),
   monitored-stealing on every registration (`workspace.rs:235`),
   current-only playback advance (historical playback freezes during
   live monitoring; ownership itself is per-record, no shared clock).
4. Trivial lifts, as designed: Busy refusal (`workspace.rs:258-260`),
   ambiguity-skip policy (`discovery.rs:72-83`).
5. Product decisions for L4.2: same-path re-registration is Duplicate
   forever until explicit removal (resumed-session re-attach), retention
   cap/resource policy for N sessions, what `monitored` means with N
   live sessions (default binding target vs dissolution), single vs
   multiple simultaneous playbacks.

Suggested L4.2 order: `poll_managed` restructure → gate lifts +
register-all → seen/error isolation → wakeup/playback → monitored
redefinition → waiting-launch records (or explicit deferral).

## 4. Future architecture

Boundaries are compatible; nothing is pre-built, which is the correct
L4.1 posture.

- **Codex/other harnesses:** adapter seam exists (`Ingestor` dispatch,
  per-record `harness`); the work is a discovery/ownership source, not a
  refactor. Gev-isms are localized (hardcoded `"gev"` registration,
  `harness=="gev"` ended checks, stringly adapter).
- **Persistent workspace server:** Workspace/WindowState is the right
  seam, but nothing is wire-ready — `pub(crate)` epoch-less ids,
  non-serializable `PtyTab`/reader/`Instant`, `App`-level transient
  state outside WindowState (a second window today means duplicating
  `App`).
- **Multiple windows:** sessions shareable as-is; terminal
  size/scrollback is single-owner friction.
- **Native gev runtime:** no control seam yet, none blocked; the
  waiting-launch rework is the place to avoid baking in one-runtime
  assumptions.
- **Model access:** JSON projection exists; Workspace is `pub(crate)`
  and terminal history is only vt100 scrollback — new API surface on a
  sound identity substrate.

## 5. Documentation (MAP.md)

115 lines, right scope: architecture, dependency direction, ownership
invariants, one-line module responsibilities. No function inventories,
no verification history, no duplicated implementation docs — keep it
that way. Spot-checks against source pass. Three wording overstatements
worth clause-level correction: "`ui` mutates only through `App` APIs"
(direct field writes in `draw`); "neither owner refers back" (Workspace
names `DetailId`/`Mode`); omissions — monitored fallback/demo
resurrection, tab-close-terminates exception, `ShellId` defined in
`app.rs:93` not `workspace.rs`, "per-session live polling" overstates
monitored-gated `poll_managed`, and placeholder retirement excepts the
retention claim.

## Corrections before merging

None required. Recommended, in order:

1. Decide consciously: monitored-removal fallback + demo resurrection
   (A2), and tab-close-terminates vs pane-close-detaches — both
   deliberate in code, neither stated in MAP.md.
2. Fix or document layout/preset application resetting session bindings
   and Detail pins (§2 top observation).
3. MAP.md clause-level corrections (§5).
4. Correct the "L4.2 lifts the restriction in one place" source
   comments, or scope L4.2's brief to the six gates in §3 so the plan
   is not built on them.

## Final verdict

**ACCEPT WITH NON-BLOCKING OBSERVATIONS** at `a861922`. Awaiting Jo's
acceptance; no production changes, no merge, no L4.2 begun.
