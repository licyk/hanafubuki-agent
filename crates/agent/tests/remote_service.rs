//! The `remote` row's service through the facade's public API: a host that
//! embeds the Agent reaches the connection the row made, and is told why it
//! cannot while the row is off.

use hanafubuki_agent::test_support::{service_with_host, shutdown_service, test_host};
use hanafubuki_agent::AgentError;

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
