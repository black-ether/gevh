# Session discovery, inspection and recording import

gevh opens sessions in three ways: automatic discovery in ordinary terminal panes, a managed `--gev` launch, and recorded files passed to `--session`. This guide covers discovery, session history, managed launches, the supported recording formats and the external recording contracts. Playback controls are in [the playback guide](playback/README.md); the same session data is available headlessly through `--bin inspect` and the `gevh::session` library.

## Ordinary terminal panes

1. Start `gevh` with no source flag. Press Alt-L or Alt-J to split out a shell, or open a shell tab with Ctrl-R. Keep Session visible for status.
2. Run `gev open Cargo.toml` from the repository. Press `a` and look for **Monitoring**. No request is necessary; the editor extension must inherit its environment.
3. While the attached terminal has focus, Escape and Ctrl+C reach that terminal. Use Ctrl+Alt+arrow to change focus. For activity checks use only a local offline provider.
4. Press Escape to leave AI and `q` to quit the unchanged editor. The Session shows **Session ended**; inspect the snapshot, then repeat step 2 in the same shell to start a fresh session. Use Ctrl+G to show Session.

### Environment and privacy

An eligible shell and its descendants inherit `GEVH_PANE_ID=gevh-<pid>-<nanoseconds>` and a private `GEV_AI_LOG_DIR=<temp>/<GEVH_PANE_ID>` (created exclusively, 0700 on Unix). This enables research logging for any inheriting gev process that uses the logger. Recordings and sidecars can contain private data and remain under the OS temporary directory. gevh never inspects commands or changes the parent environment, shell profiles or extension registration; shells in recorded playback keep their original environment.

A nonempty inherited `GEV_AI_LOG_DIR` wins. Because gev also accepts `log_dir` in `ai.toml`, gevh conservatively skips injection when `GEV_CONFIG_DIR` or `.config/gev` configuration mentions a logging destination, even with an empty value; a managed launch reports the conflict. A profile that changes these variables after startup, or a launcher that clears them, can prevent attachment.

## Session discovery and history

