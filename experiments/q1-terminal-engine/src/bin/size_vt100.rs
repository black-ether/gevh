use q1_terminal_engine::mem::{format_mib, process_memory};
use q1_terminal_engine::vt100_engine::Vt100Engine;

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
            let mut engine = Vt100Engine::production_like(24, 80);
            for n in 1..=20 {
                engine.feed(&line(n));
            }
            let history = engine.history_len();
            let m = process_memory();
            println!(
                "engine=vt100 working_set={} ({}) private={} ({}) history={history}",
                m.working_set,
                format_mib(m.working_set),
                m.private_bytes,
                format_mib(m.private_bytes)
            );
        }
        "--growth" => {
            let mut engine = Vt100Engine::production_like(24, 80);
            let mut fed = 0usize;
            println!("engine=vt100 lines history working_set private");
            for target in [0usize, 250, 500, 1000, 2000, 3000, 4000] {
                while fed < target {
                    fed += 1;
                    engine.feed(&line(fed));
                }
                let m = process_memory();
                println!(
                    "engine=vt100 lines={fed} history={} working_set={} private={}",
                    engine.history_len(),
                    m.working_set,
                    m.private_bytes
                );
            }
            let _ = engine.take_evictions();
        }
        _ => {
            let mut engine = Vt100Engine::production_like(24, 80);
            engine.feed(b"hello vt100\r\n");
            let snap = engine.snapshot();
            println!("vt100 probe rows={}", snap.rows.len());
        }
    }
}
