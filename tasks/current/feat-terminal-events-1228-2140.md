Agent: Pi (DeepSeek-V4.1-Flash-1214)
Start time: 2026-12-28T21:40:00+08:00
End time:

- Outcome:

## Requirements checklist

- [ ] Started on `feat/headless-server` at `09812b44798c0e5a415165e82c4e7110655f8a0a`; preserved pre-existing untracked `gev-What does alpha do_-transcript.md`; staged only task paths; local commits only, no push.
- [ ] Separate commit settling `exit_code` as effective code (`128 + signal` for signal deaths) in `list --json`, `wait --json`, snapshots and `terminal_exited`, with `exit_signal` still identifying signal deaths; tests and docs updated.
- [ ] `gevh terminal events [--instance <prefix>]`: selects one instance (bare single, ambiguous ids error, prefix selection), never auto-starts, no-instance exit 3; NDJSON stdout flushed per event; clean exit 0 on interrupt/client disconnect or final `server_stopping`; exit 5 + stderr note if server dies without notice.
- [ ] Envelope `{seq, ts, instance_id, type, terminal_id?, ...payload}`; per-instance monotonic `seq` from server start; first event `subscribed` carries current-terminal snapshot identical to `list --json`; snapshot + subscription atomic with respect to event emission.
- [ ] v1 events: `subscribed` snapshot, `terminal_created` summary fields, `terminal_exited` exit fields, `terminal_removed` reason (killed/dismissed), `server_stopping`; no output/input events; unknown future types documented as skippable.
- [ ] Backpressure: bounded per-subscriber queue, lagging subscriber disconnected with best-effort final `lagged` event naming dropped count without blocking app tick/input/other subscribers; subscriber cap separate from request capacity; ordinary commands unaffected with subscribers including stuck one; caps documented; established subscriptions exempt from request/connection deadlines; disconnected client slots freed promptly without waiting for next event.
- [ ] Events reflect each lifecycle transition once across TUI/IPC creation, kill/terminate-all/server-stop exits; rename/title not events; `terminal_exited` always precedes `terminal_removed` including kill; removing already-exited terminal emits only `terminal_removed`; assert exact order in tests and smoke; verify kill termination behavior is not reordered/altered.
- [ ] Additive v1 compatibility: new client vs old server returns structured error, non-zero exit, clear stderr; old clients unaffected; descriptor/discovery unchanged.
- [ ] Help and `docs/TERMINAL-ACCESS.md`: events command, envelope, event types, snapshot semantics, seq gaps, lagged disconnect, caps, no output streaming, same-user trust boundary.
- [ ] Focused tests cover all requirements: snapshot/live ordering under concurrent create, seq monotonic, exited slice-4 payload, removed vs exited distinction, server stop ordering/clean exit, slow subscriber bounded drop without delaying input/other subscribers, subscriber cap, idle subscription past request deadline, repeated connect/disconnect slot release with no events, request commands while subscribed, ambiguous/no-instance/old-server errors.
- [ ] Run focused IPC/PTY/terminal-access suites plus bin tests; report exact commands and counts; cross-platform clean for 4-platform CI (named pipe + Unix socket).
- [ ] Scripted isolated Windows smoke: cold `new --name a`; background `events` to file; `new --name b -- cmd /c exit 7`; run marker in a; kill a; server stop; assert exact event order (`subscribed` snapshot has a, created b, exited b code 7, exited a, removed a, server_stopping), events client exit 0, no orphans; events with nothing running exits 3 spawning nothing.
- [ ] Task record completed/archived, committed locally, no push.

## What changed

## How

## Verification

## Left over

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