# fix-inference-round-detail-1220-1619

- Agent: DeepSeek-V4.1-Flash-1214 (pi)
- Started: 2026-12-20 16:19 +0800
- Completed: 2026-12-20 17:12 +0800

## Report

- Outcome: done.
- Implementation SHA: `83bdb717cf4edcb51791c90c311f5b618743ae97` (implementation commit `83bdb717cf4edcb51791c90c311f5b618743ae97`; the closing commit records this final report and archives the task).
- What changed: Round Detail is now a strictly inference-oriented document: newly consumed inputs first, then recorded model outputs in order (Thinking, Progress, Actions, Final answer); retained history/Previous Context, original invocation wrappers, raw execution metadata, retained inputs and repeated provenance are absent from the ordinary document and remain in Context/Metadata; actions use compact operation presentation plus compact outcome summaries and never append full tool result payloads; results are placed at the consuming inference through shared resource relationships, with separate originating-execution and consuming-inference attribution and explicit Recorded/Inferred/Ambiguous states; usage-only Round 7 exposes the sleep result as a newly consumed Inferred input while Round 8 starts with Steering and retains the sleep result only in context; Round Copy follows the same boundaries; removed initial routine harness metadata from default Round Detail while keeping newly introduced harness input and Metadata/Context access.
- How: added shared consumption projection (`RoundProjection.consumed_inputs`, `result_consumptions`) in `src/session/projection.rs`, public `ConsumptionAttribution` in `src/session/model.rs`, `ConsumedInput`/`RoundResource::consumed_inputs()` in `src/session/access.rs`, and `ResultConsumption`/`ExecutionResource::result_consumers()`, `consuming_rounds()`, `result_consumption_ambiguous()` in `src/session/hierarchy.rs`. `src/session/document.rs` now renders `document::round` from inputs first and output children second, removes Previous Context/Original invocation·raw/result payloads from actions, keeps compact outcome gating and failure/unsupported/ambiguity indicators, and skips initial routine harness input. `src/session/markdown.rs` keeps comprehensive metadata copy (round input content, observed command content, original execution content, original invocation raw, execution/unresolved result raw) while ordinary copy uses the same compact document. No reducer, recording format, count/identity, steering ownership, execution ownership, Context projection, or chronological export changes.
- Before/after summary: Round 1/6/8/9/16/44/45 actions changed from `Exit ... · Recorded/Inferred` and occasional appended `Result` sections to `Outcome · ...` summaries; Round 7 gained `Result · Inferred` with `Sleep completed.` and moved `Response content unavailable` to the output position; Round 8 starts with `## Steering`; Round 3 and Round 2 result payloads remain only in the consuming Round input; full result payload duplication across consecutive rounds is demonstrated below (boundary fixture: before Round 1 action `Result` + Round 2 input `Result`; after Round 1 `Outcome · Unresolved` and payload only in Round 2 input).
- Relationship representation:
  - Originating execution remains `ExecutionResource::round()`/`round_id()` from the recorded parent link (sleep execution stays owned by Round 6; 39 executions and 41 native commands unchanged).
  - Consuming inference is a separate relationship exposed as `ExecutionResource::result_consumers() -> Vec<ResultConsumption>` and `consuming_rounds()`, and `RoundResource::consumed_inputs() -> impl Iterator<Item = ConsumedInput>`. `ResultConsumption::round()/round_id()/attribution()/result_line()` preserves `Recorded` (result is present in the round's recorded/sampled input list), `Inferred` (usage-only round whose recorded `token_usage_record` follows the preceding round's uniquely attributed execution result), or `Ambiguous` (multiple possible consumers/conflicting evidence; no round assigned). `ConsumedInput::attribution()/evidence()/origin_execution_id()/recorded_input_index()` expose the same distinction; inferred consumption has no fabricated recorded input occurrence and reports `Evidence::Inferred`.
  - Narrow inference rule: only an immediately preceding round's uniquely owned execution result recorded before a usage-only round's recorded accounting is inferred as that round's consumed input. No unconditional adjacency rule; delayed results stay fresh in whichever later round records them; results with no consuming inference keep no consumer relation and remain in Metadata/original execution evidence; ambiguous cases expose `ConsumptionAttribution::Ambiguous` with `round() == None` and are not assigned to a round.
- Tool result placement: a result occurrence produced by an execution is matched to the first consuming inference that has it as a fresh recorded input (or the narrow usage-only inferred case); later rounds treat it as retained (from earlier input/output identity or prior consumer relation) and Context mode retains it. Full payloads are rendered only in the consuming inference's input section (or metadata/original execution evidence when unconsumed); actions never append them.
- Access paths: Previous/retained context via Context mode (`Context` wall/dot or `SessionAccess::markdown_context*` / `RoundResource::inputs()`); original invocation/raw evidence via Detail **Metadata** (`Enter`, `execution::round_metadata`, raw records and Original execution/invocation sections) and Metadata Copy (`round_document_activity`); supplementary evidence via existing dedicated Supplementary Detail target/document; chronological export `markdown_execution()` unchanged.
- Playback/live ingestion: no separate projection; all relationships are built from the installed snapshot prefix. At seek before the usage-only accounting line, the result has no inferred consumer; when the accounting line arrives, Round 7 exposes `Result · Inferred`; forward seek/backend seek rebuild the same projection; live replacement resets the semantic projection cache. Result reveal and compact outcome summaries remain gated by existing timings/source lines (partial reveal, pause, resume, forward/backward seek, live snapshot replacement covered by playback tests); full result payloads are no longer displayed in actions, so they cannot leak future completion text. Compact outcome summaries are gated on the result/native source line and output units and stay hidden until evidence/reveal is available.
- Invariants: private reference remains 45 rounds, Turn distribution 21/3/11/10, 39 executions, 41 native commands, existing round/execution IDs (unchanged reducer/identity code), no separate steering brick, aggregate usage summary complete for 45/45 rounds and Round 45 tokens 106916/106368/65 unchanged, original execution evidence preserved in Metadata. Deterministic Codex and gev direct/NEED fixtures verified.
- Regression results: formatted clean (`cargo fmt --all -- --check`). Focused runs: `round_` 51 passed/3 ignored; `session::hierarchy::tests` 47 passed/1 ignored; `app::content_access_tests` 19 passed; `app::playback_tests` 18 passed/2 ignored; `ui::tests` 20 passed. Private reference focused: `private_reference_round_wall_and_detail`, `private_reference_round_scope_input_attribution_and_context_fallback`, `private_reference_compact_round_presentation`, `private_reference_hierarchy_coverage` passed with `GEVH_REFERENCE` set. Full suite `cargo test --all-targets -- --test-threads=4` passed: lib 668 passed/17 ignored; bin main 9 passed; duration_terminal 1 passed; all targets 0 failures.
- Verification details: added deterministic regressions in `src/session/hierarchy/tests.rs` for ordinary input→action→next-round result, multiple executions consumed by one round, delayed result not consumed by the immediately following round, yielded commands and polling, usage-only consuming round, result with no consuming inference, ambiguous consumption, newly introduced harness input/routine harness metadata, gev direct/NEED native structure and retained history; updated playback regressions for inferred result attribution before/after usage line and backward seek; updated app copy/metadata/context/disclosure tests and added exact copy/metadata/unavailable-response tests in `src/app/round_detail_tests.rs`.
- Left over: manual interactive Windows TUI visual inspection was not run (headless UI tests and private reference checks cover rendering; manual commands below). Pre-existing ignored stale private playback test `app::playback_tests::private_reference_walls_and_live_detail` still asserts the old pre-Round-wall `Session · 89/171 (52%)` string and fails when explicitly run with `GEVH_REFERENCE`; unchanged by this task (same as C2). The full non-ignored suite passes; two pre-existing PTY/shell environment tests (`detached_tests::process_and_output_survive_detachment_and_reattachment_recovers_the_terminal`, `shell_identity_tests::terminals_in_two_panes_keep_working_directory_and_environment_separate`) were flaky once under PowerShell profile startup timing, then passed on the final full run. No Turn/Execution wall, brief export, Context redesign, new glyphs, dependencies, recording-format, or terminal changes; no push/merge.

