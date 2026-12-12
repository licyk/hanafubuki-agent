//! Opt-in startup measurements for the standalone binaries. Each process has
//! its own monotonic clock. The terminal and the server can append to the
//! same file, including when stdout carries protocol frames.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::OnceLock;
use std::time::Instant;

static CLOCK: OnceLock<(Instant, File)> = OnceLock::new();

/// Only a caller that prepared the file explicitly can enable measurements.
pub fn begin() {
    let start = Instant::now();
    if let Some(file) = std::env::var_os("HANAFUBUKI_AGENT_STARTUP_TIMINGS")
        .and_then(|path| OpenOptions::new().append(true).open(path).ok())
    {
        let _ = CLOCK.set((start, file));
        mark("begin");
    }
}

/// Keep arguments, paths, plugin names and conversation data out of this stream.
pub fn mark(stage: &'static str) {
    if let Some((start, file)) = CLOCK.get() {
        let mut file = file;
        let line = format!(
            "{} {} {stage}\n",
            std::process::id(),
            start.elapsed().as_micros()
        );
        let _ = file.write_all(line.as_bytes());
    }
}
