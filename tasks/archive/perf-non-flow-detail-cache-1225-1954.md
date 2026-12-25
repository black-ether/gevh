Agent: Pi
Start time: 2026-12-25 19:54 CST+0800
End time: 2026-12-25 20:38 CST+0800

- Outcome: Implemented a per-Detail-tab non-Flow document and prepared-layout cache. Unchanged Context drag frames now rebuild zero documents and compute zero wrapped layout/selection-index passes; allocations per drag frame dropped from roughly 10–13k / 3.1–5.9 MB to 0.86–1.3k / 0.09–0.23 MB across the frozen 45/171/535-round recordings. Verified complete serial Windows all-target suite and release build; committed and pushed.

## Requirements checklist

- [x] Verified baseline `aa4c194226998c772791275975506c2482f7df9e` on `q5-architecture`, working tree clean.
- [x] Inspected `DetailView`, `DetailDocKey`, `draw_detail_text`, Flow document/layout caches, `Body`, `LineMap`, `DetailSurface`, selection mapping and ratatui `Paragraph` wrapping behavior.
- [x] Cached non-Flow Detail document and prepared layout, reused across redraws with unchanged keys (`execution::DetailCache`, `DetailDocument`, `DetailLayout`).
- [x] Cached rendering performs no full-document wrapping, cloning or selection indexing; it paints visible rows from cached `WrappedRow` cells and shares cached logical lines via `Arc`.
- [x] Invalidations cover session/resource identity, snapshot revision, target/event, context mode, settings, metadata/disclosure/reveal state, width, palette, focused section, playback reveal key and live elapsed seconds.
- [x] Independent Detail views have independent caches; pinned/following/playback targets remain qualified by target/session/revision; cache holds at most one document and two width layouts; tab removal and session purge release state; placeholder retirement clears cache.
- [x] Correctness verified across Context dragging, repeated redraws, Turn/Round/Execution/Context modes, large documents, scrolling/resizing, selection/copy, search highlighting/navigation, settings/disclosure, pinned/following, multiple panes, revision updates, playback reveal and removal using existing suite plus new regressions.
- [x] Added regression tests proving unchanged redraws and Context drags rebuild no document/layout, and cached painting matches Paragraph wrapping, cells and transient search highlights.
- [x] Performance compared on frozen 45/171/535 recordings at 120x32 in release mode: cold, warm, 100 Context drags, document/layout/wrap counts, allocations, latency, retained memory and revision invalidation.
- [x] Ran focused regressions, complete serial Windows all-target suite with `--jobs 1`, and release build with `--jobs 1`.
- [x] Recorded findings, implementation, verification, measurements and limitations in this task record; archived it; cleaned task scratch; committed and pushed; verified final tree.

## What changed

- `src/execution.rs`: added `DetailRevealKey`/`detail_reveal_key` shared with Flow; added `DetailDocumentKey`, `DetailDocument`, `DetailLayout`, `DetailCache` (one cached document, at most two cached width layouts, cached logical lines via `Arc`, wrapped rows/cells per logical line, test counters/retained-size estimate). Corrected `wrapped_rows` to mirror ratatui `WordWrapper` `trim: false` leading-whitespace retention, making cached layout/painting parity exact.
- `src/app/detail.rs`: `DetailView` now owns `cache: DetailCache`; added `App::detail_document_cache_key`; target changes and Flow transitions clear the non-Flow cache.
- `src/selection.rs`: `DetailSurface` carries `DetailSurfaceText` (transient fixed header strings + shared cached body logical lines) and extracts fixed/body/crossing selections without cloning full body text on redraws.
- `src/ui.rs`: `draw_detail_content` checks/prepares the cached document before painting, keeps header/fixed rows and search highlights transient, ensures layouts from the cache, paints visible rows directly from cached wrapped rows (no `Paragraph` wrapping/cloning on cached path), and builds selection surface rows from cached cells. Flow draw clears the non-Flow cache when active.
- `src/app.rs`: placeholder retirement clears affected Detail caches.
- `src/app/detail_tests.rs`: cache reuse, drag/scroll, invalidation and independent-pane regression coverage.
- `src/ui.rs` tests: cached painter parity vs `Paragraph` across widths 1–24, scroll offsets, styles, wide/emoji text and search highlighting.

## How

- Cache identity is the existing `DetailDocKey` (session/resource identity, snapshot revision, target, settings, metadata/expansion/reveals, width) extended by context mode, palette, focused section, event index, playback/live reveal key and live elapsed seconds.
- A miss builds the complete non-Flow body once, stores one `DetailDocument` including cached logical body lines and optional round header lines, then builds layout at the outer width and, when the scrollbar appears, the reduced width. At most two layouts are retained; replacing the document clears old layouts.
- Cached drawing computes scrollbar visibility from cached outer layout, uses cached heights/starts/rows for search row lookup, section hit rectangles, scroll bounds, painted cells and visible selection surface rows. Search highlighting clones only currently visible highlighted lines for styling; ordinary cached redraws clone no document lines and wrap no lines.
- Scrolling, selection highlighting, search highlighting and wall panning do not enter the key. Scrolling is presentation state; selection text is shared `Arc` body plus small fixed rows; search styling is transient.
- Detail tab removal drops `DetailView`; session purge replaces `DetailView` with default and drops cache; Flow/placeholder transitions clear it explicitly.

## Verification

