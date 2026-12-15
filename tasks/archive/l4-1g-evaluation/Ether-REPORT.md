# L4.1g — Independent Implementation Evaluation

- Agent: Ether
- Started: 2026-12-15T20:31:43+08:00
- Completed: 2026-12-15T20:43:35+08:00
- Repository: https://github.com/black-ether/gevh
- Branch: `l4-1a-session-ownership`
- Evaluation revision: `a8619220a721dd95c7042c2cd0a975695ca7073f` (verified `git rev-parse HEAD`)
- Accepted baseline: `5bb511a46802f84957b74b178a89b186e7a562e7`
- Scope honoured: no production code modified, branch not merged, L4.2 not begun. The evaluation clone's working tree stayed clean; the only writes are this report and the task record.

## Executive verdict

**ACCEPT WITH NON-BLOCKING OBSERVATIONS**

No blocking defect was found. The ownership architecture is implemented as designed: session resources live solely on `SessionRecord`s in `Workspace`, presentation solely in `WindowState`, terminal placement is derived exclusively from explicit `TabKind::Shell(ShellId)` tabs, stored inspection targets are session-qualified with no cross-session fallback, and all four identity allocators are monotonic and never reuse ids. Regression behaviour matches the approved L4.1a–f changes; every changed test expectation traces to an approved milestone change. The L4.1f acceptance record's claims are accurate on counts, inventories, dumps and sizes, with three evidence-wording corrections recorded below (NB-6). L4.2 requires ordinary feature implementation, not architectural correction.

Note on provenance: `a861922` is source-identical to the L4.1f gate revision `bd5a5ef` — measured: `git diff bd5a5ef..a861922 -- src/ Cargo.toml` is empty (the two intervening commits are docs/evidence only), so the L4.1f Windows gate evidence legitimately applies to the evaluated revision.

## 1. Implementation correctness

Contracts verified in source (line numbers at `a861922`):

- **Identity allocation / no reuse.** `Sessions::allocate` is monotonic `checked_add`, panic on exhaustion (`src/app/workspace.rs:521-525`); same pattern for `ShellId` (`workspace.rs:176-182`), `TabId` (`src/app/window.rs:90-94`), `SessionViewId` (`src/session_view.rs:282-286`). No allocator decrements or recycles on removal. `Sessions::remove` also cleans the `by_recording` dedupe map (`workspace.rs:538-545`) — no stale dedupe entry.
- **Source representation.** One enum `SessionSource::{Demo, Static, Recorded, Live}` (`workspace.rs:855-868`) makes incompatible combinations (demo with reader, static import with playback) unrepresentable. The record owns source + one shared projection (`workspace.rs:560-575, 640-695`); views hold only `session: SessionId` plus inspection state (`src/session_view.rs:49ff`). `WindowState` owns no snapshot/reader/playback (`window.rs:14-22, 26-102`).
- **Registration.** `Workspace::register_live` (`workspace.rs:246-280`): canonical-path duplicate returns `Duplicate` before allocating; any live reader returns `Busy`; `debug_assert!(live_reader_count() <= 1)`. Canonical key via `canonical_recording_path` (`workspace.rs:471-476`).
- **No fallback resolution.** `Workspace::get` returns `None` for stale/unknown ids (`workspace.rs:438-441`); `target_event_index` / `resolve_target` resolve the target's session first and never fall back to monitored (`src/app/detail.rs:182-189, 240-256`). `detail_source_session` falls back to monitored only when no view exists at all (`detail.rs:193-197`).
- **No reader leak.** Removing/retiring a record drops its `LiveBinding`; `Reader::drop` drops the finish sender and joins the worker (`src/session/live.rs:192-199`), and the worker polls on a 150 ms `recv_timeout` (`live.rs:12, 138-145`), so the join is bounded. Placeholder retirement in `insert_session` (`workspace.rs:219-240`) uses the same drop path.
- **TabStrip invariants.** `push`/`insert` reject duplicate ids without mutation (`src/app/tab_strip.rs:145-165`); `activate` on a stale id is a no-op (`tab_strip.rs:168-175`); `remove` reassigns active to the taking-over neighbour (`tab_strip.rs:177-189`). Mouse hits now carry identity (`HitRects.tabs: Vec<(TabId, PaneId, Rect)>`, `src/app.rs:130`) and clicks re-check `strip.contains(tab)` before activating — strictly safer than the baseline's kind-based resolution.
- **Terminal placement.** Only `TabKind::Shell(ShellId)` tabs place a process; `shell_placed` / `detached_terminals` derive from `win.tabs` (`src/app/terminals.rs:22-44, 220-233`). `PtyTab.owner` is deleted; there is no second detached collection. `pump_shells` pumps all workspace shells including detached (`src/app.rs:1448-1454`); resize remains draw-driven and unchanged from baseline (`src/ui.rs:1452`, baseline `ui.rs:1269`).

