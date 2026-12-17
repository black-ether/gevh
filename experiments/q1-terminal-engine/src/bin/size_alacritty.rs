use q1_terminal_engine::alacritty_engine::AlacrittyEngine;
use q1_terminal_engine::mem::{format_mib, process_memory};

fn line(n: usize) -> Vec<u8> {
    let mut s = format!("G{n:05} ");
    while s.len() < 79 {
        s.push('x');
    }
    s.push_str("\r\n");
    s.into_bytes()
}

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_default();
    match mode.as_str() {
        "--mem" => {
            let mut engine = AlacrittyEngine::with_history(24, 80, 2000);
            for n in 1..=20 {
                engine.feed(&line(n));
            }
            let history = engine.history_size();
            let m = process_memory();
            println!(
                "engine=alacritty_terminal working_set={} ({}) private={} ({}) history={history}",
                m.working_set,
                format_mib(m.working_set),
                m.private_bytes,
                format_mib(m.private_bytes)
            );
        }
        "--growth" => {
            let mut engine = AlacrittyEngine::with_history(24, 80, 2000);
            let mut fed = 0usize;
            println!("engine=alacritty_terminal lines history working_set private");
            for target in [0usize, 250, 500, 1000, 2000, 3000, 4000] {
                while fed < target {
                    fed += 1;
                    engine.feed(&line(fed));
                }
                let m = process_memory();
                println!(
                    "engine=alacritty_terminal lines={fed} history={} working_set={} private={}",
                    engine.history_size(),
                    m.working_set,
                    m.private_bytes
                );
            }
        }
        _ => {
            let mut engine = AlacrittyEngine::with_history(24, 80, 2000);
            engine.feed(b"hello alacritty\r\n");
            let snap = engine.snapshot();
            println!("alacritty probe rows={}", snap.rows.len());
        }
    }
}
