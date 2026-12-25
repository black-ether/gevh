Agent: Pi (DeepSeek-V4.1-Flash-1214)
Start time: 2026-12-26T06:35:17+08:00
End time:

- Outcome:

## Requirements checklist

- [x] Apply Q6.1 code corrections: effective two-column pty/emulator dimensions agree with list/capture at one column; combining-character budget validation stops at the first excess character; capture adds an explicit cell-scan work bound (`MAX_CAPTURE_CELLS = 2,097,152`) alongside geometry and text-byte bounds without truncation. [ ] Final maximum-geometry/empty/oversized-combining measurements to be recorded.

- [x] Add narrow shared local transport boundary for Windows named pipes and Unix domain sockets using std/windows-sys only.

- [x] Add per-instance opaque identity and descriptor discovery using runtime artifact/lock conventions; validate ownership, permissions, size, contents; derive/validate endpoints; handle stale/crashed/concurrent instances and cleanup; do not reuse GEVH_PANE_ID or create a terminal registry.

- [x] Add versioned length-prefixed JSON wire protocol separate from domain types with independent bounds for request frame, response size, discovery enumeration, list response, concurrent connections, pending requests and pending responses; reject malformed/oversized/unsupported/incomplete frames safely.

- [x] Enforce local-user authorization (Unix private dir/socket ownership/symlink handling; Windows explicit DACL, reject remote clients, verify policy); document same-user trust boundary.

- [x] Implement bounded workers and channels; transport workers never touch App/Workspace/emulator; dispatcher can receive/return without blocking on clients; enforce actual end-to-end deadlines; avoid queued work for expired requests; bounded cancellation/shutdown; no locks across blocking I/O/serialization/disposal.

- [x] Add fake-dispatcher verification covering round trips, version/instance mismatch, errors/malformed/oversized frames, partial I/O, slow/disconnected clients, deadlines, saturation, expiry, multiple instances, stale/restart identity, authorization, startup rollback, blocked-client shutdown, repeated lifecycle without leaks.

- [ ] Verify Windows named-pipe behavior on actual Windows host; measure local round-trip latency, idle CPU, resource retention and shutdown latency; run focused tests, full serial Windows regression suite and release build with --jobs 1 one compilation at a time.

- [ ] Record protocol contract, bounds, authorization, worker ownership, deadlines, verification evidence and limitations in primary task record; commit after major steps, push after finish.

## What changed

- Q6.1 correction pass (committed `dff95bc`): `PtyTab` clamps effective columns to two at spawn/resize, matching Alacritty and making list/capture dimensions identical at one column; combining-character budget validation stops at the first character exceeding the remaining budget; added `MAX_CAPTURE_CELLS = 2,097,152` and structured cell-work-limit errors checked before grid scanning; expanded ignored measurement coverage for maximum permitted geometry, empty screens, filled screens and oversized combining content.
- Added `src/ipc/` with identity, protocol, discovery, transport (Unix sockets/Windows named pipes), bounded server, client and fake-dispatcher tests.
- Added checked canonical decimal `ShellId::parse_decimal` for external identity parsing; added `InstanceId` (opaque 32-hex token per server lifetime) and `QualifiedTerminalId` (`<instance_id>:<shell_id>`).
- Added runtime-artifact descriptor allocation/write/validation/discovery using existing `RuntimeDir` marker/lock conventions and storage cleanup support for an inactive runtime IPC endpoint socket.
- Added `Cargo.toml` Windows features `Win32_Security`, `Win32_Security_Authorization`, `Win32_System_Pipes` only; no versions/dependencies changed.

- Q6.1 correction pass: `PtyTab` spawn/resize now clamp effective columns to Alacritty's two-column minimum, so workspace list dimensions and capture dimensions agree at the one-column boundary.
- Capture budget validation in `push_capture_cell` checks the remaining text budget before each combining character and returns at the first excess character; it no longer sums an entire oversized combining sequence first.
- Added `MAX_CAPTURE_CELLS = 2,097,152` and `TextCaptureError::CellLimitExceeded` / `TerminalAccessError::CaptureWorkLimit`, checked before grid scanning, so empty maximum-geometry screens have bounded execution work; updated ignored measurement coverage for maximum geometry, empty screens, filled screens, and oversized combining content (measurement run pending final verification).