### 1. Exact implementation SHA

`83bdb717cf4edcb51791c90c311f5b618743ae97` (implementation commit; closing archive report commit follows it and records this SHA).

### 2. Final Round presentation contract

`Round Detail = header (Turn/Round identity + response status; one primary duration with recorded/inferred distinction; input/cached input/output tokens) → newly consumed inputs in recorded semantic order (User, Steering, Result, newly introduced harness input; routine initial harness metadata excluded; inferred consumption marked) → recorded model outputs in chronological order (Thinking, Progress, Actions/Executions with compact structured operations and outcome summaries, Final Answer); unavailable response shown in output position. Retained history and Previous Context, original invocation wrappers, raw execution metadata, repeated evidence provenance and duplicate result payloads are outside the default document.`

### 3. Consecutive-round before/after rendered Detail samples

### Rounds 1–3 (consecutive)

Round 1 — before:
```markdown
- Turn 01 · Round 01 · Response recorded
- Duration · ≈2.909 s · Inferred
- Tokens · 19382 input · 11776 cached input · 82 output

## User

make the bottom bar display three dropdown, clean the other metrics expect the text-emoji one. 
1.provider(Ollama,OpenAI..)
2.model(--)
3.profile(p1,p2,p3)

## Progress

I’ll find the bottom bar and update it to show provider, model, and profile dropdowns, keeping the text/emoji metric.

## Execution · exec

```bash
git status --short; Get-Content MAP.md; rg -n '^status:' tasks -g index.md
```

- Exit 0 · Completed · 1.320 s · Recorded
```

Round 1 — after:
```markdown
- Turn 01 · Round 01 · Response recorded
- Duration · ≈2.909 s · Inferred
- Tokens · 19382 input · 11776 cached input · 82 output

## User

make the bottom bar display three dropdown, clean the other metrics expect the text-emoji one. 
1.provider(Ollama,OpenAI..)
2.model(--)
3.profile(p1,p2,p3)

## Progress

I’ll find the bottom bar and update it to show provider, model, and profile dropdowns, keeping the text/emoji metric.

## Execution · exec

```bash
git status --short; Get-Content MAP.md; rg -n '^status:' tasks -g index.md
```

- Outcome · Exit 0 · Completed · 1.320 s
```

Round 2 — before:
```markdown
- Turn 01 · Round 02 · Response recorded
- Duration · ≈3.808 s · Inferred
- Tokens · 21819 input · 19328 cached input · 104 output

## Execution · request_user_input_async

## Question

- `Question`: There are several active tasks and existing edits in this repo. Should I handle this bottom-bar change as a separate task, leaving those edits intact?
- `Option`: Create a separate bottom-bar task
- `Option`: Use an existing task (name it)
- Question · Accepted · accepted true · answered no
```

Round 2 — after:
```markdown
- Turn 01 · Round 02 · Response recorded
- Duration · ≈3.808 s · Inferred
- Tokens · 21819 input · 19328 cached input · 104 output

## Execution · request_user_input_async

## Question

- `Question`: There are several active tasks and existing edits in this repo. Should I handle this bottom-bar change as a separate task, leaving those edits intact?
- `Option`: Create a separate bottom-bar task
- `Option`: Use an existing task (name it)
- Question · Accepted · accepted true · answered no
```

Round 3 — before:
```markdown
- Turn 01 · Round 03 · Response recorded
- Duration · ≈3.388 s · Inferred
- Tokens · 21941 input · 21760 cached input · 104 output

## Result

```text
{
  "accepted": true
}
```

## Execution · exec

```bash
rg -n 'footer|bottom_bar|status_bar|metrics|Emoji|emoji' src/ui.rs src/app.rs; Get-Content tasks/2026-12-12-h1-1/notes.md -Tail 30; Get-Content tasks/2026-12-12-h1-3/notes.md -Tail 20; git log -5 --oneline
```

- Exit 0 · Completed · 1.279 s · Recorded
```

Round 3 — after:
```markdown
- Turn 01 · Round 03 · Response recorded
- Duration · ≈3.388 s · Inferred
- Tokens · 21941 input · 21760 cached input · 104 output

## Result

```text
{
  "accepted": true
}
```

## Execution · exec

```bash
rg -n 'footer|bottom_bar|status_bar|metrics|Emoji|emoji' src/ui.rs src/app.rs; Get-Content tasks/2026-12-12-h1-1/notes.md -Tail 30; Get-Content tasks/2026-12-12-h1-3/notes.md -Tail 20; git log -5 --oneline
```

- Outcome · Exit 0 · Completed · 1.279 s
```

### Rounds 6–9 (sleep/wake-up, usage-only Round 7, steering Round 8)

Round 6 — before:
```markdown
- Turn 01 · Round 06 · Response recorded
- Duration · ≈4.396 s · Inferred
- Tokens · 30555 input · 27776 cached input · 109 output

## Progress

The bottom bar currently shows runtime statistics; the text/emoji label is separate from the system metrics at the top. I’ll replace the bottom statistics with the three selectors and keep the top bar as it is. Provider and profile selections will be local UI state, with model showing `--`, since this app uses synthetic model data.

## Execution · sleep

## Sleep

- Requested · 20.000 s
- Completed · 20.015 s
```

Round 6 — after:
```markdown
- Turn 01 · Round 06 · Response recorded
- Duration · ≈4.396 s · Inferred
- Tokens · 30555 input · 27776 cached input · 109 output

## Progress

The bottom bar currently shows runtime statistics; the text/emoji label is separate from the system metrics at the top. I’ll replace the bottom statistics with the three selectors and keep the top bar as it is. Provider and profile selections will be local UI state, with model showing `--`, since this app uses synthetic model data.

## Execution · sleep

## Sleep

- Requested · 20.000 s
- Completed · 20.015 s
```

Round 7 — before:
```markdown
- Turn 01 · Round 07 · Response unavailable
- Duration · Unavailable
- Tokens · 30687 input · 30464 cached input · 1 output
- Response content unavailable
```

Round 7 — after:
```markdown
- Turn 01 · Round 07 · Response unavailable
- Duration · Unavailable
- Tokens · 30687 input · 30464 cached input · 1 output

## Result · Inferred

```text
Wall time: 20.0159 seconds
Sleep completed.
```

- Response content unavailable
```

