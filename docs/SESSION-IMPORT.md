# Local session inspection

## Managed gev

From a terminal with gev on PATH, run `gevh --gev Cargo.toml` or substitute another existing file. Use a wide terminal so Session, Detail and the editor are visible together. The launch uses a temporary layout and preserves saved pane arrangements. The editor needs to be registered with environment inheritance enabled. The gev extension launcher clears the environment for installations without this permission. gevh leaves registration, provider settings and the parent environment alone.

### Manual acceptance

1. Check **Waiting for recording**, focus the gev pane and press `a`. Opening the AI panel should change the bottom bar to **Monitoring** without sending a request. Resize the pane and type in the panel. Idle time should leave it connected.
2. For an end-to-end inference check, use an already configured offline provider. Ask a short question, switch between Execution and Context, and pin the first model activity with `p` in Detail. Check that its response and duration update in place. Use **Live** to follow a second request. Switch profiles and densities. There should be no timeline. The elapsed counter measures time since launch, including the wait for logging.
3. Press Escape in the editor to leave the panel and `q` to quit an unchanged file. The final snapshot should remain inspectable with **Session ended**. Escape and Ctrl+C go to the running editor when focused. Use Ctrl+Alt+arrow to move focus to Session before using Ctrl+C to quit gevh.

### Recording and lifecycle

`gev open <absolute-file>` starts the registered editor and waits for it. Only that PTY command receives the new `GEV_AI_LOG_DIR`. The directory is created exclusively under the OS temporary directory as `gevh-<pid>-<nanoseconds>`. On panel open, gev creates `<stamp>-<session-id>/events.jsonl` and sibling `payloads/`. See the editor’s research logging notice for the local path. These files can contain sensitive input, document content and answers. They remain on disk subject to normal temporary-directory cleanup.

The adapter looks only one directory below this launch root and rejects ambiguous candidates. Once attached, the reader follows one open file by identity and offset. It polls every 150 ms, draining bursts in 64 KiB batches on a worker. Ingestor holds partial bytes until newline. The logger writes referenced sidecars first, then writes and flushes each event. For late or incomplete sidecars the live path retries in order for up to three seconds, then uses ordinary missing-evidence handling. Exit drains remaining bytes immediately. Only the newest changed snapshot waits for the UI. Session cloning and wall reindexing still scale with accumulated history.

Cancelled requests can have partial responses and cancelled request or turn outcomes. Cancellation alone leaves monitoring active. Normal logger shutdown emits `session_end`. Process exit triggers a final read and Ingestor finalization. A missing end marker, malformed record or unfinished line leaves the recording disconnected. Read errors, observed shrinkage and replacement stop the reader. A truncate and regrow past the old offset between polls on the same file can escape detection. An exit before logging starts reports a recording error. Closing the whole workspace cancels the worker.

## Recorded files

Run from the repository root. Omit the final number for Execution. Supply a one-based model round for Context. Output is JSON and can contain private input, tool data and local paths when used with your own files.

```powershell
cargo run --quiet --bin inspect -- gev tests/fixtures/gev/direct/events.jsonl
cargo run --quiet --bin inspect -- gev tests/fixtures/gev/direct/events.jsonl 1
cargo run --quiet --bin inspect -- gev tests/fixtures/gev/need/events.jsonl
cargo run --quiet --bin inspect -- gev tests/fixtures/gev/need/events.jsonl 2
cargo run --quiet --bin inspect -- codex tests/fixtures/codex.jsonl
cargo run --quiet --bin inspect -- codex tests/fixtures/codex.jsonl 2
cargo run --quiet --bin inspect -- codex tests/fixtures/window.jsonl 1
```

## Interactive inspection

Open a static snapshot with `cargo run --release -- --session codex tests/fixtures/codex.jsonl` or `cargo run --release -- --session gev tests/fixtures/gev/need/events.jsonl`. Click **Execution / Context** at the right of the Session toolbar. Each Context row shows the corresponding inspector round’s ordered `inputs`, followed by its model dot. Drag with the middle button to pan. Shift+Left, Shift+Right, Shift+wheel and horizontal scrolling move three occurrences at a time. The footer samples recorded round input usage at the corresponding dots. If the latest recorded input’s dot lies to the right, its count appears beside **→**. Brick widths count occurrences. Outputs remain available through model Detail and Execution. [Visual guide and coverage limits](context-wall/README.md).

The global bottom bar replays the loaded recording. Click **Live** on a Detail toolbar to follow observed activities independently of the selected wall. See the [playback timing, rendered examples and manual checks](playback/README.md). Headless inspection and the append API keep their existing behavior.

## Contract

One read-only source represents a session with an optional thread and optional turn IDs. A turn may span several model rounds. Each round is a model activity. Other activity kinds cover correlated tools, retrievals, commands, file changes, compaction and child work. Execution follows first observation in file order. A response boundary can appear after its tool call. Session and turn observations are separate from activity counts.

An activity ID hashes adapter and canonical path, session, thread and turn known at creation, kind and native key (line fallback). Codex model activities always use their first observed line. A native response ID enriches the existing round in place. Appending records never renames, removes or merges exposed activities. Save the activity ID and use `Session::resolve` after appends. Status, usage and completion do not participate. Replaying the same bytes at the same path preserves IDs. Moving or rewriting the source or comparing with the older snapshot importer has no such guarantee. Native references use one-based lines and optional producer ordinals. Timestamps describe observations. Missing closure, usage or timing carries no implication of success, failure or zero cost.

