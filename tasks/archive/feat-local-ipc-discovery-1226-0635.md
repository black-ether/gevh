Agent: Pi (DeepSeek-V4.1-Flash-1214)
Start time: 2026-12-26T06:35:17+08:00
End time: 2026-12-26T07:23:48+0800

- Outcome: done — implemented and verified the minimal local IPC transport, protocol, instance identity/descriptor discovery and bounded fake-dispatcher server/client infrastructure, with the narrow Q6.1 capture corrections. Windows named-pipe behavior, authorization policy, bounds, deadlines, shutdown and measurements were verified on the actual Windows host. Interactive App integration and CLI subcommands remain intentionally out of scope for Q6.3. Commits: `dff95bc` (Q6.1 corrections), `19fbcb3` (IPC transport/discovery), and the closing commit with final measurement test update and task record; push follows the closing commit.

## Requirements checklist

- [x] Apply narrow Q6.1 corrections: one-column list/capture dimensions agree; combining-character budget validation stops at the first excess character; explicit cell-scan work bound plus maximum-geometry/empty/oversized-combining measurements; no silent truncation and no API redesign/caching.
- [x] Add narrow shared local transport boundary: Windows named pipes and Unix domain sockets using std/windows-sys only; no new dependency/version, TCP listener, RPC framework or daemon.
- [x] Add unique opaque per-lifetime instance identity and qualified external terminal identity (`instance_id:ShellId`); descriptor discovery via runtime artifact/lock conventions; validate ownership, permissions, size and contents; derive/strictly validate endpoints; reject arbitrary descriptor addresses; handle multiple instances, stale/crashed artifacts, restart identity and cleanup; no terminal registry and no `GEVH_PANE_ID` reuse.
- [x] Add versioned length-prefixed JSON protocol with separate wire/domain types and independent bounds for request frames, serialized responses, discovery enumeration, list responses, concurrent connections, pending operation requests and pending responses; structured errors for version/instance/operation/malformed/oversized/incomplete/domain failures without panic or uncontrolled allocation.
- [x] Enforce local-user authorization: Unix private directory/socket/descriptor ownership, mode and symlink handling; Windows explicit DACL with `PIPE_REJECT_REMOTE_CLIENTS`, owner/ACE verification and local-client check; same-user trust boundary documented.
- [x] Implement bounded listener/worker ownership and bounded request/response channels; transport workers never access App/Workspace/emulator; dispatcher receives/responds non-blockingly; actual absolute end-to-end deadlines for partial frames/slow clients/stalled reads and writes/Windows overlapped pipe operations; expired/disconnected queued work skipped; bounded cancellation/shutdown joins; no shared coordination locks held across blocking I/O, serialization or response disposal.
- [x] Fake-dispatcher verification covers list/capture round trips, structured errors, version/instance mismatch, unknown operations/malformed/oversized/incomplete frames, partial reads/writes, slow readers/partial writers, disconnected clients, absolute deadlines, queue/connection/pending-response bounds, expired pending requests, multiple instances, stale/restarted identity, endpoint ACL/permission checks, startup failure rollback, blocked-client shutdown and repeated lifecycle without leaked threads/endpoints.
- [x] Verify Windows named-pipe behavior on the actual Windows host; measure release round-trip latency, idle CPU, handle/thread retention, descriptor size and shutdown latency; run focused tests, complete serial Windows regression suite and release build with `--jobs 1` one compilation at a time.
- [x] Record protocol contract, bounds, authorization, worker ownership, deadlines, verification evidence and limitations in this primary Flowork task record; commit after major steps and push after task finish.

## What changed

