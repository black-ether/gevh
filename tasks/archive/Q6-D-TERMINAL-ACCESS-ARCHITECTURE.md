# Q6-D — Model-Accessible Terminal Workspace Architecture

Agent: Pi (DeepSeek-V4.1-Flash-1214)  
Start time: 2026-12-25T21:57:10+08:00  
End time: 2026-12-25T22:01:03+08:00

Repository: `black-ether/gevh`  
Branch: `q6-terminal-access`  
Baseline: `5ab2caf70aebf889d02efb46a8f91c7d73b5559e`

## Outcome

The running interactive `gevh` process already owns the exact state needed to answer terminal discovery and visible-screen capture. No terminal state, recording replay, or second emulator copy is required. Alacritty's live active grid behind `Arc<Mutex<Emulator>>` is authoritative for the visible screen, including overwritten lines, carriage returns, alternate screens, wide/combining text, wrapping, and resizing. Existing `ShellId` values are the correct resource identities for terminals, but they are workspace-local and restart at zero, so an external identity must combine the running instance with `ShellId`.

The smallest sound architecture is:

1. Add a narrow plain-text extraction method to the emulator boundary, reading the live viewport under one emulator lock without cloning render cells or using the user's scrolled viewport.
2. Add transport-neutral terminal workspace operations (`list`, `capture`) over `App`/`Workspace` and `ShellId`.
3. Add one local IPC endpoint per running interactive instance: Unix domain socket on Unix and named pipe on Windows, with a versioned length-prefixed JSON request/response and strict bounds/timeouts.
4. Have a listener worker thread forward bounded requests to the main event-loop thread; the main thread remains the sole owner of `App`, `Workspace`, placement, titles, lifecycle, and status, and builds the response from the authoritative state. It never performs socket I/O.
5. Dispatch `gevh terminal list` and `gevh terminal capture <id>` early in `main` as short-lived CLI clients, before TUI/terminal setup.

No network service, general RPC framework, headless daemon, new terminal registry, or new crate is justified. On Windows, the existing direct `windows-sys` dependency needs only the named-pipe/security feature flags; on Unix, `std::os::unix::net` is sufficient.

---

## 1. Existing infrastructure

### 1.1 Terminal ownership, registry, and lifecycle

- `Workspace` owns every live terminal in `shells: BTreeMap<ShellId, PtyTab>`, failed-start placeholders in `missing_shells: BTreeMap<ShellId, MissingShell>`, the test-only explicit-sharing set `shared`, and the monotonic `next_shell_id` allocator (`src/app/workspace.rs:173-229`).
- `allocate_shell_id` assigns monotonically increasing `ShellId(u64)` values and never reuses one for the lifetime of the workspace (`src/app/workspace.rs:238-248`). `remove_terminal` removes the process/placeholder and sharing state (`src/app/workspace.rs:304-312`).
- `ShellId` is defined as `pub struct ShellId(u64)` with `Display` as the decimal number (`src/app.rs:267-273`). It has no parsing constructor, and its value is not globally unique across instances.
- Placement never lives in `Workspace`: it is only an explicit `TabKind::Shell(ShellId)` tab in a pane's ordered `TabStrip` (`src/app/tab_strip.rs:29-40`; `src/app/terminals.rs:19-51`). A resource with no such placement is detached; there is no second detached collection (`src/app/terminals.rs:237-253`).
- `App` owns `Workspace` and `WindowState` on the UI/main thread (`src/app.rs:577-585`). All mutation, including terminal termination, detach/attach, rename, layout replacement, and shell pumping, happens through `App` methods called from the event loop.
- Closing a terminal tab or explicitly terminating removes the resource and drops `PtyTab`; closing a panel or replacing a layout detaches terminals by removing their placement while retaining the `PtyTab` (`src/app/terminals.rs:85-235`; `docs/TERMINAL.md`). `PtyTab::drop` closes input, kills/waits the child, closes the master, joins the reader with a bounded timeout, and finalizes the recorder (`src/pty.rs:787-820`).
- Exited processes are retained in `PtyTab` with `exit: Option<String>` and remain in `ws.shells` until their tab is closed or their detached entry is dismissed (`src/pty.rs:224-251`, `580-594`). Failed starts have no `PtyTab`/emulator; they exist only as `MissingShell`.
- Restoration reserves fresh `ShellId`s in `WindowState::pending_shells` and spawns new processes only in `open_restored_terminals`; saved layout never restores a process identity (`src/app/terminals.rs:54-66`, `713-765`; `docs/TERMINAL.md`). Pending reservations are not terminal resources.

### 1.2 Shell identity and pane/placement

