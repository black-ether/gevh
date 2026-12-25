Agent: DeepSeek-V4.1-Flash-1214 (pi coding agent)
Start time: 2026-12-25T17:57:52+08:00
End time: 2026-12-25T18:15:57+08:00

- Outcome: done. Wall mode labels now select their exact mode directly, the modes display and cycle in Turn, Round, Execution, Context order, and number keys 1-4 select the corresponding mode only while a Session wall has keyboard focus. Clicking or pressing the number for an already selected mode changes nothing; per-view and per-mode inspection state, selection mapping, pinning and follow behavior are preserved. Investigation and implementation are recorded below; changes are committed locally with no push or merge.

## Requirements checklist

- [x] Record exact completed Q5.4c baseline revision and establish before-state defect evidence for wall mode label clicks.
- [x] Fix direct mouse selection of wall mode labels: clicking each label selects that exact mode; clicking already-selected mode changes nothing; preserve independent per-mode selection, navigation, pinning and follow behavior.
- [x] Arrange display order as Turn, Round, Execution, Context.
- [x] Bind number keys 1-4 directly to the corresponding modes when the Session wall has keyboard focus; do not intercept numeric input for terminals, Notepad, search fields or other text inputs.
- [x] Check existing shortcut conflicts, mouse hit regions, mode cycling and persisted mode identities; do not reinterpret saved mode values for the new display order.
- [x] Add regression coverage for direct label selection, ordering, shortcuts, focus/text input isolation and mode cycling/persistence where applicable.
- [x] Keep implementation and investigation findings in the primary Flowork task record; no supplementary docs or unrelated documentation changes.
- [x] Run focused and applicable verification, commit locally without pushing or merging.

## What changed

- `src/ui.rs`, `src/app.rs`: mode controls now record one hit rectangle per rendered mode label (`mode_buttons: Vec<(PaneId, Rect, WallMode)>`) with exact label bounds and separator gaps instead of one whole-control rectangle.
- `src/app/input_mouse.rs`: mode label clicks dispatch `switch_wall_mode_in` for the clicked label's mode instead of cycling with `toggle_wall_in`; clicking the selected label is a no-op in mode switching while still focusing and noting Session input.
- `src/session_view.rs`: `WallMode::ALL` is now `[Turn, Round, Execution, Context]` for display, number-key mapping and cycling; added `WallMode::from_digit`. Enum variant declaration, ordering derives, default `Round` and all saved-value mappings were left intact.
- `src/shortcuts.rs`, `src/app/input_key.rs`: added Local shortcuts `1`-`4` labelled `Show Turn wall`, `Show Round wall`, `Show Execution wall`, `Show Context wall`; local key handling switches the focused Session wall view to `WallMode::from_digit` only for `Wall`/`SessionTab` panes. Existing early dispatch keeps terminals, Notepad, search, prompts and modal text inputs consuming their numeric characters first.
- Tests updated/added in `src/app/wall_mode_tests.rs`, `src/session_view.rs`, `src/app/test_support.rs`, and affected test setup/expectations (`src/app/view_tests.rs`, `src/app/viewport_tests.rs`, `src/app/playback_tests.rs`, `src/app/flow_detail_tests.rs`, `src/app/managed.rs`, `src/context/tests.rs`, `src/ui.rs`). Added regressions for direct per-label mouse selection, selected-label no-op, display order and label text, per-view/per-mode state preservation, number keys with wall focus only, local shortcut/lack of conflicts/rebinding, preservation of editable text/search/terminal input, and existing appearance/layout preference compatibility.

## How

