//! The in-process connection: `app-server` and its client in one process,
//! the frames on channels. It is tested as a connection rather than as a
//! mock, so what it proves holds for the local session that will run on it.

use std::sync::Arc;

use hanafubuki_agent::{
    AgentCancellationToken, AgentRuntime, AgentRuntimeHost, AgentRuntimeOptions, AgentStartOptions,
    RemoteAgentService, RemoteConfig,
};
use hanafubuki_agent_app_server::AppServerOptions;
use hanafubuki_agent_app_server_protocol::ServerInfo;

/// A runtime whose data and configuration live in `dir`.
fn runtime(dir: &std::path::Path) -> Arc<AgentRuntime> {
    let runtime = AgentRuntime::standalone(
        AgentRuntimeOptions {
            dirs: hanafubuki_agent::AgentDirs {
                config_dir: dir.join("config"),
                data_dir: dir.join("data"),
            },
            bundled_skills: None,
            cwd: dir.to_path_buf(),
            add_dirs: Vec::new(),
            profile: None,
            overrides: Default::default(),
            start: AgentStartOptions::default(),
        },
        AgentRuntimeHost::default(),
    )
    .expect("a runtime");
    Arc::new(runtime)
}

#[test]
fn a_client_and_a_server_in_one_process_hold_a_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = runtime(dir.path());
    runtime.start();
    let agent = runtime
        .wait_until_started(std::time::Duration::from_secs(30))
        .expect("the Agent started");

    let options = AppServerOptions {
        server: ServerInfo {
            name: "hanafubuki-agent".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        },
    };
    let service = agent.service();
    let contained = agent.runtime().clone();
    let client =
        RemoteAgentService::rejecting(RemoteConfig::default(), AgentCancellationToken::default());

    // `connect_over` performs `initialize`, so a session made afterwards is
    // one the server registered for this connection.
    let done = contained.block_on(async move {
        // The pumps need a runtime, which is why this runs here.
        let ends = super::serve(service, options);
        let connection = client
            .connect_over(ends.from_server, ends.to_server, "in-process")
            .await
            .expect("the in-process Agent was reached");
        assert_eq!(connection.server.name, "hanafubuki-agent");

        // What the server answers about the Agent itself, which needs no
        // Provider: the read is the point, not the value.
        let plugins = client
            .plugins_status()
            .await
            .expect("the plugin rows were read over the in-process connection");
        assert!(plugins.is_array(), "{plugins}");

        let roles = client
            .roles()
            .await
            .expect("the roles were read over the in-process connection");
        assert!(
            roles.is_array() && !roles.as_array().unwrap().is_empty(),
            "`default` is always a role: {roles}"
        );
    });
    done.expect("the connection ran to its end");
}
