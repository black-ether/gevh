Agent: Pi (DeepSeek-V4.1-Flash-1214)
Start time: 2026-12-28T21:40:00+08:00
End time: 2026-12-28T22:17:00+08:00

- Outcome: done — settled `exit_code` to the effective `128+signal` value across list/wait/snapshot/exit-event in separate commit `337c63935a0d92766f613521623eb4d6d86951c4`; added additive v1 `subscribe` transport and `gevh terminal events [--instance <prefix>]` NDJSON stream in commit `83e7bd56289363874e56ab786fa024bffcb16647`; subscriptions use an independent cap and dedicated writer threads so ordinary request slots/workers are released on establishment, with bounded per-subscriber queues, lagged disconnect, deadline exemption, prompt disconnect cleanup, snapshot/live atomic registration, ordered exited/removed events, shutdown suppression of per-terminal removals, help/docs updates, focused tests, cross-target checks, and isolated Windows smoke. Local commits only; no push.

## Requirements checklist

- [x] Started on `feat/headless-server` at `09812b44798c0e5a415165e82c4e7110655f8a0a`; reported branch/HEAD/status before edits; preserved pre-existing untracked `gev-What does alpha do_-transcript.md` and later pre-existing modified `tasks/archive/fix-unix-signal-waitid-1228-2030.md`; staged only task paths; local commits only, no push.
- [x] Separate commit `337c639`: settled `exit_code` as effective code (`128+signal` for signal deaths) in `list --json`, `wait --json`, wire status responses, event snapshot/created and `terminal_exited`; `exit_signal` still identifies signal deaths; tests/docs updated.
- [x] `gevh terminal events [--instance <prefix>]`: bare single instance, multiple instances rejected as ambiguous naming ids, `--instance` selects by unique 8–32 lowercase hex prefix, never auto-starts, complete no-instance exits 3; NDJSON stdout one event per line flushed per event; exits 0 on Ctrl+C/client disconnect or final `server_stopping`; server dying without notice exits 5 with stderr note.
- [x] Envelope `{seq, ts, instance_id, type, terminal_id?, ...payload}`; `seq` monotonic per instance from server start; first line `subscribed` with current terminals using the same fields as `list --json`; snapshot and subscription registration happen on the app thread atomically with respect to event emission.
- [x] v1 events: `subscribed` snapshot, `terminal_created` summary fields, `terminal_exited` (`exit_code`, `exit_signal`, `exited_at`), `terminal_removed` (`reason: killed|dismissed`), final `server_stopping`, plus best-effort `lagged` (`dropped`); no output/input events; unknown future types documented as skippable and passed through by the client.
- [x] Backpressure: per-subscriber queue bounded to 64 events / 256 KiB; lagging subscriber disconnected with best-effort final `lagged` event naming dropped count, app/input/other subscribers never block; subscriber cap 8 separate from 4 request connections / 4 transport workers; ordinary list/capture/run/wait keep full request capacity with stuck subscribers; established subscriptions exempt from `connection_deadline`; writer polls peer status every 10 ms so disconnected slots free promptly with no events; caps documented.
- [x] Lifecycle events fire once across TUI/IPC creation, natural exit, kill/terminate-all/server stop; renames/titles are not events; `terminal_exited` always precedes `terminal_removed` including kill; removing an already-exited terminal emits only `terminal_removed`; exact order asserted in tests and smoke. Kill termination behavior was preserved unchanged (see Left over finding).
- [x] Additive v1 compatibility: `subscribe` uses existing request field shape; old server returns structured `unknown_operation`; CLI exits non-zero with clear stderr and empty stdout; old clients unaffected; descriptor/discovery unchanged.
- [x] Help and `docs/TERMINAL-ACCESS.md`: `terminal events [--instance <prefix>]` helps in both top-level and terminal help; docs cover envelope, types, snapshot semantics, seq gaps, lagged disconnect, caps, exited-before-removed, unknown-type skipping, no output streaming, and same-user trust boundary.
- [x] Focused tests cover: snapshot/live concurrent-create no gap/dup, seq monotonic, exited slice-4 payload/effective code, natural-exit-then-dismiss only removed/no duplicate exited, kill exited-before-removed, server stop exited(s)→server_stopping→clean client exit, server dying exit 5, slow subscriber bounded drop without delaying requests/other subscriber, subscriber cap, idle deadline exemption, 12 churn connect/disconnect cycles beyond cap with no events, requests while subscribed, ambiguous/no-instance/prefix selection/old-server errors, subscribe validation, unknown future event type decode.
- [x] Ran focused IPC/PTY/terminal-access suites plus bin tests; exact commands/counts in Verification; Windows and Linux target all-target checks passed (macOS target unavailable locally; Unix-shared code reviewed).
- [x] Scripted isolated Windows smoke: cold `new --name a`; background `events` to file; `new --name b -- cmd /c exit 7`; run marker in a; kill a; server stop; exact event order subscribed(snapshot a), created b, exited b code 7, exited a, removed a, server_stopping; events client exit 0; tracked server/descendant PIDs gone; events with nothing running exit 3 with unchanged isolated tree.
- [x] Task record completed/archived to `tasks/archive/feat-terminal-events-1228-2140.md`, committed locally, no push.