Round 8 — before:
```markdown
- Turn 01 · Round 08 · Response recorded
- Duration · ≈5.386 s · Inferred
- Tokens · 30709 input · 30464 cached input · 189 output

## Steering

yes, start as a new task and mark the other tasks as done, and archive them

## Progress

I’ll create a new bottom-bar task and mark the other open tasks done and archive them, as requested. I’ll leave the existing source edits intact and commit only this work.

## Execution · exec

```bash
Get-Content src/app.rs -TotalCount 85; Get-Content src/app.rs | Select-Object -Skip 1176 -First 35; Get-Content src/app.rs | Select-Object -Skip 1850 -First 70; Get-Content src/app.rs | Select-Object -Skip 2290 -First 40; Get-ChildItem tasks -Directory | Select-Object -ExpandProperty Name; git log -20 --format='%s%n%b'
```

- Exit 0 · Completed · 1.307 s · Recorded
```

Round 8 — after:
```markdown
- Turn 01 · Round 08 · Response recorded
- Duration · ≈5.386 s · Inferred
- Tokens · 30709 input · 30464 cached input · 189 output

## Steering

yes, start as a new task and mark the other tasks as done, and archive them

## Progress

I’ll create a new bottom-bar task and mark the other open tasks done and archive them, as requested. I’ll leave the existing source edits intact and commit only this work.

## Execution · exec

```bash
Get-Content src/app.rs -TotalCount 85; Get-Content src/app.rs | Select-Object -Skip 1176 -First 35; Get-Content src/app.rs | Select-Object -Skip 1850 -First 70; Get-Content src/app.rs | Select-Object -Skip 2290 -First 40; Get-ChildItem tasks -Directory | Select-Object -ExpandProperty Name; git log -20 --format='%s%n%b'
```

- Outcome · Exit 0 · Completed · 1.307 s
```

Round 9 — before:
```markdown
- Turn 01 · Round 09 · Response recorded
- Duration · ≈18.011 s · Inferred
- Tokens · 33748 input · 30720 cached input · 821 output

## Execution · exec

```bash
@'
from pathlib import Path
import subprocess
root=Path.cwd()
base=subprocess.check_output(['git','rev-parse','--short','HEAD'],text=True).strip()
for folder in (root/'tasks').iterdir():
    if not folder.is_dir() or folder.name=='archive': continue
    index=folder/'index.md'
    content=index.read_text()
    import re
    content=re.sub(r'^status: .*$', 'status: done', content, flags=re.M)
    index.write_text(content)
    with (folder/'notes.md').open('a') as out: out.write('\n- 2026-12-12: User marked this task done and requested archival.\n')
    dest=root/'tasks/archive'/folder.name
    assert not dest.exists() and folder.resolve().is_relative_to(root/'tasks')
    folder.rename(dest)
task=root/'tasks/2026-12-12-bottom-bar'
task.mkdir()
(task/'R1.md').write_text('# R1 — 2026-12-12\n\nmake the bottom bar display three dropdown, clean the other metrics expect the text-emoji one. \n1.provider(Ollama,OpenAI..)\n2.model(--)\n3.profile(p1,p2,p3)\n')
(task/'R2.md').write_text('# R2 — 2026-12-12\n\nyes, start as a new task and mark the other tasks as done, and archive them\n')
(task/'index.md').write_text(f'''---
id: bottom-bar
status: active
base: {base}
revision: 1
requests: [R1, R2]
evaluation: not-needed
related: []
---

# Interpretation (current)

Scope: Replace bottom runtime metrics with provider, model, and profile dropdowns; preserve text/emoji indicator; archive other open tasks at user direction.
Out of scope: Live provider integration, model discovery, persisted selections, top system metrics.
Assumptions: Providers are Ollama and OpenAI; model is a selectable -- placeholder; profiles are p1, p2, p3.
Done when: All three selectors open, accept mouse and keyboard choices, dismiss cleanly, fit a 40-column terminal, and old bottom metrics are absent.

# Plan

- [ ] G1 (R1,R2): Replace bottom metrics with dropdown controls and archive accepted tasks
  - [ ] S1: Archive existing tasks as requested and implement selectors using rendered hit rectangles.
  - [ ] S2: Add rendering and interaction regression coverage, run affected package checks, and commit only task changes.

# Close-out
''')
(task/'notes.md').write_text('- 2026-12-12 [G1]: Pre-existing edits in .gitignore, AGENTS.md, src/app.rs, src/data.rs, src/shortcuts.rs and docs deletions are excluded. No remote is configured. Existing group trailers match their task records.\n')
(root/'target/bottom-bar-app-before.rs').write_bytes((root/'src/app.rs').read_bytes())
'@ | python -
```

- Exit 0 · Completed · 1.366 s · Recorded
```

Round 9 — after:
```markdown
- Turn 01 · Round 09 · Response recorded
- Duration · ≈18.011 s · Inferred
- Tokens · 33748 input · 30720 cached input · 821 output

## Execution · exec

```bash
@'
from pathlib import Path
import subprocess
root=Path.cwd()
base=subprocess.check_output(['git','rev-parse','--short','HEAD'],text=True).strip()
for folder in (root/'tasks').iterdir():
    if not folder.is_dir() or folder.name=='archive': continue
    index=folder/'index.md'
    content=index.read_text()
    import re
    content=re.sub(r'^status: .*$', 'status: done', content, flags=re.M)
    index.write_text(content)
    with (folder/'notes.md').open('a') as out: out.write('\n- 2026-12-12: User marked this task done and requested archival.\n')
    dest=root/'tasks/archive'/folder.name
    assert not dest.exists() and folder.resolve().is_relative_to(root/'tasks')
    folder.rename(dest)
task=root/'tasks/2026-12-12-bottom-bar'
task.mkdir()
(task/'R1.md').write_text('# R1 — 2026-12-12\n\nmake the bottom bar display three dropdown, clean the other metrics expect the text-emoji one. \n1.provider(Ollama,OpenAI..)\n2.model(--)\n3.profile(p1,p2,p3)\n')
(task/'R2.md').write_text('# R2 — 2026-12-12\n\nyes, start as a new task and mark the other tasks as done, and archive them\n')
(task/'index.md').write_text(f'''---
id: bottom-bar
status: active
base: {base}
revision: 1
requests: [R1, R2]
evaluation: not-needed
related: []
---

# Interpretation (current)

Scope: Replace bottom runtime metrics with provider, model, and profile dropdowns; preserve text/emoji indicator; archive other open tasks at user direction.
Out of scope: Live provider integration, model discovery, persisted selections, top system metrics.
Assumptions: Providers are Ollama and OpenAI; model is a selectable -- placeholder; profiles are p1, p2, p3.
Done when: All three selectors open, accept mouse and keyboard choices, dismiss cleanly, fit a 40-column terminal, and old bottom metrics are absent.

# Plan

- [ ] G1 (R1,R2): Replace bottom metrics with dropdown controls and archive accepted tasks
  - [ ] S1: Archive existing tasks as requested and implement selectors using rendered hit rectangles.
  - [ ] S2: Add rendering and interaction regression coverage, run affected package checks, and commit only task changes.

# Close-out
''')
(task/'notes.md').write_text('- 2026-12-12 [G1]: Pre-existing edits in .gitignore, AGENTS.md, src/app.rs, src/data.rs, src/shortcuts.rs and docs deletions are excluded. No remote is configured. Existing group trailers match their task records.\n')
(root/'target/bottom-bar-app-before.rs').write_bytes((root/'src/app.rs').read_bytes())
'@ | python -
```

- Outcome · Exit 0 · Completed · 1.366 s
```