- Q6.1 narrow corrections (`dff95bc`): `PtyTab` spawn/resize now uses Alacritty's two-column minimum as the effective pty geometry, so `list_terminals` and `capture_terminal` report matching dimensions at the one-column boundary; `push_capture_cell` checks remaining text budget before each combining character and returns at the first excess character; added `MAX_CAPTURE_CELLS = 2,097,152`, `TextCaptureError::CellLimitExceeded` and `TerminalAccessError::CaptureWorkLimit` checked before scanning; expanded ignored emulator measurement for maximum permitted geometry, empty screens, filled screens and oversized combining content.
- Added `src/ipc/`: `identity` (opaque 32-hex `InstanceId`, `QualifiedTerminalId`), `protocol` (separate wire structs/conversions, bounded framing/serialization, `Operation`/`OperationResult` domain bounds), `discovery` (runtime artifact descriptors, validation, stale filtering), `transport/{mod,windows,unix}` (narrow `LocalStream`/acceptor boundary), `server` (bounded listener/workers, non-blocking dispatcher handoff, deadlines/shutdown), `client` (deadline-bounded exchange and qualified-ID requests), and focused fake-dispatcher tests.
- Added checked canonical decimal `ShellId::parse_decimal` for external identity parsing; descriptor endpoint validation and client revalidation prevent connecting to arbitrary addresses from descriptor contents.
- Extended storage cleanup narrowly to recognize and remove an inactive runtime artifact containing the expected private Unix `terminal.sock`, while preserving active artifacts, links and unexpected special files.
- Added only Windows feature flags `Win32_Security`, `Win32_Security_Authorization` and `Win32_System_Pipes` to the existing `windows-sys = 0.61.2` dependency; no crate or version changes; no documentation changes other than this task record.

## How

- **Protocol contract**: one request per connection. Frame = 4-byte big-endian body length + UTF-8 JSON body (body excludes prefix). Version `v = 1`. Request fields: `v`, `instance_id` (32 lowercase hex), `op` (`"list"` or `"capture"`), optional `id` only for capture as canonical qualified id `<instance_id>:<shell_id>`. Response fields: `v`, `instance_id` (server id), and exactly one of `result` (`kind:"list"` with wire terminal summaries or `kind:"capture"` with wire terminal/cursor/alternate/rows) or `error` (`{code,message}`). Wire terminal ids are qualified external ids. Capture requires the qualified id instance to match both the request instance and server instance. Error codes: `bad_request`, `unsupported_version`, `instance_mismatch`, `unknown_operation`, `invalid_terminal_id`, `unknown_terminal`, `unavailable_terminal`, `emulator_unavailable`, `capture_geometry_limit`, `capture_work_limit`, `capture_text_limit`, `capture_allocation_failed`, `too_large`, `busy`, `internal`.
- **Independent bounds**: protocol request body 4 KiB (`MAX_REQUEST_FRAME_BYTES`); serialized response body 8 MiB (`MAX_RESPONSE_FRAME_BYTES`); list response body 256 KiB (`MAX_LIST_RESPONSE_BYTES`); descriptor 4 KiB (`MAX_DESCRIPTOR_BYTES`); discovery direct entries 256 (`MAX_DISCOVERY_ENTRIES`); concurrent connections 4 (`MAX_CONCURRENT_CONNECTIONS`); fixed transport workers 4 (`MAX_TRANSPORT_WORKERS`); pending operation requests 32 (`MAX_PENDING_REQUESTS`); pending responses 8 (`MAX_PENDING_RESPONSES`). Q6.1 capture bounds distinguished: columns 4096, rows 2048, cells/work 2,097,152, text bytes 4 MiB; retained allocation is measured separately from text bytes and serialized response size. Oversized requests are rejected from the length prefix before allocation; response serialization uses a capped writer so excess data (including JSON escaping/metadata expansion) returns `too_large` without unbounded buffering or truncation.
- **Discovery/identity**: each server allocates a unique `RuntimeDir` (`ipc-<pid>-<nanos>-<counter>`) under the runtime root, derives endpoint inside it (Unix `terminal.sock`; Windows `\\.\pipe\gevh-terminal-<instance_id>`), binds it, writes `descriptor.json` atomically (temp+rename, 0600 Unix) and validates it back. Descriptor contains format `gevh-terminal-ipc-descriptor-v1`, protocol version, `instance_id`, pid and derived endpoint. Discovery validates runtime root and artifact directory ownership/permissions (Unix 0700 dir owner uid, root owner uid and not world-writable; Windows current-user owner and no reparse point), exact artifact marker, lock presence/ownership, descriptor regular file/no link, exact 0600 Unix mode, size 1..4096, strict JSON, format/version/pid and exact endpoint equality to the derived address; stale probes are ignored/counted stale. Instance ids hash time, pid, counter and randomized state; stale descriptors/restarted instances cannot resolve to new terminal ids. No second terminal registry, no `GEVH_PANE_ID` reuse.
- **Authorization behavior**: same-user trust boundary only; terminal content may be sensitive and is not encrypted between same-user processes. Unix: private 0700 artifact directory owned by current uid, 0600 descriptor and socket owned by current uid, symlink/link rejection and runtime-root validation. Windows: named pipe created with explicit SDDL `D:P(A;;GA;;;<current-user-SID>)`, `PIPE_REJECT_REMOTE_CLIENTS`, byte-stream/overlapped mode; policy is verified after creation via `GetSecurityInfo`/`GetAclInformation`/`GetAce`/`EqualSid` (owner current user, exactly one non-inherited allow ACE for current user SID with full access), and accepted connections additionally verify a local client process id. No remote access, accounts, or per-request approval.
- **Worker ownership and shutdown**: one listener thread plus a fixed 4-worker pool are the only transport threads. Workers only read/validate frames, talk to bounded channels, serialize, and perform stream I/O; they never access `App`, `Workspace` or emulator state. Connection slots are acquired before enqueue and held through queued and in-flight handling, accounting for workers. `ServerDispatcher::try_recv` is non-blocking and discards expired/cancelled queued requests; `PendingOperation::respond` atomically acquires a bounded response permit and `try_send`s without waiting for clients. Shutdown sets stop, cancels active streams via a short-lived weak registry, drains queued connections, wakes the acceptor, and joins listener/workers within a 500 ms overall bound before dropping the runtime artifact/endpoint; shared coordination locks are never held across blocking I/O, serialization or response disposal.
- **Deadline semantics**: server connection deadline is absolute from connection start (default 2 s) across header/body/partial frames, dispatcher wait, serialization and response write; client timeout is absolute across connect/write/read (default 2 s); discovery probe timeout is 300 ms. Unix uses remaining-time socket timeouts checked against the absolute deadline before/after each read/write. Windows uses overlapped `ReadFile`/`WriteFile`/`ConnectNamedPipe` with `WaitForSingleObject`/`WaitForMultipleObjects` against remaining milliseconds; on timeout `CancelIoEx` runs and `GetOverlappedResult(wait=1)` reaps completion before stack `OVERLAPPED` storage is released. Peer-close detection cancels queued waiting requests; expired/disconnected responses are discarded without blocking the dispatcher.

