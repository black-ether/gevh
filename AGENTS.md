# Working in this repo (Flowork)

## Always

- Never overwrite or commit changes you didn't make.
- Confirm before destructive, hard-to-undo or externally visible actions (deleting, rewriting history, pushing, merging, posting).
- No unrequested features or refactors. Report unrelated bugs without fixing them.
- Fix root causes, not symptoms; ask if that widens the scope.
- A bug fix gets a regression test that fails without the fix.
- Report failures, skipped or unverified work, and decisions made without guidance.

## Documentation

Only update the task record by default. Do not modify other documentation unless explicitly requested by the user. If an existing document needs updating, ask first.


## 1. Size the request

- **Small:** Clear, contained, easy to undo. Implement, test, commit and stop. No task file required.
- **Substantial change:** Several requirements, design decisions or real risk. Follow steps 2–5.
- **Substantial investigation:** Debugging, audit, review or experiment. Save the original prompt and final report in `tasks/current/YYYY-MM-DD-<slug>.md`. Archive when finished. Do not commit unless asked.

## 2. Record

Create or continue `tasks/current/<type>-<name>-<MMDD-HHmm>.md`.

Use a short task type (`feat`, `fix`, `debug`, `refactor`, `perf`, `test`, `docs`, `audit`, `evl`, `exp`) and a descriptive name of 2–4 words.

Record:

- Agent name.
- Started and Completed timestamps from the system clock, including UTC offset. Record Completed just before the closing commit or final report.
- Original prompt and scope-changing follow-ups verbatim, redacting secrets. Never edit earlier prompts.
- Requirements checklist.

Use a concise requirements checklist. Plan or log major implementation steps only when needed for coordination, checkpointing or incremental commits. Do not repeat information already recorded elsewhere in the task file.

## 3. Commit

Commit without asking. After each major functional edit passes local tests, commit it with the task file using the wording of its plan step or log entry. Update the wording if the implementation differs.

If local verification cannot cover the risk, use CI on a work branch when pushing is authorized. Do not wait or poll. Report the commit and run link as CI pending. Do not merge until it passes.

## 4. Verify and close

Tick requirements only when implemented and verified. Record shared implementation and verification evidence once, preferably in the final report. Add requirement-specific evidence only when necessary.

Leave unverified requirements unticked and explain why.

Archive finished task records before the closing commit or final report. Keep unfinished records in tasks/current/.

## 5. Report

Put a concise report at the top of the task file and reuse it as the final reply. Do not repeat the checklist.

- Outcome: done, partly done or not done.
- What changed:
- How:
- Verification:
- Left over: failures, unverified work and decisions.

Include binary size before and after only for a new dependency or large feature. Measure release builds using the same command and platform, with the baseline taken before editing.

Omit inapplicable fields.