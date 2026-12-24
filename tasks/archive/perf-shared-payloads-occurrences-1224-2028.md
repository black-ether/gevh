# perf — Shared Immutable Payloads and Occurrence Strings

- Agent: DeepSeek-V4.1-Flash-1214 (pi coding agent)
- Started: 2026-12-24 20:28 +0800
- Repository: black-ether/gevh
- Branch: `q5-architecture`
- Accepted prerequisite: `a829d6f6117f8f4e0eb9cf4acaf966e879cc540f` (Q5.1b-E1 accepted)
- Q5.1b closeout revision / Q5.2a starting revision: `dd48f282073ba7648bbd458ec71468d432bac11a`
- Implementation revision: `73220b09e3a6cd54fe4b4a0847511fc29fce2d6a`
- Acceptance: Q5.2a-E1 accepted (accepted implementation `73220b09e3a6cd54fe4b4a0847511fc29fce2d6a`). The Q5.2b prerequisite closeout records acceptance and confirms the verified checklist is complete; no Q5.2a production behavior, storage representation or test behavior changed.
- Completed: 2026-12-24 21:23 +0800

## Report

- Outcome: done — C1 shared immutable JSON payloads and C2 shared occurrence strings implemented locally; not pushed or merged.
- Prerequisite closeout: commit `dd48f282073ba7648bbd458ec71468d432bac11a` recorded Q5.1b-E1 acceptance in `tasks/archive/perf-recovered-command-provenance-index-1224-1917.md`, completed its verified checklist, and added the direct explicit-empty provenance index regression assertion (`recovered_provenance_index_has_explicit_empty_execution_entries` plus per-execution key presence in `assert_provenance_index_matches_exhaustive`). Test-only/record change, separate from Q5.2a production changes; provenance representation unchanged. Accepted `a829d6f6117f8f4e0eb9cf4acaf966e879cc540f` is an ancestor.
- What changed:
  - C1: `Session.content: BTreeMap<String, Arc<Value>>` and `Session.raw_records: BTreeMap<usize, Arc<Value>>`. Content insertion keeps `entry(id).or_insert_with(|| Arc::new(value))` (duplicate key keeps original payload; new occurrence content ID preserved). Raw insertion keeps `insert(line, Arc::new(row))` replacement semantics. Payloads remain separate maps. `Session::clone` shares both map values; no compatibility wrappers. Added `Cargo.toml` serde `rc` feature so `Arc<Value>` serializes identically; serde version pins and `Cargo.lock` unchanged. Added crate-private `Session::content_value`/`raw_record_value` borrow helpers for existing `&Value` call sites.
  - C2: added `pub struct SharedStr(Arc<str>)` with `Clone`, `Deref<Target=str>`, `AsRef<str>`, `Borrow<str>`, `From<&str/String/Arc<str>>`, exact `Debug`/`Display`, transparent JSON string serialization, content equality/ordering/hashing, cross `str/&str/String` equality, and test-only `ptr_eq`. Changed `Occurrence.{role,content_id,phase,status,reference}` to `SharedStr`/`Option<SharedStr>`. Occurrence fields, defaults, optional `None` vs `Some("")`, ordering and multiplicity are unchanged. Codex adapter assignments convert once; retained history and occurrence copies clone `Arc` without new string allocations. No global interning, compact IDs, descriptor registry or duplicate-string dedup within one session.
  - Updated existing borrow/constructor/test call sites in `src/session/{access,codex,document,group,hierarchy,operations,semantic,semantic/response}.rs`, `src/session/tests.rs`, `src/session/projection/tests.rs`, `src/app/content_access_tests.rs`, `src/context/tests.rs`, and `src/execution.rs` (test COW mutation via `Arc::make_mut`). Added `src/session/shared_tests.rs` and registered it test-only in `src/session/mod.rs`. Activity storage remains `Vec<Activity>` unchanged; no C3/out-of-scope work.
  - Public Rust API changes: `Session.content` and `Session.raw_records` map value types now `Arc<Value>`; `Occurrence` string fields now `SharedStr`/`Option<SharedStr>`; `SharedStr` is public via the existing session re-exports. Serialized JSON formats, stable identities, CLI behavior and presentation are unchanged.