Baseline/start revision: `aa4c194226998c772791275975506c2482f7df9e` on `q5-architecture`, clean.

Focused checks:
- `cargo test --lib app::detail_tests -- --test-threads=1`: 12 passed.
- `cargo test --lib ui::tests::cached_detail_paint_matches_paragraph_wrapping_and_highlights -- --test-threads=1`: 1 passed.
- `cargo test --lib app::detail_tests::nonflow_detail_cache_reuses_document_and_layout_and_invalidates_on_inputs -- --test-threads=1`: passed after adding Context drag coverage.

Complete serial Windows suite:
- `cargo test --all-targets --jobs 1 -- --test-threads=1`: lib 1089 passed / 24 ignored; main 10 passed; `duration_terminal` 1 passed; 0 failed.
- `cargo build --release --jobs 1`: succeeded.

Performance method:
- Scratch copy of the checkout (removed after measurement), release mode, `120x32`, Crossterm backend encoding into an in-memory writer, counting global allocator, same App `handle_mouse` + `ui::draw` path. Frozen recordings: `C:/Users/ncode/.gev/tmp/q4-p4/45-round.jsonl`, `171-round.jsonl`, `large-11mb.jsonl`; selected Context Detail inputs: 45 slot 1, 171 slot 14, 535 slot 9. `app` is `ui::draw`; `backend` is Crossterm diff/ANSI encoding into memory plus terminal swap; actual OS Windows console write was not measured (no practical non-interactive console harness in scratch).
- Baseline metric meanings: `detail_builds=1/frame`; `line_counts=2/frame` full `Paragraph::line_count` passes; `wrap_calls` = full-document surface-height `wrapped_rows` pass plus visible rewraps (199/560/231 per frame). Final: `doc_builds`/`layout_builds`/`wrap_calls` are cache construction counts; warm and drag are zero.

Measurements (baseline → final; latency latest release run, host-load-sensitive; final counts/allocations retained identical across two runs):
- 45 rounds: warm app `4.102 → 0.986 ms`; 100-drag app avg/p50 `4.995/4.529 → 0.668/0.605 ms` (first final run `0.439/0.401`); drag app allocs/bytes `10,298 / 4,427,400 → 859 / 89,738`; drag doc/layout/wrap counts `1 / — / 199` frame → `0 / 0 / 0`; retained cache estimate `1,119,450 B` (`1.12 MB`), process live `6,105,887 → 7,693,829 B` after warm, stable through drags; revision invalidation `1 doc / 2 layouts / 352 wraps`, `9,346 alloc / 4,030,262 B`.
- 171 rounds: warm app `3.652 → 1.758 ms`; 100-drag app avg/p50 `3.606/3.461 → 1.359/1.361 ms` (first final run `0.661/0.617`); drag allocs/bytes `13,475 / 3,130,198 → 980 / 118,298`; drag doc/layout/wrap `1 / — / 560` frame → `0 / 0 / 0`; retained cache `1,001,728 B` (`1.00 MB`), process live `22,288,892 → 23,781,493 B` after warm; revision invalidation `1 / 2 / 1,074`, `16,769 alloc / 3,759,390 B`.
- 535 rounds: warm app `6.009 → 2.948 ms`; 100-drag app avg/p50 `5.914/5.764 → 3.364/3.197 ms` (first final run `2.177/1.894`); drag allocs/bytes `13,268 / 5,896,348 → 1,306 / 226,384`; drag doc/layout/wrap `1 / — / 231` frame → `0 / 0 / 0`; retained cache `1,437,470 B` (`1.44 MB`), process live `94,624,327 → 96,676,251 B` after warm; revision invalidation `1 / 2 / 416`, `11,863 alloc / 5,161,353 B`.
- Cold frame: final builds `1 doc / 2 layouts` once (outer and scrollbar-reduced widths), wrap calls `352/1,074/416`; cold allocations `9,730 / 16,772 / 11,866` and `4.23 / 5.28 / 14.90 MB` (baseline `10,651 / 13,448 / 13,240` and `4.63 / 4.65 / 15.63 MB`). The 171 cold cost is higher because both width layouts are prepared and retained; warm/drag paths eliminate repeated work.
- Backend drag frame encoding: `26,938 / 26,770 / 28,124` output bytes, `0.454/0.500/0.534 ms` latest; output volume is unchanged by the cache because Context panning repaints the wall, but backend encoding is separate from application rendering and remains bounded.

Remaining limitations / observations:
- Actual Windows console write latency was not measured; only application rendering and in-memory Crossterm backend encoding are reported.
- `cargo clippy --all-targets --jobs 1 -- -D warnings` still reports pre-existing lints across existing code (29 errors, e.g. existing too-many-arguments and session/document lints); no new cache-specific lint remains after keeping `paint_detail_document` at seven parameters. The pre-existing `draw_detail_text` long signature remains flagged as before.
- `cargo fmt -- --check` reports pre-existing formatting diffs in numerous untouched files/lines; changed/new regions were formatted with rustfmt.
- Cold frame prepares both possible width layouts (outer width and scrollbar-reduced width), so one-time cold allocation is not lower in every recording, though warm and repeated drag work is eliminated.
- Cache retention per open Detail tab is one document plus at most two layouts (~1.0–1.4 MB estimated for the frozen large documents), released on target replacement, Flow/placeholder transitions, tab close and session purge.

## Original prompt

