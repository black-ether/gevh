# Layout presets

Click 🗔 at the top right to choose Single, Columns, Rows, or Workspace.
Use the mouse or Up/Down and Enter; Escape dismisses the dropdown.

Choose Save current as… to name the current pane layout and tabs. Enter saves;
Escape cancels. Saving an existing custom name replaces that preset.
The active layout and custom presets are saved automatically in the user
layout.conf alongside appearance settings, and restored at startup.
Existing layout.conf files remain supported. Custom entries use this format:

```text
[preset My layout]
focus 0
pane 0

0|wall||
```

Shell processes are not serialized; presets use the same panel-tab persistence
as the active layout. The exit confirmation accepts Enter or Y; N/Escape cancels.

The live simulation waits at launch with an empty Session. Send a nonempty
message from Request to start its simulated response. Blank submissions leave
it idle. Restarting the live session returns it to this waiting state.
