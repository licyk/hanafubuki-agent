//! stdio: frames on stdin, frames on stdout, and nothing else on stdout.
//!
//! A client reads stdout as the protocol, so a diagnostic written there
//! would be a frame it cannot decode. Every note therefore goes to stderr,
//! as `exec --json` keeps its own stream clean.

use std::pin::Pin;

use hanafubuki_agent_app_server_protocol::frame::{Frame, LineDecoder};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::Carrier;
use hanafubuki_agent_app_server_protocol::method::METHOD_SERVER_SHUTDOWN;

/// A carrier over this process's standard streams.
pub fn carrier() -> Carrier {
    let (inbound_tx, inbound) = tokio::sync::mpsc::unbounded_channel();
    let (outbound, mut outbound_rx) = tokio::sync::mpsc::unbounded_channel::<Frame>();
    let running = Box::pin(async move {
        let mut stdin = tokio::io::stdin();
        let mut stdout = tokio::io::stdout();
        let mut decoder = LineDecoder::new();
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            tokio::select! {
                read = stdin.read(&mut buffer) => {
                    let read = read.map_err(|error| format!("stdin could not be read: {error}"))?;
                    if read == 0 {
                        // The client closed its end; whatever it left is
                        // half a frame and cannot be served.
                        if decoder.has_partial() {
                            eprintln!("app-server: the client stopped mid-frame");
                        }
                        return Ok(());
                    }
                    let (frames, skipped) = decoder.push(&buffer[..read]);
                    for reason in skipped {
                        eprintln!("app-server: {reason}");
                    }
                    for frame in frames {
                        if inbound_tx.send(frame).is_err() {
                            return Ok(());
                        }
                    }
                }
                Some(frame) = outbound_rx.recv() => {
                    let line = frame
                        .to_line()
                        .map_err(|error| format!("a frame could not be written: {error}"))?;
                    stdout
                        .write_all(line.as_bytes())
                        .await
                        .map_err(|error| format!("stdout could not be written: {error}"))?;
                    stdout
                        .flush()
                        .await
                        .map_err(|error| format!("stdout could not be flushed: {error}"))?;
                        if frame.method_name() == Some(METHOD_SERVER_SHUTDOWN) {
                            return Ok(());
                        }
                }
            }
        }
    });
    Carrier {
        management: true,
        inbound,
        outbound,
        running: running as Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send>>,
    }
}
