use std::{sync::Arc, time::Duration};

use hanafubuki_agent::test_support::{
    assistant_events, configure_test_provider, queue_wake_event, reopen_service_waking,
    set_wake_policy, shutdown_service, test_host, test_paths, FakeServer,
};
use hanafubuki_agent::{
    AgentConfig, AgentSessionMode, AgentSubagentWake, AgentWakePolicy, AgentWakeSource,
};
use hanafubuki_agent_app_server::{Routes, ServerBackground};

#[tokio::test(flavor = "multi_thread")]
async fn queued_background_work_runs_with_no_client_attached() {
    let model = FakeServer::start(vec![(
        assistant_events("Read the background update."),
        Duration::ZERO,
    )])
    .await;
    let paths = test_paths("server-offline-wake");
    let config = AgentConfig::new(&paths.config_dir);
    configure_test_provider(&config, &model.base_url, None);
    config.set_plugin_disabled("titles", true).unwrap();
    let (sink, worker) = ServerBackground::channel();
    let service = reopen_service_waking(config, test_host(&paths), &paths, sink);
    service.start_plugins().await;
    let driving = tokio::spawn(worker.run(Arc::new(service.clone()), Arc::new(Routes::new())));
    let session = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    set_wake_policy(&service, session, AgentWakePolicy::On)
        .await
        .unwrap();
    queue_wake_event(
        &service,
        session,
        AgentWakeSource::Subagent {
            session_id: session,
            name: "worker".into(),
            event: AgentSubagentWake::Message {
                text: "ready to review".into(),
            },
        },
    )
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let state = service.snapshot(session).unwrap();
            if let Some(turn) = state.turn.filter(|turn| turn.phase.is_terminal()) {
                assert!(turn.last_error.is_none(), "{:?}", turn.last_error);
                assert_eq!(state.pending_wake_events, 0);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert!(model
        .requests()
        .iter()
        .any(|request| String::from_utf8_lossy(&request.body).contains("ready to review")));
    driving.abort();
    shutdown_service(service).await;
}