- **Baseline identity.** Completed Q5.4c implementation revision is `9c78be63e3054b712e19e877c05df945442c1d9e`; its closing documentation record and the exact starting HEAD were `2cfd3d412a63741f2baa6aa9e695c4a00eb15976` on `q5-architecture`. `git diff 9c78be6..2cfd3d4 -- src tests` was empty, so production code and tests matched the completed Q5.4c implementation at start; the working tree was clean.
- **Before-state defect evidence.** A temporary baseline probe at `2cfd3d4` clicked the Execution label region of the rendered `Round / Context / Turn / Execution` control; `toggle_wall_in` ignored the x coordinate and changed Round to Context instead of Execution, failing as expected (`../scratch/gevh/wall-interaction-baseline.log`). The probe was replaced by final regressions.
- **Investigation findings.** The old UI recorded a single whole-control rectangle and mouse input always called `toggle_wall_in`, so label identity and separators were not represented. No existing Global/Local/Prompt/Shared shortcut used number keys 1-4; Settings numeric keys are consumed in the modal earlier, and tab-menu digits are already scoped to that menu. Numeric input paths for terminals (`kind_is_shell` early send), Notepad editing, session/Notepad search fields, System prompts, rename/export/custom prompts and open menus are all dispatched before Local shortcuts. Mode order affected only `WallMode::ALL` (rendering, cycle helper, slot/state iteration); the enum variant declaration and derived ordering were not reordered. Layout persistence stores tab kinds, not wall modes. Appearance persistence uses named keys `execution_size` (Round compatibility) and `context_size` (Context); restore and serialization continue to map by key, not by display index, and the existing compatibility test remains green without reinterpreting saved values.
- **Implementation.** The renderer iterates the chosen full/short/tiny labels in `WallMode::ALL` order, records each label's exact rectangle, and still renders the same spans and active styling. Mouse hit-testing resolves the matched label to its stored `WallMode` and routes through the existing `switch_wall_mode_in` path, preserving selection identity mapping, saved per-mode positions, geometry, pin/follow behavior and independent views. Number shortcuts are Local bindings resolved through the existing shortcut system; the new key arm is guarded to Session wall panes and maps `from_digit` through `WallMode::ALL`, so pressing a selected mode's number also leaves state unchanged. Cycle helpers used only by tests keep `#[cfg_attr(not(test), allow(dead_code))]` to avoid new non-test dead-code warnings.

## Verification

- Focused regression: `cargo test --jobs 1 --lib app::wall_mode_tests -- --test-threads=1` — 10 passed / 0 failed (log `../scratch/gevh/wall-interaction-focused2.log`).
- Complete serial Windows regression suite (final revision): `cargo test --all-targets --jobs 1 -- --test-threads=1` — lib 1,086 passed / 0 failed / 24 ignored (252.49 s), main 10 passed / 0 failed, `duration_terminal` 1 passed / 0 failed, bench/inspect 0 failed; status 0 (log `../scratch/gevh/wall-interaction-full-final.log`).
- Static checks: `cargo clippy --all-targets --jobs 1` status 0; no diagnostics in changed code, only pre-existing repository warnings in untouched modules/tests (log `../scratch/gevh/wall-interaction-clippy2.log`). `git diff --check` clean. `rustfmt --edition 2021 --config skip_children=true --check` clean for all changed files except pre-existing formatting differences in untouched regions of `src/app.rs`, `src/app/input_mouse.rs` and `src/ui.rs`; no unrelated formatting cleanup was committed.
- Scope/cleanup: only implementation files, tests and this primary task record were changed; no documentation was created or modified. Retained verification logs under `../scratch/gevh/` total 152 KB; intermediate failed/obsolete logs were removed. No push or merge was performed.

## Left over

- None for this task. Pre-existing repository clippy/fmt debt and unrelated documentation remain untouched per scope constraints.

## Original prompt
Q5.4c-C1a — Wall Interaction Corrections

Follow Flowork.

Repository: black-ether/gevh
Branch: q5-architecture

Use the completed Q5.4c implementation as the baseline. Record its exact revision.

1. Direct mouse selection

Clicking a wall mode label currently cycles to the next mode instead of selecting the clicked mode.

Correct the hit-testing and event dispatch so that each mode label directly selects its corresponding mode.

Clicking the already selected mode must not change the mode.

Preserve independent per-mode selection, navigation, pinning and follow behavior.

2. Mode ordering and keyboard shortcuts

Arrange the wall modes in this order:

Turn

Round

Execution

Context

Assign number keys 1–4 to directly select the corresponding modes when the Session wall has keyboard focus.

Do not intercept numeric input intended for terminals, Notepad, search fields or other text inputs.

Check existing shortcut conflicts, mouse hit regions, mode cycling and persisted mode identities.

Do not reinterpret existing saved mode values because of the new display order.

Keep implementation and investigation findings in the primary Flowork task record.

Do not create supplementary documentation or modify unrelated documentation.

Commit locally. Do not push or merge.