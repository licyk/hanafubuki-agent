use super::connection_profile;

const CONFIG: &str = r#"
[pluginOptions.remote]
mode = "direct"
url = "ws://100.64.0.7:8788"
token = "home-token"

[pluginOptions.remote.servers.office]
mode = "direct"
url = "ws://100.64.0.8:8788"
token = "office-token"

[pluginOptions.remote.servers.lab]
mode = "tunnel"
url = "ws://127.0.0.1:8788"
tunnelHost = "lab.example"
tunnelRemotePort = 8788
token = "lab-token"
"#;

#[test]
fn named_servers_are_read_from_plugin_options_remote() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("config.toml"), CONFIG).unwrap();
    let config = hanafubuki_agent::AgentConfig::new(directory.path());
    let profile = connection_profile(&config).unwrap();
    assert_eq!(
        profile.server_names().collect::<Vec<_>>(),
        ["lab", "office"]
    );
    let office = profile.resolve_endpoint("office", false);
    assert_eq!(office.url, "ws://100.64.0.8:8788");
    assert_eq!(office.token.as_deref(), Some("office-token"));
    let lab = profile.resolve_endpoint("lab", false);
    assert_eq!(lab.mode, hanafubuki_agent::RemoteMode::Tunnel);
    assert_eq!(lab.tunnel_host, "lab.example");
    assert_eq!(lab.token.as_deref(), Some("lab-token"));
}

#[test]
fn the_row_itself_is_still_an_endpoint() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("config.toml"), CONFIG).unwrap();
    let config = hanafubuki_agent::AgentConfig::new(directory.path());
    let profile = connection_profile(&config).unwrap();
    assert_eq!(profile.url, "ws://100.64.0.7:8788");
    assert_eq!(profile.token.as_deref(), Some("home-token"));
    let named = profile.resolve_endpoint("nobody", false);
    assert_eq!(named.url, "nobody");
}