### Rounds 38–39 (audited steering boundary)

Round 38 — before:
```markdown
- Turn 04 · Round 38 · Response recorded
- Duration · Unavailable
- Tokens · 94412 input · 92288 cached input · 1684 output
```

Round 38 — after:
```markdown
- Turn 04 · Round 38 · Response recorded
- Duration · Unavailable
- Tokens · 94412 input · 92288 cached input · 1684 output
```

Round 39 — before:
```markdown
- Turn 04 · Round 39 · Response recorded
- Duration · ≈45.119 s · Inferred
- Tokens · 94540 input · 94208 cached input · 2176 output

## Steering

check the code as well not just the ui

## Progress

I’ll remove the backing `status_msg` field, its assignments and formatting, and the status-row test as well. Dedicated error messages in input dialogs will stay.

## Execution · exec

```bash
@'
from pathlib import Path
import subprocess
folder=Path('tasks/2026-12-12-status-line-removal');folder.mkdir()
(folder/'R1.md').write_text('# R1 — 2026-12-12\n\ni see a small status line on top of the bottom bar, could it be removed?\n')
(folder/'R2.md').write_text('# R2 — 2026-12-12\n\ncheck the code as well not just the ui\n')
(folder/'index.md').write_text('''---
id: status-line-removal
status: active
base: '''+subprocess.check_output(['git','rev-parse','--short','HEAD'],text=True).strip()+'''
revision: 1
requests: [R1, R2]
evaluation: not-needed
related: [bottom-bar, bottom-bar-cleanup]
---

# Interpretation (current)

Scope: Remove the extra status row and all status-message state, formatting, assignments, and redraw bookkeeping. Keep dropdowns, shortcut hints, top metrics, and dedicated dialog validation errors.
Out of scope: Other existing source edits and changes to provider integration.
Assumptions: Operations previously reported only through the status line become best effort without a status message; dedicated dialog errors remain.
Done when: No status row consumes terminal space after startup or actions, no status_msg references remain, and affected tests and checks pass.

# Plan

- [ ] G1 (R1,R2): Remove the status line and its backing code
  - [ ] S1: Remove rendering, status state and producers, obsolete redraws, and status-only locals; update documentation.
  - [ ] S2: Replace obsolete status tests with row-allocation regression coverage, verify source references and affected targets, and commit isolated changes.

# Close-out
''')
(folder/'notes.md').write_text('- 2026-12-12 [G1]: Linked prior tasks remain awaiting evaluation. Prior group trailers match their records. Existing edits to src/app.rs, src/data.rs, src/shortcuts.rs, instructions/ignore files and docs deletions remain outside this commit. No Git remote is configured.\n')
Path('target/status-line-app-before.rs').write_bytes(Path('src/app.rs').read_bytes())
p=Path('src/ui.rs');s=p.read_text().replace('            Constraint::Length(u16::from(!app.status_msg.is_empty())),\n','');a=s.index('    if !app.status_msg.is_empty() {');b=s.index('    if app.show_shortcut_hints',a);s=s[:a]+s[b:];s=s.replace('draw_keys(frame, app, chunks[3]);','draw_keys(frame, app, chunks[2]);').replace('draw_bottom_bar(frame, app, chunks[4],','draw_bottom_bar(frame, app, chunks[3],')
a=s.index('    #[test]\n    fn status_feedback_is_separate');b=s.index('    #[test]',a+12)
s=s[:a]+'''    #[test]
    fn actions_do_not_add_a_status_row_above_bottom_controls() {
        use crossterm::event::KeyEvent;
        for width in [40, 80] {
            let mut app = App::new();
            let mut terminal = Terminal::new(TestBackend::new(width, 12)).unwrap();
            // A resize attempt without a split previously generated a status message.
            app.handle_key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::ALT), 8);
            terminal.draw(|frame| draw(frame, &mut app)).unwrap();
            let pane = app.hits.pane_rects[0].1;
            assert_eq!(pane, Rect::new(0, 1, width, 9));
            let row = |terminal: &Terminal<TestBackend>, y| -> String {
                (0..width).map(|x| terminal.backend().buffer()[(x, y)].symbol()).collect()
            };
            assert!(row(&terminal, 10).contains("Settings"));
            assert!(row(&terminal, 11).contains("Ollama"));
            assert!(!terminal.backend().to_string().contains("nothing to resize"));
            app.show_bottom_bar = false;
            terminal.draw(|frame| draw(frame, &mut app)).unwrap();
            assert_eq!(app.hits.pane_rects[0].1.height, 10);
            assert!(app.hits.bottom_buttons.is_empty());
        }
    }

'''+s[b:];p.write_text(s)
p=Path('src/app.rs');s=p.read_text().replace('    /// Transient message shown in the status line (e.g. the result of opening a link).\n    pub status_msg: String,\n','').replace('            status_msg: String::new(),\n','').replace('                        self.status_msg = format!("Saved layout: {name}");\n','').replace('                    } else {\n                        self.status_msg = "this event has no file".to_string();\n','                    ')
# Remove comparison and message used only for a no-op resize.
s=s.replace('        let before = self.layout.ratio_of_focused();\n','',1).replace('        if self.layout.ratio_of_focused() == before {\n            self.status_msg = "nothing to resize: split the pane first".to_string();\n        }\n','')
a=s.index('            self.status_msg = match dir {');b=s.index('            match self.spawn_shell',a);s=s[:a]+s[b:]
s=s.replace('                Err(error) => {\n                    self.set_kind_in(id, Kind::Detail);\n                    self.status_msg = format!("could not open shell: {error}");\n                }','                Err(_) => self.set_kind_in(id, Kind::Detail),')
s=s.replace('            panic!("expected a shell in the focused pane: {}", self.status_msg);','            panic!("expected a shell in the focused pane");')
s=s.replace('        if let Err(e) = self.try_open_shell(shell) {\n            self.status_msg = format!("could not open shell: {e}");\n        }','        let _ = self.try_open_shell(shell);')
s=s.replace('        self.status_msg = format!("opened {}", tab.title());\n','')
s=s.replace('    /// Opens a `file://` URL (or path) with the platform opener. Best effort: the result is shown\n    /// in the status line, and a failure is not fatal.','    /// Opens a `file://` URL (or path) with the platform opener on a best-effort basis.')
s=s.replace('let launched = std::process::Command::new(', 'let _ = std::process::Command::new(')
a=s.index('        self.status_msg = match launched {');b=s.index('        };',a)+len('        };\n');s=s[:a]+s[b:];p.write_text(s)
p=Path('src/main.rs');s=p.read_text().replace('    let workspace = seed_workspace();','    seed_workspace();').replace('    app.status_msg = format!("demo files in {}", workspace.display());\n','')
s=s.replace('        match load_or_create_preferences(path, &app.shortcuts.preferences()) {\n            Ok(saved) => app.shortcuts.restore_preferences(&saved),\n            Err(error) => app.status_msg = format!("Could not load shortcuts: {error}"),\n        }','        if let Ok(saved) = load_or_create_preferences(path, &app.shortcuts.preferences()) {\n            app.shortcuts.restore_preferences(&saved);\n        }')
a=s.index('        match load_or_create_preferences(path, &app.layout_preferences()) {');b=s.index('\n    }',a);s=s[:a]+'''        if let Ok(saved) = load_or_create_preferences(path, &app.layout_preferences()) {
            app.restore_layout(&saved);
        }'''+s[b:]