- A terminal tab's `TabId` and pane location are window-local presentation identities; `TabId` can change or disappear on close/detach/reorder, while `TabKind::Shell(ShellId)` names the stable resource (`src/app/tab_strip.rs:1-40`).
- Renaming calls `PtyTab::set_tab_title` / updates `ShellOptions.title`; it changes display name only, never `ShellId`, process, emulator, or launch configuration (`src/pty.rs:287-297`; `src/app/terminals.rs:613-644`).
- Explicitly shared shells have one `ShellId` and one `PtyTab` with multiple `TabKind::Shell(ShellId)` placements (`src/app/terminals.rs:408-434`). Capture/list by resource already handles this naturally.
- `GEVH_PANE_ID`, injected into child environments, is not a terminal identity. It is a per-launch recording ID (`gevh-<pid>-<nanos>-<counter>`) or managed launch directory name used for recording discovery (`src/pty.rs:164-186`). It is assigned during spawn before `ShellId` allocation, is not tied to the workspace map, and can differ for configured `gev` runs. It should not be overloaded as the external terminal ID.

### 1.3 Alacritty emulator and screen state

- Each `PtyTab` owns `emulator: Arc<Mutex<Emulator>>` (`src/pty.rs:224-229`). `Emulator` wraps the Alacritty `Term` backend behind a narrow boundary (`src/pty/emulator/mod.rs:1-17`; `src/pty/emulator/alacritty.rs`).
- The PTY reader thread owns output ingestion: it reads bytes, records them, locks the emulator, calls `emulator.feed(&buf[..n])`, drains protocol replies, unlocks, and enqueues replies without blocking output on input delivery (`src/pty.rs:503-538`). `PtyTab::pump` only notices that a frame may need redraw (`src/pty.rs:596-598`); the emulator is updated independently of `pump`/draw.
- The emulator has the active grid plus Alacritty's inactive grid for the alternate screen. Its active grid is returned by `term.grid()`, and `swap_alt` swaps grids on alternate-screen mode changes (`src/pty/emulator/alacritty.rs:225-253`; Alacritty `Term::grid`/`swap_alt`).
- Scrollback history is live in the Alacritty grid with a fixed `SCROLLBACK = 2000` lines (`src/pty/emulator/mod.rs:17`), not reconstructed from recordings. `Engine::snapshot` exposes only the current viewport rows, cursor, display offset, and history count (`src/pty/emulator/alacritty.rs:433-466`).
- `ScreenSnapshot` contains styled render cells (`text`, colors, modifiers, `wide`, `wide_cont`, `selected`), cursor, scrollback offset, and history (`src/pty/emulator/mod.rs:121-147`). `capture_row` converts a row into one `Cell` per column, substitutes a space for wide continuation/leading spacers, appends each cell's zero-width combining characters to its text, and resolves colors for ratatui (`src/pty/emulator/alacritty.rs:468-540`).
- The renderer consumes that snapshot cell-by-cell (`src/ui.rs:2723-2860`). Selection uses Alacritty's `selection_to_string`, which joins soft-wrapped rows (no newline when a row's last occupied cell has `Flags::WRAPLINE`) and trims trailing spaces on each line (`src/pty/emulator/alacritty.rs:360-399`; Alacritty `term/mod.rs` selection logic).
- Existing tests already verify Unicode wide/combining normalization, scrollback/display offsets, resize reflow, alternate screen 47/1049, and wrapped-line selection (`src/pty/emulator/tests.rs`).

### 1.4 Application event loop and ownership

- The interactive loop is in `main::run` (`src/main.rs:823-1017`). `App` is owned and mutated only by this thread; `App::tick` pumps shells, polls managed sessions, playback, loading, notes, etc. (`src/app.rs:2242-2265`; `pump_shells` at `src/app.rs:2363-2374`).
- Input waits with `HostInput::poll(poll_for)`; `poll_for` comes from `App::next_wakeup`, clamped to `poll_real = 16 ms` whenever `has_terminals()` is true (`src/main.rs:838`, `897-908`). `has_terminals` checks only live `ws.shells`, not `missing_shells` (`src/app/terminals.rs:700-704`). With no terminals and no timer, `next_wakeup` can be `None` and `poll_for` can be up to the 250 ms refresh interval.
- Rendering calls `tab.screen_snapshot()`, which locks the emulator on the main thread (`src/pty.rs:777-784`). The reader thread holds the same mutex only while feeding one read chunk. Thus capture via the same mutex has the same brief contention profile as drawing a frame; it does not require stopping the reader or writer.
- `PtyTab::screen_snapshot` currently swallows a poisoned mutex by returning `ScreenSnapshot::default()` (`src/pty.rs:779-784`). A dedicated capture path should report a capture failure rather than silently return blank output.

### 1.5 CLI parsing and startup