Context contains ordered inputs and outputs. The round ID, direction and array position identify an occurrence. Equal compact JSON values share a SHA-256 content key within the snapshot. Equality alone establishes no causal link. Occurrences keep role, source line, phase, status and evidence. Recorded means directly observed, HashVerified means a reconstructed logical message matched its digest, Inferred marks sequence-based membership, and Unavailable preserves a gap. Inspect round gaps even when every visible item has content. Usage belongs to the round.

## Append API

```rust
use gevh::session::{Ingestor, import};
use std::path::Path;

fn replay(path: &Path) -> std::io::Result<()> {
    let mut stream = Ingestor::new("codex", path)?;
    for chunk in std::fs::read(path)?.chunks(4096) {
        stream.push(chunk);
        let open = stream.snapshot();
        let _count = open.execution().count();
    }
    let closed = stream.finish();
    assert_eq!(closed.projection(None), import("codex", path)?.projection(None));
    Ok(())
}
```

Pass an existing source path and either `gev` or `codex`. Supply newly appended bytes exactly once, starting at offset zero. The caller owns reads and offsets. LF delimits rows, including CRLF. An empty push or temporary EOF does nothing. The reader buffers a trailing fragment, even valid JSON or split UTF-8. A malformed delimited row produces a line diagnostic immediately. Only consuming `finish` parses a nonempty unterminated tail and marks missing counterparts and incomplete rounds. `snapshot` borrows the current session without flushing, cloning or replaying it. Save IDs or owned projections before the next mutable call.

Offline import streams through this same API. Equivalent results assume identical bytes, source scope and unchanged gev sidecars available at record time. There is no sidecar retry, file watching, rotation handling, persistence, selection binding or runtime control. Start a fresh reader for a replaced source. Memory grows with retained history, round inputs, content and the unfinished line. Lookups scan activities.

## Built-in readers

The library passes JSONL objects with line numbers to a selected reader. The offline inspector treats EOF as final. Readers own correlation, sidecar resolution and native interpretation. The model and projections consume normalized activities and occurrences. Unknown or malformed rows retain diagnostic locations. Payloads are data and are never executed.

- gev pairs request events within turns and links NEED retrievals to requests. Only plain filenames beneath the adjacent payloads directory are accepted. Logged request hashes are checked when present. Context shows submitted message content and assembled response text. The audit copies omit the local log directory and retain original sidecar bytes.
- Codex uses native call and response IDs, constrained by supplied turns. A unique match can receive a result or usage revision even after turn completion or compaction. Later usage replaces the accounting value. Token-count mirrors are ignored. The outbound envelope and dispatch time remain unknown.
- The Claude compatibility test retains a prefix and checks compact sorted JSON against an independent SHA-256 value. An unmatched tail reference stays in position. This verifies logical content only. There is no Claude reader.

## Codex correlation and relationships

A model activity appears at first output or usage. Explicit response IDs take precedence. Without a shared ID, pairing is inferred from a unique compatible unaccounted round or an open usage-first boundary and nearby output with a common sampling cutoff. Both Execution and Context expose `response_id`. Reordered tests exercise defensive behavior and establish no producer ordering guarantee. Missing IDs and cutoffs can make distinct responses indistinguishable.

An empty usage-first round cannot claim an unkeyed output whose cutoff includes an intervening user item. A cutoff before those inputs still allows a late output. Missing sequence evidence across that boundary or competing eligible usage records leave the relationship unresolved. Reimporting a previously misgrouped capture can change the later model ID once, from its accounting line to its first output line. The earlier usage round and independently anchored messages, tools and commands retain their IDs. Delayed accounting enriches the corrected round in place.

Compaction replaces input history and clears the current grouping. Known prior calls and responses can still receive updates without inserting old items into replacement history. Unknown records tagged for another window and ambiguous native matches retain the original row in session records under `native.unresolved` with a line diagnostic. Without window tags or identifying relationships, chronology can be the only evidence. Old input snapshots are not reconstructed retroactively.

A `Link::Parent` points from tool to model or command to tool. A response ID on a call or an explicit matching command call reference gives Recorded evidence. Grouped output and a single open tool in the same turn and window give Inferred evidence. Multiple open tools without a reference leave a command unlinked with a diagnostic. Commands retain their independent status and timing. An explicit command reference with no known call stays unresolved. Child thread references remain external.

## Windows sample results

| Snapshot | Turns | Rounds | Activities | Input coverage |
|---|---:|---:|---:|---|
| gev direct | 1 | 1 | 1 | 2 recorded |
| gev NEED | 1 | 2 | 3 | 2 then 4 recorded, including two retransmissions |
| Codex gevh development | 1 | 42 | 169 | 2,259 inferred, 421 unavailable |

The two loopback captures have no provider usage. The 305-row Codex fixture replaces identifiers and text and omits private fields. The original and sanitized rollout agree on counts across all rounds, including 41 paired tools, 58 commands and six file changes. Unavailable positions include opaque reasoning, additional tools and configuration. Counts include repeated occurrences. The separate synthetic window and damaged-record fixtures exercise edge cases and are excluded from totals.
