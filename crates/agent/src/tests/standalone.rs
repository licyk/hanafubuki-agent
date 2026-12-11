//! The standalone runtime end to end: started on its own configuration and
//! data directories with the host ports' defaults, it runs a turn in its
//! working directory, shares its data directory with a second runtime, and
//! shuts down cleanly.

use std::path::{Path, PathBuf};

use hanafubuki_agent_foundation::paths::ResolvedPath;

use super::*;

struct Standalone {
    _root: tempfile::TempDir,
    home: PathBuf,
    cwd: PathBuf,
    secrets: MemorySecretStore,
}

/// A home (the configuration and data directory) whose provider is
/// `base_url`, and a working directory inside a Git repository.
fn standalone(base_url: &str) -> Standalone {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let repository = root.path().join("repository");
    let cwd = repository.join("src");
    std::fs::create_dir_all(repository.join(".git")).unwrap();
    std::fs::create_dir_all(&cwd).unwrap();
    configure_test_provider(&AgentConfig::new(&home), base_url, None);
    std::fs::write(
        home.join("config.toml"),
        "permissionMode = \"manual\"\n\n[modelMetadata]\ndiscovery = \"off\"\n\n[profiles.ci]\npermissionMode = \"auto_review\"\n",
    )
    .unwrap();
    Standalone {
        _root: root,
        home,
        cwd,
        secrets: MemorySecretStore::default(),
    }
}

impl Standalone {
    fn runtime(&self) -> Result<AgentRuntime, String> {
        AgentRuntime::standalone(
            AgentRuntimeOptions {
                dirs: AgentDirs::resolve(Some(self.home.clone())).unwrap(),
                bundled_skills: None,
                cwd: self.cwd.clone(),
                add_dirs: Vec::new(),
                profile: Some("ci".to_string()),
                overrides: ConfigOverrides::parse(&["logLevel=debug"]).unwrap(),
                start: AgentStartOptions::default(),
            },
            AgentRuntimeHost {
                secrets: Some(Arc::new(self.secrets.clone())),
                ..AgentRuntimeHost::default()
            },
        )
    }
}

#[derive(Default)]
struct RecordingSink(Mutex<Vec<AgentEvent>>);

impl AgentEventSink for RecordingSink {
    fn emit(&self, event: AgentEvent) {
        self.0.lock().unwrap().push(event);
    }
}

