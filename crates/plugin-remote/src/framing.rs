//! Newline-delimited framing for the SDK's JSON-RPC: one message per `\n`.
//!
//! A WebSocket message is not a frame. The peer may send several frames in
//! one message or one frame across several, and a frame may end mid-run of
//! a multi-byte character, so the decoder holds bytes rather than text.

/// Reassembles `\n`-delimited frames from arbitrary chunks.
#[derive(Debug, Default)]
pub(crate) struct FrameDecoder {
    pending: Vec<u8>,
}

impl FrameDecoder {
    /// The complete frames in `chunk`, in order. A trailing partial frame is
    /// kept for the next chunk; a frame that is empty after trimming
    /// `\r`/space is dropped, since a peer may pad with blank lines.
    pub(crate) fn push(&mut self, chunk: &[u8]) -> Vec<Vec<u8>> {
        self.pending.extend_from_slice(chunk);
        let mut frames = Vec::new();
        while let Some(end) = self.pending.iter().position(|byte| *byte == b'\n') {
            let mut frame: Vec<u8> = self.pending.drain(..=end).collect();
            frame.pop();
            if frame.last() == Some(&b'\r') {
                frame.pop();
            }
            if frame.iter().any(|byte| !byte.is_ascii_whitespace()) {
                frames.push(frame);
            }
        }
        frames
    }
}

/// One frame's bytes as text, decoded as a whole so a character split across
/// chunks is joined before it is validated.
pub(crate) fn frame_text(frame: Vec<u8>) -> Result<String, String> {
    String::from_utf8(frame).map_err(|error| format!("a frame was not UTF-8: {error}"))
}

#[cfg(test)]
mod tests;