s=s.replace('                if let Err(error) = crossterm::execute!(', '                let _ = crossterm::execute!(').replace('                ) {\n                    app.status_msg = format!("Could not send clipboard copy: {error}");\n                    dirty = true;\n                }','                );')
for kind in ['appearance','shortcuts']:
    s=s.replace('                            if let Err(error) = save_preferences(path, &after) {\n                                app.status_msg = format!("Could not save '+kind+': {error}");\n                            }','                            let _ = save_preferences(path, &after);')
s=s.replace('                    match save_preferences(path, &current) {\n                        Ok(()) => *saved = current,\n                        Err(error) => app.status_msg = format!("Could not save layout: {error}"),\n                    }','                    if save_preferences(path, &current).is_ok() {\n                        *saved = current;\n                    }')
p.write_text(s)
p=Path('MAP.md');s=p.read_text().replace('through bottom-bar metric cleanup.', 'through status-line removal.').replace('selectors; nonempty status/error feedback gets a separate row above the controls.', 'selectors, with shortcut hints above and no separate status row.');p.write_text(s)
'@ | python -
cargo fmt
cargo test --all-targets
```

- Exit 0 · Completed · 8.753 s · Recorded
```

Round 39 — after:
```markdown
- Turn 04 · Round 39 · Response recorded
- Duration · ≈45.119 s · Inferred
- Tokens · 94540 input · 94208 cached input · 2176 output

## Steering

check the code as well not just the ui

## Progress

I’ll remove the backing `status_msg` field, its assignments and formatting, and the status-row test as well. Dedicated error messages in input dialogs will stay.

## Execution · exec

```bash
@'
from pathlib import Path
import subprocess
folder=Path('tasks/2026-12-12-status-line-removal');folder.mkdir()
(folder/'R1.md').write_text('# R1 — 2026-12-12\n\ni see a small status line on top of the bottom bar, could it be removed?\n')
(folder/'R2.md').write_text('# R2 — 2026-12-12\n\ncheck the code as well not just the ui\n')
(folder/'index.md').write_text('''---
id: status-line-removal
status: active
base: '''+subprocess.check_output(['git','rev-parse','--short','HEAD'],text=True).strip()+'''
revision: 1
requests: [R1, R2]
evaluation: not-needed
related: [bottom-bar, bottom-bar-cleanup]
---

# Interpretation (current)

Scope: Remove the extra status row and all status-message state, formatting, assignments, and redraw bookkeeping. Keep dropdowns, shortcut hints, top metrics, and dedicated dialog validation errors.
Out of scope: Other existing source edits and changes to provider integration.
Assumptions: Operations previously reported only through the status line become best effort without a status message; dedicated dialog errors remain.
Done when: No status row consumes terminal space after startup or actions, no status_msg references remain, and affected tests and checks pass.

# Plan

- [ ] G1 (R1,R2): Remove the status line and its backing code
  - [ ] S1: Remove rendering, status state and producers, obsolete redraws, and status-only locals; update documentation.
  - [ ] S2: Replace obsolete status tests with row-allocation regression coverage, verify source references and affected targets, and commit isolated changes.

# Close-out
''')
(folder/'notes.md').write_text('- 2026-12-12 [G1]: Linked prior tasks remain awaiting evaluation. Prior group trailers match their records. Existing edits to src/app.rs, src/data.rs, src/shortcuts.rs, instructions/ignore files and docs deletions remain outside this commit. No Git remote is configured.\n')
Path('target/status-line-app-before.rs').write_bytes(Path('src/app.rs').read_bytes())
p=Path('src/ui.rs');s=p.read_text().replace('            Constraint::Length(u16::from(!app.status_msg.is_empty())),\n','');a=s.index('    if !app.status_msg.is_empty() {');b=s.index('    if app.show_shortcut_hints',a);s=s[:a]+s[b:];s=s.replace('draw_keys(frame, app, chunks[3]);','draw_keys(frame, app, chunks[2]);').replace('draw_bottom_bar(frame, app, chunks[4],','draw_bottom_bar(frame, app, chunks[3],')
a=s.index('    #[test]\n    fn status_feedback_is_separate');b=s.index('    #[test]',a+12)
s=s[:a]+'''    #[test]
    fn actions_do_not_add_a_status_row_above_bottom_controls() {
        use crossterm::event::KeyEvent;
        for width in [40, 80] {
            let mut app = App::new();
            let mut terminal = Terminal::new(TestBackend::new(width, 12)).unwrap();
            // A resize attempt without a split previously generated a status message.
            app.handle_key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::ALT), 8);
            terminal.draw(|frame| draw(frame, &mut app)).unwrap();
            let pane = app.hits.pane_rects[0].1;
            assert_eq!(pane, Rect::new(0, 1, width, 9));
            let row = |terminal: &Terminal<TestBackend>, y| -> String {
                (0..width).map(|x| terminal.backend().buffer()[(x, y)].symbol()).collect()
            };
            assert!(row(&terminal, 10).contains("Settings"));
            assert!(row(&terminal, 11).contains("Ollama"));
            assert!(!terminal.backend().to_string().contains("nothing to resize"));
            app.show_bottom_bar = false;
            terminal.draw(|frame| draw(frame, &mut app)).unwrap();
            assert_eq!(app.hits.pane_rects[0].1.height, 10);
            assert!(app.hits.bottom_buttons.is_empty());
        }
    }

'''+s[b:];p.write_text(s)
p=Path('src/app.rs');s=p.read_text().replace('    /// Transient message shown in the status line (e.g. the result of opening a link).\n    pub status_msg: String,\n','').replace('            status_msg: String::new(),\n','').replace('                        self.status_msg = format!("Saved layout: {name}");\n','').replace('                    } else {\n                        self.status_msg = "this event has no file".to_string();\n','                    ')
# Remove comparison and message used only for a no-op resize.
s=s.replace('        let before = self.layout.ratio_of_focused();\n','',1).replace('        if self.layout.ratio_of_focused() == before {\n            self.status_msg = "nothing to resize: split the pane first".to_string();\n        }\n','')
a=s.index('            self.status_msg = match dir {');b=s.index('            match self.spawn_shell',a);s=s[:a]+s[b:]
s=s.replace('                Err(error) => {\n                    self.set_kind_in(id, Kind::Detail);\n                    self.status_msg = format!("could not open shell: {error}");\n                }','                Err(_) => self.set_kind_in(id, Kind::Detail),')
s=s.replace('            panic!("expected a shell in the focused pane: {}", self.status_msg);','            panic!("expected a shell in the focused pane");')
s=s.replace('        if let Err(e) = self.try_open_shell(shell) {\n            self.status_msg = format!("could not open shell: {e}");\n        }','        let _ = self.try_open_shell(shell);')
s=s.replace('        self.status_msg = format!("opened {}", tab.title());\n','')
s=s.replace('    /// Opens a `file://` URL (or path) with the platform opener. Best effort: the result is shown\n    /// in the status line, and a failure is not fatal.','    /// Opens a `file://` URL (or path) with the platform opener on a best-effort basis.')
s=s.replace('let launched = std::process::Command::new(', 'let _ = std::process::Command::new(')
a=s.index('        self.status_msg = match launched {');b=s.index('        };',a)+len('        };\n');s=s[:a]+s[b:];p.write_text(s)
p=Path('src/main.rs');s=p.read_text().replace('    let workspace = seed_workspace();','    seed_workspace();').replace('    app.status_msg = format!("demo files in {}", workspace.display());\n','')
s=s.replace('        match load_or_create_preferences(path, &app.shortcuts.preferences()) {\n            Ok(saved) => app.shortcuts.restore_preferences(&saved),\n            Err(error) => app.status_msg = format!("Could not load shortcuts: {error}"),\n        }','        if let Ok(saved) = load_or_create_preferences(path, &app.shortcuts.preferences()) {\n            app.shortcuts.restore_preferences(&saved);\n        }')
a=s.index('        match load_or_create_preferences(path, &app.layout_preferences()) {');b=s.index('\n    }',a);s=s[:a]+'''        if let Ok(saved) = load_or_create_preferences(path, &app.layout_preferences()) {
            app.restore_layout(&saved);
        }'''+s[b:]
