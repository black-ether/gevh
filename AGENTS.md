# Repository Guidelines

## Project Structure & Module Organization

gevh is a standalone Rust terminal UI prototype featuring the Session. `src/main.rs` starts the demo. Keep synthetic events in `src/data.rs`, input and redraw scheduling in `src/app.rs`, and rendering in `src/ui.rs`. Tile geometry lives in `src/layout.rs`, pane splitting and resizing in `src/bsp.rs`, simulated terminal tabs in `src/term.rs`, and real PTY tabs in `src/pty.rs`. The headless benchmark lives in `src/bin/bench.rs`. See `docs/` for frame captures and measurement output, and `tools/` for Python helpers.

## Build, Test, and Development Commands

Use Rust 1.88 or newer and run these commands from the crate directory.

- `cargo build --release` builds the optimized demo and benchmark.
- `cargo run --release` launches the interactive demo. Add `-- --stress` to load 5,000 events.
- `cargo test` runs the Rust unit tests.
- `cargo run --release --bin bench` measures headless render times. Add `-- --widths` to inspect glyph widths.

## Coding Style & Naming Conventions

Use four-space indentation, `snake_case` for functions and modules, and `UpperCamelCase` for types. Format Rust changes with `cargo fmt` and check them with `cargo fmt -- --check`. Keep geometry independent of rendering and use rectangles recorded during drawing for mouse hit-testing. Ask before changing the dependency pins copied from `gev-editor`.

## Testing Guidelines

Place regression tests in inline `#[cfg(test)]` modules. Name each `#[test]` for the behavior it checks, such as `splitting_makes_the_new_pane_the_second_child`. Run `cargo test --bin gevh bsp::` to focus on pane geometry. For input or rendering changes, check resizing, tab focus, and mouse hit-testing in a real terminal. On Unix, `python tools/drive_pty.py target/release/gevh` exercises terminal interactions and requires `pyte`.

## Commit & Pull Request Guidelines

Use short, imperative commit subjects. In pull requests, describe the behavior change, list the checks you ran, and link the issue when available. Include a terminal capture for visible changes and before-and-after benchmark results for performance changes.