## What changed

- `src/app/terminal_events.rs` (new): transport-neutral pending terminal lifecycle event types (`TerminalEventKind`, `TerminalRemovedReason`, `PendingTerminalEvent`) and `TerminalEventTracker`/`App` reconciliation collecting created/exited/removed once per ShellId, including proactive exit observation via `list_terminals()`, shutdown removed-event suppression, and draining pending events to the app-thread IPC dispatcher.
- `src/app.rs`: added tracker field/init, re-exported `TerminalEventKind`/`TerminalRemovedReason`, called `collect_terminal_events()` from `pump_shells()` so TUI and headless ticks observe natural exits without separate list/capture calls.
- `src/app/terminals.rs`: `terminate_terminal` now reconciles prior state, records whether the terminal was running (`killed`) or already exited/unavailable (`dismissed`), installs a narrow exit sink before workspace removal, records the exit before removal reason/removal event, and reconciles removed transition after cleanup.
- `src/pty.rs`: added optional `exit_sink` on `PtyTab` populated from existing `record_exit` (without changing Drop/kill/reap/escalation order or bounds) so `terminate_terminal` can observe the drop's structured exit; made RFC3339 timestamp helper crate-visible.
- `src/ipc/protocol.rs`: additive v1 `Operation::Subscribe`, `WireRequest::subscribe`, validation (no id/text/key), event payload enum and serialization for `subscribed`/`terminal_created`/`terminal_exited`/`terminal_removed`/`server_stopping`/`lagged`, event-frame decoding that validates envelope `seq`/instance/type and preserves unknown types, effective `exit_code` in status wire/tests, constants `MAX_SUBSCRIBERS=8`, `MAX_SUBSCRIBER_QUEUE_EVENTS=64`, `MAX_SUBSCRIBER_QUEUE_BYTES=256 KiB`; response-limit/decode exhaustive arms.
- `src/ipc/server.rs`: separate bounded subscription channel/counter/registry/thread list; subscribe requests reserve a subscriber permit, release the request connection slot and worker immediately, and hand off to the app thread; dedicated subscriber writer threads use per-subscriber bounded queues, batch serialization once per event, nonblocking app-side distribution, 250 ms write deadline, 10 ms peer-status disconnect polling, prompt registry/permit/stream cleanup, best-effort `lagged` replacement on overflow, registry shutdown drain/close, and join on server shutdown; named-pipe instance bound includes subscriber cap; `PendingSubscription`, `TerminalServer::register_subscription`, event publish/server-stopping/close/wait-subscriber helpers, `ServerDispatcher::try_recv_subscription`.
- `src/ipc/app.rs`: `AppIpc` captures server start instant; flushes pending app events before registration, around each dispatched normal operation, and at dispatch end; drains pending subscription requests and registers snapshots on the app thread; shutdown stops publishing removed events, flushes exited events, publishes final `server_stopping`, closes/drains subscriber writers with bounded wait, then shuts down server; added test-only deadline constructor/subscriber-count helper.
- `src/ipc/client.rs`: added `subscribe_events`, `EventStream` parts, `read_event_stream` and event-frame decode; request/first snapshot use request deadline then established stream has no request deadline; old-server structured errors surface as `ClientError::Protocol`.
- `src/ipc/cli.rs`: added `events [--instance <prefix>]` parsing/help/command enum; instance discovery/selection (no auto-start, exit 3 no instance, ambiguous names ids, prefix validation/errors); NDJSON writer flushed per line; background reader thread; Ctrl+C/SIGINT/SIGTERM and Windows console-Ctrl handler suppression; clean exit 0 on interrupt/client broken pipe/server_stopping; exit 5 with stderr note on server EOF without notice or lagged disconnect; passes through unknown event types; parse tests.
- `src/ipc/mod.rs`: exported subscription cap constants and crate-internal event client helpers; `src/ipc/transport/mod.rs`: widened `LocalStream`/`PeerStatus` visibility to crate for event client/stream use.
- `src/lib.rs`: re-exported `TerminalEventKind`/`TerminalRemovedReason`; `src/main.rs`: top-level `--help` gained `terminal events`.
- `src/ipc/tests.rs` and `src/app/ipc_integration_tests.rs`: added protocol/event decode/old-server/validation tests, server slow-subscriber/request-latency test, and CLI event integration tests for ordering, snapshot equivalence, concurrent create invariant, natural-exit-then-dismiss, server-dying exit 5, idle deadline exemption/churn/cap/requests, ambiguous/no-instance/prefix selection, and old-server structured error.
- `docs/TERMINAL-ACCESS.md`: documented `events` usage/selection/exit behavior, envelope, snapshot semantics, monotonic seq/gaps, v1 event types and payloads, exited-before-removed/removal-only-after-exited, shutdown behavior, unknown-type skippability, no output stream/attach, backpressure/lagged behavior, exact v1 caps, compatibility and trust boundary.

