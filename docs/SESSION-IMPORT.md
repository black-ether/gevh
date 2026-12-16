# Local session inspection

## Ordinary terminal panes

1. Start `gevh` with no source flag. Press Alt-L or Alt-J to split out a shell. A shell tab opened with Ctrl-R also works. Keep Session visible for the status.
2. Run `gev open Cargo.toml` from the repository. Press `a` and look for **Monitoring**. No request is necessary. The editor extension must inherit its environment.
3. While the attached terminal has focus, Escape and Ctrl+C reach that terminal. Use Ctrl+Alt+arrow to change focus. Check that the Session and Detail views have no recorded transport. For activity checks use only a local offline provider.
4. Press Escape to leave AI and `q` to quit the unchanged editor. Check **Session ended**, inspect the snapshot, then repeat step 2 in the same shell. Escape at the idle prompt stays in the shell. Use Ctrl+G to show Session.

### Environment and privacy

The existing PTY command builder supplies `GEVH_PANE_ID=gevh-<pid>-<nanoseconds>` and `GEV_AI_LOG_DIR=<temp>/<GEVH_PANE_ID>` to each eligible shell and its descendants. The directory is created exclusively (0700 on Unix). This enables research logging for **any** inheriting gev process that uses the logger. Recordings and sidecars can include private data and remain under the OS temporary directory. gevh never inspects commands or changes the parent environment, shell profiles or extension registration. Shells in recorded playback keep their original environment.

A nonempty inherited `GEV_AI_LOG_DIR` wins. Because gev also accepts `log_dir` in `ai.toml`, gevh checks `GEV_CONFIG_DIR` or `.config/gev` under HOME, USERPROFILE or HOMEDRIVE plus HOMEPATH, in that order. The conservative check skips injection for unreadable configuration or a possible logging key, including non-comment lines mentioning `log_dir` or escaped double-quoted keys. This can opt out even for an empty value or an unrelated mention. Ordinary shells still open and no shared destination is searched. Managed launch reports a configuration conflict. A profile that changes these variables after startup or a launcher that clears them can prevent attachment.

### Binding and replacement

The workspace owns the session registry and every live recording binding. A terminal identity is the stable PTY `ShellId`, independent of reusable layout slots. Each live `SessionRecord` carries the adapter name, recording path, native ID from the ingested session, its own reader, installed snapshot, projection and lifecycle state. Every ordinary shell receives a private recording root, independent of the default inspection session or recorded playback. `Workspace::register_live` accepts an explicit path and can register concurrently with any other live reader; `App::register` remains the window-facing entry that updates placeholder bindings and synchronizes only the registered session. Future Codex support needs a trusted way to associate the pane with its native session and path, plus a reliable completion signal. It can bypass gev discovery. No registration hook is installed.

The existing PTY tick checks every eligible terminal recording root independently at most every 250 ms. `gev::recordings` accepts nonempty regular `events.jsonl` files directly under session directories with a canonical path inside the assigned root; trusted-root boundaries are unchanged. A tab remembers processed paths for its lifetime. Every valid unseen candidate in a pass is registered, whether it is alone, in another root or one of several recordings in the same root; there is no single-winner or ambiguity skip. Canonical paths deduplicate in the workspace, so aliases never create a second record or reader. One root's scan error is stored against that root and never prevents other roots from registering. A candidate is marked processed only after registration succeeds (or resolves as an existing duplicate or an explicitly removed recording). A recoverable registration failure stays unseen and retries after a 500 ms candidate cooldown with the 250 ms scan throttle instead of a tight retry loop. Explicitly removed recording paths are suppressed from automatic rediscovery. Scanning (`discovery::scan`), register-all policy (`discovery::policy`) and registration remain separate stages.

