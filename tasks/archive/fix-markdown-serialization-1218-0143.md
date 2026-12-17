# Q2.2a — Correct Human-Readable Markdown Serialization

Agent: pi (DeepSeek-V4.1-Flash-1214)

Started: 2026-12-18 01:43 +0800
Completed: 2026-12-18 01:56 +0800

## Report

- Outcome: done.
- What changed:
  - Added `src/session/document.rs`, a presentation-independent semantic document layer that interprets a `SemanticActivity` into shared blocks (sections, fields, text/raw Markdown, commands, code/output, diffs) with reveal metadata.
  - Refactored `src/execution.rs` Detail content rendering to consume that shared layer while preserving Detail styling/reveal, and removed the Context occurrence JSON fallback so opaque message content is presented as unavailable rather than raw JSON.
  - Corrected `src/session/markdown.rs` to serialize the shared document: original assistant Markdown and readable user/reasoning text, fenced commands/scripts/outputs/diffs, semantic tool argument fields, and structured JSON only for genuinely structured values. Removed ordinary activity `Records`/raw-record dumps and top-level `Session records` observations. Kept activity metadata/evidence/links/gaps/diagnostics and all Q2.1 typed accessors intact; Copy/Export resolution, clipboard, export path and overwrite protection are unchanged.
  - Added explicit expected-output tests in `src/session/content_tests.rs` and `src/app/content_access_tests.rs` for user text, assistant Markdown, reasoning (including unavailable), shell commands/output, command chunks, tool arguments/results, file diffs/add/stdout/stderr, Context occurrences, complete GEV export, and app-level Detail Copy/Export human content with native-JSON-record cases.
- How: Root cause was `markdown.rs` independently reinterpreting semantic content and dumping raw activity/session observations and raw JSON payloads, plus a Context occurrence JSON fallback for non-text messages. Shared semantic formatting now prevents divergence with Detail; raw/native data remains independently available through Q2.1 accessors.
- Verification:
  - `cargo test --lib session::content_tests` (12 passed)
  - `cargo test --lib app::content_access_tests` (16 passed)
  - `cargo test --lib` (481 passed, 12 ignored)
  - `cargo test --test duration_terminal` (1 passed)
  - `cargo fmt --all -- --check`
  - `cargo clippy --all-targets -- -D warnings`
  - `git diff --check`
- Before/after samples:
  - Before — Codex fixture User message (`Activity 5`) included metadata/evidence and then raw JSON:
    ```markdown
    #### Records

    - Line 8 · `message`
      - Ordinal: 7
      - Observed at: `2026-12-12T11:48:14.410Z`

    ##### Raw record · line 8

    ```json
    {
      "metadata": { "history_sequence": 6, "sampled_through_sequence": 0 },
      "payload": { "content": [{ "text": "example 8", "type": "input_text" }], "role": "user", "type": "message" }
    }
    ```
    ```
  - After — same Activity:
    ```markdown
    # User message

    - Activity ID: `4aecd245...`
    - Kind: User
    - Turn: `id2`
    - Status: Unknown
    - Source: `codex:...`
    - Observed: 11:48:14.410 UTC
    - Duration: Unavailable

    example 8

    ## Evidence

    - user · Recorded · line 8
      - Content ID: `9c728dde...`
      - Reference: `history:6`
    ```
  - Before — GEV `Model inference` (`Activity 1`) dumped raw `request_start`/`request_end` JSON records; after it matches Detail with clean sections:
    ```markdown
    - `Model`: fixture
    - Tokens unknown

    ## Recorded system message

    (empty)

    ## Recorded user message

    File: piped input (text)
    ...
    Question: retrieve fixture

    ## Assistant response

    NEED: lines 2-2
    ```
  - Before — Codex `example_tool` (`Activity 93`) included both raw `custom_tool_call`/`custom_tool_call_output` JSON records after the readable Input/Result. After:
    ```markdown
    ## Input

    ```text
    sample input 160
    ```

    ## Result

    ```text
    sample output 162
    ```

    ## Evidence
    - custom_tool_call · Recorded · line 160
    - custom_tool_call_output · Recorded · line 162
    - Parent: `a21fb444...` · Inferred
    ```
  - Representative semantic-form output now produced by the shared serializer:
    ```markdown
    ## Visible reasoning

    Think about **this**
    second reasoning line

    ## Command

    ```powershell
    first
    second
    ```

    - `Shell`: pwsh.exe
    - `Working directory`: repo
    - `Path`: src/a.rs

    ## Output

    ```text
    line one
    line two
    ```

    ## Update

    - `Path`: src/example.rs

    ```diff
    @@ -1 +1 @@
    -old
    +new
    ```
    ```