## 2. Regression assessment

Intentional, approved changes (verified against task records, not just code):

- Closing a pane / layout replacement **detaches** pane-owned terminals instead of terminating them; closing a terminal tab still terminates. Approved in `tasks/archive/feat-terminal-detachment-recovery-1215-1543.md:16-22, 52-54` (L4.1d.2), covered by real-PTY tests in `src/app/detached_tests.rs` (619 lines).
- Detail targets session-qualified; pins retained (unresolved, not rebound) when their session is missing (L4.1b).
- Playback restart/seek scoped to views bound to the recorded session; single-session behaviour identical because `App::playback()` is `ws.current().playback()` (`src/app.rs:807-809`).
- Per-pane imported checks (bottom menu, System prompt scope, Detail Enter/`o`, animate) resolve through the receiving pane's own record (`src/app/input_key.rs:109, 431, 445, 532ff`; `App::pane_imported`, `app.rs:483ff`).

No accidental regressions found in: keyboard/mouse routing (remaining hunks are mechanical `layout→win.layout`, `views→win.views`, `shells→ws.shells` relocations, plus Esc/outside-click now also clearing the two new submenus); independent Session views (`App::session_view(pane)`, `app.rs:438-445`; `sync_session_views` GCs only unreferenced views); Detail Follow/Live/Pin mutual exclusion (`detail.rs:344-365`); layout persistence — format unchanged, legacy 4-field lines still load (`layout_tests::legacy_four_field_layouts_still_load`), validation-before-mutation preserved (whole file validated on a throwaway `App`, `src/app/persist.rs:356-385`, before `replace_layout`); invalid layouts change nothing (`detached_tests::invalid_layouts_leave_attached_and_detached_resources_unchanged`). `bsp.rs` loses only the dead `Layout::ratio_of_focused` (no callers at either revision; private module).

## 3. Test and verification integrity

### L4.1f record — verified

- Counts match `tasks/archive/l4-1f-final/test.log` exactly (lib 330 passed / 0 failed / 10 ignored of 340; main 4; `duration_terminal` 1).
- Inventory chain recomputed independently from each stage's archived `--list` file: 282 (baseline) → 291 → 300 → 302 → 315 → 319 → 329 → 340 → 340. Every stage's claimed delta matches. Net: +63 names, −5 names, and all 5 disappeared baseline names are renames (detachment semantics, `PtyTab.owner` removal, L4.1e retention), not deletions. No baseline test was silently dropped; assertion balance across migrated test files is neutral-to-positive.
- The one inverted expectation — `managed::tests::attaching_a_different_recording_drops_positions…` → `a_second_registration_keeps_existing_real_session_views_and_positions` — is the approved L4.1e retention change, documented in `feat-session-retention-discovery-1215-1648.md:193-195`, and the new body asserts the retained positions survive.
- New test files total 2,573 lines / 473 asserts (`workspace_tests` 346, `session_target_tests` 424, `retention_tests` 648, `tab_strip_tests` 409, `detached_tests` 619, `window_state_tests` 127) and exercise real contracts: matching activity ids in two records, removed-id-then-reallocate, canonical-path alias dedupe (`retention_tests.rs:373-405`), `ptr::eq` single-projection ownership (`workspace_tests.rs:254ff`), real PTYs for detachment. Caveat: several isolation tests use the test-only `Workspace::insert_synthetic` / `install_with_placeholders`, so they prove qualification logic, not a production multi-registration path (which L4.1 deliberately does not have).
- Benchmark dumps: all 8 files in `l4-1f-final/` are byte-identical to `l4-1a-baseline/` (SHA-256 recomputed), and I re-ran them at `a861922` (below) with the same result. Scope limit: the dumps are `bench --dump` frames of the demo/default workspace (`src/bin/bench.rs:116ff`) — they prove default/demo rendering is unchanged, not multi-session/picker/detached rendering.
- The 10 `#[ignore]` tests exist exactly as listed, prerequisites unchanged.