Discovery and polling are independent of the default inspection target and recorded playback. Every active reader is polled on each tick and each updated session synchronizes only its own projection and views. Completed and disconnected records are retained with their snapshots and projections instead of being replaced. Default selection is separate from registration: the first real session may replace the demo placeholder, and subsequent discoveries never change an existing valid real-session default. A new recording receives a fresh `SessionId`, except that the recording of an explicit waiting launch keeps that waiting record's identity; registering the same canonical recording path resolves to the existing record without another reader. Existing views bound to real sessions keep their bindings, their inspection positions and their Detail pins; only demo placeholders and waiting placeholders bind to a real session, resetting with the established replacement rules. Within a recording, ordinary snapshot updates preserve selection and pins. Polling continues with zero open Session views, while terminal tabs are detached, and while the default session is historical, static or playing. A new inspection view in a pane with a Session view follows that focused binding; otherwise it uses the stable default. Removing the default deterministically promotes the newest active live session over retained history (the newest remaining record when no live session is active), or restores a fresh demo using the configured application mode when none remains, and references to the removed identity stay unresolved.

Successful live registration also ensures one Session tab for the new session. Existing views rebound from a demo placeholder or already bound to the waiting launch's preserved identity are reused; otherwise one Session tab is appended to the focused Session-containing pane, else the last-interacted valid Session pane, else an existing Session-containing pane, else the focused pane, without stealing focus or changing any active tab. Duplicate registration, rendering and subsequent recording updates never create or recreate automatic tabs, and closing an automatic tab closes only its view while monitoring continues. Automatic provenance lives on the window's `SessionView` (never on `SessionRecord` or in persisted layout): automatic registration tabs, default pane strips and restored default Session slots are automatic and disappear when their session reaches a confirmed terminal lifecycle state (`ended` or `disconnected`), including the initial demo view adopted by the first discovered session; manually created or deliberately rebound Session views remain available after session completion. The active automatic tab uses the existing tab fallback without stealing focus, other monitored sessions continue, completed records/snapshots/metadata and Detail pins remain available through the session picker, SessionIds are never reused, and temporary ingestion gaps or inactivity never close a tab. Session tabs display a compact label derived from the record's harness prefix (at most five characters) and workspace `SessionId` (for example `gev1`, `gev2`, `codex3`, `claud4`); every view of the same session shows the same label, and layout persistence still stores only `session`/`session-n` slots, never runtime ids.

The tab menu's `s Sessions (N)` lists active live sessions only (waiting, following or draining); `h History (N)` lists retained inactive sessions, including completed, disconnected and imported/recorded sessions (the synthetic demo placeholder is in neither list). History and its count omit cleanly completed live sessions with no recorded user turns or execution activity, while keeping incomplete, failed/cancelled and previously active sessions. Both menus bind a pane's Session tab on Enter and explicitly remove a retained record with `x`. When the final automatic Session tab has no fallback tab to close into, it stays as an empty Session presentation showing "No active sessions": it binds no `SessionId`, creates no synthetic `SessionRecord`, preserves presentation preferences, and is adopted by the next discovered live session without a redundant tab, while manually created or deliberately rebound historical views remain untouched. Detail pins, retained records, snapshots and monotonic SessionIds are preserved. The active recorded playback transport is one session at a time. Selecting another recorded session through the picker makes it the active target; switching pauses the previous transport without resetting its position. Playback controls, seek, restart, the timeline and wakeup deadlines follow the active target, while other retained recordings keep their own independent snapshots and paused positions. Live discovery, selecting a live session in the picker and inspection-only view binding never redirect playback. Playback status reflects whether the active recorded transport is playing.

The tab menu session picker lists registered sessions by identity, harness and lifecycle status and binds the pane's Session tab to the selected session, resetting only that view's inspection state. Selecting a recorded session also makes it the active playback target. The picker marks the default inspection target (`· default`); every live record with a reader is monitored concurrently, independent of that marker. Explicitly removing a session record invalidates views and Detail pins that name it without resolving them against another session: a removed pinned Detail renders an unavailable state, and closing a view, closing a terminal or removing a session never erases retained history or terminates an associated terminal. Completing, disconnecting or removing one session leaves other readers running. Discovery coordination (throttle, per-root errors and candidate retry cooldown) lives in `Workspace`.

Explicit managed launches are independent. Each launch creates its own waiting `SessionRecord`, terminal association, private recording root and lifecycle; an existing session is never transformed into a waiting record. Registration attaches to the waiting launch owning the recording's shell and preserves that waiting record's `SessionId`, so views and pins naming it stay bound. A shell that exits before recording resolves only its own waiting launch, recoverable registration failures leave the waiting record waiting until retry, and successful, failed, completed, terminated or removed launches do not affect other sessions. Managed launches coexist with ordinary discovery and canonical-path deduplication still applies. Resumed-session reattachment is not implemented.

