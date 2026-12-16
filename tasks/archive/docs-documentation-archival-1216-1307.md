# docs — documentation archival and final cleanup

- Agent: Coder S
- Started: 2026-12-16T13:07:40+08:00
- Completed: 2026-12-16T13:11:44+08:00

## Report

- Outcome: done.
- What changed: moved historical documents and assets into `tasks/archive/2026-12-16-d3-archived-docs/` (22 files, 543,093 bytes); removed historical sections from four active docs; removed two stale entries from MAP.md's docs index; marked documentation consolidation complete in PLAN.md.
- How: moved the root audits, R1 responsibility map, `docs/inference-dots/`, and the `docs/context-wall/wall-*.png` earlier-milestone captures; extracted the removed Detail/Context-wall sections with their images; rewrote relative links for the new locations.
- Verification: Markdown link and heading-anchor scan: active docs 12 files, 0 broken targets; D3 archive 7 Markdown files, 0 broken targets. All relocated assets present. Sizes below are LF-normalized text / raw binary bytes.
- Left over: existing archived task records still link to the pre-move locations and were intentionally left unmodified: `tasks/archive/2026-12-13-inference-dots.md` (2 links to `../docs/inference-dots/README.md`), `tasks/archive/refactor-r1-3-module-boundaries-1215-0148.md` (link to `../../docs/R1-RESPONSIBILITY-MAP.md#counting-conventions`). Line anchors (`#L...`) into the sibling `scripts/gev` checkout are historical and may have drifted.

Sizes:
- Active documentation (root Markdown plus `docs/`): 1,666,071 -> 1,126,222 bytes including the two archived root audits; 1,627,742 -> 1,126,222 bytes excluding them.
- PLAN.md 3,229 -> 3,219; MAP.md 11,324 -> 11,178.
- docs/SEMANTIC-ACTIVITY.md 12,049 -> 11,300; docs/ACTIVITY-DURATION.md 7,536 -> 6,576; docs/MODEL-RESPONSE-TIMING.md 6,080 -> 4,099; docs/context-wall/README.md 10,497 -> 8,628.

Archival location: `tasks/archive/2026-12-16-d3-archived-docs/`
- `README.md` — archive index.
- `MULTI-HARNESS-AUDIT.md` — preserved for future L5 live Codex integration reference.
- `SESSION-DATA-AUDIT.md`.
- `R1-RESPONSIBILITY-MAP.md` (link to the L4.1a record corrected to its archived path).
- `inference-dots/` — README with its 10 before/after PNGs; fixture links adjusted.
- `context-wall-earlier-milestone/` — the removed "Earlier milestone" section with its six `wall-*.png` images; fixture links adjusted.
- `detail-history.md` — the removed sections from SEMANTIC-ACTIVITY ("Before the corrections" framing), ACTIVITY-DURATION ("Historical Detail excerpts before G2") and MODEL-RESPONSE-TIMING ("Historical Detail examples before G2").

Link corrections in moved docs: `src/...` links now `../../../src/...`, sibling `../gev/...` links now `../../../../gev/...`; the five SESSION-DATA-AUDIT links to the sibling repo's evaluation file were pointed at its current `tasks/archive/...` location (all targets exist). Active docs: SEMANTIC-ACTIVITY's link to `inference-dots/README.md` and "Before the corrections" block removed; its "After the corrections" heading is now "Model, tool and shell"; the three other docs lost only their superseded sections. TERMINAL.md, DURATION-PROFILE.md and playback docs unchanged.

## Requirements

- [x] Historical documents and assets archived under `tasks/archive/` with the multi-harness audit preserved for L5 reference.
- [x] Superseded historical sections removed from the four listed docs; unique material and images kept together; no duplication of already-archived material.
- [x] Current references, user instructions and current screenshots kept; unaffected docs unchanged.
- [x] Affected links and MAP.md's documentation index updated without expanding descriptions; PLAN.md marks documentation consolidation complete with priorities unchanged.
- [x] Relative links, anchors and relocated assets verified; sizes, locations and unresolved issues reported; no production code/AGENTS/existing task records modified; committed locally, not pushed.

## Original prompt (verbatim)

# D3 — Documentation Archival and Final Cleanup

Follow AGENTS.md and the completed D0 audit.

Archive historical documents:

- MULTI-HARNESS-AUDIT.md
- SESSION-DATA-AUDIT.md
- docs/R1-RESPONSIBILITY-MAP.md
- docs/inference-dots/ visual review and associated assets

Preserve the multi-harness audit for future L5 reference.

Remove superseded historical sections from:

- docs/ACTIVITY-DURATION.md
- docs/MODEL-RESPONSE-TIMING.md
- docs/SEMANTIC-ACTIVITY.md
- docs/context-wall/README.md

Preserve unique historical material and associated images together under tasks/archive/. Do not duplicate material already archived.

Keep current technical references, user instructions and useful current screenshots. Leave TERMINAL.md, DURATION-PROFILE.md and playback documentation unchanged unless correcting affected links.

You are explicitly authorized to update affected documentation links and MAP.md's documentation index. Do not expand their descriptions.

Mark documentation consolidation complete in PLAN.md without changing development priorities.

Verify relative links, anchors and relocated assets. Report before/after active documentation sizes, archival locations and unresolved issues.

Do not modify production code, AGENTS.md or existing historical task records.

No code tests required. Commit locally. Do not push.
