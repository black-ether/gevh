# Semantic activities

Use `gevh::session::semantic` to inspect imported content without a terminal. The projection is read-only and has one row per existing activity. It leaves [ingestion, Context and the inspector JSON](SESSION-IMPORT.md) unchanged. The imported Execution wall and Detail use the same projection.

The [Context wall](context-wall/README.md) reads input membership directly from the round. Only the selected input needs a full semantic view. Message roles, argument decoding and result formatting share the Execution helpers. Input Detail shows just that occurrence, even if a correlated tool activity contains both a call and a later result. Source lines and history references remain separate from the owning round ID and input position.

```rust
use gevh::session::{Ingestor, semantic::Content};

fn append(stream: &mut Ingestor, bytes: &[u8], selected: &str) {
    stream.push(bytes);
    let session = stream.snapshot();
    if let Some(view) = session.semantic_activity(selected) {
        let evidence = session.resolve(view.id).unwrap();
        if let Content::Tool(tool) = view.content {
            for call in tool.calls {
                let _requested = (call.command(), call.script(), call.cwd(), call.path());
                let _source = session.raw_records.get(&call.line);
            }
        }
        let _links = &evidence.links;
    }
}
```

`session.semantic()` iterates in execution order. Keep an owned copy of the activity ID across appends and resolve it again on the new snapshot or the finished session. A missing ID returns `None`. The views borrow the session, including text, paths, arguments and output where possible. Embedded JSON may require decoding and allocation. No view cache or duplicate session is maintained.

The wall shows a generating model before its linked message or call when they first appear on the same source row. Siblings and unrelated activities keep source order. Late identification leaves earlier rows in place. The wall, Detail numbers and message references share this order. Selection, the top visible activity, Follow and pins resolve by full ID when positions change. A model round number in Metadata counts only models.

## Common fields

- `id` is the existing activity ID. Use it to reach records, links, occurrences, gaps, turn and round through `Session::resolve`. Source lines index `raw_records`. Content IDs index `content`. The projection never executes commands or resolves paths against the local filesystem.
- `label` is a short description or the recorded tool name. Match on `content` for the category. Serialized views use `content.category` and `content.body`. The Rust API also offers derived accessors on calls and command chunks.
- `status` is Unknown, Running, Incomplete, Completed, Failed or Cancelled. Explicit failure or cancellation takes priority over success on the same record. A nonzero shell exit means failure. Explicit partial responses and finalized missing boundaries or counterparts can indicate Incomplete. A model inherits no status from its output messages or calls.
- `Model.response_recorded` reflects a response ID, usage or gev request end. With unknown status the header shows “Response recorded”. `Model.missing_outputs` reports missing items separately after finalization. Metadata retains all gaps, including unavailable outbound envelopes. Explicit gev outcomes and timing come from request records.
- `Call.status` describes the call item. The results list records arrival. An explicit result outcome determines tool status independently of script completion and child exits. With a result and unknown status the header shows “Result recorded”.
- `Model.response_timing` projects optional intervals from sampled Codex history and correlated observations in the current snapshot. It retains the cutoff, source lines, endpoint kinds, uncertainty and a separate heatmap eligibility check. [Model response timing](MODEL-RESPONSE-TIMING.md)
- `timing` separates first and last observation timestamps from explicit start and completion epoch milliseconds. Duration and time to first token are optional Rust durations. Recorded milliseconds and seconds plus nanoseconds are supported. `SemanticActivity::duration()` returns an optional duration and `DurationSource`. It prefers the recorded duration, then checked explicit activity boundaries, then a unique recognized wrapper. Only matching gev request start and end events can supply request boundaries from record timestamps. Other observation gaps remain ineligible for activity duration.
- `None` means unavailable or unrecognized. Zero and empty strings are recorded values. Empty occurrence lists mean no matching occurrences have been observed. Check the evidence for unsupported fields and coverage gaps. Serialized projections can contain private data.

## Content

| Category | Contract |
|---|---|
| Message | A role and ordered text parts with source line, content ID and evidence. Roles distinguish base, system and developer instructions, user messages, commentary, final answers, unphased assistant text and other roles. User-role context remains user-role content. |
| Model | Optional model name and usage, directly recorded request messages, assistant outputs and reasoning occurrences. Request retransmissions remain recorded. Inferred history stays in Context. Calls have separate linked activities. Standalone assistant messages and their round occurrences can reference the same content. Render that text once when walking execution. |
| Tool | Optional name, ordered calls and ordered results with source lines. Each call exposes generic arguments and optional command, script, path and working directory accessors. Raw exec scripts stay text. Function arguments may be native or JSON-encoded. Unknown tools use the same representation. |
| Shell | An optional command line or argument vector, recognized shell and script, working directory, recorded parsed paths, exit code and ordered output parts. The original argument boundaries survive wrapper recognition. Literal stdout stays text even if it resembles JSON. |
| Files | Optional list of changes with path, operation, destination, diff and content. Unknown operations retain their name. Standard output and error remain separate. Missing change data differs from an explicitly empty map. |
| Generic | Retrieval query and result, compaction window references or a child thread reference. Unresolved relationships stay unresolved in the evidence. |