- How:
  - Shared payloads use immutable `Arc<Value>` values with copy-on-write only if a caller mutates through `Arc::make_mut`; published snapshots retain old values when the original replaces or mutates its map entry. Shared occurrence fields use `SharedStr(Arc<str>)` with no global state; copying an existing occurrence or retaining it in later Codex round inputs reuses existing allocations. Projection invalidation and lazy semantic projection semantics are untouched.
  - Baseline and implementation release probes used the same temporary probe outside Git (removed before final build/tests), frozen recordings and separate-process OS memory sampling. Private logs/fingerprints/probe artifacts remain outside Git at `C:/Users/ncode/scripts/scratch/gevh/q5.2a/` (38 MB).
- Verification:
  - Frozen recordings unchanged: 45 `7659aca5...deb278`, 171 `2a30a039...d189df`, 535 `4292ccb6...a1c60c`.
  - Baseline versus implementation artifacts `diff` identical for all three recordings: complete evidence (`fdfdb89d...`, `2c4ff104...`, `2f5541a1...`), transcript (`978da890...`, `41c35e36...`, `8f8fad5a...`), extracted content (`356b50c0...`, `3f2c6def...`, `8daa271b...`), raw records (`9facbcee...`, `743199d0...`, `16119eee...`), serialized Session (`98b108e9...`, `1df84ff6...`, `dbbe9051...`), occurrence descriptors including ordering/multiplicity/content IDs (`6782ac30...`, `2aabd2b6...`, `b28f96ee...`), and all forensic Round documents (45/171/535 rounds; manifests `1fc162cb...`/`952b31a3...`/`a11f93d2...`, totals `df996936...`/`cdf13313...`/`8d6524d5...`).
  - Q4P6 full semantic fingerprints (fixtures, references, 45/171 prefixes, 10/25/50/75 large prefixes) and Q4 semantic fingerprints `diff -ru` identical to accepted Q5.1b baseline. Incremental versus complete-recording equivalence `q4p6_deferred_matches_incremental_on_references` passed (136.05 s debug, 1 passed). Existing playback-prefix, cold/warm, Codex/gev adapter and provenance tests passed in the full suite.
  - New focused tests: 4 passed covering `SharedStr` empty/Unicode/optional/equality/ordering/hashing/formatting/JSON semantics and no global interning; direct `Arc::ptr_eq` content/raw sharing and `SharedStr::ptr_eq` on every occurrence field between original and clone; snapshot independence after COW content/raw mutation and raw replacement; retained snapshot isolation across ordinary appends, duplicate content, late evidence/reconciliation, compaction and finalization; Codex retained-history string allocation reuse. Prerequisite explicit-empty provenance test passed.
  - Complete serial Windows regression suite `cargo test --all-targets --jobs 1 -- --test-threads=1` passed after final test formatting: lib 1033 passed / 0 failed / 24 ignored; bench 0; main 10 passed; inspect 0; `duration_terminal` 1 passed / 0 failed (453.76 s lib). Final `cargo build --release --jobs 1` passed clean; `git diff --check` clean. Our changed/new files are rustfmt-clean; repository-wide `cargo fmt -- --check` and clippy retain pre-existing unrelated baseline differences/warnings.
