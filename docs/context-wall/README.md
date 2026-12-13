# Context wall visual review

Open an imported Session and click **Execution / Context** in its toolbar. The active mode is underlined. On small panes the labels shorten to **Exec / Ctx** or **E / C**. Execution opens first. Context fills the available height. Each mode remembers its selection and scroll position for this launch.

Click a brick or dot, or use **←** and **→** to step through positions. **j** and **k** move between physical rows. Scroll with the wheel, Page Up, Page Down, Home or End. **Enter** opens Detail. In Detail, **Enter** toggles Metadata and **p** pins or resumes following. A pin stays on its original round and input when the wall changes.

## Reading a row

- The number identifies the model round. A repeated number with **↳** continues a wrapped row. **!** flags a round coverage gap. The selectable **●** closes the row and shows model usage, timing, lifecycle and coverage.
- In text mode, **c** marks instructions, **?** a user message, **t** thinking or assistant content, **a** a final answer, **e** a tool invocation and **r** a result. Other input roles use a generic glyph. Every input keeps its array position.
- Recorded inputs have no suffix. **·** marks inferred membership, **✓** hash verification and **×** an unavailable position. Check Detail for the full evidence and Metadata for identifiers. A gap without known positions adds no bricks.
- Blue, olive, amber, violet and rose cycle by introduction interval. History items keep their source interval when sampled again. A replacement begins at its compaction record. Gray indicates unknown origin. Dark, middle and light shades follow the same information categories as Execution. Selection is green by default.
- Width counts positions at the current tile size. Only the model dot reports request usage. Unknown metrics stay unknown.

The images below use Ratatui test-backend cells, Slate, bold text and 10 × 20 pixel cells. Fonts can differ in a terminal. All captured content comes from repository fixtures.

## Accumulation across rounds

[Codex fixture](../../tests/fixtures/codex.jsonl) at 108 × 19. Follow the original blue inputs down the wall. Round 2 adds the progress message, call and result in olive. The selected first dot is green.

![Accumulating request inputs with stable origin hues](wall-accumulation.png)

## After compaction

[Replacement fixture](../../tests/fixtures/context-window.jsonl) at 114 × 18. Round 3 contains seven inputs. Round 4 has only the two replacement messages sampled from line 9. The new user message repeats earlier wording and has its own origin.

![Four rounds ending in a shorter replacement snapshot with the summary selected](wall-compact.png)

## Retained tool result

Codex at 128 × 24. The selected result occurs at input 11 in round 3 and also appears in round 2. Pin it, select its counterpart in another round, then switch to Execution. The pin should still say **R03·11**.

![Selected result from line 24, with inferred membership and the earlier round in Detail](wall-result.png)

## Narrow terminal

Codex at 42 × 19. Round 3 wraps onto a second physical line. Round 7 uses three. The round number stays with each continuation.

![Narrow Context wall with repeated round numbers and continuation arrows](wall-narrow.png)

## Recorded gev inputs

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