Only explicit gev `session_end` evidence with a clean final drain establishes completion. Neither inactivity nor temporary EOF closes a session. Losing the shell, closing its terminal tab or dismissing a detached terminal ends observation and drains the reader; detaching the terminal alone leaves monitoring running and reattachment keeps the same shell association. Without a clean end marker the status is disconnected. If the editor dies silently while its shell survives, the reader may stay attached indefinitely. Close or dismiss the affected terminal to release it. Closing gevh drops and joins the readers. Discovery owns no thread or persistent directory handle.

### Physical acceptance for concurrent monitoring

1. Run `gevh` from the repository root in a terminal that has `gev` installed and its editor extension registered with environment inheritance. Open two ordinary terminal panels (for example Alt-L + Alt-J, or split and spin a second shell).
2. In the first terminal run `gev open Cargo.toml`, press `a` and leave it waiting/open; in the second terminal run `gev open README.md` and do the same. Both panels should show **Monitoring**, and the session picker (`s` in the tab menu) should list two distinct `following` records with separate identities; one is marked `· default`.
3. Choose the first session in the picker in one Session tab, the second in another Session tab (open a Session tab in a second pane if desired). Each view should show its own snapshot and continue updating independently. Ask for a short change in only one editor and confirm only that view's activity changes.
4. Close/complete one editor (`q`), disconnect another terminal, or remove one record with `x` in the picker; the other session should stay **Monitoring** and continue receiving updates. Detach a terminal with `d` while its session is live and confirm its record keeps updating after the tab is gone.
5. With no Session tabs open (all Session views closed), confirm the picker still lists live sessions and updates continue when the editor writes more events. Press Ctrl+G or reopen a Session tab to inspect them again.

### Physical acceptance for independent session lifecycle

1. Start `gevh` and open two ordinary gev sessions as above. Confirm the first registered recording replaces the demo as `· default` and the second registration leaves the default marker unchanged; opening a new Session tab follows the focused Session view's binding, and a fresh pane with no Session binding uses the default.
2. Remove the current default with `x` in the session picker while at least one other live recording is `following` and an ended recording is retained. The default should move to the newest active live session rather than the newer retained history; remove again to verify the deterministic fallback. Remove the final record and confirm a fresh demo appears in the configured mode (try `s` to switch to Stress before removing the last record: the restored demo should start in Stress).
3. Run `gevh --gev <file>` from a terminal with gev installed. The managed launch shows its own waiting record; pressing `a` in the editor changes it to **Monitoring** without changing its `SessionId`. Open an ordinary shell in the same workspace and start another gev recording: both sessions should be monitored independently and the default should remain the managed session. Quit/kill one editor or terminal and confirm the other stays **Monitoring** and the failed/completed record keeps its own status.
4. In a recorded playback session (`gevh --session codex tests/fixtures/codex.jsonl`), start an ordinary gev recording in a shell pane. Playback should stay on the recorded session and keep advancing; selecting the live session in the picker must not redirect the playback transport. Check pause, seek, restart at EOF and the timeline clock target the recorded session.
5. Multiple simultaneously retained recordings can only be inserted through the library test fixtures (there is no multi-file import UI yet); run `cargo test --lib app::lifecycle_tests` and observe `picker_switches_recorded_playback_target_without_resetting_previous_position` for picker-driven target switching, preserved positions and one active transport.

### Physical acceptance for automatic session tabs