## Verification

- Focused final run (Windows, `--jobs 1`, `--test-threads=1`): `cargo test --lib -- --test-threads=1 ipc::tests storage::tests::runtime_ipc_endpoint_artifacts_are_cleaned_only_when_inactive pty::emulator::tests::text_capture` — 27 passed, 0 failed, 2 ignored (measurement tests).
- Complete serial Windows regression suite (`cargo test --all-targets --jobs 1 -- --test-threads=1`): passed — lib 1125 passed / 0 failed / 27 ignored; bench 0; main 10 passed / 0 failed; inspect 0; `duration_terminal` 1 passed / 0 failed (lib run 270.23 s). No test failures in the required suite.
- Release build (`cargo build --release --jobs 1`): passed. Release binary size 6,410,752 bytes vs local pre-change accepted-Q6.1 target baseline 6,405,120 bytes (+5,632 bytes).
- Windows named-pipe transport and authorization verified on this actual Windows host: round-trip/discovery/error/timeout/saturation/rollback/shutdown tests exercised real named pipes; explicit DACL policy verified and a default-DACL pipe plus wrong-SID pipe were rejected by the policy verifier; local clients accepted, disconnecting clients rejected without terminating the listener. Unix socket code likewise implemented and covered by platform-gated tests, but no Unix host was available for compile/runtime verification here.
- Release measurements (Windows, `--jobs 1`, `--test-threads=1`, targeted tests):
  - `measure_text_capture_latency_and_allocation`: 80x24 mean 21.2 µs / lock 21.1 µs / max 29.0 µs, retained allocation 3,840 B (text 1,920 B); 200x60 104.7 / 104.6 / 112.0 µs, 17,280 B (12,000 B); 400x120 424.6 / 424.5 / 792.1 µs, 65,280 B (48,000 B); max-empty 4096x512 mean 6,740.6 µs / lock 6,740.3 µs / max 7,830.1 µs, allocation 16,384 B (text 0); max-empty 1024x2048 5,922.6 / 5,922.3 / 8,566.5 µs, 65,536 B (text 0); max-filled 4096x512 15,866.7 / 15,866.5 / 16,230.3 µs, allocation 2,113,536 B (text 2,097,152 B); max-oversized-combining 4096x512 7,968.9 / 7,968.7 / 7,968.7 µs, structured text-limit error at 4,194,304-byte limit with 0 retained allocation.
  - `measure_capture_wire_retained_allocation_and_serialization`: 4096x512 max-filled wire representation — text 2,097,152 B, retained domain allocation 2,113,536 B, serialized JSON response 2,111,833 B (limits: response 8,388,608 B, list 262,144 B, text 4,194,304 B, work 2,097,152 cells). JSON escaping expansion is handled by the capped writer (2 MiB control-character test returns `too_large`).
  - `measure_ipc_latency_idle_cpu_retention_and_shutdown`: list round trip mean 806.4 µs / p50 785.3 µs / p95 904.5 µs / max 1,321.4 µs; capture mean 828.9 µs / max 1,053.0 µs; idle over 1.0002867 s CPU 0.000 ms (below Windows process-time sampling resolution); active server baseline 115 handles, 11 threads, descriptor 198 B; first shutdown 2.945 ms; 10 repeated start/shutdown cycles mean 2.733 ms / max 3.211 ms, handles 115→105, threads 11→5, 0 artifacts retained; server thread counter returned to 0.