## How

- **Protocol contract**: one request per connection. Frame = 4-byte big-endian body length + UTF-8 JSON body. Request `{v:1, instance_id:<32-hex>, op:"list"|"capture", id?:<instance_id>:<shell_id>}`; response `{v:1, instance_id:<server-id>, result?:{kind:"list",terminals:[...]} | {kind:"capture",capture:{...}}, error?:{code,message}}`. Capture requires a canonical qualified id whose instance matches both the request and server; list/capture wire terminal ids are qualified external ids. Structured error codes: `bad_request`, `unsupported_version`, `instance_mismatch`, `unknown_operation`, `invalid_terminal_id`, `unknown_terminal`, `unavailable_terminal`, `emulator_unavailable`, `capture_geometry_limit`, `capture_work_limit`, `capture_text_limit`, `capture_allocation_failed`, `too_large`, `busy`, `internal`.
- **Independent bounds**: request frame body 4 KiB; serialized response body 8 MiB; list response body 256 KiB; descriptor file 4 KiB; discovery direct entries 256; concurrent connections 4; fixed transport workers 4; pending operation requests 32; pending responses 8; Q6.1 capture columns 4096, rows 2048, cells 2,097,152, text 4 MiB. Serialization uses a capped writer so oversized responses become `too_large` without unbounded buffering or silent truncation; requests reject declared oversized lengths before allocation.
- **Discovery/identity**: each server allocates a unique `RuntimeDir` under the runtime root, derives an endpoint inside it (Unix `terminal.sock`, Windows `\.\pipe\gevh-terminal-<instance_id>`), binds it, writes descriptor atomically (0600 Unix) and validates it back. Discovery validates root/dir/descriptor ownership, Unix permissions, no links/reparse points, exact marker, descriptor size/format/version/pid and exact derived endpoint; stale unreachable entries are ignored/counted stale. Instance ids combine time, pid, counter and randomized hashes; stale descriptors/restarted instances cannot alias old terminal ids. No second terminal registry and no `GEVH_PANE_ID` reuse.
- **Authorization**: Unix private artifact directory 0700 owner current uid, descriptor/socket 0600 owner current uid, socket/file link checks, runtime root owned by current user and not world-writable. Windows named pipe uses explicit SDDL `D:P(A;;GA;;;<current-user-SID>)`, `PIPE_REJECT_REMOTE_CLIENTS`, byte-stream/overlapped mode, then verifies owner, exactly one non-inherited allow ACE for the current user SID with full access, and local client process id; descriptor/dir validation rejects reparse points and foreign owners. Same-user trust boundary only; no encryption/authentication accounts/remote access.
- **Ownership/concurrency/deadlines**: listener thread and fixed worker pool are the only transport threads; they parse/validate/serialize/do socket or pipe I/O and exchange `Operation`/`OperationResult` only through bounded channels. `ServerDispatcher::try_recv` is non-blocking and skips expired or cancelled queued requests; `PendingOperation::respond` is non-blocking (`try_send` plus bounded response permit) and never waits for a client. Connection slots cover queued plus in-flight workers. Connection deadline (2 s default) is absolute across partial reads/writes/dispatch/write; clients use a total timeout (2 s default); discovery probes use 300 ms; Windows pipe operations use overlapped I/O waited against remaining deadline with `CancelIoEx` and completion reaped before stack overlapped storage is released. Shutdown cancels active streams via a short-lived weak registry (no lock held across I/O), wakes the acceptor, drains queued connections, and joins listener/workers within a 500 ms overall bound before removing the artifact/endpoint.

## Verification

- Focused Q6.1 correction tests (Windows, `--jobs 1`, `--test-threads=1`): `cargo test --lib -- --test-threads=1 pty::emulator::tests app::terminal_access_tests` — 26 passed, 0 failed, 1 ignored. Added one-column list/capture consistency, cell-work-limit, and oversized-combining early-stop tests.

## Left over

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