1. Start `gevh` and register one ordinary gev session as above. The existing demo Session tab adopts it and is labelled `gev1`; no duplicate tab appears, focus does not move and the active tab is unchanged.
2. Register a second gev session from another terminal. One new Session tab labelled `gev2` appears in the focused Session-containing pane without becoming active or stealing focus; other panes do not receive copies.
3. Open an additional Session tab (the `+` control) or split a Session pane; every view of one session shows the same short label, while each view keeps its own Execution/Context mode, selection and scroll.
4. Close the automatic `gev2` tab with Alt+W or the pane's close action while its editor keeps writing events. The tab stays closed, monitoring continues (the session picker still lists it as `following`) and the remaining tab is unaffected.
5. Exit one editor cleanly. Its automatic Session tab disappears without stealing focus or disturbing the other session; the completed record remains in the session picker, a new manual Session tab can inspect it, and any manually created or rebound view of it stays open. Check the tab menu: `s Sessions (N)` counts only active live sessions and `h History (N)` lists the completed session (and any imported recordings). Remove the record with `x` in the History menu: its manual views remain as unavailable views and the other session stays unaffected. Leave an editor running with no new events for a while: its automatic tab stays open.
6. Close every non-Session tab in a pane while its only Session tab is an automatic active-session tab, then exit that editor cleanly. The final Session tab remains as an empty presentation showing **No active sessions** rather than stale history or demo data. Start another editor recording under a terminal root: the empty presentation adopts the new session without opening a redundant tab.
7. Run `gevh --gev <file>`: the waiting launch's adopted view changes to **Monitoring** without adding a duplicate Session tab under its preserved identity, and closes automatically when the session ends.

### Windows verification

In a release build, 2,000 consecutive discovery calls averaged 144 µs with one empty pane root and 160 µs with ten previously seen recordings. At four checks per second this is approximately 0.58–0.64 ms of elapsed scan time per second for one idle pane on this machine. This measures the incremental synchronous work, not process CPU usage. Slow temporary storage and more panes can increase it. The seen set grows by one path per consumed or skipped candidate until the tab closes. Concurrent reader scaling measurements with 1, 2, 5 and 10 live readers are recorded in the L4.2a task evidence; each reader polls at 150 ms on its own worker while the UI tick continues at the existing 50 ms wakeup.

## Managed gev

From a terminal with gev on PATH, run `gevh --gev Cargo.toml` or substitute another existing file. Use a wide terminal so Session, Detail and the editor are visible together. The launch uses a temporary layout and preserves saved pane arrangements. The editor needs to be registered with environment inheritance enabled. The gev extension launcher clears the environment for installations without this permission. gevh leaves registration, provider settings and the parent environment alone.

### Manual acceptance

1. Check **Waiting for recording**, focus the gev pane and press `a`. Opening the AI panel should change the bottom bar to **Monitoring** without sending a request. Resize the pane and type in the panel. Idle time should leave it connected.
2. For an end-to-end inference check, use an already configured offline provider. Ask a short question, switch between Execution and Context, and pin the first model activity with `p` in Detail. Check that its response and duration update in place. Use **Live** to follow a second request. Switch profiles and densities. There should be no timeline. The elapsed counter measures time since launch, including the wait for logging.
3. Press Escape in the editor to leave the panel and `q` to quit an unchanged file. The final snapshot should remain inspectable with **Session ended**. Escape and Ctrl+C go to the running editor when focused. Use Ctrl+Alt+arrow to move focus to Session before using Ctrl+C to quit gevh.

### Recording and lifecycle

`gev open <absolute-file>` starts the registered editor and waits for it. In managed mode that PTY command receives the new `GEV_AI_LOG_DIR`. The directory is created exclusively under the OS temporary directory as `gevh-<pid>-<nanoseconds>`. On panel open, gev creates `<stamp>-<session-id>/events.jsonl` and sibling `payloads/`. See the editor’s research logging notice for the local path. These files can contain sensitive input, document content and answers. They remain on disk subject to normal temporary-directory cleanup.

The adapter looks only one directory below this launch root and rejects ambiguous candidates. Once attached, the reader follows one open file by identity and offset. It polls every 150 ms, draining bursts in 64 KiB batches on a worker. Ingestor holds partial bytes until newline. The logger writes referenced sidecars first, then writes and flushes each event. For late or incomplete sidecars the live path retries in order for up to three seconds, then uses ordinary missing-evidence handling. Exit drains remaining bytes immediately. Only the newest changed snapshot waits for the UI. Session cloning and wall reindexing still scale with accumulated history.

Cancelled requests can have partial responses and cancelled request or turn outcomes. Cancellation alone leaves monitoring active. Normal logger shutdown emits `session_end`. The marker or loss of the PTY triggers a final read and Ingestor finalization. A missing end marker, malformed record or unfinished line leaves the recording disconnected. Read errors, observed shrinkage and replacement stop the reader. A truncate and regrow past the old offset between polls on the same file can escape detection. An exit before logging starts reports a recording error. Closing the whole workspace cancels the worker.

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
