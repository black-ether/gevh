use q1_terminal_engine::mem::{format_mib, process_memory};

fn main() {
    if std::env::args().any(|a| a == "--mem") {
        let m = process_memory();
        println!(
            "engine=base working_set={} ({}) private={} ({})",
            m.working_set,
            format_mib(m.working_set),
            m.private_bytes,
            format_mib(m.private_bytes)
        );
    } else {
        println!("q1 terminal engine size baseline");
    }
}
