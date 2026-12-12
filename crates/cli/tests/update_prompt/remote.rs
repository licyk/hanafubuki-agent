use super::*;

#[test]
fn remote_launch_runs_without_a_local_core_and_resumes_on_the_same_endpoint() {
    use std::io::BufRead;
    let host = Installed::new();
    let providers = host.home().join("providers.toml");
    let provider = "http://provider.invalid/v1";
    let text = std::fs::read_to_string(&providers).unwrap();
    assert!(text.contains(&host.model.base_url));
    std::fs::write(providers, text.replace(&host.model.base_url, provider)).unwrap();
    let system_proxy = host.model.base_url.trim_end_matches("/v1");
    let manual = host._model_runtime.block_on(FakeServer::start(vec![(
        assistant_events("Manual route confirmed."),
        Duration::ZERO,
    )]));
    let client = tempfile::tempdir().unwrap();
    let desktop = host.root.path().join("server-desktop");
    std::fs::create_dir_all(&desktop).unwrap();
    let mut command = std::process::Command::new(BINARY);
    for key in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "REQUEST_METHOD",
    ] {
        command.env_remove(key).env_remove(key.to_ascii_lowercase());
    }
    if cfg!(target_os = "linux") {
        std::fs::write(
            desktop.join("kioslaverc"),
            format!("[Proxy Settings]\nProxyType=1\nhttpProxy={system_proxy}\n"),
        )
        .unwrap();
        command
            .env("XDG_CONFIG_HOME", &desktop)
            .env("GSETTINGS_BACKEND", "memory");
    } else {
        command.env("HTTP_PROXY", system_proxy);
    }
    let mut server = command
        .env(AGENT_HOME_ENV, host.home())
        .env("TEST_TUI_TOKEN", "peer-test-token")
        .args([
            "app-server",
            "--transport",
            "websocket",
            "--bind",
            "127.0.0.1:0",
            "--token-env",
            "TEST_TUI_TOKEN",
        ])
        .current_dir(host.root.path().join("project"))
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    struct Server(std::process::Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let stderr = server.stderr.take().unwrap();
    let mut server = Server(server);
    let endpoint = std::io::BufReader::new(stderr)
        .lines()
        .map(Result::unwrap)
        .find_map(|line| {
            line.strip_prefix("app-server listening on ")
                .map(str::to_string)
        })
        .unwrap();
    let client_home = client.path().to_str().unwrap();
    let env = [
        (AGENT_HOME_ENV, client_home),
        ("HTTP_PROXY", "http://127.0.0.1:9"),
        ("HANAFUBUKI_REMOTE_TOKEN", "peer-test-token"),
    ];
    let mut first = host.launch_at(
        Path::new(BINARY),
        &["--connect", &endpoint, "Say done."],
        &env,
        client.path(),
    );
    first.wait_for_screen("the first answer and an idle composer", |screen| {
        screen.contains("Done.") && !screen.contains("esc to interrupt")
    });
    assert!(host.model.requests().iter().any(|request| {
        request.method == "POST" && request.path == format!("{provider}/responses")
    }));
    first.submit_after_turn("/config network");
    first.wait_for("› Proxy mode");
    first.send("\r");
    first.wait_for("2. Manual proxy");
    let row = first
        .contents()
        .lines()
        .position(|line| line.contains("2. Manual proxy"))
        .unwrap()
        + 1;
    for _ in 0..2 {
        first.send(&format!("\x1b[<0;12;{row}M\x1b[<0;12;{row}m"));
    }
    first.wait_for("enter save");
    first.send("\x1b");
    first.wait_for("esc close");
    assert!(!std::fs::read_to_string(host.home().join("config.toml"))
        .unwrap()
        .contains("proxyMode"));
    first.send("\x1b[A");
    first.wait_for("› Proxy mode");
    first.send("\r");
    first.wait_for("2. Manual proxy");
    first.send("2");
    first.wait_for("enter save");
    first.submit(manual.base_url.trim_end_matches("/v1"));
    first.wait_for("Saved");
    let saved = std::fs::read_to_string(host.home().join("config.toml")).unwrap();
    assert!(
        saved.contains("proxyMode = \"manual\"")
            && saved.contains(manual.base_url.trim_end_matches("/v1"))
    );
    first.close_to_composer("Manual proxy address");
    first.submit("Confirm the route");
    first.wait_for("Manual route confirmed.");
    assert!(manual.requests().iter().any(|request| {
        request.method == "POST"
            && request.path == format!("{provider}/responses")
            && String::from_utf8_lossy(&request.body).contains("Confirm the route")
    }));
    first.submit_after_turn("/tui");
    first.wait_for("Group tool calls");
    first.send(&"\x1b[B".repeat(5));
    first.wait_for("› Group tool calls");
    first.send("\r");
    first.wait_for("Saved");
    assert!(std::fs::read_to_string(host.home().join("config.toml"))
        .unwrap()
        .contains("groupToolCalls = true"));
    assert!(!client.path().join("config.toml").exists());
    first.close_to_composer("Group tool calls");
    first.submit("/quit");
    assert_eq!(first.exit_code(), 0);
    assert!(first.written().contains("--connect 'ws://"));
    assert!(!first.written().contains("peer-test-token"));
    let mut resumed = host.launch_at(
        Path::new(BINARY),
        &["resume", "--last", "--connect", &endpoint],
        &env,
        client.path(),
    );
    resumed.wait_for("Manual route confirmed.");
    resumed.submit("/tui");
    resumed.wait_for("Group tool calls");
    assert!(
        resumed
            .contents()
            .lines()
            .any(|line| line.contains("Group tool calls") && line.contains("[x] On")),
        "{}",
        resumed.contents()
    );
    resumed.close_to_composer("Group tool calls");
    resumed.submit("/status");
    resumed.wait_for("Overview");
    resumed.send("\t");
    resumed.wait_for("Permissions:");
    resumed.close_to_composer("Permissions:");
    resumed.submit("/context");
    resumed.wait_for("Composition");
    resumed.close_to_composer("Composition");
    resumed.submit("/trajectory");
    resumed.wait_for("Turn 2");
    assert_eq!(resumed.contents().matches("Step 1.1").count(), 2);
    resumed.send("\t");
    resumed.wait_for("Session total");
    resumed.close_to_composer("Session total");
    assert!(!client.path().join("history").exists());
    resumed.submit("/maintenance");
    resumed.wait_for_screen("remote diagnostics and the serving endpoint", |screen| {
        screen.contains("Run diagnostics (doctor)") && screen.contains("Remote server")
    });
    resumed.send("\x1b[B\x1b[B\r");
    resumed.wait_for("passed ·");
    resumed.send("\x1b[F");
    resumed.wait_for("use doctor --online");
    assert!(!resumed.contents().contains("esc close"));
    assert!(resumed
        .written()
        .contains(&host.root.path().display().to_string()));
    let output = resumed
        .contents()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(output.contains("held by the running Agent"), "{output}");
    resumed.send("\x1b");
    resumed.wait_for("Run diagnostics (doctor)");
    resumed.send("\x1b");
    // The breadcrumb already names the maintenance page while its picker is open.
    // A sibling setting appears only after Esc has returned to the Advanced list.
    resumed.wait_for("Configuration layers");
    resumed.close_to_composer("Configuration layers");
    let server_workspace = host.root.path().join("project/remote-work");
    std::fs::create_dir(&server_workspace).unwrap();
    resumed.submit("/cd remote-work");
    resumed.wait_for("Working directory changed to");
    resumed.close_to_composer("Working directory changed to");
    resumed.submit("/export transcript.md");
    resumed.wait_for("Saved the conversation to");
    resumed.close_to_composer("Saved the conversation to");
    let exported = std::fs::read_to_string(server_workspace.join("transcript.md")).unwrap();
    assert!(exported.contains("Done."));
    assert!(!client.path().join("transcript.md").exists());
    resumed.submit("/quit");
    assert_eq!(resumed.exit_code(), 0);
    for path in [".lock", "history", "tui-state.json"] {
        assert!(!client.path().join(path).exists(), "{path}");
    }
    host._model_runtime.block_on(async {
        use hanafubuki_agent_app_server_client::{RemoteAgentService, RemoteConfig};
        let admin = RemoteAgentService::rejecting(
            RemoteConfig {
                url: endpoint,
                token: Some("peer-test-token".into()),
                ..Default::default()
            },
            Default::default(),
        );
        admin.connect().await.unwrap();
        admin.shutdown().await.unwrap();
    });
    let deadline = Instant::now() + DEADLINE;
    while server.0.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "server did not finish draining");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(server.0.wait().unwrap().success());
}

impl Term {
    fn submit_after_turn(&self, command: &str) {
        // The answer can be visible before the turn ends. Finish the
        // command token, then use Tab to run it as soon as the turn is idle.
        self.send(&format!("\x1b[200~{command} \x1b[201~\t"));
    }
}