s=s.replace('                if let Err(error) = crossterm::execute!(', '                let _ = crossterm::execute!(').replace('                ) {\n                    app.status_msg = format!("Could not send clipboard copy: {error}");\n                    dirty = true;\n                }','                );')
for kind in ['appearance','shortcuts']:
    s=s.replace('                            if let Err(error) = save_preferences(path, &after) {\n                                app.status_msg = format!("Could not save '+kind+': {error}");\n                            }','                            let _ = save_preferences(path, &after);')
s=s.replace('                    match save_preferences(path, &current) {\n                        Ok(()) => *saved = current,\n                        Err(error) => app.status_msg = format!("Could not save layout: {error}"),\n                    }','                    if save_preferences(path, &current).is_ok() {\n                        *saved = current;\n                    }')
p.write_text(s)
p=Path('MAP.md');s=p.read_text().replace('through bottom-bar metric cleanup.', 'through status-line removal.').replace('selectors; nonempty status/error feedback gets a separate row above the controls.', 'selectors, with shortcut hints above and no separate status row.');p.write_text(s)
'@ | python -
cargo fmt
cargo test --all-targets
```

- Outcome · Exit 0 · Completed · 8.753 s
```

### Rounds 44–45 (multi-command and final answer)

Round 44 — before:
```markdown
- Turn 04 · Round 44 · Response recorded
- Duration · ≈4.662 s · Inferred
- Tokens · 106425 input · 104320 cached input · 143 output

## Execution · exec

## Command 1

- Approval · Requested · grant not recorded
- `Permissions`: require_escalated
- `Justification`: Allow committing the verified status-line and backing-code removal? Pre-existing edits remain uncommitted.

```bash
git commit -m "status-line-removal G1: Remove status row and message bookkeeping" -m "Task: status-line-removal" -m "Group: G1"; git status --short
```

- Exit 0 · Completed · 1.381 s · Recorded

## Command 2

```bash
Remove-Item -LiteralPath target/status-line-app-before.rs, target/status-line-stage.patch
```

- Exit 0 · Completed · 1.187 s · Recorded
```

Round 44 — after:
```markdown
- Turn 04 · Round 44 · Response recorded
- Duration · ≈4.662 s · Inferred
- Tokens · 106425 input · 104320 cached input · 143 output

## Execution · exec

## Command 1

- Approval · Requested · grant not recorded
- `Permissions`: require_escalated
- `Justification`: Allow committing the verified status-line and backing-code removal? Pre-existing edits remain uncommitted.

```bash
git commit -m "status-line-removal G1: Remove status row and message bookkeeping" -m "Task: status-line-removal" -m "Group: G1"; git status --short
```

- Outcome · Exit 0 · Completed · 1.381 s

## Command 2

```bash
Remove-Item -LiteralPath target/status-line-app-before.rs, target/status-line-stage.patch
```

- Outcome · Exit 0 · Completed · 1.187 s
```

Round 45 — before:
```markdown
- Turn 04 · Round 45 · Response recorded
- Duration · ≈3.671 s · Inferred
- Tokens · 106916 input · 106368 cached input · 65 output

## Final Answer

Removed in `5458e0c`—including the status row, `status_msg` field, message assignments, formatting, and related redraw code. No `status_msg` references remain.

76 tests pass; Clippy, formatting, and release build pass. Dropdowns and dialog validation errors remain.
```

Round 45 — after:
```markdown
- Turn 04 · Round 45 · Response recorded
- Duration · ≈3.671 s · Inferred
- Tokens · 106916 input · 106368 cached input · 65 output

## Final Answer

Removed in `5458e0c`—including the status row, `status_msg` field, message assignments, formatting, and related redraw code. No `status_msg` references remain.

76 tests pass; Clippy, formatting, and release build pass. Dropdowns and dialog validation errors remain.
```

### Multi-command execution (Round 16)

Round 16 — before:
```markdown
- Turn 01 · Round 16 · Response recorded
- Duration · ≈8.722 s · Inferred
- Tokens · 45000 input · 43392 cached input · 372 output

## Execution · exec

## Command 1

```bash
@'
from pathlib import Path
import difflib
before=Path('target/bottom-bar-app-before.rs').read_text().splitlines(keepends=True)
after=Path('src/app.rs').read_text().splitlines(keepends=True)
Path('target/bottom-bar-stage.patch').write_text(''.join(difflib.unified_diff(before,after,fromfile='a/src/app.rs',tofile='b/src/app.rs',n=3)),newline='\n')
'@ | python -
```

- Exit 0 · Completed · 1.303 s · Recorded

## Command 2

```bash
git apply --cached --check target/bottom-bar-stage.patch
```

- Exit 0 · Completed · 1.151 s · Recorded
```

Round 16 — after:
```markdown
- Turn 01 · Round 16 · Response recorded
- Duration · ≈8.722 s · Inferred
- Tokens · 45000 input · 43392 cached input · 372 output

## Execution · exec

## Command 1

```bash
@'
from pathlib import Path
import difflib
before=Path('target/bottom-bar-app-before.rs').read_text().splitlines(keepends=True)
after=Path('src/app.rs').read_text().splitlines(keepends=True)
Path('target/bottom-bar-stage.patch').write_text(''.join(difflib.unified_diff(before,after,fromfile='a/src/app.rs',tofile='b/src/app.rs',n=3)),newline='\n')
'@ | python -
```

- Outcome · Exit 0 · Completed · 1.303 s

## Command 2

```bash
git apply --cached --check target/bottom-bar-stage.patch
```

- Outcome · Exit 0 · Completed · 1.151 s
```