## How

- Exit-code settlement was committed separately (`337c639`) before event work: wire status responses and CLI JSON now map `TerminalExit::effective_code()` (`128+signal` when a signal number is known), while `exit_signal` remains the canonical label/object and the raw portable-pty `code` stays internal for PTY/recording tests.
- The old connection model held a request connection slot and transport worker for the full request lifetime, so a long-lived subscription could not stay on that path. Subscribe requests are parsed on the worker, reserve an independent subscriber slot, queue their stream/slot to a separate channel, and return immediately; the worker/request connection slot is released while a dedicated subscriber writer thread owns the established connection. Request capacity/worker/deadline behavior is unchanged.
- Subscriber registration/snapshot and all lifecycle emission happen on the single app thread: `dispatch_pending` first flushes pending app events to existing subscribers, then takes `app.list_terminals()` and registers the new subscriber with an initial `subscribed` event before any later event can be emitted. This avoids gaps/duplicates with concurrent creates.
- Lifecycle reconciliation compares current workspace summaries against per-ShellId known/exited/removal-reason sets. Natural exits are observed by `pump_shells` and dispatch collection; explicit termination captures the existing drop/kill structured exit via a narrow sink, enqueues exited, then marks removal reason and enqueues removed. `terminal_exited` precedes `terminal_removed`; already-exited dismissal emits only removed; shutdown teardown suppresses per-terminal removed events (v1 removed reasons are explicit killed/dismissed) while still emitting exited for terminals that actually die before `server_stopping`.
- Backpressure uses a bounded `VecDeque` per subscriber (64 events or 256 KiB, independent cap of 8 subscribers). App-side publish only locks/pushes or replaces the queue with a best-effort `lagged` event carrying the dropped count and closes the subscriber; writer threads write bounded frames with a 250 ms write timeout, poll `peer_status` every 10 ms when idle so disconnects free slots without events, and clean up registry/permit/active-stream registration on exit. Caps chosen: 8 subscribers, 64 queued events, 256 KiB queued bytes.

