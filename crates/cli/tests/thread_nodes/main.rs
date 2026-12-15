//! Two ordinary stdio controllers. Each keeps its own number 1 and its own
//! model while the running nodes communicate over a separate private socket.

mod controller;
#[path = "../support/mod.rs"]
mod support;

use std::path::Path;
use std::time::Duration;

use controller::Controller;
use hanafubuki_agent::test_support::{assistant_events, tool_events, FakeServer};
use hanafubuki_agent::{AgentConfig, ThreadNode};
use serde_json::{json, Value};
use support::Home;

fn home(model: &FakeServer, id: &str, socket: Option<&Path>) -> Home {
    let home = Home::new();
    std::fs::write(
        home.home.join("config.toml"),
        "disabledPlugins = [\"titles\"]\n[pluginOptions.threads]\npeerTools = true\n",
    )
    .unwrap();
    let home = home.with_provider(&model.base_url);
    AgentConfig::new(&home.home)
        .update_thread_directory(0, |directory| {
            directory.nodes.push(ThreadNode {
                name: "main".into(),
                node_id: id.to_owned(),
                enabled: true,
                socket_enabled: socket.is_some(),
                socket_path: socket
                    .map(|p| p.to_str().unwrap().to_owned())
                    .unwrap_or_default(),
                ..Default::default()
            });
            Ok(())
        })
        .unwrap();
    home
}

#[tokio::test(flavor = "multi_thread")]
async fn private_delivery_survives_a_receiver_restart_with_its_controller_and_number_local() {
    #[cfg(windows)]
    if hanafubuki_agent_local_socket::ensure_daemon_launcher().is_err() {
        return;
    }
    tokio::time::timeout(Duration::from_secs(90), deliver_and_reopen())
        .await
        .expect("two independent agents can finish their turns");
}

async fn deliver_and_reopen() {
    let root = tempfile::Builder::new().prefix("ht").tempdir().unwrap();
    let socket = root.path().join("t").join("peer.sock");
    let a = "a".repeat(32);
    let b = "b".repeat(32);
    let sender = FakeServer::start(vec![
        (
            tool_events(
                "send_message_to_thread",
                r#"{"threadId":1,"peer":"studio","prompt":"work in studio"}"#,
            ),
            Duration::ZERO,
        ),
        (assistant_events("Sent."), Duration::ZERO),
    ])
    .await;
    let receiver = FakeServer::start(
        ["Original answer.", "Finished remotely.", "Still here."]
            .map(|s| (assistant_events(s), Duration::ZERO))
            .into(),
    )
    .await;
    let caller = home(&sender, &a, None);
    let studio = home(&receiver, &b, Some(&socket));
    let mut to = Controller::start(&studio).await;
    let mut from = Controller::start(&caller).await;
    to.call(
        "settings/action",
        json!({
            "collection":"threadPeers","action":"add","expectedRevision":1,"values":{
                "name":"caller","localNode":b,"nodeId":a,"enabled":true,
                "allowIncoming":true,"incoming.send":true,"incoming.read":true,
                "incoming.wait":true,"sharedThreads":["1"]
            }
        }),
    )
    .await;
    let issued = to
        .call(
            "settings/action",
            json!({
                "collection":"threadPeers","action":"issue","expectedRevision":2,
                "record":"caller","values":{}
            }),
        )
        .await;
    let token = issued["issuedCredential"].as_str().unwrap();
    from.call(
        "settings/action",
        json!({
            "collection":"threadPeers","action":"add","expectedRevision":1,"values":{
                "name":"studio","localNode":a,"nodeId":b,"enabled":true,
                "allowOutgoing":true,"outgoing.send":true,"outgoing.read":true,"outgoing.wait":true,
                "socketPath":socket,"connection.mode":"socket","connection.token":token
            }
        }),
    )
    .await;
    from.create().await;
    to.create().await;
    to.prompt("Start.").await;
    to.completed(false).await;
    from.prompt("Delegate.").await;
    from.completed(true).await;
    let live = to.completed(false).await;
    let request: Value = serde_json::from_slice(&sender.requests()[1].body).unwrap();
    let output = request["input"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["type"] == "function_call_output")
        .unwrap();
    let sent: Value = serde_json::from_str(output["output"].as_str().unwrap()).unwrap();
    assert_eq!(sent["nodeId"], b);
    assert_eq!(sent["threadId"], 1);
    let op = sent["receipt"]["operationId"].as_str().unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0]["origin"]["nodeId"], a);
    assert_eq!(live[0]["origin"]["operationId"], op);
    assert_eq!(live[0]["text"], "work in studio");
    assert_eq!(
        String::from_utf8_lossy(&receiver.requests()[1].body)
            .matches("work in studio")
            .count(),
        1
    );

    // An abrupt exit leaves the old socket on disk. An authenticated
    // observer must still find the exact receipt after a fresh process starts.
    to.kill().await;
    let mut to = Controller::start(&studio).await;
    to.call("session/resume", json!({"sessionId":1})).await;
    let progress = from
        .call(
            "session/thread-progress",
            json!({
                "sourceThreadId":1,"target":{"nodeId":b,"threadId":1},"operationId":op
            }),
        )
        .await;
    assert_eq!(progress["receipt"]["delivery"], "consumed");
    assert_eq!(progress["answer"], "Finished remotely.");
    to.prompt("Continue in this controller.").await;
    assert!(to.completed(false).await.is_empty());
    assert_eq!(receiver.requests().len(), 3);
    assert_eq!(sender.requests().len(), 2);
    for request in sender.requests().iter().chain(receiver.requests().iter()) {
        assert!(!String::from_utf8_lossy(&request.body).contains(token));
    }
    from.stop().await;
    to.stop().await;
    assert!(!socket.exists());
}