- There is no CLI framework. `main` parses `Options` manually with `OsString` iteration and rejects unknown arguments (`src/main.rs:19-70`). `--export-transcript` is the precedent for a non-TUI command that returns before terminal setup (`src/main.rs:157-197`).
- Normal startup checks `stdout().is_terminal()`, initializes raw mode/alternate screen, loads preferences/layout, optionally starts managed `gev`, then calls `run` (`src/main.rs:199-310`). A terminal-access subcommand must dispatch before the `IsTerminal` check and before any TUI/preferences/layout/demo-workspace side effects.
- There is no existing socket, pipe, network, or IPC code anywhere under `src`.

### 1.6 Existing synchronization and resource limits

- Per-terminal input delivery is a bounded FIFO with its own writer thread; base budget is 16 MiB + paste framing + 64 KiB headroom, 1024 operations, plus a 64 KiB/64-operation protocol-reply reserve (`src/pty/delivery.rs:27-54`). No caller blocks the UI on PTY capacity.
- A process-wide worker registry caps terminal resources at `MAX_TERMINAL_RESOURCES = 32`; reservations cover reader and writer lifetimes and remain occupied through abandoned/detached workers (`src/pty/delivery.rs:49-54`, `266-449`, `516-568`).
- Recording is bounded (256 queued events / 2 MiB default queue, 2 s shutdown timeout; `src/pty/recording.rs:37-43`). Retention uses companion lock files to avoid deleting active recordings (`src/pty/retention.rs:1-20`).
- Persistent application data resolves to `<home>/.gev/gevh/`; temporary artifacts resolve to `<GEV_TMP_DIR or ~/.gev/tmp>/gevh/runtime/` or the OS-temp fallback (`src/app_data.rs:27-45`, `109-157`; `src/temp.rs:1-20`, `109-118`). Runtime artifacts are uniquely named directories carrying `.gevh-artifact` and an exclusively held `.gevh-active.lock`; storage cleanup only removes direct children with matching markers and acquirable locks (`src/temp.rs:26-33`, `143-193`; `src/storage.rs:1-13`, `395-440`).

---

## 2. Screen extraction

### 2.1 Existing state is sufficient

Capture does not require new terminal state, a replayed recording, or a second emulator. The live Alacritty `Term` already holds the authoritative parsed active grid for the current screen, the alternate-screen grid, cursor, modes, WIDE_CHAR/WIDE_CHAR_SPACER/LEADING_WIDE_CHAR_SPACER flags, combining characters via `zerowidth()`, and WRAPLINE flags. Resizing is applied directly to the emulator by `PtyTab::resize` (`src/pty.rs:601-625`) and reflows the grid.

The only state/API gaps are exposure gaps:

1. `ScreenSnapshot` does not expose whether a row is soft-wrapped (`Flags::WRAPLINE` is not copied into `Cell`). Alacritty sets `WRAPLINE` on the cursor cell when wrapping (`alacritty_terminal/src/term/mod.rs:968`) and its `LineLength` treats a row whose last cell has `WRAPLINE` as full (`.../term/cell.rs:269-276`).
2. `Engine::snapshot` applies the current `display_offset`, so after the user scrolls up it returns the historical viewport, not the live screen (`src/pty/emulator/alacritty.rs:445-450`). External capture should be defined explicitly: default capture of the live visible screen (`Line(r)` for `r in 0..rows`) independent of the host user's scroll position, with an optional future option for viewed scrollback. It should not silently depend on UI scroll state.
3. `ScreenSnapshot` clones and resolves every cell into styled ratatui cells. Plain text should be extracted directly from the grid under one emulator lock to avoid colors, modifiers, selection ranges, and per-cell `String` allocations for blank cells.

### 2.2 Required extraction semantics

A new narrow method (for example `Emulator::capture_text(...)` implemented as `Engine::capture_text`) should return a transport-neutral text snapshot, not `ScreenSnapshot`:

