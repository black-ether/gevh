# Layout inspection bindings — future design

- Agent: Coder S
- Started: 2026-12-15T21:01:14+08:00
- Status: deferred — future layout/workspace design, not started

Recorded during the L4.1 evaluation close-out. Sources: `tasks/archive/evl-l4-1g-closeout-1215-2101.md` and the archived L4.1g reports in `tasks/archive/l4-1g-evaluation/`.

## Deferred observation

- **Preserving inspection bindings across layout replacement** (Hana §2 top observation). `restore_layout` binds every restored Session tab to the monitored session and `replace_layout` drops all views, Detail state and pins; the layout format has no session-binding field. Two views inspecting a historical session therefore rebind to the monitored session and pins disappear after preset application, while displaced terminals remain recoverable. No data loss or misattribution; current behaviour is documented as resetting views and pins while preserving workspace resources. Future design should either preserve bindings and pins for surviving slots or define the layout-format change deliberately.

## Requirements (not started)

- [ ] Decide whether layout presets preserve per-slot session bindings and Detail pins.
- [ ] If preserved, design the layout representation and restore path without breaking legacy `layout.conf`.
- [ ] Keep the documented terminal detachment and workspace-resource preservation unchanged.
