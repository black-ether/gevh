# feat — Continuous Detail Flow mode

Agent: DeepSeek-V4.1-Flash-1214 (pi)
Started: 2026-12-21 00:55:17 +0800
Completed:

Baseline: `46394d291bbc862a1bbf65fa0860b2c392d5d0f7` on `q3-terminal-recording`.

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

- [ ] Flow setting default Off, popup toggle, persisted with existing settings; no new wall mode/toolbar
- [ ] Structured Round documents composed in session order with compact headers, section identities, disclosure and Metadata; stable session-qualified Round ID anchors
- [ ] Flow navigation/sync: brick jump, continuous scroll, scroll->wall sync, no feedback loops, anchors kept on fold/resize, independent panes, pinned fixed, Live follows, disabling returns to active round
- [ ] Neutral session-level beginning document; no #0/unknown; supplementary and session Metadata folded/configurable; zero-round and standalone evidence preserved; ownership unchanged
- [ ] Compact outcome paths respect execution status/exit/duration independently and omit empty Outcome line
- [ ] Per-resource Metadata inside Flow; Copy scoped to active round; full-session export unchanged
- [ ] Cached composition/layout invalidated by snapshot/settings/disclosure/width/reveal; stable anchors
- [ ] Focused regression tests, formatting, full suite with --test-threads=4; private and larger performance measurements; before/after samples
- [ ] Report exact SHA, architecture, performance, verification, limitations; local commit only

## Plan / log

1. Extend Detail settings, session-level document and Flow composition anchors.
2. Correct compact execution outcome field filtering.
3. Add Flow rendering cache, navigation sync, anchors and UI.
4. Update/add regression tests, measure performance, full verification.