- **Cursor movement/overwritten lines**: reading the final grid naturally reflects all cursor moves, clears, inserts, deletes, and overwritten cells; no stream replay is needed.
- **Progress bars and carriage returns**: the emulator has already applied `\r` overwrites and erase sequences to the grid, so capture shows the final rendered line, not raw PTY output containing repeated overwritten fragments.
- **Alternate screens**: `term.grid()` is the active grid; alternate screen 47/1049 is already represented by the active grid, and primary screen content/cursor is preserved by Alacritty when leaving alternate mode (`src/pty/emulator/tests.rs` alternate tests; `alacritty.rs:225-253`). Capture should include an `alternate: bool` metadata field if useful, but no special extraction branch is required.
- **Wide and combining characters**: iterate columns; for a non-spacer cell append `cell.c` plus all `cell.zerowidth()` characters; skip `WIDE_CHAR_SPACER` and `LEADING_WIDE_CHAR_SPACER` cells so a wide glyph contributes one glyph, not a phantom space. Preserve combining sequences intact.
- **Wrapped lines**: read `Flags::WRAPLINE` from the row to report whether the row continues on the next row. Default plain text can keep one visible screen row per output line (honest screen geometry, equivalent to a pane capture without joining); a `join_wrapped` option can later use the flag to join soft-wrapped rows without inventing newlines. Do not infer wrapping from text width.
- **Empty cells and trailing whitespace**: blank cells are spaces; trim trailing blank spaces per row while preserving leading and interior spaces. Keep all screen rows, or have an explicit option for trailing blank rows; document the chosen contract. Because continuation cells are skipped, a trailing wide character is not followed by a bogus space.
- **Resizing**: use the emulator's current `rows`/`cols` and active grid after `Engine::resize`; detached terminals retain their last effective dimensions (`docs/TERMINAL.md`; `src/app/detached_tests.rs`). No capture-driven resize should occur.
- **Running/exited/detached**: a live `PtyTab` in `ws.shells` is capturable whether attached or detached. An exited `PtyTab` still exists with its last emulator screen; capture returns that screen plus `status: exited` rather than the UI's exit overlay (the overlay is only drawn into the frame in `draw_pty_tab`, `src/ui.rs:2783-2794`, and does not mutate the emulator). A `MissingShell` has no emulator: capture returns an unavailable/failed error; list may show it as `unavailable` consistent with the detached menu. A terminated/closed terminal is absent from both maps: capture returns unknown/stale ID.
- **Visible screen vs raw PTY/history**: capture operates on the parsed active grid, never on the terminal recording JSONL or raw PTY byte stream. Historical scrollback is not part of the initial visible-screen milestone; the underlying grid does retain up to 2000 history lines and `history_size`, so scrollback can be added later as an explicit bounded operation without changing capture identity or storage. Do not expose history text implicitly.
- **Cursor and metadata**: expose cursor `(col,row)` and visibility separately from plain text; do not reuse `Engine::snapshot`'s condition that hides the cursor whenever the user's display offset is nonzero.

Extraction must happen under one `emulator.lock()` call so the returned rows/cursor describe one coherent parsed state, not a mix across writes. It does not include bytes still unread in the OS PTY buffer or input writer queue; state reflects everything the reader thread has parsed up to that lock.

---

## 3. Terminal identity and discovery

`ShellId` is the correct existing resource identity:

- It is assigned when the terminal resource enters `Workspace` and is stable across pane/tab moves, detach/attach, rename, sharing, and display changes (`src/app/workspace.rs:238-261`; `src/app/terminals.rs:213-235`, `613-644`).
- It is independent of position: `TabId`, pane IDs, and strip order are presentation and may be recreated/removed (`src/app/tab_strip.rs`; `src/app/terminals.rs:149-211`).
- It is monotonic and never reused within one workspace/instance, so a closed terminal's numeric ID cannot alias a later terminal in the same instance (`src/app/workspace.rs:238-248`).
- Explicit shared placements reference one `ShellId`/one `PtyTab`, so the resource is naturally listed/captured once (`src/app/terminals.rs:406-434`). Renaming changes `ShellOptions.title`/`tab_title` only, not `ShellId` (`src/pty.rs:287-297`).
- Detached resources remain in `ws.shells`/`missing_shells`; `detached_terminals` derives absence of placement (`src/app/terminals.rs:237-253`). Exited resources remain in `ws.shells` until dismissed; `shell_resource_exists` also covers pending restoration reservations (`src/app/terminals.rs:540-545`). Pending reservations are not spawned terminal resources and should not be exposed as capturable terminals.

Two limits make raw numeric `ShellId` insufficient as a global external identity:

1. `ShellId` is workspace-local and starts at `0` in every process. Multiple running `gevh` instances therefore have overlapping IDs.
2. A restarted `gevh` instance also starts at `0`. Only the per-instance endpoint/discovery identity distinguishes a restarted process from the previous one; an old external ID must not resolve to a new terminal that happens to have the same number.

Recommendation: define external identity as a pair `(instance_id, shell_id)` where `instance_id` is a unique opaque token generated for each running interactive process and carried in both its endpoint descriptor and responses. Within a process, `ShellId` remains the sole authority and lookup is against existing `ws.shells`/`missing_shells` entries; do not create a second terminal registry. Parsing `<id>` should validate decimal syntax and resolve against the selected instance's existing resources. If only one live instance exists, a bare `<shell_id>` may be accepted and qualified internally; with multiple live instances, require an instance selector (or include the instance in a qualified ID) and report ambiguity rather than guessing. A stale instance ID/endpoint fails connection or instance-token verification; a stale shell ID in a live instance fails lookup without aliasing because IDs are monotonic and removed IDs remain absent.

No existing instance-discovery mechanism exists. `GEVH_PANE_ID` is unsuitable (per-launch recording ID, not workspace resource identity; see §1.2). `TabId` is unsuitable (window-local, reused/recreated semantics are presentation only). Do not add an on-disk terminal registry; discover running instances from their live local endpoints/descriptors described in §4.

