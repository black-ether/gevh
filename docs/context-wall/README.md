# Context wall visual review

Open an imported Session and click **Execution / Context** in its toolbar. The active mode is underlined. On small panes the labels shorten to **Exec / Ctx** or **E / C**. Execution opens first. Use **−** and **+** to step through Micro (1×1), Compact (2×1), Small (3×1, default) and Large (4×2 with a one-cell gutter). **t** cycles to the next larger size and wraps to Micro. The two modes save their sizes separately in `appearance.conf`. Switching walls reveals a matching activity or round, with independent scroll positions and density settings. A model dot selects the same round. A message, call or result follows its recorded history occurrence. The current Context occurrence wins when it still matches, then another match in that round, then the earliest matching occurrence. Returning to Execution selects the owning message or tool. Unmatched items keep the destination selection and viewport. Shell parent links, duplicate text, request-local copies and replacement history alone cannot establish ownership.

Click a brick or dot, or use **←** and **→** to step through positions. **j** and **k** move between rounds. **Enter** opens Detail. In Detail, **Enter** toggles Metadata and **p** pins or resumes following. A pin stays on its original round and input when the wall changes.

## Panning

Hold the **middle mouse button** inside the Context grid and drag in any direction. The bricks follow the pointer in whole columns and rows, stopping at the content edges. Release to stop. Round numbers stay fixed horizontally, even when a short round scrolls entirely out of view.

**Shift+←** and **Shift+→** move the viewport three occurrences at a time, like the horizontal wheel or **Shift+wheel**. Scroll vertically with the wheel, Page Up, Page Down, Home or End. **End** resumes following the bottom. Panning leaves the selected occurrence and Detail unchanged. Moving to another occurrence brings it into view.

The terminal must forward middle-button presses, motion and releases. If it uses the middle button for paste or reserves Shift+wheel, use the keyboard controls.

## Reading a row

- The number identifies the model round. Check input or model Detail for coverage gaps, including incomplete reconstructions with no known missing positions. The selectable **●** closes the row and shows model usage, timing, lifecycle and coverage.
- In text mode, **c** marks instructions, **?** a user message, **t** thinking or assistant content, **a** a final answer, **e** a tool invocation and **r** a result. Other input roles use a generic glyph. Every input keeps its array position.
- Recorded inputs have no suffix. **·** marks inferred membership, **✓** hash verification and **×** an unavailable position. When a suffix cannot fit, inferred membership uses italics and verification uses an underline. Wide emoji fall back to text. At Micro, **⊗**, **⊘** and **◌** combine the dot with failed, cancelled and incomplete states. Check Detail for the full evidence and Metadata for identifiers. A gap without known positions adds no bricks.
- Blue, olive, amber, violet and rose cycle by introduction interval. History items keep their source interval when sampled again. A replacement begins at its compaction record. Gray indicates unknown origin. Dark, middle and light shades follow the same information categories as Execution. Selection is green by default.

## Input-token references

The **Input tok refs** axis samples up to four model rounds. Each **↑** aligns with the dot immediately after that round’s inputs. Read **↑47.6k** as roughly 47,600 recorded input tokens for one request. Select the dot for its exact recorded usage. The arrow follows the dot’s column when panning or changing density. Vertical scrolling leaves the references in place, even when the source round is above or below the viewport.

Horizontal distance counts ordered occurrences. Their token lengths vary. A reference describes the whole request, so there is no per-brick token value or interpolation between arrows. A shorter context after compaction can have more tokens than a longer one. Zero appears as **0**. Rounds lacking recorded input usage are skipped, even when total usage is known.

The newest round with recorded input usage gets first priority. If its dot is beyond the right edge, the count stays at the end of the footer with **→**. As soon as the dot enters the viewport, **↑** replaces **→** and aligns with the dot. A dot off the left edge has no indicator.

Each further sample uses the endpoint farthest from its nearest existing sample. Ties and repeated lengths favor the newest eligible round. Labels can move to the left of their arrow near an edge. Secondary labels drop out if off screen or overlapping. In a narrow pane the legend shortens or disappears to leave room for the count. A pane only tall enough for one brick gives that brick priority.

### Manual check

Open the [Codex fixture](../../tests/fixtures/codex.jsonl) at 72 × 20 and select Context at Small. With the first brick selected, drag nine cells left and three rows up. Round 04 should move to the top. The two footer lines below show the same axis before and after the drag.

```text
Input tok refs              ↑21.1k                             57.4k →
Input tok refs     ↑21.1k                                      57.4k →
```