#[test]
fn the_standalone_runtime_runs_a_turn_in_its_working_directory() {
    let model = tokio::runtime::Runtime::new().unwrap();
    // The `titles` plugin's request races the turn's for the responses.
    let reply = assistant_events(r#"{"title":"Standalone answer"}"#);
    let server = model.block_on(FakeServer::start(vec![(reply, Duration::ZERO); 2]));
    let fixture = standalone(&server.base_url);
    let runtime = fixture.runtime().unwrap();
    let settings = runtime.config().settings().unwrap();
    assert_eq!(settings.permission_mode, AgentPermissionMode::AutoReview);
    assert_eq!(
        runtime.config().standalone_settings().unwrap().log_level,
        AgentLogLevel::Debug
    );

    runtime.start();
    let agent = runtime.wait_until_started(TEST_WAIT).unwrap();
    let sink = Arc::new(RecordingSink::default());
    let session = agent
        .runtime()
        .block_on({
            let agent = agent.clone();
            let sink = sink.clone();
            async move {
                let session = agent
                    .create_session(hanafubuki_agent_kernel::AgentSessionMode::Default, None)
                    .await
                    .unwrap();
                agent
                    .submit_turn_with_sink(
                        session.id,
                        AgentTurnRequest {
                            text: "Say something".to_string(),
                            images: Vec::new(),
                            skills: Vec::new(),
                            host: Default::default(),
                        },
                        sink,
                    )
                    .await
                    .unwrap();
                session
            }
        })
        .unwrap();
    let deadline = Instant::now() + TEST_WAIT;
    let turn = loop {
        let turn = agent.snapshot(session.id).unwrap().turn;
        if let Some(turn) = turn.filter(|turn| turn.phase.is_terminal()) {
            break turn;
        }
        assert!(Instant::now() < deadline, "the turn did not end");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(turn.phase, AgentTurnPhase::Completed, "{turn:?}");
    assert!(!sink.0.lock().unwrap().is_empty());

    // The model saw the working directory as the workspace, and the
    // embedded System Skills were published into the data directory.
    // The roots are a JSON section sent as text inside the request's JSON,
    // so the working directory, the first root, is escaped twice there.
    let cwd = ResolvedPath::resolve(&fixture.cwd).unwrap();
    let section =
        serde_json::to_string(&serde_json::json!({ "roots": [cwd.native_text()] })).unwrap();
    let first_root = serde_json::to_string(&section).unwrap();
    // Without the closing `]}"`: the Git root follows.
    let first_root = &first_root[1..first_root.len() - 3];
    let requests = server.requests();
    assert!(
        requests
            .iter()
            .any(|request| String::from_utf8_lossy(&request.body).contains(first_root)),
        "no request names {} first: {first_root}",
        cwd.native_text()
    );
    assert!(fixture
        .home
        .join("skills/system/skill-creator/SKILL.md")
        .is_file());

    let second = fixture.runtime().unwrap();
    second.start();
    let other = second.wait_until_started(TEST_WAIT).unwrap();
    let other_session = other
        .runtime()
        .block_on({
            let other = other.clone();
            async move {
                other
                    .create_session(hanafubuki_agent_kernel::AgentSessionMode::Default, None)
                    .await
            }
        })
        .unwrap()
        .unwrap();
    assert_ne!(session.id, other_session.id);
    assert!(other.snapshot(session.id).is_err());
    drop(other);
    assert_eq!(second.shutdown(AGENT_SHUTDOWN_BUDGET), []);
    assert_eq!(
        agent.snapshot(session.id).unwrap().turn.unwrap().phase,
        AgentTurnPhase::Completed
    );

    drop(agent);
    let diagnostics = runtime.shutdown(AGENT_SHUTDOWN_BUDGET);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    // Released with the shutdown.
    DataDirLock::acquire(&fixture.home).unwrap();
}

/// The working directory changes while the Agent runs: a path relative to
/// the current one, whose Git root follows it as before; the commands run
/// there and the session's next request names it. A directory that does
/// not exist changes nothing.
#[test]
fn the_working_directory_changes_while_the_agent_runs() {
    let model = tokio::runtime::Runtime::new().unwrap();
    let server = model.block_on(FakeServer::start(vec![(
        assistant_events("Moved"),
        Duration::ZERO,
    )]));
    let fixture = standalone(&server.base_url);
    let other = fixture
        .cwd
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("other");
    let app = other.join("app");
    std::fs::create_dir_all(other.join(".git")).unwrap();
    std::fs::create_dir_all(&app).unwrap();
    let runtime = fixture.runtime().unwrap();
    runtime.start();
    let agent = runtime.wait_until_started(TEST_WAIT).unwrap();
    let session = agent
        .runtime()
        .block_on({
            let agent = agent.clone();
            async move {
                agent
                    .create_session(hanafubuki_agent_kernel::AgentSessionMode::Default, None)
                    .await
                    .unwrap()
            }
        })
        .unwrap();

    let roots = runtime
        .set_working_directory(Path::new("../../other/app"))
        .unwrap();

    let app = ResolvedPath::resolve(&app).unwrap();
    let other = ResolvedPath::resolve(&other).unwrap();
    assert_eq!(
        roots.roots(),
        [app.native().to_path_buf(), other.native().to_path_buf()]
    );
    assert_eq!(agent.workspace_roots().unwrap(), roots);
    assert_eq!(
        agent.test_executions().working_directory().as_deref(),
        Some(app.native())
    );
    assert!(runtime.set_working_directory(Path::new("missing")).is_err());
    assert_eq!(agent.workspace_roots().unwrap(), roots);
    agent
        .runtime()
        .block_on({
            let agent = agent.clone();
            async move {
                agent
                    .start_turn(session.id, "Where are you?".to_string().into())
                    .await
                    .unwrap()
            }
        })
        .unwrap();
    let section =
        serde_json::to_string(&serde_json::json!({ "roots": [app.native_text()] })).unwrap();
    let first_root = serde_json::to_string(&section).unwrap();
    let first_root = &first_root[1..first_root.len() - 3];
    assert!(
        String::from_utf8_lossy(&server.requests()[0].body).contains(first_root),
        "the request does not name {} first",
        app.native_text()
    );

    drop(agent);
    let diagnostics = runtime.shutdown(AGENT_SHUTDOWN_BUDGET);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn a_profile_the_configuration_does_not_have_fails_the_runtime() {
    let fixture = standalone("http://127.0.0.1:9/v1");
    let error = AgentRuntime::standalone(
        AgentRuntimeOptions {
            dirs: AgentDirs::resolve(Some(fixture.home.clone())).unwrap(),
            bundled_skills: None,
            cwd: fixture.cwd.clone(),
            add_dirs: Vec::new(),
            profile: Some("missing".to_string()),
            overrides: ConfigOverrides::default(),
            start: AgentStartOptions::default(),
        },
        AgentRuntimeHost::default(),
    )
    .err()
    .unwrap();
    assert!(error.contains("no profile `missing`"), "{error}");
}

#[test]
fn the_configured_proxy_reaches_the_agents_processes() {
    let fixture = standalone("http://127.0.0.1:9/v1");
    let runtime = |proxy: &str| {
        AgentRuntime::standalone(
            AgentRuntimeOptions {
                dirs: AgentDirs::resolve(Some(fixture.home.clone())).unwrap(),
                bundled_skills: None,
                cwd: fixture.cwd.clone(),
                add_dirs: Vec::new(),
                profile: None,
                overrides: ConfigOverrides::parse(&[format!("network.proxy={proxy}")]).unwrap(),
                start: AgentStartOptions::default(),
            },
            AgentRuntimeHost::default(),
        )
        .unwrap()
        .child_environment_for_test()
    };
    // Upper and lower case outside Windows, whose names are not
    // case-sensitive.
    let names: &[&str] = if cfg!(windows) {
        &["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"]
    } else {
        &[
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
        ]
    };
    let explicit = runtime("\"http://127.0.0.1:7890\"");
    let proxy = Some("http://127.0.0.1:7890".to_string());
    for name in names {
        assert_eq!(explicit.get(*name), Some(&proxy), "{name}");
    }
    assert!(explicit.contains_key("NO_PROXY"));
    assert_eq!(explicit.contains_key("no_proxy"), !cfg!(windows));
    // Disabled removes what this process's environment would pass on.
    let disabled = runtime("disabled");
    for name in names {
        assert_eq!(disabled.get(*name), Some(&None), "{name}");
    }
    // The system's proxy is this process's environment, left as it is.
    let system = runtime("system");
    assert!(!system.contains_key("HTTP_PROXY"));
    assert!(!system.contains_key("NO_PROXY"));
}

#[test]
fn the_standalone_settings_are_read_and_written_through_the_running_agent() {
    let fixture = standalone("http://127.0.0.1:9");
    let runtime = fixture.runtime().unwrap();
    runtime.start();
    let agent = runtime.wait_until_started(TEST_WAIT).unwrap();
    let call = agent.clone();
    let (before, written) = agent
        .runtime()
        .block_on(async move {
            let before = call.standalone_settings_view().await.unwrap();
            let written = call
                .write_standalone_settings(AgentStandaloneSettingsPatch {
                    network: Some(AgentNetworkSettings {
                        proxy_mode: hanafubuki_agent_config::ProxyMode::Disabled,
                        proxy_url: None,
                    }),
                    log_level: Some(AgentLogLevel::Debug),
                })
                .await
                .unwrap();
            (before, written)
        })
        .unwrap();
    assert_eq!(before.settings.network.proxy(), AgentProxy::System);
    assert_eq!(written.settings.network.proxy(), AgentProxy::Disabled);
    // The processes the Agent starts from now on take the new proxy.
    assert_eq!(
        runtime.child_environment_for_test().get("HTTPS_PROXY"),
        Some(&None)
    );
    assert_eq!(written.settings.log_level, AgentLogLevel::Debug);
    let file = std::fs::read_to_string(fixture.home.join("config.toml")).unwrap();
    assert!(file.contains("proxyMode = \"disabled\""), "{file}");
    assert!(file.contains("logLevel = \"debug\""), "{file}");
    assert!(file.contains("[profiles.ci]"), "{file}");
    runtime.shutdown(AGENT_SHUTDOWN_BUDGET);
}

#[test]
fn the_interface_preferences_are_read_and_written_through_the_running_agent() {
    let fixture = standalone("http://127.0.0.1:9");
    let runtime = fixture.runtime().unwrap();
    runtime.start();
    let agent = runtime.wait_until_started(TEST_WAIT).unwrap();
    let call = agent.clone();
    let (before, written) = agent
        .runtime()
        .block_on(async move {
            let before = call.tui_preferences().await.unwrap();
            let written = call
                .write_tui_preferences(AgentTuiPreferencesPatch {
                    presets: BTreeMap::from([(
                        "1".to_string(),
                        Some(AgentTuiPreset {
                            input: "/status".to_string(),
                            label: None,
                        }),
                    )]),
                    ..AgentTuiPreferencesPatch::default()
                })
                .await
                .unwrap();
            (before, written)
        })
        .unwrap();
    assert_eq!(before, AgentTuiPreferences::default());
    assert!(written.presets.contains_key("1") && written.fullscreen_transcript);
    let file = std::fs::read_to_string(fixture.home.join("config.toml")).unwrap();
    assert!(
        file.contains("[tui.presets.1]\ninput = \"/status\""),
        "{file}"
    );
    assert!(file.contains("[profiles.ci]"), "{file}");
    runtime.shutdown(AGENT_SHUTDOWN_BUDGET);
}