- Changed files pass `rustfmt --check` and `git diff --check`; clippy produced no diagnostics in the changed/new IPC/storage/capture files (the full-repo clippy command has pre-existing unrelated failures). Broad `--ignored measure` parallel invocation also hit pre-existing unrelated `app::playback_tests::measure_seek_latency`; all targeted serial measurement tests passed.

## Left over

- Interactive `App` event-loop wiring, real Dispatcher implementation and `gevh terminal` CLI subcommands are explicitly deferred to Q6.3; no live terminal process was exposed through IPC in this task.
- Unix domain socket implementation and Unix permissions/socket tests were not runtime-verified in this Windows-only environment; they should be compiled and exercised on Linux/macOS. Unix local socket connect uses std's blocking connect inside the overall client deadline; framing, dispatch and response I/O are deadline-bounded.
- Same-user trust boundary has no encryption, remote access, authentication accounts or per-request approval, by design.
- Measurements are local Windows release-test-harness figures; Unix latency/CPU figures are not measured. Maximum permitted capture work (2,097,152 cells / 4 MiB text) bounds worst-case emulator lock hold to the measured ~8 ms empty / ~16.2 ms filled release maxima; normal terminal dimensions are far below these bounds.
- No uncommitted task-owned changes remain after the closing commit; final pushed branch state is reported in the closing reply.

## Original prompt

# Q6.2 — Local IPC Transport and Instance Discovery

Follow AGENTS.md and Flowork.

Repository: black-ether/gevh
Branch: q6-terminal-access
Accepted Q6.1 revision: 6d5546b460588b9af608d5629728c06c0463edf2

References:
- Q6-D-TERMINAL-ACCESS-ARCHITECTURE.md
- Q6.1 implementation and evaluation records

## 1. Objective

Implement the minimal local IPC infrastructure required for external processes to invoke gevh terminal discovery and capture operations.

Implement and verify the transport using a test dispatcher. Actual interactive application integration and CLI subcommands belong to Q6.3.

Preserve the transport-neutral Q6.1 workspace operations and existing single-threaded App ownership.

## 2. Q6.1 corrections

Address the following independent evaluation findings narrowly:

- Make list and capture dimensions consistent at the one-column boundary.
- Make combining-character budget validation terminate as soon as the remaining text budget is exceeded.
- Measure maximum-geometry capture latency and emulator-lock duration, including empty screens and oversized combining-character content.

Distinguish text-byte limits, retained allocation, serialized response size and execution-work bounds.

Establish a defensible bound on externally requested capture work. Do not silently truncate captures or unnecessarily restrict normal terminal dimensions.

Do not redesign the capture API or introduce caching.

## 3. Local transport

Implement:

- Windows named pipes.
- Linux/macOS Unix domain sockets.
- A narrow shared internal transport boundary.

Prefer std on Unix and the existing windows-sys dependency on Windows.

