//! The `remote` row's service through the facade's public API: a host that
//! embeds the Agent reaches the connection the row made, and is told why it
//! cannot while the row is off.

use hanafubuki_agent::test_support::{service_with_host, shutdown_service, test_host};
use hanafubuki_agent::AgentError;
use hanafubuki_agent::{SettingsActionRequest, SettingsCollection};
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn a_host_reaches_the_remote_row_through_the_facade() {
    let (service, paths, _config) =
        service_with_host("remote-service-running", test_host, |_, _| {});
    service.start_plugins().await;
    let remote = service
        .remote_agent()
        .await
        .expect("the running row provides its service");
    assert!(remote.connected().is_none(), "nothing has connected yet");
    drop(remote);
    shutdown_service(service).await;
    let _ = paths;
}

/// The `remoteServers` collection is the one way a host adds named
/// endpoints: what it writes is what the running row's service offers to
/// `/remote <name>`, so an embedding host and the TUI edit the same table.
#[tokio::test(flavor = "multi_thread")]
async fn a_named_server_written_through_the_catalog_reaches_the_running_row() {
    let (service, paths, _config) = service_with_host("remote-service-named", test_host, |_, _| {});
    service.start_plugins().await;
    let catalog = service.settings_catalog().await.unwrap();
    let collection: &SettingsCollection = catalog
        .collections
        .iter()
        .find(|collection| collection.id == "remoteServers")
        .expect("the catalog offers the remoteServers collection");
    assert!(collection
        .actions
        .iter()
        .any(|action| action.id == "add" && action.names_record.is_some()));
    let request: SettingsActionRequest = serde_json::from_value(json!({
        "collection": "remoteServers",
        "record": "office",
        "action": "add",
        "values": {
            "mode": "tunnel",
            "url": "ws://127.0.0.1:8765/",
            "tunnelHost": "office.lan",
        },
    }))
    .unwrap();
    service.run_settings_action(request).await.unwrap();
    let remote = wait_for_server(&service, "office").await;
    assert_eq!(remote.server_names(), ["office"]);
    let office = remote.named_server("office").expect("the named endpoint");
    assert_eq!(office.mode, hanafubuki_agent::RemoteMode::Tunnel);
    assert_eq!(office.tunnel_host, "office.lan");
    drop(remote);
    let request: SettingsActionRequest = serde_json::from_value(json!({
        "collection": "remoteServers",
        "record": "office",
        "action": "delete",
    }))
    .unwrap();
    service.run_settings_action(request).await.unwrap();
    let remote = wait_for_gone(&service).await;
    assert!(remote.server_names().is_empty());
    drop(remote);
    shutdown_service(service).await;
    let _ = paths;
}

/// The running `remote` row provides a service whose named servers include
/// `name`; the reconfigure after the write is asynchronous.
async fn wait_for_server(
    service: &hanafubuki_agent::AgentApplicationService,
    name: &str,
) -> std::sync::Arc<hanafubuki_agent::RemoteAgentService> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        if let Ok(remote) = service.remote_agent().await {
            if remote.server_names().iter().any(|server| server == name) {
                return remote;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the `remote` row never offered `{name}`"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

async fn wait_for_gone(
    service: &hanafubuki_agent::AgentApplicationService,
) -> std::sync::Arc<hanafubuki_agent::RemoteAgentService> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        if let Ok(remote) = service.remote_agent().await {
            if remote.server_names().is_empty() {
                return remote;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the `remote` row never dropped the deleted server"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_disabled_row_says_why_it_has_no_service() {
    let (service, paths, _config) =
        service_with_host("remote-service-disabled", test_host, |_, config| {
            config.set_plugin_disabled("remote", true).unwrap();
        });
    service.start_plugins().await;
    let error = match service.remote_agent().await {
        Ok(_) => panic!("a row that is off provides no service"),
        Err(error) => error,
    };
    let AgentError::FeatureUnavailable { feature, reason } = error else {
        panic!("a row that is off is unavailable, not {error:?}");
    };
    assert_eq!(feature, "remote");
    assert!(!reason.is_empty(), "the reason says why");
    shutdown_service(service).await;
    let _ = paths;
}