---

## 4. Local IPC

### 4.1 Transport comparison

| Option | Assessment |
|---|---|
| Unix domain socket (`std::os::unix::net`) + Windows named pipes | **Recommended.** Native local-only transports; no listening TCP port; Unix needs no dependency; Windows can use the existing direct `windows-sys` dependency with named-pipe/security features. Both support local-user authorization and stream framing. |
| Loopback TCP | Reject. It is a network listener, exposes a port surface, needs token/ACL discipline and firewall considerations, and contradicts the local-only requirement. |
| Filesystem request/response spools | Reject for the core path. Requires polling, atomic temp/rename coordination, partial-write/locking discipline, stale file cleanup, and has worse latency/failure semantics than streams. |
| General RPC/IPC crate | Not justified. The protocol is two read-only operations with short bounded JSON frames. Adding `interprocess`/`tonic`/etc. would add an unapproved dependency and more API surface than needed. |

Platform differences for the recommended pair:

- **Unix**: `UnixListener`/`UnixStream` in std; create the socket inside a private runtime artifact directory (`0700`), set socket file mode `0600`, reject symlinks. Use nonblocking accept/poll with a shutdown flag or self-connect to wake accept. Set client/server read/write timeouts.
- **Windows**: create a named pipe `\\.\pipe\gevh-<user-scope>-<instance-token>` with `CreateNamedPipeW`/`ConnectNamedPipe`/`ReadFile`/`WriteFile` from `windows-sys` (add `Win32_System_Pipes`, `Win32_Security`, and related features as needed; no new crate). Use an explicit DACL granting access only to the current user/SYSTEM/administrators as appropriate and `PIPE_REJECT_REMOTE_CLIENTS`. Implement connect/read/write timeout with overlapped I/O/event or a bounded helper thread so a stuck client never blocks the server loop. Client can open the pipe with std `OpenOptions` on the `\\.\pipe\...` path (or the matching Win32 calls for timeout/connect error control). Verify default pipe ACLs empirically; do not rely on an unverified default DACL for local-user authorization.

### 4.2 Instance discovery and addressing

Use the existing runtime root and artifact conventions (`src/temp.rs:109-193`; `src/storage.rs:1-13`):

- On startup of the interactive loop, allocate one unique runtime artifact directory under `gevh/runtime` (e.g. an `ipc` tag) using the existing exclusive marker/lock lifecycle pattern. Hold the exclusive `.gevh-active.lock` for the process lifetime. This gives a unique per-instance directory and lets existing storage cleanup remove crashed stale artifacts whose lock is acquirable, without inventing a second registry. Reuse/extend the private runtime artifact helper rather than inventing unrelated lock/marker conventions.
- Store in that directory a small bounded descriptor (JSON or line-key format) containing protocol version, unique `instance_id`, PID, and transport address (Unix socket path inside the directory or Windows pipe name). Create it atomically/exclusively; reject/ignore symlinks and malformed or oversized descriptors on read. On normal shutdown, drop/remove the endpoint and directory; on crash, stale descriptors are ignored after connect failure and can be removed by existing artifact cleanup.
- Clients resolve the same runtime root from their environment/home exactly as gevh does. For a command with no explicit instance selector: enumerate descriptor directories (bounded count), connect-probe with a short timeout, discard unreachable/stale entries, and if exactly one live instance is found use it; if none, report “no running gevh instance”; if multiple, require an instance selector. `terminal list` can include the instance token with each row, and `terminal capture` accepts the qualified token or explicit selector. If desired later, an in-child shell environment hint (for example `GEVH_INSTANCE`, separate from `GEVH_PANE_ID`) could select the owning instance, but it is not required for the first milestone and must not overload `GEVH_PANE_ID`.
- Local-user authorization is filesystem ownership/mode on Unix and pipe DACL on Windows. Running instances are per-user; do not expose a cross-user service.

### 4.3 Framing, bounds, timeouts, and failure handling

