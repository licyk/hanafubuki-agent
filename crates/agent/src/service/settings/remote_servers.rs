//! The named remote servers (`[pluginOptions.remote.servers.<name>]`): a
//! record per name, each a full endpoint of its own keys. `/remote <name>`
//! and `--connect <name>` switch between them; a named server does not
//! inherit the `[pluginOptions.remote]` row's own values. A save writes the
//! `pluginOptions.remote.servers.<name>` table of the user's `config.toml`.

use hanafubuki_agent_config::{
    SettingChoice, SettingKind, SettingPicker, SettingSpec, SettingsGroup, UserEntry,
};
use hanafubuki_agent_plugin_remote::DEFAULT_TUNNEL_REMOTE_PORT;
use serde_json::{Map, Value};

use super::record::{merged, record_of, with_defaults};
use super::{
    SettingsAction, SettingsActionOutcome, SettingsActionRequest, SettingsCollection, ADD, DELETE,
    SAVE,
};
use crate::service::AgentApplicationService;
use crate::{RemoteMode, RemoteServer};

pub(super) const ID: &str = "remoteServers";
const SERVERS: &str = "servers";
const REMOTE: &str = "remote";

fn fields() -> Vec<SettingSpec> {
    let text = |key: &str, label: &str, summary: &str, nullable: bool| SettingSpec {
        summary: summary.into(),
        ..SettingSpec::new(
            key,
            label,
            SettingKind::Text {
                maximum_chars: None,
                secret: false,
                nullable,
            },
        )
    };
    let integer = |key: &str, label: &str, summary: &str, minimum: i64, maximum: i64| SettingSpec {
        summary: summary.into(),
        ..SettingSpec::new(
            key,
            label,
            SettingKind::Integer {
                minimum: Some(minimum),
                maximum: Some(maximum),
            },
        )
    };
    let modes = ["direct", "tunnel", "relay", "socket"]
        .into_iter()
        .filter(|mode| RemoteMode::parse(mode).is_some())
        .map(|value| SettingChoice::new(value, value))
        .collect();
    vec![
        SettingSpec {
            summary: "How this peer is reached: `direct` connects to the endpoint, `tunnel` runs \
                      an SSH forward to it, `relay` connects to a frame relay there"
                .into(),
            ..SettingSpec::new("mode", "Access mode", SettingKind::Choice { values: modes })
        },
        text(
            "url",
            "Endpoint",
            "The peer's endpoint: a WebSocket URL, or its socket path in tunnel mode",
            false,
        ),
        SettingSpec {
            summary: "The bearer credential; unset reads HANAFUBUKI_REMOTE_TOKEN".into(),
            ..SettingSpec::new(
                "token",
                "Token",
                SettingKind::Text {
                    maximum_chars: None,
                    secret: true,
                    nullable: true,
                },
            )
        },
        SettingSpec {
            picker: Some(SettingPicker::Provider),
            ..text(
                "provider",
                "Provider",
                "The provider the peer's runtime serves: offered from the server when it \
                 answers, or an id typed in",
                false,
            )
        },
        SettingSpec {
            picker: Some(SettingPicker::Model {
                provider_key: "provider".into(),
            }),
            ..text(
                "model",
                "Model",
                "The model the peer's runtime serves",
                false,
            )
        },
        text(
            "reasoningEffort",
            "Reasoning effort",
            "The reasoning effort the peer is asked to run with",
            true,
        ),
        integer(
            "maxTokens",
            "Maximum output",
            "The largest output the peer is asked for; unset leaves it to the peer",
            1,
            i64::MAX,
        ),
        integer(
            "requestTimeoutSeconds",
            "Request timeout",
            "How long a request waits for its answer (seconds)",
            1,
            86_400,
        ),
        integer(
            "reconnectDelaySeconds",
            "Reconnect delay",
            "How long to wait before reconnecting (seconds)",
            1,
            600,
        ),
        text(
            "tunnelHost",
            "Tunnel host",
            "The host the SSH forward reaches, as ssh names it",
            false,
        ),
        text(
            "tunnelDestination",
            "Tunnel destination",
            "Where the forward lands, read on the SSH host; its own loopback when empty",
            true,
        ),
        text(
            "tunnelSsh",
            "ssh program",
            "The ssh program; the system's when empty",
            false,
        ),
        text(
            "tunnelResolveCommand",
            "Resolve command",
            "What turns a tunnel: name into the socket path on the ssh host",
            false,
        ),
        text(
            "tunnelUser",
            "Tunnel user",
            "The login name; unset leaves it to ~/.ssh/config",
            true,
        ),
        integer(
            "tunnelPort",
            "SSH port",
            "The SSH port; unset leaves it to ssh",
            1,
            65_535,
        ),
        text(
            "tunnelIdentityFile",
            "Identity file",
            "The key file; unset leaves it to ssh's configuration and agent",
            true,
        ),
        integer(
            "tunnelRemotePort",
            "Peer port",
            "The peer's port on the tunnel host",
            1,
            65_535,
        ),
        integer(
            "tunnelLocalPort",
            "Local port",
            "The loopback port the forward listens on; 0 has one picked",
            0,
            65_535,
        ),
        SettingSpec {
            summary: "Further ssh arguments".into(),
            ..SettingSpec::new(
                "tunnelOptions",
                "ssh arguments",
                SettingKind::TextList {
                    maximum_items: None,
                    maximum_item_chars: None,
                },
            )
        },
        integer(
            "tunnelProbeTimeoutSeconds",
            "Probe timeout",
            "How long the forward is given to accept a connection (seconds)",
            1,
            600,
        ),
        integer(
            "tunnelIdleStopSeconds",
            "Idle stop",
            "How long a tunnel no connection uses is kept (seconds); 0 keeps it",
            0,
            86_400,
        ),
    ]
}