- Performance and memory (release probes, same harness; frozen recordings 45/171/535; medians with observed ranges/sample counts; allocation bytes are allocation volume, not process memory):
  - Occurrence inline size: 136 -> 96 bytes (-40 B).
  - Session clone latency / net bytes / allocation count / disposal latency (n=5 after 2 warmups): 45 4.670 (4.266-4.996) -> 0.344 (0.337-0.533) ms; 4,773,970 -> 777,753 B; 34,451 -> 4,242 allocs; drop 2.488 (2.084-2.668) -> 0.231 (0.225-0.304) ms. 171 25.474 (24.887-26.590) -> 5.085 (4.572-5.421) ms; 21,807,104 -> 6,099,429 B; 220,977 -> 15,185 allocs; drop 11.281 (11.132-13.245) -> 2.885 (2.511-3.063) ms. 535 105.666 (100.620-145.648) -> 24.972 (24.842-26.862) ms; 97,623,525 -> 33,921,904 B; 1,174,990 -> 46,360 allocs; drop 46.656 (44.116-53.109) -> 16.193 (16.070-16.437) ms.
  - 535 exclusive clone field attribution (n=3): content 2.824 -> 0.115 ms and 5,482,300 -> 197,856 B (20,179 -> 1,938 allocs); raw_records 13.014 -> 0.126 ms and 22,016,615 -> 130,080 B (149,692 -> 633 allocs); round_inputs 71.267 -> 18.418 ms and 65,373,295 -> 29,178,048 B (953,311 -> 543 allocs); details 0.690 -> 0.164 ms and 431,797 -> 207,528 B (6,502 -> 1,200 allocs). Single occurrence copy: 18 B/2 allocs -> 0 B/0 allocs (n=5). 45/171 field numbers follow the same pattern (171 content 2,587,441 -> 62,224 B, raw 7,610,323 -> 42,720 B, round_inputs 10,042,462 -> 4,537,920 B and 148,168 -> 178 allocs).
  - Sharing versus within-session dedup: clone net bytes/count and direct pointer tests prove cross-snapshot sharing of content/raw values and occurrence string allocations. No global interning: independently ingested duplicate role strings allocate separately; retained history copies share the source occurrence's `SharedStr` pointers. Round-input vector copies allocate only backing descriptors (535: 543 allocations versus 953,311; ~96 B per occurrence), with zero new string allocations.
  - Semantic projection construction (n=5): 45 2.918 (2.610-3.326) -> 2.588 (2.410-2.708) ms; 171 15.508 (14.948-27.651) -> 13.488 (13.333-13.839) ms; 535 92.095 (84.636-99.733) -> 73.792 (73.636-81.922) ms; projection allocation bytes/count unchanged (535 3,538,561 B / 38,402 allocs), timings reflect run variance.
  - Live update phases (n=10 per recording): 45 push 0.445 -> 0.432, clone 3.739 -> 0.481, install 2.020 -> 0.321, sync 3.672 -> 3.344, draw 1.222 -> 1.174, total 11.104 (10.537-12.174) -> 5.736 (5.377-6.168) ms. 171 push 3.647 -> 3.610, clone 21.805 -> 3.986, install 10.454 -> 2.732, sync 19.956 -> 17.179, draw 3.309 -> 3.119, total 57.816 (55.251-61.986) -> 30.318 (26.919-37.966) ms. 535 push 26.233 (0.644-75.388) -> 17.807 (0.125-27.657), clone 290.708 (165.018-328.069) -> 24.012 (23.342-26.493), install 129.812 (56.596-134.234) -> 16.525 (15.712-18.505), sync 302.611 (194.728-328.822) -> 95.309 (94.203-99.734), draw 19.146 (9.751-22.857) -> 5.936 (5.731-7.106), total 790.350 (438.366-829.449) -> 158.381 (144.834-170.912) ms (host variance; same probe).
  - Installation/disposal probe 535 (n=5): replace old projected snapshot 221.069 (153.024-272.660) -> 17.069 (16.693-19.028) ms; following sync 480.699 (364.593-819.548) -> 97.512 (97.076-115.218) ms; install with prewarmed semantic snapshot 223.180 -> 17.403 ms; sync after prewarmed 107.792 -> 24.916 ms.
  - Exports (n=3 for evidence/transcript, n=2 all-round docs; output bytes unchanged): evidence 45 13.585 -> 8.581 ms, 171 36.770 (36.571-44.166) -> 47.962 (35.617-61.616) ms (variance; implementation max includes host noise), 535 238.551 (228.113-244.845) -> 198.625 (170.556-218.569) ms; transcript 45 6.336 -> 5.061, 171 29.920 -> 28.293, 535 180.033 (179.921-187.523) -> 170.340 (164.731-182.493) ms; all-round docs 45 144.962 -> 140.249, 171 1,554.936 -> 1,690.602 (variance), 535 8,803.416 (7,333.650-8,803.416) -> 6,690.938 (6,684.976-6,690.938) ms.
  - OS process memory (separate process per recorded phase; bytes; columns working/private/pagefile/peak-pagefile were sampled; private commit = pagefile/private column): baseline 535 loaded private 151,572,480, retained 1 clone 268,050,432 (+116.48 MB), retained 2 clones 390,692,864 (+239.12 MB), peak pagefile 390,692,864. Implementation loaded 90,079,232, retained 1 clone 120,373,248 (+30.29 MB), retained 2 clones 154,963,968 (+64.88 MB), peak pagefile 154,963,968. Allocation volume reductions above are distinct from these process figures.
