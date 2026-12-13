# Semantic activities

Use `gevh::session::semantic` to inspect imported content without a terminal. The projection is read-only and has one row per existing activity. It leaves [ingestion, Context and the inspector JSON](SESSION-IMPORT.md) unchanged. The imported Execution wall and Detail use the same projection.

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

## Common fields

- `id` is the existing activity ID. Use it to reach records, links, occurrences, gaps, turn and round through `Session::resolve`. Source lines index `raw_records`. Content IDs index `content`. The projection never executes commands or resolves paths against the local filesystem.
- `label` is a short description or the recorded tool name. Match on `content` for the category. Serialized views use `content.category` and `content.body`. The Rust API also offers derived accessors on calls and command chunks.
- `status` is Unknown, Running, Incomplete, Completed, Failed or Cancelled. Explicit failure or cancellation takes priority over a success on the same record. A nonzero shell exit means failure. A completed call with no result stays Unknown on an open stream. Finalized missing counterparts, an unconfirmed response boundary or an explicit partial response indicate Incomplete. A late call cannot override its result's explicit outcome. Neither a child exit nor a chunk exit determines tool status. A model inherits no status from its output messages or calls.
- `timing` separates first and last observation timestamps from explicit start and completion epoch milliseconds. Duration and time to first token are optional Rust durations. Recorded milliseconds and seconds plus nanoseconds are supported. Missing values stay absent, even when two observation timestamps are available.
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

`Data` represents nulls, booleans, numbers, text, lists and named objects recursively. Tool results and structured shell output contain text, command chunks or other generic data. A command chunk carries output plus optional exit code, session ID, chunk ID, wall time and original token count. A session ID alone gives no exit status. Chunk token counts are separate from model usage.

## Synthetic examples

These excerpts use invented data and omit unrelated fields. Each row shows one typed view or accessor result.

| Category | Normalized example |
|---|---|
| Message | `role = Commentary`, `parts = ["Checking the example."]`, `evidence = Recorded` |
| Model | `status = Unknown`, `usage.input = 24`, `usage.cached_input = 0`, `usage.total = None`, `reasoning[0].parts = ["Compare two samples."]` |
| Tool | `name = "sample"`, `arguments = {"path":"sample.txt","limit":2}`, `path() = "sample.txt"`, `status = Completed`, `results[0].parts = [Command(output = "missing", exit_code = 1)]` |
| Shell | `command = Argv(["sh","-c","ls sample.txt"])`, `script = "ls sample.txt"`, `exit_code = 1`, `status = Failed` |
| Files | `path = "example.txt"`, `operation = Update`, `diff = "-old\n+new"`, `destination = None` |
| Generic | `Retrieval(query = "NEED: lines 2-2", result.parts = ["2: example"])` |

Run `cargo test --lib session::semantic` for the fixture and incremental checks.

## Rendered Detail examples

These excerpts come from synthetic 84 × 22 terminal frames. The toolbar, navigation row and trailing blank rows are omitted. Press Enter in Detail to switch between the content and its source evidence.

The tool completed and its nested command exited with code 1. The original token count belongs to that output.

```text
#3 exec  done read+write
──── Input ────
const result = await tools.exec_command({ cmd: "check rows.csv" })
text(result)

──── Result ────
Execution 1 · exit 1 · 42 ms · 14 original tokens
Chunk  c17

──── Output ────
row 1  ok
row 2  missing email
1 error
```

The shell activity owns its exit code and duration. When the header is too narrow, these metrics move together to the first line of the body.

```text
#4 Shell command  failed read+write  exit 1  42 ms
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

A session ID can appear without a recorded exit code.

```text
#6 exec  done read+write
──── Input ────
text(await tools.exec_command({ cmd: "watch rows.csv" }))

──── Result ────
Execution 1 · 10 ms
Session  73

──── Output ────
watching rows.csv
ready
```

Message text appears on its own tile. When a model output has a standalone message, the model shows its tile number. Token usage stays with the model.

```text
#1 User message  recorded read
Check the two sample rows.
Report any missing fields.

#2 Model inference  unknown read+write
Tokens · 120 input · 24 output · 0 cached input · 144 total

──── Visible reasoning ────
Compare both rows with the required field list.
```

Files show the operation and path before the diff. The Generic retrieval example comes from the gev fixture.

```text
#5 File change  done write
──── Update ────
Path  samples/rows.csv
@@ -2 +2 @@
-2,Lee,
+2,Lee,lee@example.org

#2 Retrieval  unknown read  0 ms
──── Query ────
NEED: lines 2-2

──── Result ────
[gev fetched: lines 2–2]
2: fixture data
```
