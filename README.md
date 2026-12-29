# gevh

**A terminal workspace for humans and AI agents.**

gevh brings terminals, AI sessions and notes into a single interactive workspace. Run multiple agents, observe their activity, explore their execution history and interact with running terminals — without switching between applications.

Designed to work with agent harnesses rather than replace them.

## Features

### Terminal workspace

- Split panes, tabs and persistent layouts.
- Detach and reattach running terminals.
- Terminal recording and scrollback.
- Built-in Notepad for composing and transferring prompts.

### Session observability

- Concurrent live session monitoring and recorded session inspection.
- Four perspectives: Turn, Round, Execution and Context.
- Inspect model requests, reasoning, tool calls, results, token usage and timing.
- Search, compare, replay and export recorded sessions.

Structured session inspection currently supports [gev](https://github.com/black-ether/gev) and Codex.

### Agent access

External agents can discover, inspect and control running terminals through the CLI.

```sh
gevh terminal list
gevh terminal capture bash
gevh terminal run bash "git status"
```

No harness-specific plugin is required. See
[Terminal access from the CLI](docs/TERMINAL-ACCESS.md) for selectors, the
same-user trust boundary and exit codes.

Use `gevh attach [--instance <prefix>]` to view a running headless workspace.
It accepts one viewer and never starts a server. The latest resize sets the
workspace size. Press **Ctrl+]** to detach and leave the workspace running.
Headless settings start from defaults, and changes last only for the session.
Use `gevh attach <selector>` to view one terminal.

## Getting started

Build from source with Rust:

```sh
git clone https://github.com/black-ether/gevh.git
cd gevh
cargo build --release --locked
```

Run:

```sh
cargo run --release --bin gevh
```

Designed for Windows, Linux and macOS. Cross-platform verification is in progress.

## Direction

A shared workspace where humans and AI agents can access the same resources.

Terminals, sessions, execution records and notes become independently addressable resources rather than isolated streams of text.

Humans navigate them visually. Agents access them programmatically.

## License

Licensed under the [Apache License, Version 2.0](LICENSE-APACHE).
