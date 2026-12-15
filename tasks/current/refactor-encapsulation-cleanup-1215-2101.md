# Encapsulation and test-only terminal cleanup

- Agent: Coder S
- Started: 2026-12-15T21:01:14+08:00
- Status: deferred — not started

Recorded during the L4.1 evaluation close-out. Sources: `tasks/archive/evl-l4-1g-closeout-1215-2101.md` and the archived L4.1g reports in `tasks/archive/l4-1g-evaluation/`.

## Deferred observations

- **Test-only shared-terminal model in production `Workspace`** (Hana A4). The explicit shared-shell set and its branches in tabs/persist/panes/terminals carry a second lifecycle rule created only by tests; clean up or fence it into test support.
- **Conventional rather than encapsulated boundaries** (Hana A5/A6). `pub(crate)` maps are mutated directly, modules use `use super::*`, and `Workspace` still names `DetailId`/`Mode`. Smaller derived-state items include the view slot cache, stored `discovery.enabled`, `pending_shells` split across the boundary, discovery state on `PtyTab`, and discontinuous waiting-launch identity. Broaden encapsulation deliberately rather than as part of L4.2.
- **Unreachable defensive branch in layout restore** (Ether NB-8). `persist.rs` silently skips a pane when `tab_ids.get(parsed_pane.active)` is `None` while still returning `Some(())`. Current parsing bounds-checks the active index, so the branch is unreachable; simplify or make the failure explicit with future slot kinds.

## Requirements (not started)

- [ ] Move or remove the test-only shared-shell lifecycle rule from production paths.
- [ ] Decide and apply broader module encapsulation where it reduces coupling without churning behavior.
- [ ] Simplify or make explicit the defensive restore branch.