- Use a small versioned framed protocol: 4-byte big-endian length prefix + UTF-8 JSON body, with serde/serde_json already present (`Cargo.toml`). Separate request and response frames; one request per connection or a bounded sequence, clearly documented. JSON strings escape newlines, so response fields containing terminal text remain valid single JSON values; do not use raw newline-delimited terminal output as the wire frame.
- Request types: `v`, `instance_id` (optional/validated), `op: "list"` or `"capture"`, `id` for capture. Optional capture flags (e.g. `join_wrapped`, `include_cursor`) can be added only if needed; keep initial request schema minimal. Response: success with domain data or structured error (`unknown_terminal`, `unavailable_terminal`, `instance_mismatch`, `bad_request`, `too_large`, `busy`, `internal`).
- Bounds: hard cap request bytes (e.g. 4–16 KiB; requests are tiny), hard cap response bytes (e.g. 2 MiB, chosen to cover large real screens while preventing memory abuse), and cap capture geometry/derived text (check rows/cols and accumulated UTF-8 bytes; return `too_large` rather than truncating silently). Reject invalid/oversized length prefixes before allocating; require exact frame read. Existing terminal limits (32 terminal resources) bound list size; scrollback is not included.
- Client timeouts: short connect timeout and bounded read/write timeout (e.g. 1–3 seconds total, shorter for discovery probes), with clean error text and nonzero exit status. Handle short reads/writes/partial frames and peer disconnect as ordinary errors; never panic.
- Server timeouts: each accepted connection has read/write deadlines; a client that never sends or stops reading is closed by its handler thread without touching `App`. A disconnect after sending a request is ignored when sending the response.
- Bounded concurrency: one listener thread plus a small fixed limit of handler workers/connections (for example 2–4; reject or close excess connections rather than spawning unbounded threads). A bounded channel (`SyncSender`/capacity e.g. 16–32) carries operation requests to the main thread; if full, return `busy` immediately. Response channel per request is bounded; if the client timed out/dropped, the main thread's send is nonblocking and failure is ignored.
- Shutdown/stale endpoints: stop listener before/at end of `run`, close the listening socket/pipe to unblock accept, stop/join handler threads only with a bounded wait (do not hang shutdown on a stalled client), remove the Unix socket/descriptor and release the runtime artifact lock. Clients treat connection failure/EOF as “instance unavailable”; stale descriptors are ignored/pruned. A crash leaves only a stale descriptor/socket/pipe name; unique instance tokens prevent a later instance from inheriting an old endpoint or ID.

### 4.4 Thread ownership and consistency

Recommended ownership boundary:

```
CLI process                         interactive gevh process
-----------                         ------------------------
arg parse -> client connect  --->  listener thread (framing, bounds, timeouts)
                                       |
                                       | bounded request channel (no App access)
                                       v
                                    main event-loop thread
                                    App/Workspace authoritative lookup
                                    Emulator mutex capture -> domain result
                                       |
                                       | bounded reply channel
                                       v
                                    handler thread writes framed response ---> CLI stdout
```

- Only the main event-loop thread touches `App`, `Workspace`, placement/titles/exited state, and `WindowState`. Listener/worker threads never hold `&App` or a workspace lock; they only parse/validate/frame I/O and forward requests.
- The main thread executes a pure operation (`list`/`capture`) and returns a response; it never writes to a socket/pipe and never waits on a client. Serialization/writing happens on the handler thread. This prevents slow/disconnected clients from blocking the UI or PTY workers.
- Capture locks the target `PtyTab`'s emulator mutex once and extracts text under that lock. It does not take a `Workspace` lock or hold the emulator lock across I/O/serialization. The reader thread continues feeding; contention is bounded to one read chunk, analogous to `draw_pty_tab`'s existing snapshot. Use an error result on lock failure (unlike the current `unwrap_or_default`).
- Resolve identity/status and capture under the main-thread operation. If the terminal is closed before the request is processed, the operation returns `unknown_terminal`; if closed after lookup, `PtyTab` cannot be dropped while borrowed by the main-thread operation. There is no separate stale pointer to a dropped resource.
- Polling integration: while terminals exist, `run` already polls every 16 ms (`src/main.rs:838`, `903-908`), so request-to-response latency is naturally bounded without a new wake primitive. Because `has_terminals()` can be false (including only missing shells or no terminals), the server-active loop should clamp its poll timeout to a small bound (for example 50 ms) even when `next_wakeup()` is `None`, or add a platform wake mechanism; clamping is the smallest change. Drain a bounded number of IPC requests per loop iteration so a burst cannot starve input/rendering; `tick`/draw ordering can remain unchanged because operations are read-only (status checks may cache an exit state; if that should repaint, signal dirty from the operation result).
- No new synchronization is needed around `Workspace`; the existing single-thread ownership remains the invariant. The only shared terminal-state lock is the existing emulator mutex.

---

## 5. Future integration boundary

Keep three layers separate:

1. **Domain operations** (library, transport-agnostic): a small module with plain Rust request/result types and methods on `App` (or a narrow borrowed `&App`/`&mut App` interface) for `list_terminals()` and `capture_terminal(shell_id, options)`. These types use `ShellId`, titles/status/dimensions/cursor/text lines, and return structured errors. They know nothing about CLI text, sockets, pipes, JSON framing, or `gev-ai`.
2. **IPC transport** (binary/server module): protocol structs, length-prefixed JSON framing, endpoint discovery, listener/worker threads, main-loop channel. It deserializes a request, calls the domain operation on the main thread, and serializes the result.
3. **CLI client** (argument parsing/output): recognizes `gevh terminal ...` before TUI startup, discovers/connects to an instance, prints plain text (and structured fields as needed), maps errors to exit codes. It has no terminal logic.

