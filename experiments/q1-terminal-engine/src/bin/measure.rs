//! Bounded, like-for-like measurements for the Q1 engine comparison.

use std::fmt::Write as _;
use std::hint::black_box;
use std::time::Instant;

use alacritty_terminal::index::{Column, Line, Point};
use q1_terminal_engine::alacritty_engine::AlacrittyEngine;
use q1_terminal_engine::demo::Vt100SelectionDemo;
use q1_terminal_engine::vt100_engine::Vt100Engine;

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--throughput") => throughput(),
        Some("--selection") => selection(),
        _ => {
            println!("usage: measure --throughput | --selection");
        }
    }
}

fn throughput_stream() -> Vec<u8> {
    let mut out = String::new();
    for n in 0..40_000u32 {
        let _ = write!(
            out,
            "\x1b[38;5;{}m{:05} \x1b[1m界🙂\x1b[0m {}\r\n",
            n % 256,
            n,
            "abcdefghijklmnopqrstuvwxyz0123456789"
        );
    }
    out.into_bytes()
}

fn throughput() {
    let stream = throughput_stream();
    let rounds = 3usize;
    println!(
        "throughput stream_bytes={} rounds={} chunk=4096 dims=24x80 history=2000",
        stream.len(),
        rounds
    );
    let mut vt_times = Vec::new();
    let mut al_times = Vec::new();
    for round in 0..rounds {
        let start = Instant::now();
        let mut engine = Vt100Engine::production_like(24, 80);
        for chunk in stream.chunks(4096) {
            engine.feed(chunk);
        }
        let elapsed = start.elapsed();
        black_box(engine.history_len());
        vt_times.push(elapsed);

        let start = Instant::now();
        let mut engine = AlacrittyEngine::with_history(24, 80, 2000);
        for chunk in stream.chunks(4096) {
            engine.feed(chunk);
        }
        let elapsed = start.elapsed();
        black_box(engine.history_size());
        al_times.push(elapsed);
        println!(
            "round={round} vt100_ms={:.2} alacritty_ms={:.2}",
            vt_times[round].as_secs_f64() * 1000.0,
            al_times[round].as_secs_f64() * 1000.0
        );
    }
    let mb = stream.len() as f64 / (1024.0 * 1024.0);
    let vt_best = vt_times.iter().min().unwrap();
    let al_best = al_times.iter().min().unwrap();
    println!(
        "vt100_best_MiB_per_s={:.2} alacritty_best_MiB_per_s={:.2}",
        mb / vt_best.as_secs_f64(),
        mb / al_best.as_secs_f64()
    );
}

fn selection() {
    let lines = 2000usize;
    let mut text = Vec::new();
    for n in 1..=lines {
        let mut line = format!("L{n:05} ");
        while line.len() < 79 {
            line.push('x');
        }
        line.push_str("\r\n");
        text.extend_from_slice(line.as_bytes());
    }

    let mut vt = Vt100SelectionDemo::new(24, 80, 2000);
    vt.feed(&text);
    let vt_timeline_len = vt.engine.timeline().len();
    vt.select((0, 0), (vt_timeline_len - 1, 79));
    let vt_start = Instant::now();
    let mut vt_bytes = 0;
    for _ in 0..5 {
        vt_bytes = vt.selection_text().map(|s| s.len()).unwrap_or(0);
    }
    let vt_elapsed = vt_start.elapsed();
    let vt_last_row = vt
        .engine
        .timeline()
        .iter()
        .position(|r| r.trimmed_text().starts_with("L02000"))
        .unwrap();
    vt.select((vt_last_row, 0), (vt_last_row, 78));
    let vt_short_start = Instant::now();
    let mut vt_short_bytes = 0;
    for _ in 0..5 {
        vt_short_bytes = vt.selection_text().map(|s| s.len()).unwrap_or(0);
    }
    let vt_short_elapsed = vt_short_start.elapsed();

    let mut al = AlacrittyEngine::with_history(24, 80, 2000);
    al.feed(&text);
    let history = al.history_size() as i32;
    al.select_simple(
        Point::new(Line(-history), Column(0)),
        Point::new(Line(23), Column(79)),
    );
    let al_start = Instant::now();
    let mut al_bytes = 0;
    for _ in 0..5 {
        al_bytes = al.selection_to_string().map(|s| s.len()).unwrap_or(0);
    }
    let al_elapsed = al_start.elapsed();
    let short_line = al.find_absolute("L02000").unwrap().0;
    al.select_simple(
        Point::new(Line(short_line), Column(0)),
        Point::new(Line(short_line), Column(78)),
    );
    let al_short_start = Instant::now();
    let mut al_short_bytes = 0;
    for _ in 0..5 {
        al_short_bytes = al.selection_to_string().map(|s| s.len()).unwrap_or(0);
    }
    let al_short_elapsed = al_short_start.elapsed();

    println!(
        "selection_full rows={} vt100_ms_per={:.3} bytes={} alacritty_ms_per={:.3} bytes={}",
        vt_timeline_len,
        vt_elapsed.as_secs_f64() * 1000.0 / 5.0,
        vt_bytes,
        al_elapsed.as_secs_f64() * 1000.0 / 5.0,
        al_bytes
    );
    println!(
        "selection_single_row vt100_us_per={:.1} bytes={} alacritty_us_per={:.1} bytes={}",
        vt_short_elapsed.as_secs_f64() * 1_000_000.0 / 5.0,
        vt_short_bytes,
        al_short_elapsed.as_secs_f64() * 1_000_000.0 / 5.0,
        al_short_bytes
    );
}