- Left over / limitations: C1+C2 only; `Session.activities` remains `Vec<Activity>`, so each clone still deep-copies activity headers/records/details/round vectors and occurrence descriptor inline storage (remaining 535 clone 33.92 MB / 24.97 ms; round_inputs 29.18 MB / 18.42 ms dominates). Projection rebuild remains full-session (~95 ms live sync at 535). C3 activity-level sharing with no-op mutation guards and C4 descriptor interning/compact IDs remain out of scope for Q5.2b/future work; C3 must still guard reconciliation/finish/compaction to avoid cloning unchanged activities, and changed activities will still copy their round-input vectors until C4. Turn/Execution wall modes can use the shared payloads and `SharedStr` fields directly, but no new wall/detail behavior was added. Both architecture audit reports unchanged. Working tree clean after closing commit; no push or merge.

## Original prompt (verbatim)

# Q5.2a — Shared Immutable Payloads and Occurrence Strings

Follow AGENTS.md and Flowork.

Repository: black-ether/gevh
Branch: q5-architecture
Accepted prerequisite: a829d6f6117f8f4e0eb9cf4acaf966e879cc540f

## 0. Prerequisite closeout

Record Q5.1b-E1 acceptance and complete its verified checklist.

Add a direct regression assertion for explicit-empty provenance index presence, as identified by the independent evaluation.

Keep this test-only correction and acceptance record separate from Q5.2a production changes.

Do not change the provenance index representation.

Verify ancestry and record the exact Q5.2a starting revision.

## 1. Objective

Implement the C1 and C2 interventions validated in Q5-D2-MINIMAL-INTERVENTION-AUDIT.md.

Reduce snapshot cloning, allocation and disposal costs by sharing immutable JSON payloads and occurrence strings.

Preserve the existing Session architecture.

## 2. References

Read the Q5-D2 audit, particularly:

- Investigation A: clone and disposal attribution.
- Investigation B: mutation measurements.
- C1: shared immutable payloads.
- C2: shared occurrence fields.
- C5: combined structural-sharing results.
- Investigation H: future wall modes.

Inspect the preserved experimental patches before implementation.

## 3. Shared immutable JSON payloads — C1

Introduce shared ownership for extracted content and raw-record JSON values.

The validated experimental representation was:

- content: BTreeMap<String, Arc<Value>>
- raw_records: BTreeMap<usize, Arc<Value>>

Preserve existing insertion, duplicate-key, lookup and replacement semantics.

Verify that published snapshots cannot observe subsequent changes to payloads.

Preserve exact raw evidence, extracted content, content IDs and serialization.

Do not merge raw records and extracted content into a single storage representation.

## 4. Shared occurrence strings — C2

Introduce shared immutable storage for the existing occurrence string fields:

- role
- content_id
- phase
- status
- reference

The validated experiment used SharedStr(Arc<str>).

Use the simplest representation consistent with existing equality, ordering, hashing, serialization and formatting requirements.

Preserve all occurrence descriptor fields, ordering and multiplicity.

Preserve exact string contents and optional-field distinctions.

Do not introduce global string interning, compact occurrence IDs or a descriptor registry.

Avoid unnecessary conversions that allocate new strings when copying existing occurrences.

## 5. API and architectural boundaries

Changes to Rust storage field types are permitted within this pre-release refactor.

Preserve serialized formats, stable identities, CLI behavior and presentation.

Do not introduce compatibility wrappers solely to retain previous concrete Rust field types.

Keep Session::clone and projection invalidation semantics intact.

Maintain independent snapshot semantics despite shared immutable allocations.

Ensure the representation remains usable by both Codex and gev adapters and future Turn and Execution wall modes.

## 6. Out of scope

- Vec<Arc<Activity>> and activity-level copy-on-write.
- Reconciliation mutation guards associated with C3.
- Occurrence descriptor interning or compact IDs.
- SessionBuilder/SessionData redesign.
- Background projection preparation.
- Incremental projection.
- Document/Block redesign.
- Context retention correction.
- Turn and Execution wall implementation.
- Unrelated cleanup.

## 7. Correctness verification

Compare against the accepted Q5.1b baseline.

Verify:

