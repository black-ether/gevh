# Working in this repo (Flowork Agent workflow protocol )

## Always

- Never overwrite or commit changes you didn't make.
- Confirm before anything destructive, hard to undo, or visible to
  others (deleting, rewriting history, pushing, merging, posting).
- No unrequested features or refactors. Mention unrelated bugs; don't
  fix them.
- Fix root causes, not symptoms; ask if that widens the scope.
- Finish by reporting failures, anything skipped or unverified, and
  decisions made without guidance.
 - A bug fix gets a regression test that fails without the fix.
- Never leave a finished task file in `tasks/current/`; move it to
  `tasks/archive/` before the commit that closes the work.
 - In every task file, record  `Agent:` (your name), 
 `Started:` when work begins and
  `Completed:` just before the final commit, or when the report is done
  if there's no commit. Read both from the system clock, with UTC offset
  (e.g. `2026-12-13T14:05:00+08:00`); never guess.

### Documentation discipline

Documentation updates are not a mandatory completion step for every implementation.

- README.md is a concise product introduction and quick-start guide, not an implementation reference or exhaustive feature specification.
- User documentation describes observable behavior and how to use the product. Exclude internal types, algorithms, ownership details and exhaustive edge cases.
- Update only the most relevant document. Do not duplicate the same explanation across multiple documents.
- Prefer replacing outdated explanations with concise, current descriptions rather than appending additional clauses.
- Document non-obvious technical contracts and rationale in source comments.
- Keep implementation history, verification evidence and detailed change descriptions in task records.
- Do not perform unrelated documentation cleanup during implementation tasks.

MAP.md and PLAN.md remain subject to their existing maintainer-controlled rules.

## 1. Size the request

Understand it before changing anything.

- **Small** (clear, contained, easy to undo): do it, test it, commit, stop here. 
  no need to write task file.
- **Substantial change** (several requirements, design choices, or real
  risk): follow steps 2–4.
  - **Substantial investigation** (debug, audit, review, experiment):
  follow the user's request and work however suits it; steps 2–4 don't
  apply. Just save the original prompt, verbatim (redact secrets), and
  your final report in `tasks/current/YYYY-MM-DD-<slug>.md`. Don't commit unless
  asked.

MAP.md is a maintainer-controlled architecture and repository navigation map. It describes direction, major ownership boundaries, module responsibilities and relationships.

Agents may consult relevant sections but must not modify MAP.md unless explicitly requested.

If an implementation makes the map materially inaccurate, report the affected section and propose a concise correction in the final report.

Implementation contracts and non-obvious invariants belong in source comments. Product behavior belongs in user documentation. Implementation history and verification evidence belong in task records.

Changes to functions, fields, algorithms, lifecycle policies, UI behavior, shortcuts or tests do not by themselves warrant changes to MAP.md.

PLAN.md is the maintainer's roadmap, not an agent instruction document. Do not read or update it unless explicitly requested. 

## 2. Record

Create `tasks/current/<type>-<name>-<MMDD-HHmm>.md`, or continue the file that
already covers this request. `<type>` is usually `feat`, `fix` (changes code to solve a bug),
`debug` (finds the cause only), `refactor`, `perf`, `test`, `docs`,
`audit`, `evl` or `exp`. could contain multiple type depending on follow-up requests. 
Use another short word only if none of these fits
. `<name>` is 2–4 words saying what the task does. with:

- The user's original prompt, verbatim (redact secrets), plus any
  follow-up that changes scope, requirements, or what "done" means. Add
  those verbatim, update the checklist, and never edit earlier ones.
- A checklist of requirements.

Then either plan before implementing, or log each major step after it's
implemented and tested.

## 3. Commit

Commit without asking. After each major functional edit passes local
tests, commit it with the task file, using the exact wording of its plan
step or log entry. If the work departs from the plan, update the wording
first.

If local tests can't cover the risk (platform-specific code, build or
dependency changes), push a work branch (never main) to start CI. Don't
wait or poll: finish, and report the commit and run link as "CI
pending". Don't merge until it passes.

## 4. Close requirements

Tick a requirement only once it records where it was implemented and how
it was verified:

```markdown
- [x] Reject expired tokens
  - Where: `src/auth.rs`, `validate_token`
  - Evidence: `cargo test auth`, 12 passed
```

Leave unverified items unticked and say why; keep it in `tasks/current/`
only if it is partly done or not done. A finished task file must be
moved to `tasks/archive/` before the closing commit — never leave it in
`tasks/current/`.

## 5. Report

Put this at the top of the task file and reuse it as your final reply.
One plain-language line each; don't repeat the checklist.

- Outcome: done, partly done, or not done
- What changed:
- How:
- Left over: failures, unverified items, decisions made or needed
- Binary size: before → after. Only for a new dependency or large
  feature; measure the release build before your first edit, then
  again with the same command and platform.
