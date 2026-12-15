# L4.2 — Multi-session monitoring policy

- Agent: Coder S
- Started: 2026-12-15T21:01:14+08:00
- Status: deferred — L4.2 not started

Recorded during the L4.1 evaluation close-out. Sources: `tasks/archive/evl-l4-1g-closeout-1215-2101.md` and the archived L4.1g reports in `tasks/archive/l4-1g-evaluation/`.

## Deferred observations

- **Monitored-session fallback and demo resurrection** (Hana A2; Ether NB-3). `Workspace::remove_session` promotes the highest-id remaining record regardless of source/lifecycle, or allocates a fresh Demo hard-coded to `Mode::Live` when none remain, ignoring `App.mode`. Views and pins of the removed id stay unresolved; the fallback only chooses the next monitored record.
- **Discovery gating, failed-registration handling and seen-marking** (Hana §3 item 3; Ether NB-5). `Discovery.enabled` is a cached derivation written in three places; `App::poll_managed` only reaches polling while the monitored record has a live reader; discovery scans only the monitored waiting shell and marks candidates seen before registration, so a `Busy`/failed registration is permanently skipped; one root error aborts all roots and errors route to the monitored/global state.
- **Related L4.2 prerequisites from the evaluation reports**: the monitored/current pointer still drives new tabs, playback transport, wakeup, launch and polling (Hana A1; Ether §6); `poll_managed` must scan and poll unconditionally; waiting-launch identity mutates the current record and retires every waiting placeholder; legacy `pane::Kind` still drives tab operations (Hana A3); the single-reader guard in `Workspace::register_live` remains.

## Requirements (not started)

- [ ] Define and implement monitored-session fallback and demo resurrection policy.
- [ ] Restructure discovery gating, per-root errors, failed-registration handling and seen-marking.
- [ ] Decouple polling, wakeup and waiting-launch association from the single monitored session.
- [ ] Define registration outcomes and multi-session lifecycle/removal policy.
- [ ] Update the L4.2 assessment in the source comments once these gates change.