Release and move the mouse. The view should stay put. Press **→** to reveal the next input in round 01. At Micro, widen the Session to 160 columns and look for **↑57.4k**. Narrow it again or zoom the terminal font until the dot moves past the right edge. Only **57.4k →** should remain for that round.

## Density comparisons

These density frames predate the right-edge indicator. They use the same [Codex fixture](../../tests/fixtures/codex.jsonl), 120 × 26 terminal, Slate theme, bold text, green selection and hidden shortcut hints. Each Context frame selects round 03, input 11. Execution selects activity 8. These are Ratatui test-backend renders with 10 × 20 pixel cells. Terminal fonts can vary.

| Size | Context | Execution |
|---|---|---|
| Large 4×2 | ![Large Context](density/wall-context-large.png) | ![Large Execution](density/wall-execution-large.png) |
| Small 3×1 | ![Small Context](density/wall-context-small.png) | ![Small Execution](density/wall-execution-small.png) |
| Compact 2×1 | ![Compact Context](density/wall-context-compact.png) | ![Compact Execution](density/wall-execution-compact.png) |
| Micro 1×1 | ![Micro Context](density/wall-context-micro.png) | ![Micro Execution](density/wall-execution-micro.png) |

### All 42 rounds at Micro

At 150 × 48 the entire fixture fits. All 2,680 inputs and 42 inference dots remain separate. The four arrows correspond to rounds 01, 22, 32 and 42.

![Maximum density with all 42 numbered rounds and four input-token references](density/wall-context-all.png)

### Compact after scrolling

At 120 × 26 the first visible round is 23. The first 60 positions have scrolled past the left edge. The arrow for round 22 remains below its column, and round 39’s selected dot appears in green.

![Panned Context with fixed numbers and two visible reference arrows](density/wall-context-pan.png)

## Earlier milestone

The following fixture captures document the accepted `f6f027f` design. Its **!** flagged nonempty round coverage gaps and **↳** marked wrapped continuations. The current wall keeps warnings in Detail and shows only numbers on the left.

### Accumulation across rounds

[Codex fixture](../../tests/fixtures/codex.jsonl) at 108 × 19. Follow the original blue inputs down the wall. Round 2 adds the progress message, call and result in olive. The selected first dot is green.

![Accumulating request inputs with stable origin hues](wall-accumulation.png)

### After compaction

[Replacement fixture](../../tests/fixtures/context-window.jsonl) at 114 × 18. Round 3 contains seven inputs. Round 4 has only the two replacement messages sampled from line 9. The new user message repeats earlier wording and has its own origin.

![Four rounds ending in a shorter replacement snapshot with the summary selected](wall-compact.png)

### Retained tool result

Codex at 128 × 24. The selected result occurs at input 11 in round 3 and also appears in round 2. Pin it, select its counterpart in another round, then switch to Execution. The pin should still say **R03·11**.

![Selected result from line 24, with inferred membership and the earlier round in Detail](wall-result.png)

### Narrow terminal

Codex at 42 × 19. Round 3 wraps onto a second physical line. Round 7 uses three. The round number stays with each continuation.

![Narrow Context wall with repeated round numbers and continuation arrows](wall-narrow.png)

### Recorded gev inputs

[gev NEED](../../tests/fixtures/gev/need/events.jsonl) at the same 128 × 24 as the Codex result above. The four inputs in round 2 include the fetched text in its recorded user role. [gev direct](wall-direct.png) shows a single request.

![Recorded gev request with fetched lines selected](wall-gev.png)

## Projection limits

The wall follows the [headless projection](../SESSION-IMPORT.md#contract) exactly. Codex sampling reconstructs partial history. The outbound envelope is unavailable. Base instructions present only as session metadata stay in Execution unless an input represents them. Missing cutoffs can leave a dot with no inputs. Opaque reasoning, configuration and tool definitions can leave unavailable positions. Replacement entries share their source line and lack individual history references in this projection, so their earlier retention can remain unknown.

gev records request-local messages without stable links between copies in different requests. Repeated messages still appear, but equality cannot establish their origin. A verified sidecar digest alone does not change Recorded to HashVerified. For an unreadable request payload the current reader can emit one unavailable `unknown` input. It denotes the projection’s missing body and says nothing about the actual number of messages.

## Local commands

```powershell
cargo run --release -- --session codex tests/fixtures/codex.jsonl
cargo run --release -- --session codex tests/fixtures/context-window.jsonl
cargo run --release -- --session gev tests/fixtures/gev/need/events.jsonl
cargo run --release -- --session gev tests/fixtures/gev/direct/events.jsonl
```
