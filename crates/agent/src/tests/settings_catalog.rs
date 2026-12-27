//! The settings catalog: what it reads from each owner, the writes by key
//! and the collections' actions, each dispatched to its owner.

use hanafubuki_agent_config::{ConfigLayers, SettingChange, SettingWriteOp};
use hanafubuki_agent_mcp::{McpApprovalPolicy, McpTransportConfig};

use super::*;

mod managed_providers;
mod model_policy;
mod pipeline_options;
mod plugin_management;
mod threads;

fn done(service: AgentApplicationService, paths: TestPaths) {
    let _ = service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE);
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

fn action(
    collection: &str,
    record: Option<&str>,
    action: &str,
    revision: Option<u64>,
    values: serde_json::Value,
) -> SettingsActionRequest {
    serde_json::from_value(json!({
        "collection": collection,
        "record": record,
        "action": action,
        "expectedRevision": revision,
        "values": values,
    }))
    .unwrap()
}

fn collection<'a>(catalog: &'a SettingsCatalog, id: &str) -> &'a SettingsCollection {
    catalog
        .collections
        .iter()
        .find(|collection| collection.id == id)
        .unwrap_or_else(|| panic!("no collection {id}"))
}

fn with_token(_: &TestPaths, config: &AgentConfig) {
    configure_test_provider(config, "http://127.0.0.1:9", None);
    config
        .mutate_providers(1, |registry| {
            registry.providers[0].api_token = Some("sk-catalog-secret".into());
            Ok(())
        })
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_local_catalog_reads_every_owner_and_includes_editable_secrets() {
    let (service, paths, _) = service_with_config("settings-catalog", with_token);
    let catalog = service.settings_catalog().await.unwrap();

    let ids = catalog
        .sections
        .iter()
        .map(|section| section.id.as_str())
        .collect::<Vec<_>>();
    assert!(ids.contains(&"web"), "{ids:?}");
    assert!(!ids.contains(&"tui"), "a host's configuration: {ids:?}");
    let options = catalog
        .sections
        .iter()
        .find(|section| section.id == "pluginOptions.subagents")
        .unwrap();
    assert_eq!(options.group, SettingsGroup::Plugins);
    let limit = options
        .settings
        .iter()
        .find(|spec| spec.key == "pluginOptions.subagents.maximumRunningAgents")
        .unwrap();
    assert!(matches!(
        limit.kind,
        hanafubuki_agent_config::SettingKind::Integer {
            minimum: Some(1),
            maximum: None
        }
    ));
    assert_eq!(
        limit.default,
        Some(hanafubuki_agent_config::SettingValue::Integer(8))
    );
    assert_eq!(
        limit.summary,
        "How many sub-agents work at once under one conversation, theirs included"
    );
    assert_eq!(options.values.len(), options.settings.len());
    assert!(options
        .settings
        .iter()
        .all(|spec| spec.key.starts_with("pluginOptions.subagents.")));

    let collections = catalog
        .collections
        .iter()
        .map(|collection| collection.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        collections,
        [
            "providers",
            "providerModels",
            "modelPolicy",
            "mcp",
            "mcpSecrets",
            "pluginMcp",
            "remoteServers",
            "plugins",
            "packages",
            "packageDefaults",
            "marketplaces",
            "skills",
            "sandboxMaintenance",
            "hooks",
            "roles",
            "roleFiles",
            "threadNodes",
            "threadPeers"
        ],
        "a host's configuration has no profiles or projects"
    );
    let providers = collection(&catalog, "providers");
    assert_eq!(providers.revision, Some(2));
    let field = providers
        .record
        .iter()
        .find(|spec| spec.key == "protocol")
        .unwrap();
    let SettingKind::Choice { values } = &field.kind else {
        panic!("protocol must be selectable")
    };
    for protocol in ["gemini_generate_content", "gemini_interactions"] {
        assert!(values
            .iter()
            .any(|choice| choice.value == protocol && choice.disabled.is_none()));
    }
    let provider = &providers.records[0];
    assert_eq!(provider.state.as_deref(), Some("default"));
    assert_eq!(
        provider.values["apiToken"],
        SettingValue::Text("sk-catalog-secret".into())
    );
    assert_eq!(provider.secrets_set, ["apiToken"]);
    let policy = &collection(&catalog, "modelPolicy").records[0];
    assert_eq!(
        policy.values["model"],
        SettingValue::Text("fixture-model".into())
    );
    let roles = collection(&catalog, "roles");
    assert!(roles.records.iter().any(|role| role.id == DEFAULT_ROLE));
    let text = serde_json::to_string(&catalog).unwrap();
    assert!(
        text.contains("sk-catalog-secret"),
        "the local editor can reveal the saved token"
    );
    done(service, paths);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_write_by_key_takes_settings_and_plugin_options_together() {
    let (service, paths, config) = service_with_config("settings-catalog-write", |_, _| {});
    let set = |key: &str, value: serde_json::Value| SettingChange {
        key: key.to_string(),
        op: SettingWriteOp::Set(value),
    };
    let outcome = service
        .write_setting_values(SettingsWrite {
            changes: vec![
                set("webFetchUseJinaReader", json!(false)),
                set("pluginOptions.subagents.maximumRunningAgents", json!(2)),
            ],
        })
        .await
        .unwrap();
    assert_eq!(outcome.written.len(), 2);
    assert!(!config.settings().unwrap().web_fetch_use_jina_reader);
    let catalog = service.settings_catalog().await.unwrap();
    let state = catalog
        .sections
        .iter()
        .flat_map(|section| &section.values)
        .find(|state| state.key == "pluginOptions.subagents.maximumRunningAgents")
        .unwrap();
    assert_eq!(state.value, Some(SettingValue::Integer(2)));
    assert_eq!(state.source, SettingSource::User);

    let refused = service
        .write_setting_values(SettingsWrite {
            changes: vec![
                set("webFetchUseJinaReader", json!(true)),
                set("pluginOptions.subagents.maximumRunningAgents", json!(0)),
            ],
        })
        .await
        .unwrap_err();
    assert!(refused.contains("maximumRunningAgents"), "{refused}");
    assert!(
        !config.settings().unwrap().web_fetch_use_jina_reader,
        "a refused write writes nothing"
    );
    done(service, paths);
}

/// The execution plugin's command timeouts have no upper bound: a large value
/// in a file stays as written, and writes only refuse values below 1 or not
/// integers.
#[tokio::test(flavor = "multi_thread")]
async fn the_command_timeout_is_the_execution_plugins_option() {
    let (service, paths, _) = service_with_config("settings-catalog-timeout", |paths, _| {
        std::fs::create_dir_all(&paths.config_dir).unwrap();
        std::fs::write(
            paths.config_dir.join("config.toml"),
            "[pluginOptions.execution]\ncommandTimeoutMinutes = 2000\n",
        )
        .unwrap();
    });
    let catalog = service.settings_catalog().await.unwrap();
    let section = catalog
        .sections
        .iter()
        .find(|section| section.id == "pluginOptions.execution")
        .unwrap();
    assert_eq!(section.group, SettingsGroup::Plugins);
    let spec = section
        .settings
        .iter()
        .find(|spec| spec.key == "pluginOptions.execution.commandTimeoutMinutes")
        .unwrap();
    assert_eq!(
        (spec.key.as_str(), spec.label.as_str()),
        (
            "pluginOptions.execution.commandTimeoutMinutes",
            "Command timeout"
        )
    );
    assert_eq!(spec.default, Some(SettingValue::Integer(60)));
    assert_eq!(
        spec.kind,
        SettingKind::Integer {
            minimum: Some(1),
            maximum: None
        }
    );
    let options = service
        .plugin_status()
        .into_iter()
        .find(|status| status.name == "execution")
        .unwrap()
        .options
        .unwrap();
    assert_eq!(options.values[0].value, Some(SettingValue::Integer(2000)));
    assert!(
        options
            .issues
            .iter()
            .all(|issue| !issue.contains("commandTimeoutMinutes")),
        "{:?}",
        options.issues
    );

    let set = |value: serde_json::Value| SettingsWrite {
        changes: vec![SettingChange {
            key: "pluginOptions.execution.commandTimeoutMinutes".to_string(),
            op: SettingWriteOp::Set(value),
        }],
    };
    for refused in [json!(0), json!(-1), json!("ten")] {
        let error = service
            .write_setting_values(set(refused.clone()))
            .await
            .unwrap_err();
        assert!(
            error.contains("commandTimeoutMinutes"),
            "{refused}: {error}"
        );
    }
    service
        .write_setting_values(set(json!(5000)))
        .await
        .unwrap();
    let catalog = service.settings_catalog().await.unwrap();
    let state = catalog
        .sections
        .iter()
        .flat_map(|section| &section.values)
        .find(|state| state.key == "pluginOptions.execution.commandTimeoutMinutes")
        .unwrap();
    assert_eq!(state.value, Some(SettingValue::Integer(5000)));

    let section = catalog
        .sections
        .iter()
        .find(|section| section.id == "pluginOptions.execution")
        .unwrap();
    let user_timeout = section
        .settings
        .iter()
        .find(|spec| spec.key == "pluginOptions.execution.userCommandTimeoutMinutes")
        .unwrap();
    assert_eq!(user_timeout.default, Some(SettingValue::Integer(60)));
    assert_eq!(
        user_timeout.kind,
        SettingKind::Integer {
            minimum: Some(1),
            maximum: None
        }
    );
    let shell = section
        .settings
        .iter()
        .find(|spec| spec.key == "pluginOptions.execution.shell")
        .unwrap();
    assert_eq!(
        shell.default,
        Some(SettingValue::Text("default".to_string()))
    );

    let set_key = |key: &str, value: serde_json::Value| SettingsWrite {
        changes: vec![SettingChange {
            key: key.to_string(),
            op: SettingWriteOp::Set(value),
        }],
    };
    service
        .write_setting_values(set_key(
            "pluginOptions.execution.userCommandTimeoutMinutes",
            json!(2500),
        ))
        .await
        .unwrap();
    service
        .write_setting_values(set_key("pluginOptions.execution.shell", json!("bash")))
        .await
        .unwrap();
    for (key, value) in [
        (
            "pluginOptions.execution.userCommandTimeoutMinutes",
            json!(0),
        ),
        ("pluginOptions.execution.shell", json!("zsh")),
    ] {
        service
            .write_setting_values(set_key(key, value))
            .await
            .unwrap_err();
    }
    let catalog = service.settings_catalog().await.unwrap();
    let state = catalog
        .sections
        .iter()
        .flat_map(|section| &section.values)
        .find(|state| state.key == "pluginOptions.execution.userCommandTimeoutMinutes")
        .unwrap();
    assert_eq!(state.value, Some(SettingValue::Integer(2500)));
    done(service, paths);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_providers_records_round_trip_and_keep_their_secret() {
    let (service, paths, config) = service_with_config("settings-catalog-providers", with_token);
    let added = service
        .run_settings_action(action(
            "providers",
            None,
            "add",
            Some(2),
            json!({
                "displayName": "Second",
                "baseUrl": "https://example.invalid/v1",
                "protocol": "chat_completions",
                "apiToken": "sk-second",
            }),
        ))
        .await
        .unwrap();
    assert_eq!(added.record.as_deref(), Some("provider-2"));

    let stale = service
        .run_settings_action(action(
            "providers",
            Some("provider-1"),
            "save",
            Some(2),
            json!({"displayName": "Renamed"}),
        ))
        .await
        .unwrap_err();
    assert!(stale.contains("stale"), "{stale}");
    let unnamed = service
        .run_settings_action(action(
            "providers",
            Some("provider-1"),
            "save",
            None,
            json!({"displayName": "Renamed"}),
        ))
        .await
        .unwrap_err();
    assert!(unnamed.contains("revision"), "{unnamed}");
    let unknown = service
        .run_settings_action(action(
            "providers",
            Some("provider-1"),
            "save",
            Some(3),
            json!({"models": {}}),
        ))
        .await
        .unwrap_err();
    assert!(unknown.contains("not a field"), "{unknown}");

    let malformed = service
        .run_settings_action(action(
            "providers",
            Some("provider-1"),
            "save",
            Some(3),
            json!({"requestHeaders": ["X-Unknown"]}),
        ))
        .await
        .unwrap_err();
    assert!(malformed.contains("NAME=VALUE"), "{malformed}");
    service
        .run_settings_action(action(
            "providers",
            Some("provider-1"),
            "save",
            Some(3),
            json!({"displayName": "Renamed", "enabled": false, "requestHeaders": ["X-Team = blue=green"]}),
        ))
        .await
        .unwrap();
    let registry = config.providers().unwrap();
    let first = &registry.providers[0];
    assert_eq!(first.display_name, "Renamed");
    assert_eq!(
        (
            first.request_headers[0].name.as_str(),
            first.request_headers[0].value.as_str()
        ),
        ("X-Team", "blue=green")
    );
    // A header's value is never returned, and a name alone keeps it.
    let catalog = service.settings_catalog().await.unwrap();
    assert_eq!(
        collection(&catalog, "providers").records[0].values["requestHeaders"],
        SettingValue::TextList(vec!["X-Team".into()])
    );
    assert!(!serde_json::to_string(&catalog)
        .unwrap()
        .contains("blue=green"));
    service
        .run_settings_action(action(
            "providers",
            Some("provider-1"),
            "save",
            Some(config.providers().unwrap().revision),
            json!({"requestHeaders": ["X-Team", "X-Other=1"]}),
        ))
        .await
        .unwrap();
    let headers = &config.providers().unwrap().providers[0].request_headers;
    assert_eq!(
        (headers[0].value.as_str(), headers[1].value.as_str()),
        ("blue=green", "1")
    );
    assert_eq!(
        first.api_token.as_deref(),
        Some("sk-catalog-secret"),
        "a save that leaves the secret out keeps it"
    );
    assert_eq!(
        registry.default_provider_id.as_deref(),
        Some("provider-2"),
        "the disabled default gave way"
    );

    service
        .run_settings_action(action(
            "providers",
            Some("provider-2"),
            "delete",
            Some(config.providers().unwrap().revision),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(config.providers().unwrap().providers.len(), 1);
    done(service, paths);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_mcp_server_is_added_saved_and_deleted() {
    let (service, paths, config) = service_with_config("settings-catalog-mcp", |_, _| {});
    let revision = |config: &AgentConfig| config.mcp().load().unwrap().revision;
    service
        .run_settings_action(action(
            "mcp",
            Some("demo"),
            "add",
            Some(revision(&config)),
            json!({
                "enabled": false,
                "transport.program": "demo-server",
                "transport.argv": ["serve"],
                "transport.environmentVariables": ["HTTP_PROXY", "EXTRA_PATH"],
                "transport.publicEnvironment": ["MODE=fast"],
                "toolApprovalPolicies": ["search=ask"],
                "toolMaximumConcurrentCalls": ["search=2"],
            }),
        ))
        .await
        .unwrap();
    let server = config.mcp().load().unwrap().servers.remove(0);
    let McpTransportConfig::Stdio(stdio) = &server.transport else {
        panic!("a stdio server");
    };
    assert_eq!(stdio.public_environment["MODE"], "fast");
    assert_eq!(stdio.environment_variables, ["HTTP_PROXY", "EXTRA_PATH"]);
    assert_eq!(
        server.tool_approval_policies["search"],
        McpApprovalPolicy::Ask
    );
    assert_eq!(server.tool_maximum_concurrent_calls["search"], 2);
    for (values, refusal) in [
        (
            json!({"toolMaximumConcurrentCalls": ["search=many"]}),
            "whole number",
        ),
        (json!({"toolApprovalPolicies": ["search"]}), "NAME=VALUE"),
        (
            json!({"transport.publicEnvironment": ["A=1", "A=2"]}),
            "twice",
        ),
    ] {
        let refused = service
            .run_settings_action(action(
                "mcp",
                Some("demo"),
                "save",
                Some(revision(&config)),
                values,
            ))
            .await
            .unwrap_err();
        assert!(refused.contains(refusal), "{refused}");
    }

    service
        .run_settings_action(action(
            "mcpSecrets",
            Some("demo/API_KEY"),
            "add",
            Some(revision(&config)),
            json!({"value": "sk-mcp-secret"}),
        ))
        .await
        .unwrap();
    let catalog = service.settings_catalog().await.unwrap();
    let secret = &collection(&catalog, "mcpSecrets").records[0];
    assert_eq!(secret.id, "demo/API_KEY");
    assert_eq!(secret.secrets_set, ["value"]);
    assert_eq!(
        secret.values["value"],
        SettingValue::Text("sk-mcp-secret".into())
    );
    let settings = config.mcp().load().unwrap();
    let McpTransportConfig::Stdio(stdio) = &settings.servers[0].transport else {
        panic!("a stdio server");
    };
    let key = stdio.credential_environment["API_KEY"].clone();
    assert_eq!(settings.credentials[&key].value, "sk-mcp-secret");
    service
        .run_settings_action(action(
            "mcpSecrets",
            Some("demo/API_KEY"),
            "save",
            Some(revision(&config)),
            json!({"value": "sk-mcp-other"}),
        ))
        .await
        .unwrap();
    assert_eq!(
        config.mcp().load().unwrap().credentials[&key].value,
        "sk-mcp-other"
    );
    for (name, verb) in [("demo/OTHER", "add"), ("demo/OTHER", "delete")] {
        service
            .run_settings_action(action(
                "mcpSecrets",
                Some(name),
                verb,
                Some(revision(&config)),
                json!({"value": "sk-other"}),
            ))
            .await
            .unwrap();
    }
    let settings = config.mcp().load().unwrap();
    assert_eq!(
        settings.credentials.len(),
        1,
        "a deleted secret's credential goes"
    );
    let public = service
        .run_settings_action(action(
            "mcpSecrets",
            Some("demo/MODE"),
            "add",
            Some(revision(&config)),
            json!({"value": "x"}),
        ))
        .await
        .unwrap_err();
    assert!(public.contains("public"), "{public}");

    service
        .run_settings_action(action(
            "mcp",
            Some("demo"),
            "save",
            Some(revision(&config)),
            json!({"transport.type": "streamable_http", "transport.url": "https://example.invalid/mcp"}),
        ))
        .await
        .unwrap();
    let catalog = service.settings_catalog().await.unwrap();
    let record = &collection(&catalog, "mcp").records[0];
    assert_eq!(record.id, "demo");
    assert_eq!(record.summary, "https://example.invalid/mcp");
    assert_eq!(
        record.values["transport.type"],
        SettingValue::Text("streamable_http".into())
    );
    assert_eq!(record.values["enabled"], SettingValue::Boolean(false));
    assert!(
        config.mcp().load().unwrap().credentials.is_empty(),
        "the stdio transport's secret went with it"
    );
    service
        .run_settings_action(action(
            "mcp",
            Some("demo"),
            "delete",
            Some(revision(&config)),
            json!({}),
        ))
        .await
        .unwrap();
    assert!(config.mcp().load().unwrap().servers.is_empty());
    done(service, paths);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_plugins_collection_marks_the_rows_that_cannot_be_turned_off() {
    let (service, paths, _) = service_with_config("settings-catalog-locks", |_, _| {});
    let catalog = service.settings_catalog().await.unwrap();

    let general = catalog
        .sections
        .iter()
        .find(|section| section.id == "general")
        .unwrap();
    let disabled = general
        .settings
        .iter()
        .find(|spec| spec.key == "disabledPlugins")
        .unwrap();
    assert_eq!(
        disabled.picker,
        Some(hanafubuki_agent_config::SettingPicker::Plugins)
    );

    let plugins = collection(&catalog, "plugins");
    let record = |name: &str| {
        plugins
            .records
            .iter()
            .find(|record| record.id == name)
            .unwrap_or_else(|| panic!("{name} is not a plugin row"))
    };
    assert!(record("agent-wake").read_only.is_some(), "a core row");
    assert!(
        record("web").read_only.is_none(),
        "a row the user turns off"
    );
    assert_eq!(
        record("agent-wake").read_only.as_deref(),
        Some("a core plugin cannot be turned off")
    );
    done(service, paths);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_is_turned_off_through_its_record() {
    let (service, paths, config) = service_with_config("settings-catalog-plugins", |_, _| {});
    service
        .run_settings_action(action(
            "plugins",
            Some("recap"),
            "save",
            None,
            json!({"enabled": false}),
        ))
        .await
        .unwrap();
    assert!(config
        .settings()
        .unwrap()
        .disabled_plugins
        .contains("recap"));
    let sources = config.setting_sources().unwrap();
    assert!(
        !sources.contains_key("permissionMode"),
        "only disabledPlugins is written"
    );
    let unknown = service
        .run_settings_action(action("plugins", Some("recap"), "explode", None, json!({})))
        .await
        .unwrap_err();
    assert!(unknown.contains("no action `explode`"), "{unknown}");
    done(service, paths);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_standalone_configuration_has_its_profiles_and_projects() {
    let paths = test_paths("settings-catalog-layered");
    let config = AgentConfig::layered(&paths.config_dir, ConfigLayers::default());
    let service = AgentApplicationService::new_with_host(
        config.clone(),
        test_host(&paths),
        AgentStoragePaths::under(paths.data_dir.join("agent-test")),
        SkillRoots {
            system: paths.data_dir.join("agent-test/skills-bundled"),
            user: paths.data_dir.join("agent-test/skills-user"),
            install_bundled_system_skills: false,
            state_file: paths.data_dir.join("agent-test/skills-state.json"),
        },
        hanafubuki_agent_process::executor::ExecutorManager::default(),
    )
    .unwrap();
    service
        .run_settings_action(action(
            "profiles",
            Some("ci"),
            "add",
            None,
            json!({"permissionMode": "full_access", "memory.enabled": true}),
        ))
        .await
        .unwrap();
    let project = paths.data_dir.join("some project");
    let project = project.display().to_string();
    service
        .run_settings_action(action("projects", Some(&project), "add", None, json!({})))
        .await
        .unwrap();
    let catalog = service.settings_catalog().await.unwrap();
    assert!(catalog.sections.iter().any(|section| section.id == "tui"));
    let profile = &collection(&catalog, "profiles").records[0];
    assert_eq!(profile.id, "ci");
    assert_eq!(
        profile.values["permissionMode"],
        SettingValue::Text("full_access".into())
    );
    assert_eq!(
        profile.values["memory.enabled"],
        SettingValue::Boolean(true)
    );
    let trusted = &collection(&catalog, "projects").records[0];
    assert_eq!(trusted.id, project);
    assert_eq!(trusted.state.as_deref(), Some("trusted"));
    service
        .run_settings_action(action(
            "projects",
            Some(&project),
            "untrust",
            None,
            json!({}),
        ))
        .await
        .unwrap();
    let value = config
        .value(&format!("projects.{}.trustLevel", json!(project)))
        .unwrap();
    assert_eq!(value, Some(json!("untrusted")));
    let refused = service
        .run_settings_action(action(
            "profiles",
            Some("ci"),
            "save",
            None,
            json!({"memory.maxSourceAgeDays": 0}),
        ))
        .await
        .unwrap_err();
    assert!(refused.contains("maxSourceAgeDays"), "{refused}");
    done(service, paths);
}

#[test]
fn an_action_request_is_strict_and_hides_its_values() {
    let refused = serde_json::from_value::<SettingsActionRequest>(json!({
        "collection": "providers",
        "action": "save",
        "surprise": true,
    }));
    assert!(refused.is_err());
    let request = action(
        "providers",
        Some("provider-1"),
        "save",
        Some(1),
        json!({"apiToken": "sk-hidden"}),
    );
    let debug = format!("{request:?}");
    assert!(debug.contains("apiToken"), "{debug}");
    assert!(!debug.contains("sk-hidden"), "{debug}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remote_server_is_added_saved_and_deleted() {
    let (service, paths, config) = service_with_config("settings-catalog-remote", |_, _| {});
    let added = service
        .run_settings_action(action(
            "remoteServers",
            Some("office"),
            "add",
            None,
            json!({
                "mode": "tunnel",
                "url": "ws://127.0.0.1:8765/",
                "token": "sk-office-secret",
                "tunnelHost": "office.lan",
                "tunnelPort": 2222,
            }),
        ))
        .await
        .unwrap();
    assert_eq!(added.record.as_deref(), Some("office"));
    let catalog = service.settings_catalog().await.unwrap();
    let servers = collection(&catalog, "remoteServers");
    assert_eq!(servers.records.len(), 1);
    let record = &servers.records[0];
    assert_eq!(record.id, "office");
    assert_eq!(record.values["mode"], SettingValue::Text("tunnel".into()));
    assert_eq!(
        record.values["tunnelHost"],
        SettingValue::Text("office.lan".into())
    );
    assert_eq!(record.secrets_set, ["token"]);
    assert_eq!(
        record.values["token"],
        SettingValue::Text("sk-office-secret".into())
    );
    let masked = service.settings_catalog().await.unwrap().for_client();
    let masked = collection(&masked, "remoteServers");
    assert!(!masked.records[0].values.contains_key("token"));
    assert_eq!(masked.records[0].secrets_set, ["token"]);
    service
        .run_settings_action(action(
            "remoteServers",
            Some("office"),
            "save",
            None,
            json!({"tunnelPort": 2200}),
        ))
        .await
        .unwrap();
    service
        .run_settings_action(action(
            "remoteServers",
            Some("lab"),
            "add",
            None,
            json!({
                "mode": "direct",
                "url": "wss://lab.example",
            }),
        ))
        .await
        .unwrap();
    let catalog = service.settings_catalog().await.unwrap();
    let lab = &collection(&catalog, "remoteServers")
        .records
        .iter()
        .find(|record| record.id == "lab")
        .unwrap();
    assert_eq!(lab.values["tunnelRemotePort"], SettingValue::Integer(8765));
    let document = config.user_document().unwrap();
    let servers = document["pluginOptions"]["remote"]["servers"]
        .as_object()
        .unwrap();
    assert_eq!(servers["office"]["tunnelPort"], json!(2200));
    assert_eq!(servers["office"]["token"], json!("sk-office-secret"));
    assert_eq!(servers["lab"]["url"], json!("wss://lab.example"));
    assert_eq!(servers["lab"]["tunnelHost"], json!(""));
    let existing = service
        .run_settings_action(action(
            "remoteServers",
            Some("office"),
            "add",
            None,
            json!({"url": "ws://127.0.0.1:1/"}),
        ))
        .await
        .unwrap_err();
    assert!(existing.contains("exists"), "{existing}");
    let refused = service
        .run_settings_action(action(
            "remoteServers",
            Some("lab"),
            "save",
            None,
            json!({"mode": "elsewhere"}),
        ))
        .await
        .unwrap_err();
    assert!(refused.contains("mode"), "{refused}");
    service
        .run_settings_action(action(
            "remoteServers",
            Some("lab"),
            "delete",
            None,
            json!({}),
        ))
        .await
        .unwrap();
    let missing = service
        .run_settings_action(action(
            "remoteServers",
            Some("lab"),
            "delete",
            None,
            json!({}),
        ))
        .await
        .unwrap_err();
    assert!(missing.contains("no remote server"), "{missing}");
    let catalog = service.settings_catalog().await.unwrap();
    let servers = collection(&catalog, "remoteServers");
    assert_eq!(servers.records.len(), 1);
    assert_eq!(servers.records[0].id, "office");
    done(service, paths);
}
