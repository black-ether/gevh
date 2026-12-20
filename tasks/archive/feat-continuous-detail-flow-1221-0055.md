# feat — Continuous Detail Flow mode

Agent: DeepSeek-V4.1-Flash-1214 (pi)
Started: 2026-12-21 00:55:17 +0800
Completed: 2026-12-21 01:27:05 +0800

Baseline: `46394d291bbc862a1bbf65fa0860b2c392d5d0f7` on `q3-terminal-recording`.

## Report

- Outcome: done. Continuous Detail Flow mode, neutral session-level beginning, compact outcome visibility corrections, caching, navigation synchronization and regression coverage are implemented and verified locally. Local implementation commit only; not pushed or merged.
- Baseline: `46394d291bbc862a1bbf65fa0860b2c392d5d0f7` on `q3-terminal-recording`.
- Implementation SHA: `5427bf69cc6b1b1c77a83e5189c090786e2fe983` (closing archive commit follows).
- What changed:
  - Flow setting: added `detail.flow` (default Off), popup `Flow mode` under Presentation, persisted/reset through existing appearance preferences. No wall mode or toolbar button was added.
  - Structured composition: new `src/session/flow.rs` composes existing `document::round` documents in chronological session order after the neutral session-level document. Stable anchors are `flow:{SessionId}:session` and `flow:{SessionId}:round:{RoundId}` (round number is display only). Section keys are namespaced by anchor; `Document.anchors` survive `apply_detail_settings`; all existing presentation settings and disclosure keys remain effective per document. Per-resource Metadata sections are appended under each anchor (session and every round), expanded only when their setting/disclosure opens them.
  - Session beginning: `document::session_overview` replaces the automatic `#0 Supplementary evidence` presentation with a minimal neutral `Session · N rounds · M turns` (or activity count for zero-round sessions) plus a configurable folded `Supplementary activities` section (`SectionKind::Supplementary`, default Fold) and session Metadata via existing Metadata controls. No artificial `#0`, `Supplementary evidence` heading or `status Unknown` activity line remains. `supplementary_activities`, ownership and sampled-context behavior are unchanged; genuine standalone user activities and zero-round sessions remain accessible and copyable.
  - Navigation/synchronization: `FlowPane` is per Detail tab. Wall brick selection jumps to the matching Round anchor (including re-clicking the selected brick); Detail scrolling across boundaries updates the source wall selection; a seen-target guard and pending-jump handling prevent scroll/selection feedback loops. Viewport anchors are restored on composition/settings/disclosure/width/reveal invalidation; focused-section reveal preserves keyboard behavior. Pinned panes keep ordinary pinned Detail and do not follow selection; independent following panes retain independent viewport/disclosure state; Live follows newly revealed content; disabling Flow returns to the active round's ordinary Detail; Context mode remains unchanged.
  - Outcome visibility: compact unresolved fallback is now a field-filtered `ExecutionOutcome` Status part; standalone shell compact Exit is tagged ExitCode; compact wrapper status/duration are split and tagged; titled supplementary execution status/duration and compact Poll status are tagged. Existing execution status/exit-code/duration filters independently remove fields and drop the entire `Outcome ·` line when empty, without altering command content or Metadata.
  - Caching/performance: `FlowCache` caches structured composition by session + snapshot revision, applied document by settings/disclosure, rendered lines by focus + playback reveal, and wrapped layout per width (keeping both full-width and scrollbar-width layouts to avoid per-frame recomputation). Repeated redraws reuse the cache.