Additional windows-sys feature flags are permitted. Do not introduce new dependencies or version changes without owner authorization.

No TCP listener, general RPC framework or headless daemon.

## 4. Instance identity and discovery

Assign each server lifetime a unique opaque instance identifier.

External terminal identity consists of instance identity plus the existing ShellId.

Requirements:

- Multiple simultaneous instances must remain distinguishable.
- Restarted instances must never inherit old external terminal identities.
- Stale identifiers must fail rather than resolve to another terminal.
- No second terminal registry.
- No reuse of GEVH_PANE_ID as terminal identity.

Reuse existing runtime artifact and lock conventions where suitable.

Validate runtime directory ownership, permissions, descriptor size and contents.

Derive or strictly validate endpoint addresses. Never blindly connect to arbitrary addresses supplied by descriptor files.

Handle stale descriptors, crashed processes, concurrent instances and normal cleanup.

Use qualified external identifiers as the authoritative capture identity.

## 5. Wire protocol

Implement a small versioned request/response protocol using length-prefixed JSON and existing serialization dependencies.

Initial operations:

- List terminals.
- Capture terminal.

Include instance identity validation and structured operation errors.

Keep wire types separate from domain types.

Define explicit independent bounds for:

- Request frame size.
- Serialized response size.
- Discovery enumeration.
- List response size.
- Concurrent connections.
- Pending operation requests.
- Pending responses.

Do not assume the terminal worker limit bounds retained terminal summaries.

Account for JSON escaping and metadata expansion beyond the Q6.1 text-byte limit.

Reject malformed, oversized, unsupported or incomplete frames without panic or uncontrolled allocation.

## 6. Authorization

Restrict access to authorized local-user processes.

Unix:

- Private runtime directory and socket permissions.
- Ownership validation.
- Symlink and unsafe-path handling.

Windows:

- Explicit named-pipe security descriptor and DACL.
- Reject remote clients.
- Verify the resulting access policy rather than relying on default permissions.

Document the same-user trust boundary. Terminal content may contain sensitive information.

Do not implement remote access, authentication accounts or per-request approval.

## 7. Concurrency, deadlines and shutdown

Use bounded workers and bounded request/reply channels.

Transport workers must not access App, Workspace or emulator state directly.

The future application dispatcher must be able to receive requests without blocking and return responses without waiting for clients.

Enforce actual end-to-end deadlines, including partial frames, slow clients, stalled reads/writes and Windows pipe operations.

A per-read timeout that can be extended indefinitely by incremental input is insufficient.

Expired or disconnected requests should not cause unnecessary queued operation work.

Ensure cancellation and shutdown release resources without unbounded thread joins.

Account for in-flight workers when enforcing concurrency limits.

Do not hold shared coordination locks across blocking I/O, serialization or expensive response disposal.

## 8. Verification

Use a fake operation dispatcher to verify both client and server behavior independently of the TUI.

Cover:

- Successful list/capture round trips.
- Protocol version and instance mismatch.
- Unknown operations and malformed frames.
- Oversized requests and responses.
- Partial reads/writes.
- Slow and disconnected clients.
- Deadline enforcement.
- Queue and connection saturation.
- Expired pending requests.
- Multiple server instances.
- Stale descriptors and restart identity.
- Endpoint authorization and permissions.
- Startup failure and rollback.
- Shutdown with blocked clients.
- Repeated startup/shutdown without leaked workers or endpoints.

Verify Windows named-pipe behavior on the actual Windows host.

Measure local round-trip latency, idle CPU consumption, resource retention and shutdown latency.

Run focused tests, the complete serial Windows regression suite and a release build.

Use the existing Cargo target, --jobs 1 and one compilation at a time.

## 9. Out of scope

- Interactive App event-loop integration.
- External CLI subcommands.
- Scrollback extraction.
- Terminal input injection or control.
- Headless hosting.
- Gev or gev-ai integration.
- General workspace RPC or capability framework.
- Unrelated refactoring and documentation maintenance.

## 10. Completion

Record the exact protocol contract, chosen bounds, authorization behavior, worker ownership, deadline semantics, verification evidence and remaining limitations in the primary Flowork task record.

Preserve the accepted Q6.1 implementation except for the narrow corrections specified above.

Commit after each majore step and push after task finish.