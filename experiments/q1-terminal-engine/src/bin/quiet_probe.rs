//! ConPTY child that prints numbered lines and then stays quiet; used to test
//! PTY resize without a shell repainting the screen.

use std::io::{self, Write};
use std::thread;
use std::time::Duration;

fn main() {
    let mut out = io::stdout();
    for n in 1..=60 {
        let _ = writeln!(out, "PROBE-{n:03}");
    }
    let _ = out.flush();
    thread::sleep(Duration::from_millis(5000));
}