- **Discovery.** Gev recordings (`events.jsonl` directly under session directories inside each shell's private root) are registered automatically while the shell's tab lives, unless gev monitoring is disabled in Settings → Monitoring. Every valid distinct recording is registered, across roots and within one root; canonical paths deduplicate so aliases never create a second record. A root's scan error never prevents other roots from registering, and explicitly removed recordings are not rediscovered automatically.
- **Monitoring.** Every live record has its own reader and is monitored independently of the default inspection target and of recorded playback. Monitoring continues with no open Session view and while terminals are detached. Completed and disconnected records are retained with their snapshots and projections; updating a recording preserves selection and pins.
- **Default inspection target.** The default names what new inspection views and Detail fallbacks follow; it is not the set of monitored sessions. The first real session may replace the demo placeholder, and later discoveries never change an existing valid real-session default. A new Session tab follows the focused Session view's binding when available, otherwise the default. Removing the default promotes the newest active live session over retained history, or restores a fresh demo in the configured mode when none remains; references to a removed identity stay unresolved.
- **Session tabs.** Successful live registration gives the new session one Session tab, labelled with its harness prefix and session id (for example `gev1`, `gev2`); every view of a session shows the same label. Automatic Session tabs, including a demo or restored default view adopted by the first discovered session, close when their session reaches a confirmed terminal state (ended or disconnected); manually created or rebound views stay open. When the final automatic Session tab has no fallback, it shows **No active sessions** bound to no record, and the next live session adopts it. Closing a tab closes only its view; monitoring and temporary ingestion gaps never close a session.
- **Picker.** `s Sessions (N)` in a Session tab's menu lists active live sessions only (waiting, following or draining); `h Discover` opens one popup with Codex and gev harness tabs listing retained workspace sessions and discoverable on-disk recordings for that harness. Enter or a click inspects, Ctrl+F follows a recording live, `x`, Delete or Backspace removes a retained record, and Ctrl+R or F5 refreshes. The selected harness catalog refreshes when Discover opens and other harness tabs load on demand; entries are cached only for the lifetime of the popup, so closing and reopening Discover starts a fresh catalog load with newly created recordings and updated index titles. Filtering, navigation and rendering use the cache, and full recording imports happen only on Inspect or Follow. Rows show a short native ID, conversation title and date; Codex titles come from `session_index.jsonl` matched by thread ID and stay distinct from recorded metadata titles. Entries deduplicate by native identity and canonical recording path, the picker marks the default (`· default`), and monitoring is concurrent regardless. Removing a record invalidates views and pins naming it without resolving them elsewhere; removing a session, closing a view or closing a terminal leaves other retained history intact and does not terminate an associated terminal.
- **Playback target.** One recorded playback transport is active at a time. Selecting a recorded session in the picker makes it the active target and pauses the previous transport in place without resetting its position; playback controls, seek, restart, the timeline and wakeups follow the active target. Live discovery, live selection and inspection-only binding never redirect playback.
- **Completion.** Only explicit gev `session_end` evidence with a clean final drain establishes completion; inactivity, temporary EOF and incomplete records do not. Losing the shell, closing its terminal tab or dismissing a detached terminal ends observation and drains the reader; detaching alone keeps monitoring, and reattachment keeps the same shell association. Without a clean end marker the status is disconnected. Closing gevh drops and joins the readers.

## Live Codex monitoring

Codex monitoring is enabled by default and discovers and follows Codex rollouts independently of terminals. Disable it in Settings → Monitoring to stop automatic discovery; existing readers, retained sessions, terminals and explicit Discover following continue. `--watch-codex` forces monitoring for one run without changing the saved preference. The sessions root is `$CODEX_HOME/sessions`, or `~/.codex/sessions` when `CODEX_HOME` is unset; only `rollout-*.jsonl` files under the `YYYY/MM/DD` hierarchy are considered, and empty, compressed and linked files are ignored. The first scan baselines existing recordings as history without importing them; later scans register new recordings and resume-on-growth for recordings that grew, while canonical-path deduplication, removal suppression and explicit stop-following reuse the ordinary session lifecycle. Codex recordings have no shell association: the thread ID recorded in `session_meta` is native identity, never workspace identity, and concurrent threads that share a session ID stay separate records.

Codex records no end marker, so a followed rollout stays **Monitoring** while readable and becomes **Disconnected** on a read error or replacement; it never reports **Session ended**. Press `u` in the `s Sessions` picker to stop following while keeping the retained snapshot and history; `x` removes the record and suppresses automatic rediscovery of that path. Discover lists Codex recordings and allows manual following whether or not automatic monitoring is enabled.

Recorded Codex metadata is consumed as recorded and never invented: the working directory comes from `session_meta.cwd` and later `turn_context.cwd` values, while branch and commit come from `session_meta.git` as captured at session creation. Codex records no repository root, name, detached flag or file status, so those stay unavailable and its repository row shows only the recorded fields labelled `at session start`; gevh never queries Git. The conversation title is not inside the rollout: it comes from the latest `session_index.jsonl` entry for the thread, read boundedly when the root is configured and when the Codex catalog loads or refreshes, and stays separate from recorded metadata titles. Terminal/process association, app-server integration, SQLite state databases and compressed `.jsonl.zst` rollouts are not supported.

## Managed gev

From a terminal with `gev` on PATH, run `gevh --gev Cargo.toml` or substitute another existing file. Use a wide terminal so Session, Detail and the editor are visible together. The launch uses a temporary layout and preserves saved pane arrangements. The editor must be registered with environment inheritance enabled; the gev extension launcher clears the environment otherwise. gevh leaves registration, provider settings and the parent environment alone.

To check attachment, focus the gev pane: it shows **Waiting for recording**. Press `a`; opening the AI panel changes the bottom bar to **Monitoring** without sending a request, and idle time or resizing leaves it connected. For an end-to-end inference check with a configured offline provider, ask a short question, switch between Execution and Context and pin the first model activity with `p` in Detail; its response and duration should update in place, and **Live** follows a second request. There is no timeline in a live session; the elapsed counter measures time since launch, including the wait for logging. Press Escape in the editor to leave the panel and `q` to quit an unchanged file: the final snapshot remains inspectable as **Session ended**. Escape and Ctrl+C go to the focused running editor; use Ctrl+Alt+arrow to move focus to Session before using Ctrl+C to quit gevh.

### Recording and lifecycle

`gev open <absolute-file>` starts the registered editor and waits for it. In managed mode that PTY command receives the new `GEV_AI_LOG_DIR`, created exclusively under the OS temporary directory as `gevh-<pid>-<nanoseconds>`. On panel open, gev creates `<stamp>-<session-id>/events.jsonl` and sibling `payloads/`. See the editor's research logging notice for the local path. These files can contain sensitive input, document content and answers and remain on disk subject to normal temporary-directory cleanup.

The adapter looks one directory below this launch root for the launch's recording, attaches once, and then follows the open file by identity and offset as records are appended. The logger writes referenced sidecars before each event; late or incomplete sidecars are retried briefly before ordinary missing-evidence handling. Cancelled requests can have partial responses and cancelled request or turn outcomes; cancellation alone leaves monitoring active.

Each explicit managed launch is independent: it creates its own waiting record, terminal association, private recording root and lifecycle, and an existing session is never transformed into a waiting record. Registration attaches to the waiting launch owning the recording's shell and preserves that record's identity, so views and pins naming it stay bound. A shell that exits before recording resolves only its own waiting launch; a recoverable registration failure leaves the waiting record waiting until retry. Managed launches coexist with ordinary discovery, and canonical-path deduplication still applies. Resumed-session reattachment is not implemented.

Normal logger shutdown emits `session_end`; that marker or loss of the PTY triggers a final read and finalization. A missing end marker, malformed record or unfinished line leaves the recording disconnected. Read errors, observed shrinkage and replacement stop the reader; a truncate and regrow past the old offset between polls on the same file can escape detection. An exit before logging starts reports a recording error. Closing the whole workspace cancels the reader.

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

Open a static snapshot with `cargo run --release -- --session codex tests/fixtures/codex.jsonl` or `cargo run --release -- --session gev tests/fixtures/gev/need/events.jsonl`. Click **Execution / Context** at the right of the Session toolbar. Each Context row shows the corresponding inspector round's ordered `inputs`, followed by its model dot. Drag with the middle button to pan. Shift+Left, Shift+Right, Shift+wheel and horizontal scrolling move three occurrences at a time. Brick widths count occurrences; outputs remain available through model Detail and Execution. See the [Context wall guide](context-wall/README.md) for the full visual guide and coverage limits.

The global bottom bar replays the loaded recording. Click **Live** on a Detail toolbar to follow observed activities independently of the selected wall. See the [playback guide](playback/README.md) for playback timing, rendered examples and manual checks. Headless inspection and the append API keep their existing behavior.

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

A model activity appears at first output or usage. Explicit response IDs take precedence. Without a shared ID, pairing is inferred from a unique compatible unaccounted round or an open usage-first boundary and nearby output with a common sampling cutoff. Both Execution and Context expose `response_id`. Reordered tests exercise defensive behavior and establish no producer ordering guarantee. Missing IDs and cutoffs can make distinct responses indistinguishable. Recorded session metadata follows the same rule: absent fields stay unavailable.

An empty usage-first round cannot claim an unkeyed output whose cutoff includes an intervening user item. A cutoff before those inputs still allows a late output. Missing sequence evidence across that boundary or competing eligible usage records leave the relationship unresolved. Reimporting a previously misgrouped capture can change the later model ID once, from its accounting line to its first output line. The earlier usage round and independently anchored messages, tools and commands retain their IDs. Delayed accounting enriches the corrected round in place.

Compaction replaces input history and clears the current grouping. Known prior calls and responses can still receive updates without inserting old items into replacement history. Unknown records tagged for another window and ambiguous native matches retain the original row in session records under `native.unresolved` with a line diagnostic. Without window tags or identifying relationships, chronology can be the only evidence. Old input snapshots are not reconstructed retroactively.

A `Link::Parent` points from tool to model or command to tool. A response ID on a call or an explicit matching command call reference gives Recorded evidence. Grouped output and a single open tool in the same turn and window give Inferred evidence. Multiple open tools without a reference leave a command unlinked with a diagnostic. Commands retain their independent status and timing. An explicit command reference with no known call stays unresolved. Child thread references remain external.