- Byte-identical raw-record and extracted-content serialization.
- Unchanged content IDs and occurrence descriptor values.
- Unchanged occurrence ordering and multiplicity.
- Byte-identical transcript and complete evidence exports.
- Byte-identical forensic Round documents.
- Unchanged semantic fingerprints.
- Incremental versus complete-recording equivalence.
- Playback-prefix equivalence.
- Cold and warm projection equivalence.
- Existing gev and Codex adapter behavior.

Add focused snapshot-isolation tests.

Retain a published snapshot while continuing ingestion into the original Session. Exercise ordinary appends, duplicate content, late evidence, reconciliation, compaction and finalization.

Verify that the retained snapshot's content, raw evidence, occurrences and projection results remain unchanged.

Where appropriate, directly verify allocation sharing rather than inferring it solely from timing improvements.

Cover empty strings, optional fields, Unicode, duplicate identifiers and missing references.

Run the complete serial Windows regression suite.

## 8. Performance and memory verification

Reuse the frozen 45-, 171- and 535-round recordings.

Measure baseline and implementation using comparable release probes:

- Session clone latency.
- Clone allocation bytes and allocation count.
- Session disposal latency.
- Live snapshot installation.
- Incremental ingestion latency.
- Semantic projection construction.
- End-to-end live update latency.
- Retained process memory and peak private commit where practical.
- Occurrence descriptor inline size.
- Evidence and transcript export performance.

Distinguish allocation volume from process memory.

Distinguish sharing between snapshots from deduplication within one session.

Measure whether shared strings are reused when retained occurrences are copied or whether new allocations are introduced unnecessarily.

The audit's C1 and C2 measurements are historical independent experimental references. Their improvements must not be added together to predict the combined result.

Report medians, ranges and sample counts.

Do not require Q5.2a to achieve the C5 combined target; activity-level sharing belongs to Q5.2b.

## 9. Environment

Use the existing Windows checkout and Cargo target.

- Cargo compilation with --jobs 1.
- One compilation at a time.
- Serial regression tests.
- Release builds for performance measurements.
- No additional build worktrees or target directories.
- Stop on allocation or system commit pressure.

Keep private recordings and benchmark artifacts outside Git.

## 10. Completion

Record implementation and verification through Flowork.

Report:

- Exact baseline and implementation revisions.
- Changed files and storage representations.
- Public Rust API changes.
- Snapshot isolation and allocation-sharing verification.
- Before/after performance and memory measurements.
- Remaining deep-copy costs.
- Any limitations relevant to Q5.2b.

Preserve both architecture audit reports.

Commit locally. Do not push or merge.

Await independent evaluation.

## Requirements checklist

- [x] Record Q5.1b-E1 acceptance and complete its verified checklist; add direct assertion for explicit-empty provenance index presence in a test-only closeout commit separate from Q5.2a production changes; verify ancestry and record exact Q5.2a starting revision.
- [x] Inspect Q5-D2 audit and preserved experimental source/probe before implementation.
- [x] Capture accepted Q5.1b baseline release measurements/artifacts/hashes before production edits.
- [x] Implement C1 shared immutable content/raw-record payloads preserving insertion/duplicate/replacement/lookup/serialization semantics and snapshot isolation.
- [x] Implement C2 shared occurrence strings via SharedStr preserving equality/ordering/hashing/serialization/formatting, optional-empty distinctions, Unicode, duplicate IDs and no extra copy allocations.
- [x] Add focused snapshot-isolation and allocation-sharing tests covering appends, duplicate content, late evidence, reconciliation, compaction, finalization, empty strings, optional fields, Unicode, duplicate identifiers and missing references.
- [x] Verify byte-identical content/raw serialization, content IDs/occurrence descriptors/ordering/multiplicity, transcript/evidence/Round documents, semantic fingerprints, incremental/complete, playback prefix, cold/warm and Codex/gev adapters.
- [x] Run complete serial Windows regression suite.
- [x] Measure before/after clone latency/allocs, disposal, installation, ingestion, projection, end-to-end live, process memory/private commit where practical, occurrence inline size, evidence/transcript exports, snapshot sharing vs within-session dedup, retained occurrence string reuse.
- [x] Preserve both audit reports, keep private artifacts outside Git, commit locally, archive task record, report fully, no push/merge.
