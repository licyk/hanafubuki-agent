//! Bounded per-extension log ring buffer + live broadcast stream for `stdout`
//! and `stderr` captured from v2 HTTP/WS extension processes.

use std::collections::VecDeque;

use parking_lot::Mutex;
use tokio::sync::broadcast;

/// Maximum retained bytes per extension process (256 KiB).
const MAX_LOG_BYTES: usize = 256 * 1024;
const LIVE_LINE_CAPACITY: usize = 256;

pub(crate) struct LogBuffer {
    bytes: Mutex<VecDeque<u8>>,
    live: broadcast::Sender<String>,
}

impl Default for LogBuffer {
    fn default() -> Self {
        let (live, _) = broadcast::channel(LIVE_LINE_CAPACITY);
        Self {
            bytes: Mutex::new(VecDeque::new()),
            live,
        }
    }
}

impl LogBuffer {
    pub(crate) fn push_line(&self, stream: &str, line: &str) {
        let formatted = format!("[{stream}] {line}\n");
        {
            let mut guard = self.bytes.lock();
            for byte in formatted.as_bytes() {
                if guard.len() >= MAX_LOG_BYTES {
                    guard.pop_front();
                }
                guard.push_back(*byte);
            }
        }
        let _ = self.live.send(formatted);
    }

    pub(crate) fn snapshot(&self) -> String {
        let guard = self.bytes.lock();
        let (front, back) = guard.as_slices();
        let mut combined = Vec::with_capacity(front.len() + back.len());
        combined.extend_from_slice(front);
        combined.extend_from_slice(back);
        String::from_utf8_lossy(&combined).into_owned()
    }

    /// Last `max_bytes` of captured output for compact status summaries.
    pub(crate) fn tail(&self, max_bytes: usize) -> String {
        let all = self.snapshot();
        if all.len() <= max_bytes {
            return all;
        }
        let mut start = all.len().saturating_sub(max_bytes);
        while start < all.len() && !all.is_char_boundary(start) {
            start += 1;
        }
        all[start..].to_string()
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<String> {
        self.live.subscribe()
    }
}