This is enough for a future embedded `gev-ai` session inside gevh to call the same domain operations through Rust without IPC, while external agents use the ordinary CLI. Do not add a general host capability framework, MCP endpoint, or `gev-ai` dependency now. Preserve `gev`/`gevh` repository independence; operations stay in gevh, and any future embedded engine is a caller of this narrow interface.

---

## 6. Recommended implementation sequence

### Step 1 — Emulator text capture API

**Change:** Extend `src/pty/emulator/mod.rs` and `src/pty/emulator/alacritty.rs` with a narrow `capture_text`/text-screen result that reads the live active grid under the existing emulator lock. Reuse flags already imported in `alacritty.rs`; expose row text, `wrapped` (from `WRAPLINE`), cursor/visibility, alternate flag, dimensions, and maybe history count. Add `PtyTab::capture_text` that propagates lock failure as an error. Keep `screen_snapshot` and UI rendering unchanged.

**Tests:** deterministic emulator tests for overwritten lines/cursor moves, `\r` progress updates, alternate screen 47/1049, wide/combining cells and spacer skipping, wrapped rows/join option, trailing blank trimming, resize/reflow, and capture independent of `display_offset` after scrolling. Keep existing emulator tests passing.

### Step 2 — Transport-neutral terminal operations

**Change:** Add a small domain module (for example `src/terminal_access.rs` or `src/app/terminal_access.rs`, exported appropriately from `lib.rs`) with list/capture result types and methods resolving `ShellId` against `ws.shells`/`ws.missing_shells` (pending omitted), deriving title through existing `terminal_title`/`tab_title`, status (`running`, `exited`, `unavailable`), dimensions, and placement/detached information if desired. Capture calls Step 1; missing/failed returns unavailable; absent returns unknown. Add a checked numeric-ID lookup/parse boundary rather than a public unchecked constructor. Keep all operations independent of CLI/IPC.

**Tests:** app/unit tests for renamed terminal, shared terminal (one result), detached terminal, exited retained terminal, failed-start placeholder, closed/stale ID, and list/capture consistency; ensure operations do not change placement, size, selection, or process state.

### Step 3 — Local endpoint transport and protocol

**Change:** Add a local IPC module with:
- runtime-artifact endpoint allocation/discovery using existing runtime root/lock/marker conventions (`src/temp.rs`/`src/app_data.rs`), descriptor parsing/validation and stale filtering;
- Unix domain socket + Windows named pipe implementations behind a small internal stream/acceptor type;
- length-prefixed versioned JSON framing with request/response bounds, per-connection timeouts, bounded handler concurrency, and clean disconnect/shutdown behavior.

Add `Win32_System_Pipes`/security features to existing `windows-sys` in `Cargo.toml` only if needed after platform check; no new crate and no pin bumps. Do not change lockfile versions.

**Tests:** framing tests (partial reads/writes, oversized length/body, malformed JSON, unknown op/version, disconnect), bounds/concurrency tests, endpoint descriptor/stale cleanup tests, and platform-local round-trip tests with a fake operation dispatcher. Verify Windows user-only pipe DACL and timeout behavior explicitly; verify Unix socket mode/directory ownership and stale-socket recovery. Check that storage cleanup recognizes/removes only inactive endpoint artifacts and leaves active ones.

### Step 4 — CLI subcommand

**Change:** Add early dispatch in `main` for `gevh terminal list` and `gevh terminal capture <id>` (plus optional instance selector/`--json` only if required). Parse manually consistent with `Options`; do not initialize TUI, raw mode, preferences/layout, or demo workspace. Client discovers/connects, sends framed request, enforces timeout/bounds, prints captured text to stdout and errors to stderr, returns nonzero on failure. Update `--help` text as part of the same CLI change.

**Tests:** argument parsing/dispatch tests (unknown subcommand, missing ID, selectors, help) and client integration against an in-process fake/real local server, including no-instance, multiple-instance ambiguity, stale endpoint, timeout, and oversized response handling.

### Step 5 — Interactive server integration and shutdown

**Change:** Start the local endpoint/thread in the interactive entry path before `run` (not from `App::new`, so tests/bench/inspect do not bind sockets), pass a bounded request channel into the event loop, process a bounded batch per iteration, and stop/join/remove on `run` exit. Clamp poll timeout while the server is active when terminals/timers do not already bound it. Ensure server start failure reports clearly without corrupting TUI; ensure shutdown removes endpoint promptly and does not hang on clients.

**Tests/verification:** end-to-end test with a real interactive App/terminal (headless test harness or scripted event loop) that lists and captures attached/detached/exited terminals while PTY output is flowing; verify output reflects parsed state, UI remains responsive, and shutdown removes endpoint. Run `cargo test --all-targets`, `cargo clippy --all-targets -- -D warnings`, and `cargo fmt -- --check` using the existing target with `--jobs 1`. On Unix manually run `tools/drive_pty.py` against release `gevh` to create/scroll/alternate-screen/wide-character terminals and invoke the CLI from another shell; on Windows verify pipe discovery, ACLs, timeouts, ConPTY output, and shutdown.