- How: extended `detail_settings.rs`, `session/document.rs`, new `session/flow.rs`, `execution.rs`, `app/detail.rs`, `ui.rs`, `app/input_mouse.rs`, `app/workspace.rs` (snapshot revision), `session/markdown.rs` and focused tests. `Palette` gained `Clone/Copy` for view preparation.
- Verification:
  - `cargo fmt --all -- --check` exit 0.
  - Focused (`--test-threads=4`): `app::flow_detail_tests` 14 passed; `app::detail_settings_tests` 13 passed; `app::round_normalization_tests` 20 passed; `ui::tests` 20 passed; `app::playback_tests` 18 passed / 2 ignored.
  - Full suite once: `cargo test --all-targets --offline -- --test-threads=4` exit 0 — lib 705 passed / 0 failed / 17 ignored; main 9 passed; `duration_terminal` 1 passed; bench/inspect 0 tests.
  - Supplementary evidence inspection (private 28-line session `…ce8622e82deb`): 1 round / 2 turns; 4 supplementary rows preserved (base instructions unassociated, developer instructions + injected AGENTS instructions turn-owned standalone, genuine `hello` user activity turn-owned standalone); neutral start shows `Session · 1 round · 2 turns` and folded `Supplementary activities`; expanding shows all 4 rows with no `status Unknown`/`#0`.
  - Before/after samples:
    - No-round selection: before `#0 Supplementary evidence  unknown` / `Supplementary evidence · 4 activities outside rounds`; after `Session` / `Session · 1 round · 2 turns` / `▸ Supplementary activities` (expanded rows omit unknown status).
    - Flow composition: before only selected-resource Detail (e.g. `#1 Turn 01 · Round 01 …`); after continuous document starts `Session · 45 rounds · 4 turns` / `▸ Supplementary activities`, then `#1 Turn 01 · Round 01 …` and `#2 …`; brick selection jumps to the matching header and scrolling into Round 2 updates the wall selection without looping.
    - Compact outcome: example `Outcome · Exit 0 · 1.733 s`; after independent settings, status Off shows `Outcome · Exit 0 · 1.733 s`, exit Off shows `Outcome · Completed · 1.733 s`, all three Off omits the entire `Outcome ·` line while `$ git status -sb; git diff --check` and Metadata remain.
  - Performance (release, Windows, headless TestBackend 180×40, 120 iterations; private 45-round reference and larger 108-round session):
    - 45-round reference (1.78 MB, 45 rounds, 1146 rendered lines): structured composition 5.05 ms; cold first Flow draw 19.68 ms; repeated static redraw p50 1.149 ms / avg 1.268 ms / p95 2.191 ms; scrolling draw p50 1.388 ms / avg 1.580 ms / p95 3.524 ms; cache-hit prepare p50 0.012 ms.
    - Larger session (3.43 MB, 108 rounds, 3376 rendered lines): structured composition 19.56 ms; cold first Flow draw 51.04 ms; repeated static redraw p50 3.820 ms / avg 3.899 ms / p95 4.527 ms; scrolling draw p50 3.966 ms / avg 4.117 ms / p95 4.873 ms; cache-hit prepare p50 0.040 ms.
  - Binary size (`cargo build --release --offline --bin gevh`, same Windows host): before `4,963,840` bytes; after `5,083,648` bytes (+119,808 bytes, +2.4%).
- Implementation locations: `src/detail_settings.rs`, `src/session/document.rs`, `src/session/flow.rs`, `src/session/markdown.rs`, `src/session/mod.rs`, `src/execution.rs`, `src/execution/reveal.rs`, `src/app/detail.rs`, `src/app/workspace.rs`, `src/app/input_mouse.rs`, `src/app.rs`, `src/appearance.rs`, `src/ui.rs`, `src/app/flow_detail_tests.rs`, `src/app/round_normalization_tests.rs`.
- Left over:
  - The ignored pre-existing private test `app::round_detail_tests::private_reference_compact_round_presentation` expects the older `- Turn 01 …` header without `- #1` and fails at baseline-compatible header output; unchanged by this task (presentation header identity code was not altered). Private recordings are not committed.
  - Pinned panes under Flow render ordinary pinned Detail rather than a continuous document, so pin/no-follow semantics stay exact.
  - Flow uses a simple full composition/render/layout cache (no virtualization); repeated redraw remains dominated by wrapped Paragraph painting (1.1–4.2 ms headless for 45–108 rounds).
  - Manual interactive Windows Terminal review was not performed; verification used TestBackend frames, release measurements and private-session inspection.

## Original prompt

# Q4.1e — Continuous Detail Flow mode

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: `46394d291bbc862a1bbf65fa0860b2c392d5d0f7` or current local HEAD. Record exact revision.

Follow AGENTS.md.

## Objective

Add a continuous Detail presentation mode by composing existing structured Round documents in session order.

This is a presentation-layer feature. Reuse the accepted semantic projection and existing document builders.

## 1. Flow setting

Add a Flow mode toggle to the existing Detail settings popup.

- Off: existing selected-resource Detail behavior.
- On: continuous Round document.

Default Off for backward compatibility.

Persist the preference through the existing settings infrastructure.

Do not add another wall mode or toolbar button.

## 2. Document composition

Compose existing Round documents in chronological session order.

Each document retains its compact header, section identities, content, disclosure behavior and Metadata.

Use stable session-qualified Round IDs as document anchors. Displayed round numbers are labels, not identities.

Compose structured documents before rendering. Do not concatenate rendered Markdown strings or duplicate semantic extraction.

Preserve existing presentation settings.

## 3. Navigation and synchronization

When Flow is enabled:

