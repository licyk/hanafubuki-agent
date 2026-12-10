//! The WebSocket carrier's own promises: a credential is required when one is
//! configured, a full server refuses rather than serves, and a frame split
//! across messages is still one frame.

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use hanafubuki_agent_app_server_protocol::error::PROTOCOL_VERSION;
use hanafubuki_agent_app_server_protocol::frame::Frame;
use tokio_tungstenite::tungstenite::Message;

use super::{listen, WebSocketOptions};
use crate::transport::Carrier;

/// Serves `initialize` over `carrier` and nothing else, so a test sees the
/// handshake's effect without an Agent behind it.
async fn serve_initialize(carrier: Carrier) -> Result<(), String> {
    let Carrier {
        mut inbound,
        outbound,
        running,
        ..
    } = carrier;
    let carrier_task = tokio::spawn(running);
    while let Some(frame) = inbound.recv().await {
        let Frame::Request {
            id, method, params, ..
        } = frame
        else {
            continue;
        };
        if method != "initialize" {
            continue;
        }
        let asked: serde_json::Value = params.unwrap_or_default();
        let answer = Frame::response(
            id,
            serde_json::json!({
                "serverInfo": { "name": "test", "version": "0" },
                "protocolVersion": PROTOCOL_VERSION,
                "cwd": asked["cwd"],
            }),
        );
        let _ = outbound.send(answer);
        // The answer leaves through the carrier's own task, so this one waits
        // for it to be written rather than dropping the sender first.
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    carrier_task.abort();
    Ok(())
}

/// What one connection to `url` gets when it sends `initialize`, presenting
/// `credential` as its `Authorization` header (`None` presents none).
///
/// The request is built here rather than handed to `connect_async` as text,
/// so the header is certain to be the one sent.
async fn initialize(url: &str, credential: Option<&str>) -> Result<serde_json::Value, String> {
    let rest = url.split("//").nth(1).unwrap_or(url);
    let (authority, target) = match rest.find('?') {
        Some(index) => (&rest[..index], &rest[index + 1..]),
        None => match rest.find('/') {
            Some(index) => (&rest[..index], &rest[index..]),
            None => (rest, ""),
        },
    };
    let path_and_query = if target.is_empty() {
        "/".to_string()
    } else if target.starts_with('/') {
        target.to_string()
    } else {
        format!("/?{target}")
    };
    let uri: tokio_tungstenite::tungstenite::http::Uri =
        format!("ws://{authority}{path_and_query}")
            .parse()
            .map_err(|error| format!("the url was not understood: {error}"))?;
    let mut builder = tokio_tungstenite::tungstenite::handshake::client::Request::builder()
        .method("GET")
        .uri(uri)
        .header("Host", authority)
        .header("Connection", "Upgrade")
        .header("Upgrade", "websocket")
        .header("Sec-WebSocket-Version", "13")
        .header(
            "Sec-WebSocket-Key",
            tokio_tungstenite::tungstenite::handshake::client::generate_key(),
        );
    if let Some(credential) = credential {
        builder = builder.header("Authorization", credential);
    }
    let request = builder.body(()).map_err(|error| error.to_string())?;
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .map_err(|error| format!("the connection was refused: {error}"))?;
    let request = Frame::request(
        hanafubuki_agent_app_server_protocol::RequestId::Number(1),
        "initialize",
        Some(serde_json::json!({ "cwd": "/work", "protocolVersion": PROTOCOL_VERSION })),
    );
    let line = request.to_line()?;
    socket
        .send(Message::Text(line.into()))
        .await
        .map_err(|error| error.to_string())?;
    // The server pings on its own schedule, so the first message is not
    // necessarily the answer: control frames are answered and skipped.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let text = loop {
        let message = tokio::time::timeout_at(deadline, socket.next())
            .await
            .map_err(|_| "the server did not answer".to_string())?
            .ok_or_else(|| "the server closed".to_string())?
            .map_err(|error| error.to_string())?;
        match message {
            Message::Text(text) => break text,
            Message::Ping(payload) => {
                socket
                    .send(Message::Pong(payload))
                    .await
                    .map_err(|error| error.to_string())?;
            }
            Message::Close(_) => return Err("the server closed".to_string()),
            _ => {}
        }
    };
    let frame: serde_json::Value =
        serde_json::from_str(text.as_str()).map_err(|error| error.to_string())?;
    Ok(frame["result"].clone())
}

fn options(token: Option<&str>, max_connections: usize) -> WebSocketOptions {
    WebSocketOptions {
        address: "127.0.0.1:0".parse().expect("an address"),
        auth: policy(token),
        max_connections,
    }
}

/// The policy a token describes: a capability token the caller presents, or
/// none at all.
fn policy(token: Option<&str>) -> hanafubuki_agent_websocket_auth::WebsocketAuthPolicy {
    match token {
        Some(token) => {
            hanafubuki_agent_websocket_auth::WebsocketAuthPolicy::capability_token(token)
        }
        None => hanafubuki_agent_websocket_auth::WebsocketAuthPolicy::none(),
    }
}

/// The server a test talks to, and the port it listens on.
async fn serving(token: Option<&str>, max_connections: usize) -> super::Listening {
    listen(options(token, max_connections), |carrier| async move {
        serve_initialize(carrier).await
    })
    .await
    .expect("the port is bound")
}

#[tokio::test]
async fn a_credential_is_required_when_one_is_configured() {
    for credential in [None, Some("Bearer nope"), Some("s3cret")] {
        let listening = serving(Some("s3cret"), 16).await;
        let url = format!("ws://{}", listening.address);
        let refused = initialize(&url, credential)
            .await
            .expect_err("the credential is not the server's");
        assert!(refused.contains("refused"), "{credential:?}: {refused}");
        listening.stop();
    }

    let listening = serving(Some("s3cret"), 16).await;
    let answered = initialize(
        &format!("ws://{}", listening.address),
        Some("Bearer s3cret"),
    )
    .await
    .expect("the right credential is served");
    assert_eq!(answered["cwd"], "/work");
    assert_eq!(answered["protocolVersion"], PROTOCOL_VERSION);
    listening.stop();
}

/// A token in the query is not a credential: only the header is read, so a
/// URL that carries one proves nothing.
#[tokio::test]
async fn a_token_in_the_query_does_not_authorize_a_connection() {
    let listening = serving(Some("s3cret"), 16).await;
    let url = format!("ws://{}?token=s3cret", listening.address);
    let refused = initialize(&url, None)
        .await
        .expect_err("a query parameter is not a credential");
    assert!(refused.contains("refused"), "{refused}");
    listening.stop();
}

#[tokio::test]
async fn an_anonymous_server_serves_without_a_credential() {
    let listening = serving(None, 16).await;
    let answered = initialize(&format!("ws://{}", listening.address), None)
        .await
        .expect("an anonymous server serves anyone");
    assert_eq!(answered["cwd"], "/work");
    listening.stop();
}

#[tokio::test]
async fn a_full_server_refuses_a_further_connection() {
    // One standing connection, kept open by holding the socket.
    let listening = serving(None, 1).await;
    let url = format!("ws://{}", listening.address);
    let (first, _) = tokio_tungstenite::connect_async(url.as_str())
        .await
        .expect("the first connection is served");
    let first = Arc::new(parking_lot::Mutex::new(first));
    // Let the accept task count it before the second attempt.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let second = initialize(&url, None).await;
    assert!(second.is_err(), "the second connection is refused");
    drop(first);
    listening.stop();
}
