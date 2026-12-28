Agent: Pi
Start time: 2026-12-28T12:53:24+08:00
End time: 2026-12-28T12:54:36+08:00

- Outcome: Added `workflow_dispatch` inputs for selecting one platform and an optional test-name filter. Dispatch runs a single targeted job on only the selected platform, applies the filter when provided, and skips the release build; push/pull_request still run the unchanged full matrix with the release build.

## Requirements checklist

- [x] Add workflow_dispatch inputs for platform and optional test-name filter.
- [x] Run only the selected platform/test selection while leaving full-matrix behavior unchanged.
- [x] Skip release build for targeted runs.
- [x] Validate workflow; commit and push once; do not dispatch or watch.

## What changed

- `.github/workflows/ci.yml`:
  - Added `workflow_dispatch.inputs.platform` (`choice`: `Windows x64`, `Linux x64`, `macOS ARM64`, `macOS x64`, required) and `workflow_dispatch.inputs.test_filter` (optional string, default empty).
  - Scoped the existing `build-and-test` matrix job to non-dispatch events (`if: github.event_name != 'workflow_dispatch'`), leaving its matrix, test command, caching, and release-build step unchanged for push/pull_request.
  - Added `targeted-test` job for `workflow_dispatch`, selecting one runner from the platform choice, using the same Rust/cache setup, and running either filtered or unfiltered `cargo test --locked --all-targets` (filtered runs use `-- "$filter"` with shell-appropriate env expansion). No release-build step is present in this job.

## How

- Kept the full matrix job intact and added a dispatch-only single-runner job rather than skipping matrix entries dynamically, ensuring dispatch starts only one runner and no release build.
- Passed the optional filter through a step environment variable and quoted it in both POSIX shell and PowerShell steps so spaces/special characters are preserved as one cargo test filter argument.

## Verification

- Filtered command verified locally under both bash and PowerShell:
  - `TEST_FILTER="app::shell_identity_tests::every_terminal_tab_belongs_to_the_pane_that_opened_it"; cargo test --locked --all-targets -- "$TEST_FILTER"` passed and filtered every target.
  - PowerShell equivalent using `$env:TEST_FILTER` passed with the same filter.
- Inspected workflow diff for trigger scoping, matrix preservation, and release-step omission from targeted runs.
- `git diff --check`: clean. No YAML linter/actionlint was available locally; workflow was not dispatched or watched.

## Left over

- CI validation of the workflow will occur on the next owner-monitored workflow_dispatch run; no dispatch or polling was performed.

## Original prompt
