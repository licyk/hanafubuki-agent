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
use hanafubuki_agent_app_server_protocol::method::METHOD_SERVER_SHUTDOWN;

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
    /// What a caller's credential is checked against. An empty policy serves
    /// anyone who can reach the port, which the caller must ask for.
    pub auth: hanafubuki_agent_websocket_auth::WebsocketAuthPolicy,
    /// How many connections may stand at once.
    pub max_connections: usize,
}

impl WebSocketOptions {
    /// The options a listener with `auth` at `address` serves with.
    pub fn new(
        address: SocketAddr,
        auth: hanafubuki_agent_websocket_auth::WebsocketAuthPolicy,
    ) -> Self {
        Self {
            address,
            auth,
            max_connections: 16,
        }
    }
}

/// A running listener: it accepts connections until the future it returns
/// with is dropped.
pub struct Listening {
    pub address: SocketAddr,
    accepting: tokio::task::JoinHandle<()>,
    /// How many connections stand right now: a daemon that ends itself when
    /// idle asks this, so a remote listener's connections count too.
    standing: Arc<Mutex<usize>>,
}

impl Listening {
    /// Stops accepting; connections already served end when their client
    /// closes them.
    pub fn stop(self) {
        self.accepting.abort();
    }

    /// How many connections stand right now.
    pub fn standing(&self) -> usize {
        *self.standing.lock()
    }

    /// A live reader of the standing count: a daemon that ends itself when
    /// idle keeps this instead of a one-time number.
    pub fn standing_handle(&self) -> std::sync::Arc<dyn Fn() -> usize + Send + Sync> {
        let standing = self.standing.clone();
        std::sync::Arc::new(move || *standing.lock())
    }
}

/// Binds the port and accepts connections, each served by `serve` with a
/// carrier of its own.
pub async fn listen<F, Fut>(options: WebSocketOptions, serve: F) -> Result<Listening, String>
where
    F: Fn(Carrier) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = Result<(), String>> + Send + 'static,
{
    let serve = Arc::new(serve);
    listen_tcp(options.address, options.max_connections, move |stream| {
        let serve = serve.clone();
        let management = !options.auth.is_none();
        let check = TokenCheck(options.auth.clone());
        async move { serve(upgrade(stream, check, management).await?).await }
    })
    .await
}

pub(crate) async fn listen_tcp<F, Fut>(
    address: SocketAddr,
    max_connections: usize,
    serve: F,
) -> Result<Listening, String>
where
    F: Fn(tokio::net::TcpStream) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = Result<(), String>> + Send + 'static,
{
    let listener = TcpListener::bind(address)
        .await
        .map_err(|error| format!("the app-server could not bind {}: {error}", address))?;
    let address = listener
        .local_addr()
        .map_err(|error| format!("the bound address could not be read: {error}"))?;
    let standing = Arc::new(Mutex::new(0usize));
    let serving = standing.clone();
    let serve = Arc::new(serve);
    let accepting = tokio::spawn(async move {
        loop {
            let Ok((stream, peer)) = listener.accept().await else {
                return;
            };
            let serve = serve.clone();
            let standing = standing.clone();
            tokio::spawn(async move {
                if *standing.lock() >= max_connections {
                    // Refused before the handshake: the client learns the
                    // server is full rather than being half served.
                    log::warn!(
                        "the app-server refused {peer}: {} connections are already served",
                        max_connections
                    );
                    return;
                }
                *standing.lock() += 1;
                let outcome = serve(stream).await;
                *standing.lock() -= 1;
                if let Err(error) = outcome {
                    log::warn!("an app-server connection ended: {error}");
                }
            });
        }
    });
    Ok(Listening {
        address,
        accepting,
        standing: serving,
    })
}

pub(crate) async fn upgrade(
    stream: tokio::net::TcpStream,
    check: impl tokio_tungstenite::tungstenite::handshake::server::Callback + Unpin,
    management: bool,
) -> Result<Carrier, String> {
    // Deliver concurrent replies without waiting for an ACK of the
    // previous small frame. This also covers clients using a relay.
    if let Err(error) = stream.set_nodelay(true) {
        log::debug!("could not enable TCP_NODELAY on the app-server connection: {error}");
    }
    let socket = tokio_tungstenite::accept_hdr_async(stream, check)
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
                        if frame.method_name() == Some(METHOD_SERVER_SHUTDOWN) {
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
    Ok(Carrier {
        management,
        inbound,
        outbound,
        running,
    })
}

/// The handshake's check: the credential the request carries must be one this
/// server accepts. The credential is an `Authorization` header and nothing
/// else — a URL reaches logs, and a secret belongs nowhere near them.
struct TokenCheck(hanafubuki_agent_websocket_auth::WebsocketAuthPolicy);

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
        match hanafubuki_agent_websocket_auth::authorize_upgrade(request.headers(), &self.0) {
            Ok(()) => Ok(response),
            Err(error) => Err(refusal(error)),
        }
    }
}

/// The refusal a handshake with an unacceptable credential gets: the status
/// the policy named, and its message, which says no more than it must.
pub(crate) fn refusal(
    error: hanafubuki_agent_websocket_auth::WebsocketAuthError,
) -> tokio_tungstenite::tungstenite::handshake::server::ErrorResponse {
    let mut refusal = tokio_tungstenite::tungstenite::handshake::server::ErrorResponse::new(Some(
        error.message().to_string(),
    ));
    *refusal.status_mut() = error.status_code();
    refusal
}

#[cfg(test)]
mod tests;
