use super::*;
use hanafubuki_agent_app_server_protocol::extensions::{
    ActionArgument, ExtensionReport, InvokeExtension,
};

#[tokio::test(flavor = "multi_thread")]
async fn clients_follow_the_servers_native_actions_and_only_drive_their_own_session() {
    let server = serve_with_host(
        "remote-user-actions",
        vec![],
        |_| {},
        |paths| {
            let mut host = test_host(paths);
            host.plugins
                .push(hanafubuki_agent::test_support::summary_row(|context| {
                    Box::pin(async move {
                        Ok(ExtensionReport {
                            title: format!("session {}", context.session.unwrap().value()),
                            pages: vec![],
                        }
                        .into())
                    })
                }));
            host
        },
    )
    .await;
    let one = client(server.address);
    let two = client(server.address);
    assert!(one.connect().await.unwrap().server.extensions);
    two.connect().await.unwrap();
    let session = one.create_session(None, None).await.unwrap();
    let catalog = one.extension_catalog().await.unwrap();
    assert_eq!(two.extension_catalog().await.unwrap(), catalog);
    let action = &catalog.actions[0].id;
    let invoke = || InvokeExtension {
        revision: catalog.revision,
        owner: action.owner.clone(),
        local_id: action.local_id.clone(),
        session_id: Some(session),
        argument: ActionArgument::None,
        continuation: None,
    };
    assert_eq!(
        one.invoke_extension(invoke())
            .await
            .unwrap()
            .to_report_fallback()
            .title,
        format!("session {session}")
    );
    assert!(two
        .invoke_extension(invoke())
        .await
        .unwrap_err()
        .contains("does not follow"));
    one.disconnect();
    let mut changes = two.subscribe().unwrap();
    server
        .service
        .set_plugin_enabled("reports".into(), false)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !matches!(
            changes.recv().await.unwrap(),
            RemoteEvent::ExtensionsChanged
        ) {}
    })
    .await
    .unwrap();
    assert!(two.extension_catalog().await.unwrap().actions.is_empty());
    one.connect().await.unwrap();
    assert!(one.extension_catalog().await.unwrap().actions.is_empty());
    one.stop();
    two.stop();
    server.listening.stop();
    shutdown_service(server.service).await;
}
