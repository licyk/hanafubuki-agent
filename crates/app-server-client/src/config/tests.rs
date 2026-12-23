use super::*;

fn decode(value: serde_json::Value) -> RemoteConfig {
    serde_json::from_value(value).expect("the configuration decodes")
}

#[test]
fn a_configuration_without_a_mode_connects_directly() {
    let config = decode(serde_json::json!({ "url": "ws://127.0.0.1:8765/sdk" }));
    assert_eq!(config.mode, RemoteMode::Direct);
    assert_eq!(config.url, "ws://127.0.0.1:8765/sdk");
}

#[test]
fn a_mode_this_build_does_not_have_reads_as_direct_instead_of_failing() {
    let config = decode(serde_json::json!({ "mode": "sneakernet", "url": "ws://host/sdk" }));
    assert_eq!(config.mode, RemoteMode::Direct);
    assert_eq!(config.url, "ws://host/sdk");
}

#[test]
fn each_mode_this_build_has_reads_as_itself() {
    for (name, mode) in [
        ("direct", RemoteMode::Direct),
        ("tunnel", RemoteMode::Tunnel),
        ("relay", RemoteMode::Relay),
    ] {
        let config = decode(serde_json::json!({ "mode": name }));
        assert_eq!(config.mode, mode);
        assert_eq!(RemoteMode::parse(name), Some(mode));
        assert_eq!(mode.as_str(), name);
    }
}

#[test]
fn a_tunnel_without_a_destination_is_refused_rather_than_started() {
    let mut config = RemoteConfig {
        mode: RemoteMode::Tunnel,
        url: "ws://build-box:8765/sdk".to_string(),
        ..RemoteConfig::default()
    };
    let error = config.tunnel().expect_err("no destination is named");
    assert!(error.contains("no tunnelHost"), "{error}");

    config.tunnel_host = "build-box".to_string();
    let tunnel = config.tunnel().expect("the destination is named");
    assert_eq!(tunnel.host, "build-box");
    assert_eq!(tunnel.remote_port, DEFAULT_TUNNEL_REMOTE_PORT);
    assert_eq!(tunnel.local_port, 0);
}

#[test]
fn a_tunnel_names_the_forward_the_configuration_asked_for() {
    let config = decode(serde_json::json!({
        "mode": "tunnel",
        "tunnelHost": "build-box",
        "tunnelUser": "dev",
        "tunnelPort": 2222,
        "tunnelIdentityFile": "~/.ssh/id_ed25519",
        "tunnelRemotePort": 9000,
        "tunnelLocalPort": 9100,
        "tunnelOptions": ["-o", "StrictHostKeyChecking=accept-new"],
    }));
    let tunnel = config.tunnel().expect("the destination is named");
    assert_eq!(
        tunnel,
        TunnelConfig {
            host: "build-box".to_string(),
            destination: "127.0.0.1".to_string(),
            ssh: "ssh".to_string(),
            user: Some("dev".to_string()),
            port: Some(2222),
            identity_file: Some("~/.ssh/id_ed25519".to_string()),
            remote_port: 9000,
            remote_socket: None,
            resolve_name: None,
            resolve_command: String::new(),
            local_port: 9100,
            options: vec![
                "-o".to_string(),
                "StrictHostKeyChecking=accept-new".to_string()
            ],
            probe_timeout_seconds: 10,
            idle_stop_seconds: 300,
        }
    );
}

#[test]
fn a_windows_drive_path_is_a_socket_path_and_a_bare_word_is_a_name() {
    assert!(looks_like_socket_path("/tmp/daemon.sock"));
    assert!(looks_like_socket_path(r"C:\Temp\daemon.sock"));
    assert!(looks_like_socket_path("C:/Temp/daemon.sock"));
    assert!(!looks_like_socket_path("default"));
    assert!(!looks_like_socket_path("ws://127.0.0.1:8788"));
    assert!(!looks_like_socket_path(""));
}

#[test]
fn a_name_url_resolves_to_a_socket_on_the_far_side() {
    let config = decode(serde_json::json!({
        "mode": "tunnel",
        "url": "default",
        "tunnelHost": "variante_server",
        "tunnelRemotePort": 0,
        "tunnelResolveCommand": "/opt/agent/bin/hanafubuki-agent daemon socket",
    }));
    let tunnel = config.tunnel().expect("a name needs no port");
    assert_eq!(tunnel.resolve_name.as_deref(), Some("default"));
    assert_eq!(tunnel.remote_socket, None);
    assert_eq!(
        tunnel.resolve_command,
        "/opt/agent/bin/hanafubuki-agent daemon socket"
    );
}

