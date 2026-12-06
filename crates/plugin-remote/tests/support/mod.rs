//! A stand-in peer: a WebSocket server that speaks the SDK's JSON-RPC well
//! enough for this plugin's calls, scripted per test.
#![allow(dead_code, reason = "each suite uses part of the scripted peer")]

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message;

/// The frames the peer received, in order, and a hook to answer each.
#[derive(Clone, Default)]
pub struct Script {
    received: Arc<Mutex<Vec<Value>>>,
    outbox: Arc<Mutex<Option<broadcast::Sender<Value>>>>,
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

    /// The client's answer to the peer request whose id is `id`.
    pub fn answer_to(&self, id: u64) -> Option<Value> {
        self.received()
            .into_iter()
            .filter(|frame| frame.get("method").is_none())
            .find(|frame| frame.get("id").and_then(Value::as_u64) == Some(id))
            .map(|frame| frame["result"].clone())
    }

    /// Sends `frame` to every connection the peer serves.
    pub async fn push(&self, frame: Value) {
        let outbox = self.outbox.lock().clone();
        match outbox {
            Some(outbox) => {
                let _ = outbox.send(frame);
            }
            None => panic!("the peer is not listening"),
        }
    }

    /// Asks the client the questions of `request`, published under the id the
    /// peer request itself carries.
    pub async fn ask(&self, request_id: &str, session_id: &str, questions: Value) {
        self.push(json!({
            "jsonrpc": "2.0",
            "id": QUESTION_REQUEST_ID,
            "method": "user-question/ask",
            "params": { "requestId": request_id, "sessionId": session_id, "questions": questions },
        }))
        .await;
    }

    /// Withdraws the question the peer published under `request_id`.
    pub async fn withdraw(&self, request_id: &str, session_id: &str) {
        self.push(json!({
            "jsonrpc": "2.0",
            "method": "user-question.cancelled",
            "params": { "requestId": request_id, "sessionId": session_id },
        }))
        .await;
    }
}

/// The JSON-RPC id every scripted `user-question/ask` is published under, so a
/// test can tell its answer apart from the approval's.
pub const QUESTION_REQUEST_ID: u64 = 9002;

/// Starts the peer on a loopback port and returns where it listens.
///
/// The peer answers `initialize`, `session/prompt`, `session/query`,
/// `session/resume`, `session/wait`, the working-directory pairs and
/// `shutdown`, pushes one `session.event` after a prompt, and asks for one
/// approval before it answers the prompt.
pub async fn start_peer() -> (SocketAddr, Script) {
    start_peer_with(QueryReply::Prompt).await
}

/// How the peer answers `session/query`.
#[derive(Clone, Copy, Debug)]
pub enum QueryReply {
    /// An ordinary prompt, queued.
    Prompt,
    /// A native command that ran.
    Command,
    /// A reply whose `kind` this plugin does not know.
    UnknownKind,
    /// A prompt reply missing its `messageId`.
    PromptWithoutMessageId,
}

pub async fn start_peer_with(query: QueryReply) -> (SocketAddr, Script) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let address = listener.local_addr().expect("the bound address");
    serve(listener, address, query).await
}

async fn serve(
    listener: TcpListener,
    address: SocketAddr,
    query: QueryReply,
) -> (SocketAddr, Script) {
    let script = Script::default();
    // A broadcast, not a queue: the peer serves several connections at once,
    // as the transport does, and a probe connection that never speaks a
    // WebSocket must not take the one the client is about to make.
    let (outbox, _) = broadcast::channel::<Value>(64);
    *script.outbox.lock() = Some(outbox);
    let serving = script.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let script = serving.clone();
            tokio::spawn(async move { converse(stream, script, query).await });
        }
    });
    (address, script)
}

/// Serves one connection until it closes. One that never completes a
/// handshake, a probe for instance, ends at once.
async fn converse(stream: tokio::net::TcpStream, script: Script, query: QueryReply) {
    let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await else {
        return;
    };
    let Some(outbox) = script.outbox.lock().clone() else {
        return;
    };
    let mut pushed = outbox.subscribe();
    loop {
        tokio::select! {
            message = socket.next() => {
                let Some(message) = message else {
                    return;
                };
                let Ok(Message::Text(text)) = message else {
                    continue;
                };
                for line in text.split('\n').filter(|line| !line.trim().is_empty()) {
                    let Ok(frame) = serde_json::from_str::<Value>(line) else {
                        continue;
                    };
                    script.received.lock().push(frame.clone());
                    reply(&mut socket, &frame, query).await;
                }
            }
            frame = pushed.recv() => {
                let Ok(frame) = frame else {
                    return;
                };
                send(&mut socket, frame).await;
            }
        }
    }
}

async fn reply<S>(socket: &mut S, frame: &Value, query: QueryReply)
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
        "session/query" => {
            let result = match query {
                QueryReply::Prompt => json!({ "kind": "prompt", "messageId": "query-msg-1" }),
                QueryReply::Command => json!({
                    "kind": "command",
                    "execution": { "name": "compact", "state": "settled" },
                }),
                QueryReply::UnknownKind => json!({ "kind": "notice", "text": "who knows" }),
                QueryReply::PromptWithoutMessageId => json!({ "kind": "prompt" }),
            };
            send(
                socket,
                json!({ "jsonrpc": "2.0", "id": id, "result": result }),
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