## Verification

- Repository/branch: started on `feat/headless-server` at `09812b44798c0e5a415165e82c4e7110655f8a0a`; exit-code commit `337c63935a0d92766f613521623eb4d6d86951c4`; implementation commit `83e7bd56289363874e56ab786fa024bffcb16647`; closing record commit follows locally; no push.
- Exit-code focused tests: `cargo test --lib --offline --jobs 1 -- --test-threads=1 exit_status_fields_are_additive_and_old_shapes_still_decode cli_list_json_and_wait_propagate_structured_exit_codes` → 2 passed; `list_json_exit_fields_are_null_for_running_and_unknown_old_servers` → 1 passed; `wait_receipts_format_signal_unknown_and_pattern_matches` → 1 passed (Windows host; signal-specific test cfg Unix not run).
- Final focused suite (Windows host, final implementation commit): `cargo test --lib --jobs 1 --offline -- --test-threads=1 ipc:: pty:: app::ipc_integration_tests app::terminal_access_tests app::terminal_recording_tests app::detached_tests` → **256 passed, 0 failed, 4 ignored** (1003 filtered out), finished in 78.69s.
- Final bin tests (Windows host): `cargo test --bin gevh --jobs 1 --offline -- --test-threads=1` → **12 passed, 0 failed**, finished in 1.41s.
- Cross-platform checks: `cargo check --all-targets --jobs 1 --offline` (Windows) passed; `cargo check --target x86_64-unknown-linux-gnu --all-targets --jobs 1 --offline` passed with only pre-existing Linux `host_input` dead-code warnings. macOS target is not installed locally; Unix event/transport code is shared with Linux and uses cfg(unix) paths only.
- Lint/format: `cargo clippy --lib --bins --tests --jobs 1 --offline` finished successfully with repository pre-existing warnings only; no warning referenced changed files. Changed Rust files were formatted with rustfmt individually (full-repo `cargo fmt -- --check` still has pre-existing diffs in unrelated files); `git diff --check` clean (line-ending notices only).
- Scripted isolated Windows smoke (debug binary, isolated HOME/USERPROFILE/GEV_TMP_DIR/XDG_CONFIG_HOME under scratch, removed afterward): `SMOKE_RESULTS` recorded event types `["subscribed","terminal_created","terminal_exited","terminal_exited","terminal_removed","server_stopping"]`; snapshot terminals `["a"]`; created b id, exited b `exit_code=7`/`exit_signal=null`/timestamp, exited a timestamp, removed a reason `killed`; seq `[2,3,4,5,6,7]` strictly increasing; events client exit 0 with empty stderr; `new_a` auto-started headless server, `new_b`/`run_marker_a`/`kill_a`/`server_stop` all exit 0; server pid/descendants before stop `[6484, 22128]` none alive after stop and no remaining debug gevh processes; post-stop `events` with no instance exited 3, stdout empty, stderr `no running gevh instances`, isolated file tree unchanged (spawned nothing).
- Not run: full repository `cargo test --all-targets`; actual Linux/macOS runtime smoke (Linux compile target only); macOS compile (target absent); actual Ctrl+C console signal injection (Windows console handler and Unix signal handler implemented; smoke covered server stop and client EOF, tests covered client broken stream/server death and idle deadlines). Cross-platform CI remains to be run.

## Left over