#[test]
fn an_empty_resolve_command_uses_the_agent_on_the_far_side_path() {
    let config = decode(serde_json::json!({
        "mode": "tunnel",
        "url": "default",
        "tunnelHost": "variante_server",
        "tunnelRemotePort": 0,
    }));
    let tunnel = config.tunnel().unwrap();
    assert_eq!(tunnel.resolve_command, "");
    assert_eq!(tunnel.resolve_name.as_deref(), Some("default"));
}

#[test]
fn a_socket_url_tunnels_to_that_socket_and_needs_no_remote_port() {
    let config = decode(serde_json::json!({
        "mode": "tunnel",
        "url": "/run/user/1000/hanafubuki-agent/daemon.sock",
        "tunnelHost": "build-box",
        "tunnelRemotePort": 0,
    }));
    let tunnel = config.tunnel().expect("a socket needs no port");
    assert_eq!(
        tunnel.remote_socket.as_deref(),
        Some("/run/user/1000/hanafubuki-agent/daemon.sock")
    );
    assert_eq!(tunnel.remote_port, 0);
}

#[test]
fn a_tunnel_prefixed_endpoint_keeps_the_configured_tunnel_and_takes_the_tunnel_mode() {
    let profile = decode(serde_json::json!({
        "mode": "direct",
        "url": "",
        "tunnelHost": "build-box",
        "tunnelUser": "dev",
        "tunnelOptions": ["-F", "/dev/null"],
        "token": "secret",
    }));
    let config = profile.for_endpoint("tunnel:/run/user/1000/hanafubuki-agent/daemon.sock", true);
    assert_eq!(config.mode, RemoteMode::Tunnel);
    assert_eq!(config.url, "/run/user/1000/hanafubuki-agent/daemon.sock");
    assert_eq!(config.tunnel_host, "build-box");
    assert_eq!(config.tunnel_user.as_deref(), Some("dev"));
    assert_eq!(config.tunnel_options, ["-F", "/dev/null"]);
    assert_eq!(config.token.as_deref(), Some("secret"));
    let tunnel = config.tunnel().expect("the tunnel is the configured one");
    assert_eq!(
        tunnel.remote_socket.as_deref(),
        Some("/run/user/1000/hanafubuki-agent/daemon.sock")
    );
}

#[test]
fn the_devices_token_is_read_from_the_configured_value_or_the_environment() {
    let configured = decode(serde_json::json!({ "token": "from-file" }));
    assert_eq!(configured.resolved_token(), "from-file");
}

#[test]
fn named_servers_become_endpoints_of_their_own() {
    let profile = decode(serde_json::json!({
        "mode": "direct",
        "url": "ws://100.64.0.7:8788",
        "token": "default-token",
        "servers": {
            "office": {
                "mode": "direct",
                "url": "ws://100.64.0.8:8788",
                "token": "office-token",
                "requestTimeoutSeconds": 30
            },
            "lab": {
                "mode": "tunnel",
                "url": "ws://127.0.0.1:8788",
                "tunnelHost": "lab.example",
                "tunnelRemotePort": 8788,
                "token": "lab-token"
            }
        }
    }));
    assert_eq!(
        profile.server_names().collect::<Vec<_>>(),
        ["lab", "office"]
    );
    let office = profile.resolve_endpoint("office", false);
    assert_eq!(office.url, "ws://100.64.0.8:8788");
    assert_eq!(office.token.as_deref(), Some("office-token"));
    assert_eq!(office.mode, RemoteMode::Direct);
    assert_eq!(office.request_timeout_seconds, 30);
    let lab = profile.endpoint_named("lab").expect("lab is named");
    assert_eq!(lab.mode, RemoteMode::Tunnel);
    assert_eq!(lab.tunnel_host, "lab.example");
    assert_eq!(lab.tunnel_remote_port, 8788);
    assert!(profile.endpoint_named("nobody").is_none());
}

#[test]
fn a_name_never_shadows_an_endpoint_spelling() {
    let profile = decode(serde_json::json!({
        "servers": {
            "office": { "url": "ws://100.64.0.8:8788", "token": "office-token" },
            "ws://100.64.0.9:8788": { "url": "ws://x:1", "token": "trick" }
        }
    }));
    assert!(profile.names_server("office"));
    assert!(!profile.names_server("ws://100.64.0.9:8788"));
    assert!(!profile.names_server("/run/user/1000/daemon.sock"));
    assert!(!profile.names_server("tunnel:default"));
    // An endpoint still resolves as itself, not through a server that
    // happens to be named after it.
    let config = profile.resolve_endpoint("ws://100.64.0.9:8788", false);
    assert_eq!(config.url, "ws://100.64.0.9:8788");
    assert_ne!(config.token.as_deref(), Some("trick"));
}
