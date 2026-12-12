//! Headless bench: draws the wall into a TestBackend and reports per-frame render cost for
//! normal and stress data. Used for the "does 5,000 bricks stay smooth" note.
//!
//! `cargo run --release --bin bench -- [--dump N] [--all]`

use std::time::Instant;

use ratatui::backend::TestBackend;
use ratatui::Terminal;

#[path = "../answer.rs"]
mod answer;
#[path = "../app.rs"]
#[allow(dead_code)]
mod app;
#[path = "../appearance.rs"]
mod appearance;
#[path = "../bsp.rs"]
#[allow(dead_code)]
mod bsp;
#[path = "../data.rs"]
#[allow(dead_code)]
mod data;
#[path = "../layout.rs"]
#[allow(dead_code)]
mod layout;
#[path = "../metrics.rs"]
#[allow(dead_code)]
mod metrics;
#[path = "../pty.rs"]
#[allow(dead_code)]
mod pty;
#[path = "../shell.rs"]
#[allow(dead_code)]
mod shell;
#[path = "../shortcuts.rs"]
mod shortcuts;
#[path = "../ui.rs"]
mod ui;

use app::{pane, App, Mode};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let val = |flag: &str| -> Option<String> {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    if args.iter().any(|a| a == "--widths") {
        report_widths();
        return;
    }
    if args.iter().any(|a| a == "--dump") {
        let opts = DumpOpts {
            w: val("--w").and_then(|v| v.parse().ok()).unwrap_or(120),
            h: val("--h").and_then(|v| v.parse().ok()).unwrap_or(34),
            glyphs: if args.iter().any(|a| a == "--emoji") {
                app::Glyphs::Emoji
            } else {
                app::Glyphs::Text
            },
            select: val("--select").and_then(|v| v.parse().ok()),
            detail: args.iter().any(|a| a == "--detail"),
            split: args
                .iter()
                .position(|a| a == "--split")
                .and_then(|i| args.get(i + 1))
                .cloned(),
            detail_scroll: val("--dscroll").and_then(|v| v.parse().ok()).unwrap_or(0),
            scroll: val("--scroll").and_then(|v| v.parse().ok()),
            stress: args.iter().any(|a| a == "--stress"),
            size: if args.iter().any(|a| a == "--large") {
                layout::Size::Large
            } else {
                layout::Size::Small
            },
            clock: val("--clock")
                .and_then(|v| v.parse().ok())
                .unwrap_or(12_000),
        };
        dump_frames(opts);
        return;
    }

    for mode in [Mode::Live, Mode::Stress] {
        let mut app = App::new();
        app.restart_session(mode);
        // Let the live session run to a busy middle point; stress is fully materialised.
        if mode == Mode::Live {
            app.clock_ms = 45_000;
            app.arrived = app
                .session
                .events
                .iter()
                .take_while(|e| e.start_ms <= 45_000)
                .count();
        }
        bench(&mut app, mode);
    }
}