### Result with a consuming inference: before repeated payload in Round 1 action and Round 2 input; after only Round 2 input

Before:
```markdown
===== ROUND 01 =====
- Turn 01 · Round 01 · Response recorded
- Duration · Unavailable
- Tokens · 10 input · 2 output · partial

## User

run it

## Execution · exec

```bash
echo hello
```

- Unknown

## Result

```text
RESULT-ONLY-NEXT-ROUND
```


===== ROUND 02 =====
- Turn 01 · Round 02 · Response recorded
- Duration · Unavailable
- Tokens · 20 input · 3 output · partial

## Result

```text
RESULT-ONLY-NEXT-ROUND
```

## Final Answer

finished
```

After:
```markdown
===== ROUND 01 =====
- Turn 01 · Round 01 · Response recorded
- Duration · Unavailable
- Tokens · 10 input · 2 output · partial

## User

run it

## Execution · exec

```bash
echo hello
```

- Outcome · Unresolved

===== ROUND 02 =====
- Turn 01 · Round 02 · Response recorded
- Duration · Unavailable
- Tokens · 20 input · 3 output · partial

## Result

```text
RESULT-ONLY-NEXT-ROUND
```

## Final Answer

finished
```

### Result without a subsequent consuming inference (deterministic orphan fixture leaves payload in Metadata only)

Before:
```markdown
- Turn 01 · Round 01 · Response recorded
- Duration · Unavailable
- Tokens · 10 input · 2 output · partial

## User

run orphan

## Execution · exec

```bash
echo orphan
```

- Unknown

## Result

```text
ORPHAN-RESULT-PAYLOAD
```
```

After:
```markdown
- Turn 01 · Round 01 · Response recorded
- Duration · Unavailable
- Tokens · 10 input · 2 output · partial

## User

run orphan

## Execution · exec

```bash
echo orphan
```

- Outcome · Unresolved
```


### 4. Access paths for retained history and original evidence

- Retained/previous history: Context mode Context round/dot (`RoundResource::inputs()`/`outputs()`, `SessionAccess::markdown_context*`) — verified in `retained_history_stays_out_of_round_detail_and_remains_in_context` and private Round 8/39 boundary test.
- Original invocation, raw execution records, diagnostic metadata: Detail **Metadata** (`Enter`; `execution::round_metadata`) and Metadata Copy (`round_document_activity`) — includes `Round input content`, `Observed command content`, `Original execution content`, `Original invocation · raw`, `Execution result · raw`, `Unresolved result · raw`, and raw records.
- Results without a consuming inference / ambiguous evidence: same original execution Metadata plus existing `supplementary_document` / `DetailId::Supplementary` collection; no silent deletion, no arbitrary round assignment.

### 5. Playback and live-ingestion verification

Existing playback reveal gating preserved; no separate semantic projection was added. Verified partial reveal, pause/resume, forward seek, backward seek and live snapshot replacement in `app::playback_tests` (including `round_scope_and_steering_stay_correct_across_forward_backward_playback_and_reveal_gating`, `round_detail_reveal_gates_operation_results_status_and_final_answers`, `seek_and_play_render_the_same_wall_colors_boundaries_and_references`) and `session::playback::tests`. At a prefix before Round 7 accounting, the sleep result has no consumer; when accounting arrives it appears as `Result · Inferred`; backward seek rebuilds the earlier prefix without future relations; outcome summaries remain hidden until their gated evidence/reveal completes.

### 6. Regression and full-suite results

See Verification details/results above: 51/47/19/18/20 focused passes (with expected ignored), private reference four focused tests pass, full `cargo test --all-targets -- --test-threads=4` 668 lib passed/17 ignored + main 9 passed + duration_terminal 1 passed, zero failures.

### 7. Remaining limitations

See Left over above: interactive Windows visual verification not run; stale ignored pre-Round-wall private playback test unchanged; PTY/shell flakiness observed once and passed final run; no future Turn/Execution walls or brief export.

### 8. Windows manual verification commands

```powershell
cargo fmt --all -- --check
cargo test --all-targets -- --test-threads=4
$env:GEVH_REFERENCE = "C:\Users\ncode\Downloads\session_data\rollout-2026-12-12T23-11-48-01a26acf-6c45-7023-9420-3663a8ba3992.jsonl"
cargo test --lib private_reference_round -- --ignored --test-threads=4
cargo test --lib private_reference_compact_round_presentation -- --ignored --test-threads=4
cargo test --lib private_reference_hierarchy_coverage -- --ignored --test-threads=4
cargo run --release -- --session codex tests/fixtures/codex.jsonl
cargo run --release -- --session gev tests/fixtures/gev/direct/events.jsonl
cargo run --release -- --session gev tests/fixtures/gev/need/events.jsonl
cargo run --release -- --session codex $env:GEVH_REFERENCE
```

In the app, use `w` to switch Round/Context, arrows/hjkl to select Round 1–3, 6–9, 38–39, 44–45 and multi-command Round 16, `Tab`/Space or click to expand Results/Thinking, `Enter` for Metadata (verify original invocation/raw evidence), `Copy` for ordinary vs Metadata copy, `Live`/playback controls to seek forward/backward and verify reveal gating; verify Round 7 shows `Result · Inferred` / `Sleep completed.` / `Response content unavailable`, Round 8 begins with `Steering` without repeating the sleep result, and Results appear only in their consuming round.

## Prompt

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: `e66c1b50cf7b9783dcc41700a341d83b1ff25727`
Previous implementation: `f2384afbce99f5d655c087e670217c11d5cd4e05`

before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else

Read the Round steering attribution audit and Q4.1d-C1/C2 task records.
"C:\Users\ncode\Downloads\AUDIT-ROUND-STEERING-ATTRIBUTION.md"
"C:\Users\ncode\scripts\gevh\tasks\archive\refactor-compact-detail-1220-1222.md" L1-L22
"C:\Users\ncode\scripts\gevh\tasks\archive\fix-round-document-scope-1220-1437.md" L1-L28

## Objective

Round Detail currently mixes model inference, execution lifecycle and accumulated context. Tool results frequently appear at the end of one round and again at the beginning of the next.

Establish a consistent inference-oriented presentation:

New input → Thinking/Progress → Action/Final answer

Round Detail represents what the model newly received and what it produced during one inference.

It does not represent the complete execution lifecycle or accumulated context.

## 1. Presentation contracts

Establish the following boundaries for current and future modes:

- Turn: user interaction and task progression.
- Round: newly consumed inputs and model-generated outputs.
- Execution: complete tool invocation and execution lifecycle.
- Context: information available to the model at a particular inference.

Implement only the Round Detail changes in this task.

Do not implement the future Turn or Execution walls.

## 2. Round input section

Begin the Round document with newly consumed inputs, where recorded or supported by evidence.

These may include:

- Initial user request.
- User steering.
- Tool results.
- Newly introduced harness input.

