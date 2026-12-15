use super::*;

type Stream =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn send(stream: &mut Stream, method: &str, params: Value) {
    let request = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
    stream
        .send(Message::Text(format!("{request}\n").into()))
        .await
        .unwrap();
}

async fn receive(stream: &mut Stream) -> Option<Value> {
    while let Some(Ok(message)) = stream.next().await {
        if let Message::Text(line) = message {
            return Some(serde_json::from_str(&line).unwrap());
        }
    }
    None
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_bearer_never_grants_app_server_access_and_revocation_ends_a_wait() {
    let host = Receiver::start("thread-upgrade", None).await;
    let url = host.service.thread_listeners().websocket.unwrap().unwrap();
    assert!(tokio_tungstenite::connect_async(&url).await.is_err());
    let mut request = url.into_client_request().unwrap();
    request
        .headers_mut()
        .insert("Authorization", "Bearer other".parse().unwrap());
    assert!(tokio_tungstenite::connect_async(request.clone())
        .await
        .is_err());
    request.headers_mut().insert(
        "Authorization",
        format!("Bearer {}", host.credential).parse().unwrap(),
    );
    let (mut stream, _) = tokio_tungstenite::connect_async(request.clone())
        .await
        .unwrap();
    send(
        &mut stream,
        method::METHOD_INITIALIZE,
        json!({"protocolVersion":PROTOCOL_VERSION,"threads":THREAD_PROTOCOL_VERSION}),
    )
    .await;
    let hello = receive(&mut stream).await.unwrap();
    assert_eq!(hello["result"]["threads"]["nodeId"], host.node);
    for method in [
        "settings/catalog",
        "settings/secret",
        "settings/write",
        "settings/action",
        "session/resume",
        "session/prompt",
        "approval/answer",
        "question/answer",
        "session/shell",
        "shutdown",
        "server/shutdown",
        "thread/read",
        "thread/list",
    ] {
        send(
            &mut stream,
            method,
            json!({"sourceThreadId":1,"type":"read","threadId":1,"pageSize":10}),
        )
        .await;
        let denied = receive(&mut stream).await.unwrap();
        assert!(denied["error"].is_object(), "{method}");
        assert!(denied.get("result").is_none());
    }
    send(
        &mut stream,
        method::METHOD_THREAD_LIST,
        serde_json::to_value(list()).unwrap(),
    )
    .await;
    let page = receive(&mut stream).await.unwrap();
    let visible = page["result"]["value"]["threads"].as_array().unwrap();
    assert_eq!(visible.len(), 1);
    send(
        &mut stream,
        method::METHOD_THREAD_WAIT,
        json!({"type":"wait","sourceThreadId":1,
        "targets":[{"threadId":1,"afterCursor":visible[0]["cursor"]}],"timeoutMs":30000}),
    )
    .await;
    assert!(
        tokio::time::timeout(Duration::from_millis(120), receive(&mut stream))
            .await
            .is_err()
    );
    action(
        &host.service,
        "threadPeers",
        "revoke",
        Some("guest"),
        3,
        json!({}),
    )
    .await;
    assert!(
        tokio::time::timeout(Duration::from_secs(5), receive(&mut stream))
            .await
            .unwrap()
            .is_none()
    );
    assert!(tokio_tungstenite::connect_async(request).await.is_err());
    host.close().await;
}
