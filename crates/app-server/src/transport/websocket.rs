//! WebSocket: one connection carries one newline-delimited frame stream, so
//! a message is not assumed to be a frame — the decoder finds the frames in
//! whatever pieces the messages come in.
//!
//! Everything here is about the carrier: the token that must be right before
//! a connection is served, how many connections may stand at once, and a
//! ping that tells a dead peer from a quiet one. What a frame means is the
//! protocol's business, not this module's.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use hanafubuki_agent_app_server_protocol::frame::{Frame, LineDecoder};
use parking_lot::Mutex;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

use super::Carrier;

/// The most bytes one frame may hold. A frame larger than this is a peer
/// this repository cannot serve, and refusing it bounds what one connection
/// can make the server allocate.
pub const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;

/// How long a connection may be silent before it is pinged, and how long the
/// ping waits for its pong.
const PING_INTERVAL: Duration = Duration::from_secs(30);
const PONG_TIMEOUT: Duration = Duration::from_secs(10);

/// What a listening server needs to know about its callers.
#[derive(Clone, Debug)]
pub struct WebSocketOptions {
    pub address: SocketAddr,
    /// The token a client must present as `?token=`; `None` serves anyone
    /// who can reach the port, which the caller must ask for explicitly.
    pub token: Option<String>,
    /// How many connections may stand at once.
    pub max_connections: usize,
}

impl WebSocketOptions {
    /// The options `--token-env` and `--allow-anonymous` describe.
    pub fn new(address: SocketAddr, token: Option<String>) -> Self {
        Self {
            address,
            token,
            max_connections: 16,
        }
    }
}

/// A running listener: it accepts connections until the future it returns
/// with is dropped.
pub struct Listening {
    pub address: SocketAddr,
    accepting: tokio::task::JoinHandle<()>,
}

impl Listening {
    /// Stops accepting; connections already served end when their client
    /// closes them.
    pub fn stop(self) {
        self.accepting.abort();
    }
}

/// Binds the port and accepts connections, each served by `serve` with a
/// carrier of its own.
pub async fn listen<F, Fut>(options: WebSocketOptions, serve: F) -> Result<Listening, String>
where
    F: Fn(Carrier) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = Result<(), String>> + Send + 'static,
{
    let listener = TcpListener::bind(options.address)
        .await
        .map_err(|error| format!("the app-server could not bind {}: {error}", options.address))?;
    let address = listener
        .local_addr()
        .map_err(|error| format!("the bound address could not be read: {error}"))?;
    let standing = Arc::new(Mutex::new(0usize));
    let options = Arc::new(options);
    let serve = Arc::new(serve);
    let accepting = tokio::spawn(async move {
        loop {
            let Ok((stream, peer)) = listener.accept().await else {
                return;
            };
            let options = options.clone();
            let serve = serve.clone();
            let standing = standing.clone();
            tokio::spawn(async move {
                if *standing.lock() >= options.max_connections {
                    // Refused before the handshake: the client learns the
                    // server is full rather than being half served.
                    log::warn!(
                        "the app-server refused {peer}: {} connections are already served",
                        options.max_connections
                    );
                    return;
                }
                *standing.lock() += 1;
                let outcome = converse(stream, &options, serve).await;
                *standing.lock() -= 1;
                if let Err(error) = outcome {
                    log::warn!("an app-server connection ended: {error}");
                }
            });
        }
    });
    Ok(Listening { address, accepting })
}