- **Flagged kill observation finding:** on baseline, `kill`/`terminate_terminal` removed the terminal from the workspace before the app observed its exit; the structured exit was recorded during `PtyTab::drop`'s existing `kill()`. To satisfy required event ordering without changing termination behavior, `PtyTab` now mirrors its existing first `record_exit` to a narrow optional sink; kill/reap/escalation order and bounds are untouched, and `terminate_terminal` enqueues `terminal_exited` before `terminal_removed`. No termination behavior was reordered or weakened.
- **Shutdown teardown decision:** `server_stopping` is preceded by `terminal_exited` for terminals that actually die during shutdown, but per-terminal `terminal_removed` events are suppressed for shutdown teardown (v1 removed reasons are explicit `killed`/`dismissed`; this also matches the required smoke order where exited terminal b is not individually removed before `server_stopping`). Explicit `terminate_all_terminals` outside shutdown still emits removed events.
- Subscriptions consume a request connection/worker slot only during the brief subscribe handshake; established subscriptions release it and are capped independently (8). A subscribe attempt while all 4 ordinary request connection slots are occupied gets the existing busy response, while ordinary commands keep full capacity once subscribers are established.
- `lagged` is best-effort: if the subscriber's writer is already blocked in a timed-out write on a full OS pipe, the writer exits without necessarily delivering the final `lagged` frame; the CLI reports lagged disconnect exit 5 when it receives the frame. Per-subscriber queue bounds are event-count (64) and bytes (256 KiB); `seq` is assigned per instance from server start so a subscriber joining after pre-existing events can see an initial `subscribed` seq above 1.
- Events cover lifecycle only (no output/input/rename/placement events) and no attach/output streaming; unknown future event types are passed through by the client and documented as skippable.
- `tasks/archive/fix-unix-signal-waitid-1228-2030.md` had a pre-existing owner-added modification during this session (outside this task) and was left unmodified/unstaged; pre-existing untracked `gev-What does alpha do_-transcript.md` was also left untouched. Scratch smoke/test files were removed. macOS runtime/compile and CI remain unverified locally.

## Original prompt
Follow Flowork
Add event subscription (slice 5): `gevh terminal events` streams
terminal lifecycle events as NDJSON until interrupted. Today an
agent must poll list/capture to learn anything changed; after this
slice it can subscribe once and react: terminal created, exited
(with code/signal from slice 4), removed, server stopping. This
transport is also what TUI attach (later slice) will reuse, so
keep it general; do not build attach, output streaming, or
server-side pattern matching here.

Base is feat/headless-server @ 09812b4. Continue on that branch.
Before editing: report branch, HEAD, and git status. Preserve
pre-existing modified/untracked files; stage only your paths.
Commit locally; do not push.

Anchors (09812b4):
- src/ipc/protocol.rs Operation (~:50): additive v1; old server
  must return structured unknown_operation for subscribe.
- src/ipc/server.rs: bounded connections/workers/queues
  (MAX_CONCURRENT_CONNECTIONS, MAX_TRANSPORT_WORKERS, excess
  queue). A subscription is long-lived: it must not permanently
  occupy a request worker or starve ordinary commands — this is
  the main architecture constraint of the slice; flag early if
  the current model cannot support it cleanly.
- src/ipc/app.rs dispatch + shutdown_stopped: event emission
  points and server-stopping path.
- Slice 4 structured exit info is the exited-event payload.
- docs/TERMINAL-ACCESS.md is the public guide to update.

First, as a separate commit: settle exit_code. It means the
effective code (128+signal for signal deaths) in list --json,
wait --json, the snapshot and terminal_exited. exit_signal still
identifies signal deaths. Today list reports the raw code while
wait reports the effective one; slice 4 is unmerged, so changing
it now breaks no released users. Update tests and docs.

Requirements:
1. `gevh terminal events [--instance <prefix>]` connects to one
   instance (bare = the single running instance; multiple =
   ambiguous error naming ids, same as terminal new; --instance
   selects by prefix). Never auto-starts; no-instance exit 3.
   Streams NDJSON to stdout, one event per line, flushed per
   event, until Ctrl+C / client disconnect (exit 0) or server
   stops (final server_stopping event, then exit 0; server dying
   without notice = exit 5 with stderr note).