Preserve semantic labels and meaningful ordering among inputs.

Do not present retained historical messages or previously consumed tool results as new inputs.

Routine harness metadata should remain outside the default document.

Do not fabricate input content when evidence is unavailable.

## 3. Round output section

After the input section, present model-generated content:

- Thinking.
- Progress/commentary.
- Actions and tool invocations.
- Final answer.

Preserve the recorded ordering of model outputs.

Use compact action presentation derived from the accepted ExecutionResource and structured operation APIs.

Show actual commands, meaningful arguments, approval requests and questions without exposing unnecessary wrapper structure.

An action may retain a compact execution outcome summary, such as:

Exit 0 · 1.5s

However, do not append the full tool result payload to the action when that result belongs to the input of a consuming inference.

Do not imply that execution completion occurred during model inference.

Preserve distinctions between running, yielded, failed, denied, completed and unresolved execution states.

## 4. Tool result placement

Distinguish two relationships:

- Originating execution: the execution that produced the result.
- Consuming inference: the round that received the result as new input.

These are separate relationships to the same underlying evidence.

Preserve execution ownership and complete execution resources.

Round Detail should follow the consuming-inference relationship for result content.

Do not duplicate result payloads across originating and consuming rounds in the default Round documents.

Do not assume that every execution result is consumed by the immediately following round.

Handle multiple executions, asynchronous commands, polling, delayed results, steering, interrupted turns and results arriving without a subsequent inference.

Results without a supported consuming-round relationship must remain accessible through original execution evidence or supplementary Detail. Do not silently discard them or assign them to an arbitrary round.

## 5. Usage-only round input attribution

Correct the specific remaining issue identified by the steering audit.

Private reference:

- Round 6 emitted the sleep invocation.
- Round 7 consumed the sleep result and produced one output token without recorded response content.
- Round 8 consumed steering.
- The sleep result is retained context by Round 8.

C2 prevents the sleep result from appearing as fresh input in Round 8 but does not expose it as newly consumed input in Round 7.

Inspect the accepted resource model and C2 evidence rule.

Where the evidence supports it, expose the consuming-inference relationship for the usage-only round through the shared resource layer.

Do not merely move text between rendered documents.

Preserve recorded versus inferred attribution and uncertainty.

Do not generalize the reference case into an unconditional adjacency rule.

Round 7 should display:

- Existing identity and usage.
- Sleep result as newly consumed input.
- Response content unavailable.

Round 8 should begin with steering and should not repeat the sleep result.

Preserve the equivalent audited steering boundary at Rounds 38/39.

## 6. Remove historical and diagnostic sections from default Round Detail

Remove the following from the ordinary Round document, including their routine collapsed headings:

- Previous Context.
- Original invocation wrapper.
- Raw execution metadata.
- Retained historical inputs.
- Repeated evidence provenance.

Previous context remains accessible through Context mode.
Original invocation, raw evidence and diagnostic metadata remain accessible through existing Metadata/evidence controls.

Ensure evidence remains accessible now, without depending on the future Execution wall.
Do not delete underlying information.

Preserve meaningful failure, ambiguity and unsupported-operation indicators in the compact document.

## 7. Copy and document composition

Ordinary Round Copy should produce the inference-oriented document for the selected round only.
It must follow the same input/output boundaries as visible Detail.
Preserve existing disclosure, metadata copy and file-link behavior.
Do not change the complete chronological session export.
Do not implement brief Markdown export yet.
Keep supplementary evidence separate from ordinary Round documents, as established in C2.

## 8. Playback and live ingestion

Preserve existing reveal gating.
A result may appear as newly consumed input only when the corresponding evidence and consuming relationship are available at the current playback prefix.
Compact execution outcome summaries must not expose future completion or exit information.
Verify partial reveal, pause/resume, forward seek, backward seek and live snapshot replacement.
Do not create a separate semantic projection for playback.

## 9. Verification

Use deterministic fixtures and the private reference.
Required invariants:
- 45 rounds.
- Turn distribution 21/3/11/10.
- 39 executions.
- 41 native commands.
- Existing round and execution identities unchanged.
- No separate steering brick.
- No change to aggregate usage.
- No loss of original execution evidence.

Add regressions for:
- Ordinary user input → action → next-round result.
- Multiple executions producing results consumed by one round.
- Delayed results not consumed by the immediately following round.
- Yielded commands and polling.
- Usage-only consuming rounds.
- Steering and retained steering.
- Results with no known consuming inference.
- Ambiguous consumption relationships.
- Final-answer rounds.
- Unavailable-response rounds.
- Exact Round Copy scope.
- Metadata access to original invocation evidence.
- Context access to retained history.
- Playback reveal and backward seek.

Verify Codex and gev direct/NEED fixtures. Do not assume identical native recording structures.

Provide actual before/after rendered Detail samples for consecutive rounds, not only individual isolated documents.
At minimum include:
1. Rounds 1–3.
2. Rounds 6–9.
3. Rounds 38–39.
4. Rounds 44–45.
5. A multi-command execution.
6. A result without a subsequent consuming inference.
Show that full result payloads no longer repeat across consecutive Round documents.

Run formatting, focused session/document/UI tests and the full suite with --test-threads=4.

## Constraints

- No round-counting redesign.
- No change to established steering ownership.
- No execution ownership redesign.
- No speculative semantic projection optimization.
- No Turn or Execution wall.
- No Context mode redesign.
- No new glyph system.
- No recording-format changes.
- No new dependencies.
- No unrelated terminal changes.
- No permanent documentation changes.
- Do not read or modify PLAN.md or MAP.md.
- Do not commit private recording data.
- Commit locally; do not push or merge.

If a consuming-inference relationship cannot be established from available evidence, preserve uncertainty and report the limitation.

## Deliverable

Report:
1. Exact implementation SHA.
2. Final Round presentation contract.
3. How originating execution and consuming inference relationships are represented.
4. Actual consecutive-round before/after samples.
5. Access paths for retained history and original evidence.
6. Playback and live-ingestion verification.
7. Regression and full-suite results.
8. Remaining limitations.
9. Windows manual verification commands.

Stop after Q4.1d-C3.

## Requirements checklist

- [x] Read audit and C1/C2 records
- [x] Round input section (newly consumed inputs only, labeled, ordered)
- [x] Round output section (thinking/progress/actions/final, compact outcomes, no full result payloads)
- [x] Separate originating execution vs consuming inference relationships in resource layer
- [x] Usage-only round input attribution (Round 7 sleep result; Round 8 steering only; Rounds 38/39 preserved)
- [x] Remove Previous Context / invocation wrapper / raw metadata / retained history / repeated provenance from default Round Detail
- [x] Evidence still accessible via Metadata/Context; nothing deleted
- [x] Round Copy inference-oriented, selected round only
- [x] Playback reveal gating preserved; compact outcomes don't expose future completion
- [x] Regressions listed in section 9
- [x] Deterministic fixtures + private reference invariants verified
- [x] Codex and gev direct/NEED fixtures verified
- [x] Consecutive-round before/after samples delivered
- [x] Formatting, focused tests, full suite (--test-threads=4)

## Report

Pending.