async fn converse<F, Fut>(
    stream: tokio::net::TcpStream,
    options: &WebSocketOptions,
    serve: Arc<F>,
) -> Result<(), String>
where
    F: Fn(Carrier) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = Result<(), String>> + Send + 'static,
{
    let socket = tokio_tungstenite::accept_hdr_async(stream, TokenCheck(options.token.clone()))
        .await
        .map_err(|error| format!("the handshake failed: {error}"))?;
    let (mut sink, mut source) = socket.split();
    let (inbound_tx, inbound) = tokio::sync::mpsc::unbounded_channel();
    let (outbound, mut outbound_rx) = tokio::sync::mpsc::unbounded_channel::<Frame>();
    let running: std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send>> =
        Box::pin(async move {
            let mut decoder = LineDecoder::new();
            let mut ping = tokio::time::interval(PING_INTERVAL);
            loop {
                tokio::select! {
                    _ = ping.tick() => {
                        if sink.send(Message::Ping(Vec::new().into())).await.is_err() {
                            return Ok(());
                        }
                        // A peer that does not answer the ping within the
                        // timeout is gone rather than idle.
                        match tokio::time::timeout(PONG_TIMEOUT, sink.flush()).await {
                            Ok(Ok(())) => {}
                            _ => return Err("the peer stopped answering".to_string()),
                        }
                    }
                    Some(frame) = outbound_rx.recv() => {
                        let line = frame.to_line()?;
                        if line.len() > MAX_FRAME_BYTES {
                            return Err("a frame was larger than the server sends".to_string());
                        }
                        if sink.send(Message::Text(line.into())).await.is_err() {
                            return Ok(());
                        }
                    }
                    message = source.next() => {
                        let Some(message) = message else {
                            return Ok(());
                        };
                        let message = message.map_err(|error| format!("the connection failed: {error}"))?;
                        let chunk = match message {
                            Message::Text(text) => text.as_str().as_bytes().to_vec(),
                            Message::Binary(bytes) => bytes.to_vec(),
                            Message::Close(_) => return Ok(()),
                            Message::Ping(payload) => {
                                let _ = sink.send(Message::Pong(payload)).await;
                                continue;
                            }
                            Message::Pong(_) | Message::Frame(_) => continue,
                        };
                        let (frames, skipped) = decoder.push(&chunk);
                        for reason in skipped {
                            log::debug!("an app-server frame was skipped: {reason}");
                        }
                        for frame in frames {
                            if inbound_tx.send(frame).is_err() {
                                return Ok(());
                            }
                        }
                        if decoder.has_partial() && decoder.pending_len() > MAX_FRAME_BYTES {
                            return Err("a frame was larger than the server takes".to_string());
                        }
                    }
                }
            }
        });
    let carrier = Carrier {
        inbound,
        outbound,
        running,
    };
    serve(carrier).await
}

/// The handshake's check: the connection's request must name this server's
/// token, when it has one.
struct TokenCheck(Option<String>);

impl tokio_tungstenite::tungstenite::handshake::server::Callback for TokenCheck {
    // The error type is a whole HTTP response by tungstenite's own design.
    #[allow(
        clippy::result_large_err,
        reason = "the handshake callback's error type is tungstenite's ErrorResponse"
    )]
    fn on_request(
        self,
        request: &tokio_tungstenite::tungstenite::handshake::server::Request,
        response: tokio_tungstenite::tungstenite::handshake::server::Response,
    ) -> Result<
        tokio_tungstenite::tungstenite::handshake::server::Response,
        tokio_tungstenite::tungstenite::handshake::server::ErrorResponse,
    > {
        if presented_token(request).as_deref() == self.0.as_deref() {
            return Ok(response);
        }
        Err(unauthorized())
    }
}

fn presented_token(
    request: &tokio_tungstenite::tungstenite::handshake::server::Request,
) -> Option<String> {
    request.uri().query().and_then(|query| {
        query.split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            (key == "token").then(|| percent_decode(value))
        })
    })
}

/// The refusal a handshake with the wrong token gets.
fn unauthorized() -> tokio_tungstenite::tungstenite::handshake::server::ErrorResponse {
    let mut refusal = tokio_tungstenite::tungstenite::handshake::server::ErrorResponse::new(Some(
        "the token is not this server's".to_string(),
    ));
    *refusal.status_mut() = tokio_tungstenite::tungstenite::http::StatusCode::UNAUTHORIZED;
    refusal
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = String::with_capacity(value.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok();
            if let Some(byte) = hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                out.push(char::from(byte));
                index += 3;
                continue;
            }
        }
        if bytes[index] == b'+' {
            out.push(' ');
        } else {
            out.push(char::from(bytes[index]));
        }
        index += 1;
    }
    out
}

#[cfg(test)]
mod tests;
