//! A stand-in peer: a WebSocket server that speaks the SDK's JSON-RPC well
//! enough for this plugin's calls, scripted per test.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

/// The frames the peer received, in order, and a hook to answer each.
#[derive(Clone, Default)]
pub struct Script {
    received: Arc<Mutex<Vec<Value>>>,
}

impl Script {
    pub fn received(&self) -> Vec<Value> {
        self.received.lock().clone()
    }

    /// The params of the first request whose method is `method`.
    pub fn params_of(&self, method: &str) -> Option<Value> {
        self.received()
            .into_iter()
            .find(|frame| frame.get("method").and_then(Value::as_str) == Some(method))
            .and_then(|frame| frame.get("params").cloned())
    }
}

/// Starts the peer on a loopback port and returns where it listens.
///
/// The peer answers `initialize`, `session/prompt`, `session/resume`,
/// `session/wait`, the working-directory pairs and `shutdown`, pushes one
/// `session.event` after a prompt, and asks for one approval before it
/// answers the prompt.
pub async fn start_peer() -> (SocketAddr, Script) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let address = listener.local_addr().expect("the bound address");
    let script = Script::default();
    let recorded = script.clone();
    tokio::spawn(async move {
        let Ok((stream, _)) = listener.accept().await else {
            return;
        };
        let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await else {
            return;
        };
        while let Some(message) = socket.next().await {
            let Ok(Message::Text(text)) = message else {
                continue;
            };
            for line in text.split('\n').filter(|line| !line.trim().is_empty()) {
                let Ok(frame) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                recorded.received.lock().push(frame.clone());
                reply(&mut socket, &frame).await;
            }
        }
    });
    (address, script)
}

async fn reply<S>(socket: &mut S, frame: &Value)
where
    S: SinkExt<Message> + Unpin,
    <S as futures_util::Sink<Message>>::Error: std::fmt::Debug,
{
    let method = frame
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let id = frame.get("id").cloned();
    match method {
        "initialize" => {
            send(
                socket,
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "serverInfo": { "name": "dsh", "version": "0.2.3" } },
                }),
            )
            .await
        }
        "session/prompt" => {
            let session_id = frame
                .pointer("/params/sessionId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            // An approval the client must decide before the prompt is taken.
            send(
                socket,
                json!({
                    "jsonrpc": "2.0",
                    "id": 9001,
                    "method": "approval/request",
                    "params": {
                        "sessionId": session_id,
                        "toolName": "shell",
                        "callId": "call-1",
                        "reason": "run a command",
                    },
                }),
            )
            .await;
            send(
                socket,
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "messageId": "msg-1" },
                }),
            )
            .await;
            send(
                socket,
                json!({
                    "jsonrpc": "2.0",
                    "method": "session.event",
                    "params": { "sessionId": session_id, "event": { "kind": "turn/started" } },
                }),
            )
            .await;
        }
        "session/resume" | "session/wait" | "session/working-directory/set" | "shutdown" => {
            send(socket, json!({ "jsonrpc": "2.0", "id": id, "result": {} })).await
        }
        "session/working-directory/get" => {
            send(
                socket,
                json!({ "jsonrpc": "2.0", "id": id, "result": { "cwd": "/work" } }),
            )
            .await
        }
        other => {
            send(
                socket,
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32601, "message": format!("unknown method {other}") },
                }),
            )
            .await
        }
    }
}

async fn send<S>(socket: &mut S, frame: Value)
where
    S: SinkExt<Message> + Unpin,
    <S as futures_util::Sink<Message>>::Error: std::fmt::Debug,
{
    let mut line = frame.to_string();
    line.push('\n');
    let _ = socket.send(Message::Text(line.into())).await;
    tokio::time::sleep(Duration::from_millis(5)).await;
}