- Left over: none. Decisions: ordinary Markdown now retains compact activity metadata, evidence/links/gaps and session diagnostics, while omitting raw activity records and top-level session observations; genuine structured tool data or literal JSON output remains fenced JSON/text.

## Original prompt

Repository: gevh

Branch: `q2-session-content-access`

Starting revision: `9b87012`

before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else

## Maintainer feedback

Physical testing of Detail Copy revealed that the copied content is JSON rather than the clean Markdown content displayed in the Detail panel.

Q2.2 is not accepted.

The original requirement is to copy the complete human-readable Detail content as Markdown, not serialize or dump its underlying JSON records.

previuos task
"C:\Users\ncode\scripts\gevh\tasks\archive\feat-detail-copy-export-1218-0122.md" (line9-32, don't read the whole file)

## Investigation

Inspect:

- `src/session/access.rs`
- `src/session/markdown.rs`
- Existing Detail content construction and formatting paths
- Q2.2 Copy and Export handlers
- `src/session/content_tests.rs`
- `src/app/content_access_tests.rs`

Reproduce the discrepancy using existing gev and Codex session fixtures.

Compare the semantic content presented in Detail with the Markdown generated for the same target.

Identify the actual cause before modifying the implementation.

## Implementation

Correct the shared Markdown serializer to produce clean, human-readable content consistent with Detail.

Requirements:

- Preserve original assistant Markdown.
- Present user messages as readable text.
- Present reasoning as readable reasoning content.
- Present commands and scripts in appropriate fenced code blocks.
- Present command output, stdout and stderr as readable content.
- Present file changes and diffs without unnecessary JSON wrappers.
- Present tool arguments and results according to their semantic meaning.
- Preserve meaningful headings, labels, paragraphs, whitespace and line breaks.
- Preserve complete content beyond the visible viewport.
- Preserve unavailable-content and evidence distinctions.
- Do not dump raw native records, redundant payloads or internal serialization structures into ordinary Copy and Export output.
- Retain JSON where it is genuinely the original meaningful content, rather than an incidental storage representation.

Reuse the existing Detail semantic interpretation wherever practical.

If Detail and Markdown currently interpret the same content independently, extract the smallest reusable presentation-independent formatting layer necessary to prevent divergence.

Do not scrape rendered cells or terminal glyphs.

## Structured access

Preserve all Q2.1 typed resource-access interfaces.

Raw JSON and native records must remain independently accessible to future agent consumers.

Human-readable serialization must not remove or mutate authoritative data.

## Copy and Export

Both Detail Copy and Session Export must use the corrected shared serializer.

Preserve Follow/Pinned target resolution, Context occurrence identity, clipboard behavior, export destination handling and overwrite protection.

## Verification

Add explicit expected-output fixtures or assertions for representative:

- User messages
- Assistant Markdown
- Reasoning
- Shell commands
- Command results
- Tool arguments and results
- File changes
- Context occurrences
- Complete session exports

Tests must verify the actual human-readable content, not merely compare Copy or Export output against the same serializer.

Include cases where the underlying native record is JSON but the meaningful Detail content is plain text, Markdown, a command or a diff.

Provide representative before-and-after Markdown samples in the report so the maintainer can assess output quality without inspecting source code.

Run focused tests, formatting and strict Clippy.

## Constraints

No unrelated UI changes.

No new dependencies.

No semantic model redesign.

No Pi integration or agent tool implementation.

No MAP.md, PLAN.md or permanent documentation changes.

Commit locally. Do not push or merge.

Stop after reporting.

## Requirements checklist

- [x] Investigate/reproduce discrepancy; identify root cause
- [x] Correct shared Markdown serializer consistent with Detail
- [x] Reuse existing Detail semantic interpretation / extract shared presentation-independent layer if needed
- [x] Preserve Q2.1 typed resource access and authoritative data
- [x] Copy and Export use corrected serializer; preserve behavior
- [x] Add explicit expected-output tests for user, assistant Markdown, reasoning, shell commands, command results, tool arguments/results, file changes, context occurrences, complete exports, JSON-native plain/Markdown/command/diff cases
- [x] Focused tests, formatting, strict Clippy
- [x] Commit locally; no push/merge