Model token fields are independently optional. Input and output accept prompt and completion aliases. Cached input, cache writes, reasoning and total use recorded counts only. The latest correlated usage replaces earlier usage. A reasoning occurrence with no visible text has absent parts. Encrypted content is never used to construct a summary.

`Data` represents nulls, booleans, numbers, text, lists and named objects recursively. Only a result correlated by call ID to a unique custom `exec` call qualifies for legacy parsing. In its `input_text` array, the first part can record a script status, wall time and empty output heading. The typed wrapper retains that text. Command chunks require a complete JSON envelope with a chunk ID, wall time, original token count, output and either exit code or live session ID. Both interpretations are inferred. Ambiguous shapes remain generic, and stdout stays literal. Nested duration and original tokens remain separate from native shell duration and model usage.

## Synthetic examples

These excerpts use invented data and omit unrelated fields. Each row shows one typed view or accessor result.

| Category | Normalized example |
|---|---|
| Message | `role = Commentary`, `parts = ["Checking the example."]`, `evidence = Recorded` |
| Model | `status = Unknown`, `usage.input = 24`, `usage.cached_input = 0`, `usage.total = None`, `reasoning[0].parts = ["Compare two samples."]` |
| Tool | `name = "sample"`, `arguments = {"path":"sample.txt","limit":2}`, `path() = "sample.txt"`, `calls[0].status = "completed"`, `results[0].parts = [Text("missing")]` |
| Shell | `command = Argv(["sh","-c","ls sample.txt"])`, `script = "ls sample.txt"`, `exit_code = 1`, `status = Failed` |
| Files | `path = "example.txt"`, `operation = Update`, `diff = "-old\n+new"`, `destination = None` |
| Generic | `Retrieval(query = "NEED: lines 2-2", result.parts = ["2: example"])` |

Run `cargo test --lib session::semantic` for the fixture and incremental checks.

## Rendered Detail examples

These historical frames show the semantic accuracy milestone. The [current Execution wall](inference-dots/README.md) shows Progress for the Commentary role and keeps the source phase in Metadata.

These excerpts come from synthetic 84 × 22 terminal frames. The toolbar, navigation row and trailing blank rows are omitted. Press Enter in Detail to switch between the content and its source evidence.

### Before the corrections

The same-row commentary appeared before the model. The tool header borrowed the call item's status.

```text
#1 Commentary  done write
#2 Model inference  unknown read+write
Tokens · 24 output
Commentary · #1

#3 exec  done read+write
──── Result ────
Script completed
Wall time: 1.5 seconds
Output:
Execution 1 · exit 1 · 42 ms · 14 original tokens
Chunk  c17

──── Output ────
row 1  ok

#5 Shell command  failed read+write  exit 1  42 ms
```

### After the corrections

These are the same synthetic activities. The model has a recorded response and an unknown outcome. The script completed while its nested command exited with code 1.

```text
#1 Model inference  Response recorded
Tokens · 24 output
Commentary · #2
#2 Commentary  done
Checking the rows.

#4 exec  Result recorded
Call item · completed

──── Input ────
const result = await tools.exec_command({ cmd: "check rows.csv" })
text(result)

──── Result ────
Script completed · 1.500 s · Inferred
Execution 1 · exit 1 · 42 ms · 14 original tokens · Inferred
Chunk  c17

──── Output ────
row 1  ok
row 2  missing email
1 error
```

The shell activity owns its exit code and duration. Imported Execution Detail keeps exit and first-token metrics in the header when space allows. The first line below the controls shows [qualified duration](ACTIVITY-DURATION.md) for every activity. Model observation intervals and readable native timestamps follow the duration row when applicable. Metadata preserves full source precision, clock offsets and explicit start and completion fields.

```text
#5 Shell command  failed  exit 1  42 ms
──── Command ────
$ check rows.csv
Shell  sh
Working directory  samples
Path  rows.csv

──── Output ────
row 1  ok
row 2  missing email
1 error
```

Additional illustrative excerpts follow. A session ID can appear without a recorded exit code.

```text
#6 exec  Result recorded
──── Input ────
text(await tools.exec_command({ cmd: "watch rows.csv" }))

──── Result ────
Execution 1 · 10 ms · 4 original tokens · Inferred
Chunk  c18
Session  73

──── Output ────
watching rows.csv
ready
```

Message text appears on its own tile. When a model output has a standalone message, the model shows its tile number. Token usage stays with the model.

```text
#1 User message  recorded
Check the two sample rows.
Report any missing fields.

#2 Model inference  Response recorded
Tokens · 120 input · 24 output · 0 cached input · 144 total

──── Visible reasoning ────
Compare both rows with the required field list.
```

Files show the operation and path before the diff. The Generic retrieval example comes from the gev fixture.

```text
#5 File change  done
──── Update ────
Path  samples/rows.csv
@@ -2 +2 @@
-2,Lee,
+2,Lee,lee@example.org

#2 Retrieval  unknown  0 ms
──── Query ────
NEED: lines 2-2

──── Result ────
[gev fetched: lines 2–2]
2: fixture data
```
