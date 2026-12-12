# Local session inspection

Run from the repository root. Omit the final number for Execution. Supply a one-based model round for Context. Output is JSON and can contain private input, tool data and local paths when used with your own files.

```powershell
cargo run --quiet --bin inspect -- gev tests/fixtures/gev/direct/events.jsonl
cargo run --quiet --bin inspect -- gev tests/fixtures/gev/direct/events.jsonl 1
cargo run --quiet --bin inspect -- gev tests/fixtures/gev/need/events.jsonl
cargo run --quiet --bin inspect -- gev tests/fixtures/gev/need/events.jsonl 2
cargo run --quiet --bin inspect -- codex tests/fixtures/codex.jsonl
cargo run --quiet --bin inspect -- codex tests/fixtures/codex.jsonl 2
cargo run --quiet --bin inspect -- codex tests/fixtures/window.jsonl 1
```

## Contract

One read-only snapshot represents a session with an optional thread and optional turn IDs. A turn may span several model rounds. Each round is a model activity. Other activity kinds cover correlated tools, retrievals, commands, file changes, compaction and child work. Execution follows first observation in file order. A response boundary can appear after its tool call. Session and turn observations are separate from activity counts.

An activity ID hashes adapter and canonical path, known session and thread, turn, kind and native key (line fallback). It survives reimport at that location. Moving the file changes scope. Native references use one-based lines and optional producer ordinals. Timestamps describe observations. Missing closure, usage or timing carries no implication of success, failure or zero cost.

Context contains ordered inputs and outputs. The round ID, direction and array position identify an occurrence. Equal compact JSON values share a SHA-256 content key within the snapshot. Equality alone establishes no causal link. Occurrences keep role, source line, phase, status and evidence. Recorded means directly observed, HashVerified means a reconstructed logical message matched its digest, Inferred marks sequence-based membership, and Unavailable preserves a gap. Inspect round gaps even when every visible item has content. Usage belongs to the round.

## Built-in readers

The inspector passes JSONL objects with line numbers to a selected reader and finalizes open work at EOF. Readers own correlation, sidecar resolution and native interpretation. The model and projections consume normalized activities and occurrences. Unknown or malformed rows retain diagnostic locations. Payloads are data and are never executed.

- gev pairs request events within turns and links NEED retrievals to requests. Only plain filenames beneath the adjacent payloads directory are accepted. Logged request hashes are checked when present. Context shows submitted message content and assembled response text. The audit copies omit the local log directory and retain original sidecar bytes.
- Codex pairs calls and results by turn and call ID. Command outcomes remain independent. Usage rows identify response boundaries. A repeat updates that response, while cumulative counters and token-count mirrors are ignored. Output membership follows nearby items and sampling bounds. Unmatched output can form an unconfirmed round. Missing sequence metadata limits reconstruction. Compaction replaces history. Child references remain unresolved. Neither the outbound envelope nor a dispatch time is established.
- The Claude compatibility test retains a prefix and checks compact sorted JSON against an independent SHA-256 value. An unmatched tail reference stays in position. This verifies logical content only. There is no Claude reader.

## Windows sample results

| Snapshot | Turns | Rounds | Activities | Input coverage |
|---|---:|---:|---:|---|
| gev direct | 1 | 1 | 1 | 2 recorded |
| gev NEED | 1 | 2 | 3 | 2 then 4 recorded, including two retransmissions |
| Codex gevh development | 1 | 42 | 147 | 2,259 inferred, 421 unavailable |

The two loopback captures have no provider usage. The 305-row Codex fixture replaces identifiers and text and omits private fields. The original and sanitized rollout agree on counts across all rounds, including 41 paired tools, 58 commands and six file changes. Unavailable positions include opaque reasoning, additional tools and configuration. Counts include repeated occurrences. The separate synthetic window and damaged-record fixtures exercise edge cases and are excluded from totals.
