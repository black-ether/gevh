# Execution wall visual review

A filled dot marks an identified model round. Its position follows the existing wall order even when the source gives no request start time. Each dot closes a color interval. A second dot immediately starts and closes another interval. A wall without dots keeps one hue throughout.

The five hues cycle through blue, olive, amber, violet and rose. Instructions and prompts have the darkest fill. Operations and ambiguous activities use the middle shade. Assistant messages use the lightest shade. These colors convey neither filesystem access nor API request membership. Check Detail and Metadata for relationships and evidence.

Each pair below uses the same fixture, selection, layout and terminal dimensions. These are Ratatui test-backend frames drawn with 10 × 20 pixel cells. The baseline is `0cb0652`. Both versions use Slate, bold text, a green selection and the same saved brick preferences. Imported walls now take their fills from the interval palette. The synthetic demo retains its own brick colors. Fonts and emoji can vary by terminal.

## Dense session at 108 × 16

All 169 activities from [the fixture](../../../../tests/fixtures/codex.jsonl) fit in five rows, including 42 rounds. Activity #8 is selected. Follow the first olive interval onto the next row and look for the open interval containing the final answer at bottom right.

**Before**

![Dense wall with rectangular model activities](before-dense.png)

**After**

![Dense wall with 42 dots and a green selection on the first progress message](after-dense.png)

Compare the same wall with dot #7 selected in [Ocean](after-ocean.png), [Forest](after-forest.png) and [Plum](after-plum.png).

## Model Detail at 112 × 22

The first model remains #7. Its green, underlined dot occupies the same slot as the previous selected brick. The response status, usage and reference to #8 still appear in Detail. The visible label is now Progress. Metadata preserves the source phase `commentary`.

**Before**

![Model brick selected beside its usage and Commentary reference](before-detail.png)

**After**

![Selected inference dot beside the same usage and Progress reference](after-detail.png)

## Retrieval at 96 × 18

The [gev retrieval fixture](../../../../tests/fixtures/gev/need/events.jsonl) starts with a model. The retrieval and second dot share olive. The selected first round still shows its timing and recorded messages.

**Before**

![Selected model, retrieval and second model as three bricks](before-need.png)

**After**

![Green selected dot, olive retrieval and olive dot](after-need.png)

## Manual check

Run `cargo run --locked -- --session codex tests/fixtures/codex.jsonl` from the repository root. Open Session if your saved layout starts on Detail. Select a dot with the arrows or click anywhere in its slot. Enter opens Detail. Press `p` in Detail to pin it, move the wall selection, then press `p` in Detail again to resume following.