/// The record an `add` starts from: the row's own defaults.
fn template() -> RemoteServer {
    RemoteServer {
        tunnel_remote_port: DEFAULT_TUNNEL_REMOTE_PORT,
        ..RemoteServer::default()
    }
}

/// `values` over `current`, each checked against the field specs.
fn server_from(
    current: &RemoteServer,
    values: &Map<String, Value>,
) -> Result<RemoteServer, String> {
    merged(current, &fields(), values)
}

pub(super) async fn collection(service: &AgentApplicationService) -> SettingsCollection {
    let collection = SettingsCollection::new(
        ID,
        "Remote servers",
        SettingsGroup::Plugins,
        with_defaults(fields(), &template()),
    )
    .with_actions(vec![
        SettingsAction::collection(ADD, "Add a server").named("Server name"),
        SettingsAction::record(SAVE, "Save"),
        SettingsAction::record(DELETE, "Delete").confirmed(),
    ]);
    let servers = match servers(service).await {
        Ok(servers) => servers,
        Err(error) => return collection.unavailable(error),
    };
    let fields = &collection.record;
    let records = servers
        .servers
        .into_iter()
        .map(|(name, server)| {
            let mut record = record_of(&name, &name, &server, fields);
            record.summary = if server.url.is_empty() {
                server.mode.as_str().to_string()
            } else {
                format!("{} · {}", server.mode.as_str(), server.url)
            };
            record
        })
        .collect();
    SettingsCollection {
        records,
        issues: servers.issues,
        ..collection
    }
}

/// What the user's `config.toml` names under
/// `[pluginOptions.remote.servers]`, and what of it could not be read.
struct Servers {
    servers: Vec<(String, RemoteServer)>,
    issues: Vec<String>,
}

async fn servers(service: &AgentApplicationService) -> Result<Servers, String> {
    let config = service.config.clone();
    let document = hanafubuki_agent_foundation::blocking::run_blocking_operation(
        service.blocking.as_ref(),
        "agent remote servers read worker",
        move || config.user_document(),
    )
    .await??;
    let table = document
        .get("pluginOptions")
        .and_then(|options| options.get(REMOTE))
        .and_then(|row| row.get(SERVERS))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut servers = Vec::new();
    let mut issues = Vec::new();
    for (name, value) in table {
        match serde_json::from_value::<RemoteServer>(value) {
            Ok(server) => servers.push((name, server)),
            Err(error) => issues.push(format!("`{name}` cannot be read: {error}")),
        }
    }
    Ok(Servers { servers, issues })
}

pub(super) async fn run(
    service: &AgentApplicationService,
    request: SettingsActionRequest,
) -> Result<SettingsActionOutcome, String> {
    let name = request.record_id()?.to_string();
    // A name is never an endpoint spelling: `/remote` and `--connect` read an
    // argument with `/` or a `tunnel:` prefix as a URL or socket path.
    if name.trim().is_empty() || name.contains('/') || name.starts_with("tunnel:") {
        return Err(format!("`{name}` cannot be a remote server's name"));
    }
    let current = servers(service)
        .await?
        .servers
        .into_iter()
        .find(|(candidate, _)| *candidate == name)
        .map(|(_, server)| server);
    let config = service.config.clone();
    match request.action.as_str() {
        ADD | SAVE => {
            let added = request.action == ADD;
            let server = match (request.action.as_str(), &current) {
                (ADD, Some(_)) => return Err(format!("the remote server `{name}` exists")),
                (ADD, None) => server_from(&template(), &request.values)?,
                (SAVE, Some(current)) => server_from(current, &request.values)?,
                (SAVE, None) => return Err(format!("there is no remote server `{name}`")),
                _ => return request.unknown_action(),
            };
            let values = serde_json::to_value(&server)
                .ok()
                .and_then(|value| value.as_object().cloned())
                .ok_or("the remote server cannot be encoded")?;
            let written = name.clone();
            hanafubuki_agent_foundation::blocking::run_blocking_operation(
                service.blocking.as_ref(),
                "agent remote server write worker",
                move || config.write_entry_values(UserEntry::RemoteServer(&written), &values),
            )
            .await??;
            service.apply_settings_to_plugins();
            Ok(SettingsActionOutcome {
                record: added.then_some(name),
                ..Default::default()
            })
        }
        DELETE => {
            if current.is_none() {
                return Err(format!("there is no remote server `{name}`"));
            }
            hanafubuki_agent_foundation::blocking::run_blocking_operation(
                service.blocking.as_ref(),
                "agent remote server delete worker",
                move || config.remove_entry(UserEntry::RemoteServer(&name)),
            )
            .await??;
            service.apply_settings_to_plugins();
            Ok(SettingsActionOutcome::default())
        }
        _ => request.unknown_action(),
    }
}
