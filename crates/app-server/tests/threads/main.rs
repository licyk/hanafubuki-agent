use std::{path::PathBuf, time::Duration};

use futures_util::{SinkExt, StreamExt};
use hanafubuki_agent::test_support::{
    configure_test_provider, reopen_service, shutdown_service, test_host, test_paths,
};
use hanafubuki_agent::{
    AgentApplicationService, AgentConfig, AgentSessionMode, SettingsActionOutcome,
    SettingsActionRequest,
};
use hanafubuki_agent_app_server::ThreadServer;
use hanafubuki_agent_app_server_client::{RemoteConfig, RemoteMode, ThreadClient};
use hanafubuki_agent_app_server_protocol::{
    error::PROTOCOL_VERSION,
    method,
    threads::{
        ThreadCall, ThreadListQuery, ThreadReadQuery, ThreadReply, ThreadRequest,
        THREAD_PROTOCOL_VERSION,
    },
};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

mod outbound;
mod socket;
mod websocket;

async fn action(
    agent: &AgentApplicationService,
    collection: &str,
    name: &str,
    record: Option<&str>,
    revision: u64,
    values: Value,
) -> SettingsActionOutcome {
    let request:SettingsActionRequest=serde_json::from_value(json!({
        "collection":collection,"record":record,"action":name,"expectedRevision":revision,"values":values
    })).unwrap();
    agent.run_settings_action(request).await.unwrap()
}

struct Receiver {
    root: PathBuf,
    temp: tempfile::TempDir,
    service: AgentApplicationService,
    node: String,
    credential: String,
    listener: ThreadServer,
}

impl Receiver {
    async fn start(name: &str, occupied: Option<PathBuf>) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let mut paths = test_paths(name);
        paths.managed_instances_dir = temp.path().to_path_buf();
        let config = AgentConfig::new(&paths.config_dir);
        configure_test_provider(&config, "http://127.0.0.1:1", None);
        let service = reopen_service(config, test_host(&paths), &paths);
        service.start_plugins().await;
        let path = occupied.unwrap_or_else(|| temp.path().join("threads").join("peer.sock"));
        let node = action(
            &service,
            "threadNodes",
            "add",
            None,
            0,
            json!({
                "name":"studio","enabled":true,"socketEnabled":true,"socketPath":path,
                "websocketEnabled":true,"websocketAddress":"127.0.0.1:0"
            }),
        )
        .await
        .record
        .unwrap();
        action(
            &service,
            "threadPeers",
            "add",
            None,
            1,
            json!({
                "name":"guest","nodeId":"b".repeat(32),"localNode":node,"enabled":true,
                "allowIncoming":true,"incoming.list":true,"incoming.wait":true,
                "incoming.send":true,"sharedThreads":["1"]
            }),
        )
        .await;
        let credential = action(
            &service,
            "threadPeers",
            "issue",
            Some("guest"),
            2,
            json!({}),
        )
        .await
        .issued_credential
        .unwrap();
        for expected in 1..=2 {
            let session = service
                .create_session(AgentSessionMode::Plan, None)
                .await
                .unwrap();
            assert_eq!(session.id.value(), expected);
        }
        let listener = ThreadServer::start(service.clone(), Some("studio"))
            .await
            .unwrap()
            .unwrap();
        Self {
            service,
            root: paths.app_data_dir,
            temp,
            node,
            credential,
            listener,
        }
    }

    fn client(&self) -> ThreadClient {
        ThreadClient::new(
            RemoteConfig {
                mode: RemoteMode::Socket,
                url: self.service.thread_listeners().socket.unwrap().unwrap(),
                token: Some(self.credential.clone()),
                ..Default::default()
            },
            self.node.clone(),
        )
        .unwrap()
    }

    async fn close(self) {
        tokio::time::timeout(Duration::from_secs(10), self.listener.shutdown())
            .await
            .unwrap();
        shutdown_service(self.service).await;
        let _ = std::fs::remove_dir_all(self.root);
    }
}

fn list() -> ThreadCall {
    ThreadCall {
        source_thread_id: 1,
        request: ThreadRequest::List(ThreadListQuery {
            page_size: 10,
            ..Default::default()
        }),
    }
}
