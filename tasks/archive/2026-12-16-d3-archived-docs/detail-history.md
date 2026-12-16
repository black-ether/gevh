# Historical Detail excerpts

Removed from active documentation on 2026-12-16 (D3). Original section headings and excerpts are kept.

## Semantic activities — Rendered Detail examples (before the corrections)

From `docs/SEMANTIC-ACTIVITY.md`:

These historical frames show the semantic accuracy milestone. The [current Execution wall](inference-dots/README.md) shows Progress for the Commentary role and keeps the source phase in Metadata.

### Before the corrections

The same-row commentary appeared before the model. The tool header borrowed the call item's status.

```text
#1 Commentary  done write
#2 Model inference  unknown read+write
Tokens · 24 output
Commentary · #1

#3 exec  done read+write
──── Result ────
Script completed
Wall time: 1.5 seconds
Output:
Execution 1 · exit 1 · 42 ms · 14 original tokens
Chunk  c17

──── Output ────
row 1  ok

#5 Shell command  failed read+write  exit 1  42 ms
```

## Activity duration — Historical Detail excerpts before G2

From `docs/ACTIVITY-DURATION.md`:

## Historical Detail excerpts before G2

These 84-column TestBackend captures use synthetic data from `imported_exec_and_shell_keep_independent_metrics_across_resize`. The toolbar and trailing blank rows are omitted. The same test checks wrapping at 36 columns.

```text
#2 exec  Result recorded
j/k scroll · Home/End                                             ▸ Metadata [Enter]
Duration · 1.500 s · Inferred wrapper
Call item · completed

──── Input ────
text(await run())

──── Result ────
Script completed · 1.500 s · Inferred
Execution 1 · exit 1 · 42 ms · 9 original tokens · Inferred
Chunk  x

──── Output ────
first
second
```

```text
#3 Shell command  failed  exit 1
j/k scroll · Home/End                                             ▸ Metadata [Enter]
Duration · 42 ms · Recorded
──── Command ────
$ check
Shell  sh

──── Output ────
first
second
```

## Model response timing — Historical Detail examples before G2

From `docs/MODEL-RESPONSE-TIMING.md`:

## Historical Detail examples before G2

See the [current rendered timing rows](../../../docs/DURATION-PROFILE.md) for the compact layout.

Timing rows from Ratatui’s test backend use a synthetic capture. The selected model shows both intervals and the accounting delay in an 84-column pane.

```text
Duration · Unavailable
Response interval · ≈31.929 s · Inferred, input to accounting
First observed output · ≈1.425 s · From input to projected item
Uncertain · Accounting 30.504 s after last output
Observed · 01:00:01.525 – 01:00:32.029 UTC
Tokens · 7 output
Final answer · #3
```

The same model wraps in a 36-column pane below the existing controls.

```text
Duration · Unavailable
Response interval · ≈31.929 s ·
Inferred, input to accounting
First observed output · ≈1.425 s ·
From input to projected item
Uncertain · Accounting 30.504 s
after last output
Observed · 01:00:01.525 –
01:00:32.029 UTC
```

The linked answer and the accounting-only round show the available evidence for each activity.

```text
#3 Final answer  recorded
Duration · 400 ms · From timestamps
Observed · 01:00:01.525 UTC
Ready
```

```text
#4 Model inference  Response recorded
Duration · Unavailable
Response interval · Unavailable · no sampled history
Observed · 01:00:33.000 UTC
Tokens unknown
Coverage · response items unavailable
```

Expanded model Metadata preserves the sampled input’s native offset and fractional precision, along with the endpoint references. Expanded answer Metadata shows the explicit item bounds as separate fields.

```text
Sampled through history sequence 1
Sampled input · line 1 · 2026-01-01T09:00:00.100123+08:00
Accounting · line 4 · inferred from observations
First projected output · line 3 · inferred from observations
Observed 2026-01-01T01:00:01.525123Z
Last observed 2026-01-01T01:00:32.029123Z
```

```text
Observed 2026-01-01T01:00:01.525123Z
Started 2026-01-01 01:00:01.100 UTC
Completed 2026-01-01 01:00:01.500 UTC
```
