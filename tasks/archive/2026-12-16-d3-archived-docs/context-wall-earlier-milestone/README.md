# Context wall — earlier milestone (`f6f027f`)

From `docs/context-wall/README.md` (archived 2026-12-16). The images in this directory are the original `docs/context-wall/wall-*.png` captures.

## Earlier milestone

The following fixture captures document the accepted `f6f027f` design. Its **!** flagged nonempty round coverage gaps and **↳** marked wrapped continuations. The current wall keeps warnings in Detail and shows only numbers on the left.

### Accumulation across rounds

[Codex fixture](../../../../tests/fixtures/codex.jsonl) at 108 × 19. Follow the original blue inputs down the wall. Round 2 adds the progress message, call and result in olive. The selected first dot is green.

![Accumulating request inputs with stable origin hues](wall-accumulation.png)

### After compaction

[Replacement fixture](../../../../tests/fixtures/context-window.jsonl) at 114 × 18. Round 3 contains seven inputs. Round 4 has only the two replacement messages sampled from line 9. The new user message repeats earlier wording and has its own origin.

![Four rounds ending in a shorter replacement snapshot with the summary selected](wall-compact.png)

### Retained tool result

Codex at 128 × 24. The selected result occurs at input 11 in round 3 and also appears in round 2. Pin it, select its counterpart in another round, then switch to Execution. The pin should still say **R03·11**.

![Selected result from line 24, with inferred membership and the earlier round in Detail](wall-result.png)

### Narrow terminal

Codex at 42 × 19. Round 3 wraps onto a second physical line. Round 7 uses three. The round number stays with each continuation.

![Narrow Context wall with repeated round numbers and continuation arrows](wall-narrow.png)

### Recorded gev inputs

[gev NEED](../../../../tests/fixtures/gev/need/events.jsonl) at the same 128 × 24 as the Codex result above. The four inputs in round 2 include the fetched text in its recorded user role. [gev direct](wall-direct.png) shows a single request.

![Recorded gev request with fetched lines selected](wall-gev.png)