fn bench(app: &mut App, mode: Mode) {
    for (w, h) in [(80u16, 24u16), (120, 40), (200, 60)] {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        // warm up: first draw pays the layout cost
        terminal.draw(|f| ui::draw(f, app)).unwrap();
        let mut times = Vec::new();
        for _ in 0..120 {
            // move the clock so spinners/layout cache do real work
            app.clock_ms = app.clock_ms.wrapping_add(16);
            let t = Instant::now();
            terminal.draw(|f| ui::draw(f, app)).unwrap();
            times.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let avg: f64 = times.iter().sum::<f64>() / times.len() as f64;
        let p50 = times[times.len() / 2];
        let p95 = times[(times.len() as f64 * 0.95) as usize];
        let max = *times.last().unwrap();
        println!(
            "{:?} {:>3}x{:<3} bricks={:<5} rows={:<5} draw avg {:.2}ms  p50 {:.2}ms  p95 {:.2}ms  max {:.2}ms",
            mode,
            w,
            h,
            app.arrived,
            app.flow.rows,
            avg,
            p50,
            p95,
            max
        );
    }
}

struct DumpOpts {
    size: layout::Size,
    w: u16,
    h: u16,
    glyphs: app::Glyphs,
    select: Option<usize>,
    detail: bool,
    /// `--split h` / `--split v`: build a two-pane layout in the dump, for screenshots.
    split: Option<String>,
    detail_scroll: u16,
    scroll: Option<u16>,
    stress: bool,
    clock: u64,
}

fn dump_frames(opts: DumpOpts) {
    let mut app = App::new();
    if opts.stress {
        app.restart_session(Mode::Stress);
    } else {
        // Live mode: fast-forward to a busy moment instead of waiting in real time.
        app.clock_ms = opts.clock;
        app.arrived = app
            .session
            .events
            .iter()
            .take_while(|e| e.start_ms <= opts.clock)
            .count();
    }
    app.glyphs = opts.glyphs;
    app.size = opts.size;
    app.flow.width = 0;
    app.sel = opts.select;
    // `--detail` selects an event and shows its detail tab; the tab itself always exists.
    // Pane 0 is the wall; `--detail` splits a second pane for the detail view.
    app.set_kind(pane::Kind::Wall);
    if opts.detail && app.sel.is_none() {
        app.sel = Some(0);
    }
    if let Some(dir) = &opts.split {
        let dir = if dir.starts_with('v') {
            bsp::Dir::Vertical
        } else {
            bsp::Dir::Horizontal
        };
        let target = app.layout.focus();
        app.layout.split(target, dir, 0.55);
    }
    app.detail_scroll = opts.detail_scroll;
    if let Some(s) = opts.scroll {
        app.follow = false;
        app.scroll = s;
    }
    let mut terminal = Terminal::new(TestBackend::new(opts.w, opts.h)).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();
    let buf = terminal.backend().buffer().clone();
    if std::env::var_os("DUMP_COLORS").is_some() {
        // One line per cell: symbol, fg, bg. Fed to tools/dump_image.py so the picture can be
        // checked against a real terminal render rather than guessed at from characters.
        for y in 0..buf.area.height {
            let mut row = Vec::new();
            let mut prev_bg = "reset".to_string();
            let mut prev_wide = false;
            for x in 0..buf.area.width {
                let c = &buf[(x, y)];
                // `Backend::draw` blanks the continuation cell of a wide glyph (symbol and style
                // reset), so the backend buffer shows a hole the screen never actually shows.
                // Put the neighbour's fill back so the dump matches what a terminal paints.
                let blank_continuation =
                    prev_wide && c.symbol() == " " && fmt_color(c.bg) == "reset";
                let bg = if blank_continuation {
                    prev_bg.clone()
                } else {
                    fmt_color(c.bg)
                };
                row.push(format!(
                    "{}\t{}\t{}\t{:?}",
                    c.symbol().replace('\t', " "),
                    fmt_color(c.fg),
                    bg,
                    c.modifier
                ));
                prev_wide = unicode_width::UnicodeWidthStr::width(c.symbol()) > 1;
                prev_bg = bg;
            }
            println!("{}", row.join("\u{1}"));
        }
        return;
    }
    for y in 0..buf.area.height {
        let mut line = String::new();
        for x in 0..buf.area.width {
            line.push_str(buf[(x, y)].symbol());
        }
        println!("{}", line.trim_end());
    }
}

fn fmt_color(c: ratatui::style::Color) -> String {
    use ratatui::style::Color;
    match c {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        Color::Reset => "reset".into(),
        other => format!("{other:?}"),
    }
}

/// Prints the width this build assigns to every glyph the prototype uses.
/// Disagreement with what the terminal actually draws is exactly what the emoji toggle hunts for.
fn report_widths() {
    use unicode_width::UnicodeWidthStr;
    let text = [
        "spinner ⠋⠙⠹",
        "✓",
        "✗",
        "⊘",
        "▶",
        "←",
        "→",
        "↔",
        ">_",
        "$",
        "~",
        "*",
        "+",
        "r",
        "w",
    ];
    let emoji = [
        "🕐", "🕓", "✅", "❌", "🚫", "⏳", "⚙", "💻", "📄", "✏", "🌐", "🧠", "🧩", "📥", "📤",
        "🔁",
    ];
    println!("unicode-width 0.2.3");
    for g in text.iter().chain(emoji.iter()) {
        println!("  {:?} width={}", g, UnicodeWidthStr::width(*g));
    }
}