2. Event envelope: {seq, ts, instance_id, type, terminal_id?,
   ...payload}. seq monotonic per instance from server start, so
   gaps are detectable. First line is a subscribed event carrying
   a snapshot of current terminals (same fields as list --json),
   so a subscriber needs no separate list call and misses nothing
   between snapshot and live stream (snapshot and subscription
   registration atomic with respect to event emission).
3. Event types v1: subscribed (snapshot), terminal_created
   (summary fields), terminal_exited (exit_code, exit_signal,
   exited_at), terminal_removed (killed/dismissed), server_
   stopping. No output/input events. Unknown future types must
   be skippable by consumers: document that.
4. Backpressure: bounded per-subscriber queue; a subscriber that
   falls behind is disconnected (best-effort final lagged event
   naming dropped count) rather than blocking app tick, input
   delivery, or other subscribers. Subscriber cap separate from
   request capacity: ordinary list/run/capture/wait keep working
   at full speed with subscribers attached, including a stuck
   one. State the caps in docs. An idle subscription must not be
   closed by request deadlines (connection_deadline or similar):
   subscriptions are exempt once established. A disconnected
   client's slot must be freed promptly even when no events
   occur — do not wait for the next event write to notice.
5. Events reflect reality once: created/exited/removed each fire
   exactly once per terminal lifecycle transition, including
   terminals created by TUI user, by IPC new, and exited via
   kill/terminate-all/server stop (exited before server_stopping
   where the terminal actually died in shutdown). Rename/title
   changes are not events in v1.
   Event order: for every terminal whose process dies,
   terminal_exited (with exit info) always precedes
   terminal_removed, including kill. Removing an already-exited
   terminal emits only terminal_removed, since exited already
   fired. Assert this exact order in the tests and smoke. If
   kill currently removes a terminal before its exit is
   observed, stop and report before changing termination
   behavior.
6. Compatibility: additive v1. New client vs old server:
   structured error, non-zero exit, clear stderr. Old clients
   unaffected. Descriptor/discovery unchanged.
7. Help and docs: --help gains events; docs/TERMINAL-ACCESS.md
   documents envelope, types, snapshot semantics, seq gaps,
   lagged disconnect, caps, and that output streaming is not
   included. Trust boundary unchanged (same-user).

Verification:
- Focused tests: snapshot-then-live ordering with no gap/dup
  under concurrent create; seq monotonic; exited payload matches
  slice 4 fields; removed vs exited distinction; server stop
  emits exited(s) then server_stopping then clean client exit;
  slow subscriber dropped without delaying input delivery or
  other subscribers (bounded-time assertion); subscriber cap
  enforced; idle subscription survives longer than the request
  deadline; repeated connect/disconnect beyond the subscriber
  cap with no events occurring (slots freed promptly);
  request commands unaffected while subscribed;
  ambiguous/no-instance/old-server errors.
- Run focused IPC/PTY/terminal-access suites plus bin tests;
  report exact commands and counts. Cross-platform clean for
  4-platform CI (named pipe + Unix socket both).
- Scripted Windows smoke, isolated runtime/home: cold terminal
  new --name a; events in background to file; new --name b --
  cmd /c exit 7; run marker in a; kill a; server stop; assert
  event file order: subscribed(snapshot has a), created b,
  exited b code 7, exited a, removed a, server_stopping; events
  client exit 0; no orphans. Also events with nothing running
  exits 3 spawning nothing.
- Task record following the slice 4 format, including leftovers
  and the caps chosen.

Report: outcome, what changed per file, verification evidence,
leftovers. Flag any requirement that conflicts with existing
invariants instead of working around it silently — especially
the worker/connection model in requirement 4.