- Selecting a wall brick jumps to the corresponding Round header.
- Detail scrolling continues across round boundaries.
- Scrolling into another round updates the selected wall brick.
- Prevent feedback loops between scroll-driven selection and selection-driven scrolling.
- Preserve the current resource and viewport anchor when folding/unfolding or resizing.
- Preserve independent Detail pane state.
- Pinned panes do not follow external selection changes.
- Live Follow continues to follow newly revealed content.
- Disabling Flow returns to the current round's ordinary Detail.

Preserve existing keyboard and mouse controls.

## 4. Session beginning and supplementary evidence

Replace the automatic #0 Supplementary evidence presentation with a neutral session-level document when no round is selected.

In Flow mode, this document appears at the beginning of the continuous document.

Keep the overview minimal.

Provide access to supplementary activities and session Metadata through configurable folded sections.

Remove the artificial #0 and unknown status labels.

Preserve zero-round sessions and genuine standalone user activities.

Do not change activity ownership or discard supplementary evidence merely because it appears in a later round's sampled context.

## 5. Outcome visibility correction

Fix the existing execution information settings so compact recovered-command outcome lines respect them.

Example:

▾ Recovered native command 2
$ git status -sb; git log -3 --oneline; git diff --check 98f06cf HEAD
Outcome · Exit 0 · 1.733 s

Inspect all compact outcome rendering paths.

Execution status, exit code and duration must independently respect their existing visibility settings.

When no outcome fields remain visible, omit the entire Outcome line.

Do not introduce redundant settings if existing settings already express the desired behavior.

Preserve actual command content and complete Metadata.

## 6. Metadata and Copy

Metadata must remain associated with its originating resource inside Flow.

Preserve existing Metadata access and disclosure controls.

Keep ordinary Copy scoped to the active round. Existing full-session export remains unchanged.

Do not silently change Copy into a full-session export when Flow is enabled.

## 7. Performance

Reuse existing semantic projection and structured document builders.

Avoid rebuilding every round document on each scroll or redraw.

Use a simple cached composition/layout approach with appropriate invalidation for:

- Session snapshot changes.
- Settings changes.
- Disclosure changes.
- Terminal width changes.
- Playback reveal changes.

Preserve stable viewport anchors during invalidation.

Measure before introducing more complex rendering infrastructure.

## 8. Verification

Verify:

- Round selection jumps to the correct document.
- Continuous scrolling across boundaries.
- Scroll-driven wall synchronization.
- Fold/unfold without losing viewport position.
- Independent pinned and following panes.
- Settings persistence.
- Session beginning and zero-round behavior.
- No #0 or unknown placeholder.
- Supplementary evidence remains accessible.
- Outcome visibility for parsed and recovered commands.
- Metadata and Copy.
- Live ingestion and playback reveal gating.
- No future content leakage.
- Context mode unchanged.

Use the private 45-round reference and a larger available session for performance checks.

Inspect the reported 28-line session ending in ce8622e82deb for supplementary behavior.

Report initial composition cost, repeated redraw cost and scrolling responsiveness.

Run formatting, focused regression tests and the full suite once with --test-threads=4.

## Constraints

- No new semantic projection.
- No parser expansion.
- No Turn or Execution wall implementation.
- No recording-format changes.
- No Changes tab or file watching.
- No new dependencies.
- No speculative virtualization framework.
- Do not read or modify PLAN.md or MAP.md.
- Do not commit private recordings.
- Commit locally; do not push or merge.

Report exact SHA, architecture, before/after samples, performance measurements, verification results and limitations.

Stop after Q4.1e.

## Requirements checklist

- [x] Flow setting default Off, popup toggle, persisted with existing settings; no new wall mode/toolbar
- [x] Structured Round documents composed in session order with compact headers, section identities, disclosure and Metadata; stable session-qualified Round ID anchors
- [x] Flow navigation/sync: brick jump, continuous scroll, scroll->wall sync, no feedback loops, anchors kept on fold/resize, independent panes, pinned fixed, Live follows, disabling returns to active round
- [x] Neutral session-level beginning document; no #0/unknown; supplementary and session Metadata folded/configurable; zero-round and standalone evidence preserved; ownership unchanged
- [x] Compact outcome paths respect execution status/exit/duration independently and omit empty Outcome line
- [x] Per-resource Metadata inside Flow; Copy scoped to active round; full-session export unchanged
- [x] Cached composition/layout invalidated by snapshot/settings/disclosure/width/reveal; stable anchors
- [x] Focused regression tests, formatting, full suite with --test-threads=4; private and larger performance measurements; before/after samples
- [x] Report exact SHA, architecture, performance, verification, limitations; local commit only

## Plan / log

1. Extend Detail settings, session-level document and Flow composition anchors.
2. Correct compact execution outcome field filtering.
3. Add Flow rendering cache, navigation sync, anchors and UI.
4. Update/add regression tests, measure performance, full verification.