### Unchanged components

- `Workspace` terminal maps, `ShellId` allocation, ownership/placement invariants, detach/attach/terminate lifecycle, and layout persistence remain authoritative and unchanged in structure.
- `PtyTab` reader/writer workers, input delivery budgets, recording, retention, and resource reservation remain unchanged; capture only adds a read-only text extraction path over the existing emulator mutex.
- Existing `ScreenSnapshot`, `Cell`, UI rendering, and selection behavior remain unchanged.
- Existing `main::run` input/tick/draw structure remains; only a bounded IPC request drain and server-active poll clamp/shutdown are added.
- No change to `gev`/`gev-ai` repositories or session ingestion.

### Dependencies

- **Unix:** none beyond std (`std::os::unix::net`) and existing `serde`/`serde_json`.
- **Windows:** existing `windows-sys = 0.61.2` plus named-pipe/security feature flags in `Cargo.toml`; no new crate and no version changes. If the existing feature set cannot provide needed timeout/ACL control cleanly, evaluate the smallest local-pipe crate separately before adding it; do not adopt a general IPC framework.
- **All platforms:** no CLI parser crate needed; manual parsing matches `main.rs`.

---

## 7. Risks, correctness limits, and verification requirements

- **Capture semantics**: must be explicitly the live visible screen, not the user's scrolled viewport and not historical scrollback. Test after wheel scrolling and after alternate-screen enter/exit.
- **Unicode/wrapping**: wide continuation cells, leading spacers, combining marks, and soft-wrapped row flags are the highest-risk text extraction cases. Test dimensions near boundaries and resize while scrolling.
- **Consistency boundary**: a capture reflects bytes parsed by the PTY reader up to the emulator lock; it may not include unread OS pipe bytes or queued input not yet consumed. Do not promise “process has finished writing”; only a coherent emulator snapshot. If future callers need quiescence/follow, add an explicit bounded wait option rather than silently blocking.
- **Main-loop responsiveness**: never block the main thread on socket/pipe I/O or unbounded queues. Keep listener/handler workers bounded, response serialization off the main thread, and drain a bounded number of requests per iteration. With terminals present the existing 16 ms poll cadence bounds latency; verify idle CPU when no terminals are open if the poll clamp is active.
- **Shutdown/stale endpoints**: crashed processes leave descriptor/socket artifacts. Unique per-instance tokens plus connect probing and existing runtime-artifact lock cleanup prevent stale ID aliasing and permission surprises. Test ungraceful process termination and restart.
- **Security**: local-user-only channel; Unix permissions/ownership and no symlink following; Windows explicit DACL and local-only pipe flags. Treat descriptor contents as untrusted input (size/format/path validation).
- **Bounds**: reject oversized request frames before allocation; cap response sizes and capture geometry; limit concurrent connections and pending operations. List is bounded naturally by the 32-terminal resource cap; capture must add its own text/size bound.
- **Platform differences**: Unix `UnixStream` vs Windows named-pipe message/byte semantics (use byte stream mode and explicit framing), accept/connect timeout mechanisms, shutdown unblocking, and error codes differ; isolate behind one small module and test a common framing/dispatch suite on both.
- **Test gaps not covered locally**: Windows named-pipe ACL/timeout and interactive real-terminal behavior require Windows verification; Unix socket + `drive_pty.py` covers the Unix interaction path. Do not claim Windows pipe behavior from Unix tests alone.

### Essential vs optional future work

**Essential for the first milestone:** Steps 1–5 above (text capture API, transport-neutral list/capture operations, local endpoint/protocol with bounds and main-thread dispatch, early CLI dispatch, shutdown/lifecycle integration). This delivers `gevh terminal list` and `gevh terminal capture <id>` for attached, detached, running, exited-retained, shared, and renamed terminals, with scrollback and input injection absent.

**Optional future capabilities:** scrollback extraction/history paging, joined-wrapped output flag, cursor/structured JSON output, scrollback viewport selection, explicit instance-selection ergonomics/environment hint, terminal creation/input/termination commands, semantic session/Notepad access, embedded `gev-ai` caller integration, agent orchestration. None should expand the initial transport into a general RPC or capability framework.

### Out of scope confirmed

This investigation does not implement or recommend headless terminal hosting, terminal input injection, external terminal creation/termination, gev execution backend integration, native AI pane, agent orchestration, remote network access, semantic session/Notepad access, or unrelated refactoring. Scrollback was investigated only to distinguish it from visible-screen capture; it is not required for the initial milestone.

## Original prompt
