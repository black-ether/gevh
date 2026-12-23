# Q4-P7B-C6 — Linux compatibility and regression closure

## Report (filled at close)

- Outcome: pending
- What changed: pending
- How: pending
- Verification: pending
- Left over: pending

## Entry

- Agent: Ether (Muse subagent)
- Started: 2026-12-24T00:47:50+08:00 (assignment start; first attempt paused on an execution-risk notice)
- Authorisation: Jojo, 2026-12-24 00:49 CST, verbatim: "Go ahead — read, build and test the gevh clone at 69f12c3" — authorises reading, running git inside, and building/testing with Cargo the clone of black-ether/gevh despite the execution-risk notice that stopped the first attempt.
- Baseline revision (verified before implementation): 69f12c31f74ab54e2369391adb82c8cfb8451252 on branch q3-terminal-recording, clean tree.
- References: Q4-P7B-EVALUATION.md and Q4-P7B-C5B-E1.md are NOT present as files in this repository (searched repo tree at baseline); their content is known only through summaries in archived Q4-P7B correction records (notably fix-terminal-resources-1223-2142.md, which quotes C5b-E1 findings D1/D2). This is recorded plainly; no contents invented.
- C5b D1/D2 presence check: C5b-E1's D1/D2 were corrected by Q4-P7b-C5b-C1 in commit d3d4fb6 ("fix: contain terminal resources and record unknown input evidence"), which IS in the baseline history, with archived record tasks/archive/fix-terminal-resources-1223-2142.md stating D1/D2 corrected locally, awaiting independent evaluation. So the D1/D2 corrections are present in baseline 69f12c3, not absent; C6 does not absorb or redo them.

## Original prompt (verbatim, condensed heading only — full text in assignment)

Q4-P7B-C6 — Linux compatibility and regression closure. Resolve B5: Linux compatibility and regression failures (original evaluation: 44 Linux test failures + one hanging PTY paste test; C5b resolved the paste hang, shell-settle and related failures remain). Establish baseline, classify by demonstrated root cause, implement corrections, verify default + vt100 suites, fmt/clippy, no push/merge, leave awaiting Hana's independent evaluation.

## Requirements checklist

- [ ] Baseline default-backend suite on Linux, --jobs 1, bounded, full logs, cargo exit codes
- [ ] Failure inventory + isolation reproduction + environment record
- [ ] Root-cause classification with evidence
- [ ] Corrections for demonstrated defects only; no weakened assertions/sleeps/skips
- [ ] Focused regression tests per correction
- [ ] Full default-backend suite after
- [ ] Full vt100-backend suite after
- [ ] cargo fmt --check and clippy
- [ ] Windows verification commands provided; no Windows/macOS claims
- [ ] Record completed, archived, committed locally; no push/merge

## Environment (baseline)

- Linux htch-runtime 7.0.0-58-generic x86_64, rustc/cargo 1.100.0
- Shells present: bash, sh (dash), dash, zsh. Absent: fish, pwsh/powershell.