### Independent gate (this evaluation, Linux, measured)

Environment: Linux VM, rustc/cargo 1.100.0. Windows is the project's primary platform; see limitations.

| Gate | Result |
|---|---|
| `cargo fmt -- --check` | exit 0, empty diff |
| `cargo clippy --all-targets -- -D warnings` | exit 0 |
| `cargo build --release` | exit 0. Linux sizes (not comparable to the record's Windows sizes): `gevh` 3,677,984 B, `bench` 2,437,424 B |
| 8 `bench --dump` comparisons | all 8 SHA-256 hashes identical to `l4-1a-baseline/dump-baseline.sha256` |
| `cargo test --all-targets` | lib: 341 tests (Linux has +2 platform tests, −1 Windows-only vs the record's 340) — **313 passed / 18 failed / 10 ignored**; bins/inspect 0; main 4 passed; `duration_terminal` 1 failed. Every failure is the Linux PTY environment, proven against baseline below — not a regression |
| Baseline comparison (same VM) | At `5bb511a`: `shell_identity_tests` 5 passed / **6 failed — the identical 6 test names, identical "the shell never settled" blank-screen panic**; the 3 failing `layout_tests` shell-type tests and `managed::tests::growing_pty` also fail identically (0/4); `duration_terminal` (a ConPTY-named test) also fails identically. At `a861922` the isolated `shell_identity_tests` rerun reproduces exactly 5 passed / 6 failed, same names |

Failure classification, with evidence: 10 of the 18 lib failures are byte-for-byte the baseline failures on this VM. The remaining 8 are the new L4.1d.2 `detached_tests`, which cannot exist at baseline; all 8 fail at the same `wait_quiet` helper ("the shell never settled", blank screen, `detached_tests.rs:45`) whose identical failure at baseline is proven above, and all 8 passed in the L4.1f Windows gate. The `wait_quiet` helper's own comment frames it around ConPTY behaviour. I did not rerun the full suite repeatedly to chase a green result: one full run, plus targeted baseline/eval comparisons.

## 4. Public API changes and consequences

Crate is `publish = false` (`Cargo.toml`), consumed by its own bins, so impact is in-repo — but formally:

- **Additive:** `gevh::TabId` re-exported (`src/lib.rs:19`; the type is nameable, not externally constructible, `src/app/tab_strip.rs:18`).
- **Breaking (deliberate encapsulation):** `App`'s formerly public fields (`session`, `clock_ms`, `arrived`, `layout`, `kinds`, `shells`, `window_rows`, and the `pub(crate)` predecessors) are removed behind `pub(crate) ws` / `win` (`src/app.rs:254-262`), replaced by accessors (`demo_clock()`, `focused_pane()`, `has_terminals()`, …). `App::extra_session_tabs` return type changed `&[usize] → Vec<usize>` (`src/app/tabs.rs:182`). `Layout::ratio_of_focused` removed (private module, no external effect).
- In-repo consumers migrated: `src/bin/bench.rs`, `src/main.rs:424` (`app.shells.is_empty()` → `!app.has_terminals()`). CLI/flags, layout-file format and session-file formats unchanged. Acceptable for an unpublished crate; it would be a major-version break if the lib were published as-is.

## 5. Findings

### Blocking defects

None.

### Non-blocking observations

- **NB-1 — `TabStrip::retain` fallback contradicts its doc.** Doc promises the same neighbour fallback as `remove` (`tab_strip.rs:191-192`); implementation (`tab_strip.rs:193-215`) picks the kept tab at the active tab's index within the removed list. Counter-example: `[B, A(active), C]`, retain removing only `A` → activates `B`; `remove` would activate `C`. The invariant (active is always a surviving tab or `None`) is never violated; only which tab the user lands on after `terminate_terminal` / `drop_pending_shell_tabs` differs. Existing test (`tab_strip.rs:284`) covers only the case where both rules agree.
- **NB-2 — `replace_layout` does not clear `pending_shells`.** `src/app/persist.rs:474-488` clears tabs/details/answers/views/`session_focus` but not `pending_shells`, unlike the structural path (`src/app/panes.rs:174-175`). Orphaned reservations are never serialised or spawned, but built-in layout switches (`choose_layout`, `persist.rs:518`) never call `open_restored_terminals`, so stale reservations can linger indefinitely. Bounded, not corrupting.
- **NB-3 — `remove_session` monitored fallback is implicit, with a mode bug-in-waiting.** `workspace.rs:283-306`: removing the monitored record silently promotes the highest-id remaining record regardless of source/lifecycle; if none remain it allocates a fresh Demo hard-coded to `Mode::Live`, ignoring `App.mode` (e.g. Stress). Views/targets of the removed id are deliberately left unresolved and render safely. Also, removal synchronously joins a live reader thread on the UI thread — bounded (~150 ms poll + in-flight batch), not a leak.
- **NB-4 — `resolve_target` does not validate `DetailId::Input` pins.** `detail.rs:247-255`: only `Demo`/`Imported` arms check existence; a vanished `Input{round, source}` pin still resolves as `Some`. Downstream consumers re-validate (`detail.rs:186-188, 262-272`), so nothing renders wrong data, but `prepare_detail` (`detail.rs:258-285`) treats the pin as live and never clears it. State hygiene only.
- **NB-5 — `Discovery.enabled` is a cached derivation written in three places.** `workspace.rs:239`, `workspace.rs:299-301`, and manually after the in-place `begin_live` transform at `src/app/managed.rs:57` (`begin_live` itself, `workspace.rs:804-807`, updates neither it nor `recording_key`). A future `begin_live` caller that forgets the manual set will drift. Related, baseline-preserved: on `attach()` error, `register_live` still inserts the record as monitored, `Disconnected`, with its canonical key in `by_recording` (`workspace.rs:262-279`), so that path can never be re-registered in the workspace's lifetime — verified equivalent to baseline behaviour, not a regression.
- **NB-6 — L4.1f flake wording is partly overstated (evidence correction, not a code defect).** The record calls both failure classes "pre-existing PTY flakes". For `interrupting_one_terminal_leaves_the_other_alone` that is supported (identical panic recorded at L4.0e). For `detached_tests::wait_quiet` it is only partly supported: those tests are new in L4.1d.2 and cannot be pre-L4.1 flakes; what is pre-existing is the settle-failure mechanism/pattern (identical helper and panic at baseline in `shell_identity_tests.rs:47,60`, and the same failure hit detached tests during L4.1e). Correct classification: "known PTY settle-flake pattern, first observed in these new tests during L4.1e". Evidence gaps: the first L4.1f run's log was overwritten (admitted in the record; panic text survives only as prose), and `l4-1f-final/intermediate/targeted-rerun.log` is a cargo usage error, not a rerun (the valid reruns are `targeted-rerun-{1,2,3}.log`). Neither gap changes the outcome.
- **NB-7 — Gate evidence limits.** The L4.1f gate logs record `Finished …` lines, not exit codes, so exit-0 rests on the record's word; all gate evidence is Windows-only (sizes are `gevh.exe` figures). My Linux gate independently reproduces fmt/clippy/build/dumps, and test parity is established by the baseline comparison rather than a green Linux run.
- **NB-8 — Unreachable defensive branch in restore.** `persist.rs:435-437`: if `tab_ids.get(parsed_pane.active)` is `None` the pane is silently skipped (no strip) yet restore returns `Some(())`. I could not construct a reachable input (`TabSlot::parse` bounds-checks, `persist.rs:186-188`); flagged only because the failure mode would be silent if a future slot kind is added.

## 6. L4.2 readiness

Every restriction listed in the L4.1f record (`evl-l4-1f-acceptance-1215-2011.md`, "L4.2 prerequisites") was verified in source at the cited locations; the list is complete — no unlisted architectural blocker was found:

1. **Registration restrictions — confirmed.** `register_live` Busy guard + `debug_assert` (`workspace.rs:256-278`); `App::register` silently discards `Busy`/`Duplicate` (`src/app/managed.rs:98-108`) — outcome handling must be defined. Dedupe is already per-path.
2. **Discovery gating / single-winner — confirmed.** One workspace-wide `Discovery.enabled` bool (`workspace.rs:76-80`), scan restricted to `monitored_live_waiting_shell() -> Option<ShellId>` (`workspace.rs:358-372, 410-415`), `discovery::scan` takes `waiting: Option<ShellId>` and returns a scalar, `discovery::policy` is single-winner/ambiguity-skip (`src/app/discovery.rs:40-98`). L4.2 needs per-root gating, a waiting set, per-shell candidate association and per-root errors.
3. **Reader polling / scheduling — confirmed, and this is the sharpest item.** `Workspace::poll_live_readers` already iterates all records (`workspace.rs:377-408`), but `App::poll_managed` reaches it only when the *monitored* record has a live reader (`managed.rs:110-136`), and `App::next_wakeup` checks only the monitored record (`src/app.rs:1387-1391`). L4.2 cannot just lift the Busy gate: polling must become unconditional and wakeup any-reader.
4. **Monitored-session dependencies — confirmed.** The single `monitored` pointer drives demo accessors, playback transport (`src/app/playback.rs:39, 70, 151`, all keyed to `current_id()`), restart, new-tab allocation (`src/app/tabs.rs:219, 321, 351, 357`), restore binding (`persist.rs:391`) and discovery error routing. A retained non-monitored `Recorded` session cannot be controlled/seeked at all today. L4.2 needs explicit monitored-set / per-operation-target semantics — roughly 15 call sites currently follow "most recently registered" silently.
5. **Waiting-launch / placeholder handling — confirmed.** `insert_session` retires *every* demo and (for a real source) *every* waiting placeholder (`workspace.rs:218-241`), and `adopt_placeholders` rebinds all placeholder-qualified views/pins (`src/app.rs:734ff`). `App::attach_gev` overwrites the current record's source via `begin_live` (`managed.rs:51-56`); `register_live`'s `adopt_start` takes `previous` from the monitored record only (`workspace.rs:262-264`). Each must become per-shell/per-launch.
6. **Lifecycle transitions — confirmed.** `remove_session` fallback/demo-creation (NB-3) and record-drop as the only reader-stop mechanism need a defined multi-live removal policy.

**Classification: L4.2 is ordinary feature implementation** (registration policy, discovery policy/gating, polling/wakeup decoupling, monitored-pointer semantics, per-launch placeholder association) **on top of a sound ownership architecture — no further architectural correction is required**, provided item 4's monitored-pointer semantics are designed explicitly before the reader cap is lifted.

## 7. Environment and verification limitations

- Executed verification is Linux-only (this VM). The project's gate platform is Windows; the L4.1f Windows gate (330 passed / 0 failed) applies to this revision by the source-identity proof above, and my Linux failures are baseline-identical PTY-environment failures, but I did not myself execute a green full suite at `a861922` on any platform.
- Real-PTY behaviour (detachment survival, shell identity) is verified on Windows by the L4.1f evidence and by source inspection here; on this Linux VM those tests cannot settle a shell, at baseline or at the evaluated revision.
- No interactive/visual run was performed; rendering evidence is the headless `bench --dump` comparison (demo/default frames only, per §3).
- The 10 `#[ignore]` opt-in tests were not run (prerequisites unchanged).
- Source-inspection findings (NB-1…NB-5, NB-8) are from caller tracing and counter-example construction, not runtime reproduction.

## Final verdict

**ACCEPT WITH NON-BLOCKING OBSERVATIONS** — revision `a861922`.

## Original prompt (verbatim)

# L4.1g — Independent Implementation Evaluation

Repository: https://github.com/black-ether/gevh

Branch: `l4-1a-session-ownership`

Evaluation revision: `a861922`

Accepted pre-L4.1 baseline: `5bb511a`

## Objective

Independently evaluate the correctness, regression safety and verification integrity of the complete L4.1 implementation.

Review the entire branch against the accepted baseline, not merely the final acceptance report.

## 1. Implementation correctness

Audit:

- Session resource ownership and source representation.
- SessionId allocation, registration and removal.
- Session-qualified inspection targets.
- View-specific rendering, navigation and projection updates.
- WindowState extraction.
- Explicit TabStrip and TabId invariants.
- Terminal ownership and placement.
- Detachment, reattachment and termination.
- Retained session history and session selection.
- Discovery ownership and single-reader enforcement.

Investigate stale references, identity reuse, incorrect fallback resolution, resource leaks, duplicated state and lifecycle inconsistencies.

## 2. Regression audit

Compare the implementation against `5bb511a`.

Pay particular attention to:

- Keyboard and mouse routing.
- Independent Session view behavior.
- Detail Follow, Live and Pin semantics.
- Playback seek and restart.
- Layout persistence and legacy compatibility.
- Terminal input, output, resizing and process lifetime.
- Invalid layout restoration.
- Public API changes.

Distinguish intentional, approved behavior changes from accidental regressions.

## 3. Test and verification integrity

Review the milestone task records and final L4.1f acceptance evidence.

Verify:

- Existing test coverage was preserved or appropriately updated.
- Changed test expectations correspond to approved behavior changes.
- New ownership and isolation tests meaningfully exercise their stated contracts.
- Benchmark comparisons are valid.
- Test inventories and verification claims are accurate.

Run an independent verification gate where the environment permits:

- cargo test --all-targets
- cargo clippy --all-targets -- -D warnings
- cargo fmt -- --check
- cargo build --release
- Eight established benchmark dump comparisons

Account for known Linux/Windows differences and intermittent PTY failures.

Do not classify a failure as pre-existing without supporting baseline evidence. Do not repeatedly rerun complete suites merely to obtain a green result.

If execution is unavailable or restricted, state that explicitly and distinguish source-inspection findings from executed verification.

## 4. L4.2 readiness

Independently verify the remaining single-session restrictions identified in the L4.1f acceptance record.

Identify:

- Registration restrictions.
- Discovery gating and single-winner policy.
- Reader polling and scheduling assumptions.
- Monitored-session dependencies.
- Waiting-launch and placeholder handling.
- Lifecycle transitions that may interfere with concurrent readers.

Determine whether L4.2 requires ordinary feature implementation or further architectural correction.

## Deliverable

Produce an independent evaluation containing:

- Executive verdict.
- Findings with precise source references.
- Regression assessment.
- Test and verification assessment.
- Public API changes and their consequences.
- Blocking defects versus non-blocking observations.
- L4.2 prerequisites.
- Environment and verification limitations.

Final verdict:

ACCEPT / ACCEPT WITH NON-BLOCKING OBSERVATIONS / NOT YET

Evaluate revision `a861922` specifically.

Do not modify production code, merge the branch or begin L4.2.
