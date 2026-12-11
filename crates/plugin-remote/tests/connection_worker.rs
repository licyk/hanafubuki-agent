use hanafubuki_agent_contracts::{PluginFaults, ToolRegistry};
use hanafubuki_agent_plugin_remote::{
    remote_plugin_rejecting, RemoteAgentService, REMOTE_AGENT_SERVICE,
};
use kardia_core::Context;
use serde_json::json;

#[tokio::test]
async fn the_reconnect_worker_follows_the_configured_endpoint() {
    let root = Context::new();
    root.provide(PluginFaults::default()).unwrap();
    root.provide(ToolRegistry::default()).unwrap();
    let row = root
        .plugin_def(&remote_plugin_rejecting(), json!({}))
        .unwrap();
    row.settled().await.unwrap();

    let has_worker = || {
        row.effects()
            .iter()
            .any(|effect| effect.label == "remote-connection")
    };
    assert!(!has_worker());
    let service = root
        .get_as::<RemoteAgentService>(REMOTE_AGENT_SERVICE)
        .unwrap();
    assert_eq!(
        service.connect().await.unwrap_err(),
        "the remote url is not configured"
    );

    row.update(json!({"url": "ws://127.0.0.1:0", "reconnectDelaySeconds": 1}))
        .unwrap()
        .await
        .unwrap();
    assert!(has_worker());

    row.update(json!({"url": "  "})).unwrap().await.unwrap();
    assert!(!has_worker());
    root.fiber().dispose().await.unwrap();
}
