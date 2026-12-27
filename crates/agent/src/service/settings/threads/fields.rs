use hanafubuki_agent_config::{
    thread_peers::{ThreadDirectory, ThreadNode, ThreadPeer},
    SettingApply, SettingChoice, SettingCondition, SettingKind, SettingSpec, SettingValue,
};
use hanafubuki_agent_plugin_remote::RemoteMode;

use super::super::record::with_defaults;

pub(super) fn nodes() -> Vec<SettingSpec> {
    let mut fields = vec![
        text("name", "Local node name"),
        toggle(
            "enabled",
            "Enable this node",
            "Disabling stops access immediately. Enabling a listener takes effect on launch.",
        ),
        toggle(
            "socketEnabled",
            "Receive on a private socket",
            "Local peers still need a separate credential.",
        ),
        conditional(
            text("socketPath", "Private socket path"),
            "socketEnabled",
            SettingValue::Boolean(true),
        ),
        toggle(
            "websocketEnabled",
            "Receive on loopback",
            "Reach this listener over SSH or a trusted TLS proxy.",
        ),
        conditional(
            text("websocketAddress", "Loopback address and port"),
            "websocketEnabled",
            SettingValue::Boolean(true),
        ),
    ];
    for spec in &mut fields {
        spec.apply = SettingApply::NextLaunch;
    }
    with_defaults(fields, &node_template())
}

pub(super) fn node_template() -> ThreadNode {
    ThreadNode {
        websocket_address: "127.0.0.1:0".into(),
        ..ThreadNode::default()
    }
}

pub(super) fn peer_template() -> ThreadPeer {
    let mut peer = ThreadPeer::default();
    peer.connection.mode = RemoteMode::Socket;
    peer
}

pub(super) fn peers(directory: &ThreadDirectory) -> Vec<SettingSpec> {
    let mut fields = vec![
        text("name", "Peer alias"),
        text("displayName", "Display name"),
        SettingSpec::new(
            "localNode",
            "Local node",
            SettingKind::Choice {
                values: directory
                    .nodes
                    .iter()
                    .map(|node| SettingChoice::new(&node.node_id, &node.name))
                    .collect(),
            },
        ),
        text("nodeId", "Remote node ID"),
        toggle(
            "enabled",
            "Enable this peer",
            "Disabling ends collaboration in both directions.",
        ),
        toggle(
            "allowOutgoing",
            "Allow outbound connections",
            "Uses a dedicated credential, independent of remote agent settings.",
        ),
    ];
    fields.extend(connection());
    fields.extend(rights("outgoing", "Outbound", "allowOutgoing"));
    fields.extend([
        toggle(
            "allowIncoming",
            "Accept inbound connections",
            "Issue a separate credential to this peer before connecting.",
        ),
        conditional(
            toggle(
                "allThreads",
                "Share all main sessions",
                "Includes future sessions. Leave off to share only the selected IDs.",
            ),
            "allowIncoming",
            SettingValue::Boolean(true),
        ),
        conditional(
            list("sharedThreads", "Shared main session IDs"),
            "allThreads",
            SettingValue::Boolean(false),
        ),
        conditional(
            list("createWorkspaces", "Workspaces allowed for new sessions"),
            "incoming.create",
            SettingValue::Boolean(true),
        ),
    ]);
    fields.extend(rights("incoming", "Inbound", "allowIncoming"));
    with_defaults(fields, &peer_template())
}

fn connection() -> Vec<SettingSpec> {
    let mode = SettingSpec::new(
        "connection.mode",
        "Connection",
        SettingKind::Choice {
            values: [
                ("socket", "Private socket"),
                ("tunnel", "SSH tunnel"),
                ("direct", "Secure WebSocket"),
            ]
            .into_iter()
            .map(|(key, label)| SettingChoice::new(key, label))
            .collect(),
        },
    );
    let mut fields = vec![
        conditional(mode, "allowOutgoing", SettingValue::Boolean(true)),
        conditional(
            text("socketPath", "Peer socket path"),
            "connection.mode",
            SettingValue::Text("socket".into()),
        ),
        conditional(
            text("connection.url", "Secure endpoint (wss://)"),
            "connection.mode",
            SettingValue::Text("direct".into()),
        ),
    ];
    for mut spec in crate::host::remote_option_schema().options {
        match spec.key.as_str() {
            "token" => {
                spec.label = "Outbound pairing key".into();
                spec.summary =
                    "Paste the key issued by this peer. Clearing it disables outbound access."
                        .into();
            }
            "requestTimeoutSeconds" | "reconnectDelaySeconds" => {
                spec = conditional(spec, "allowOutgoing", SettingValue::Boolean(true));
            }
            key if key.starts_with("tunnel") => {
                spec = conditional(spec, "connection.mode", SettingValue::Text("tunnel".into()));
            }
            _ => continue,
        }
        spec.key = format!("connection.{}", spec.key);
        fields.push(spec);
    }
    fields
}

fn rights(direction: &str, label: &str, gate: &str) -> Vec<SettingSpec> {
    [
        ("list", "List main sessions"),
        ("read", "Read messages and answers"),
        ("wait", "Wait for status changes"),
        ("send", "Send a message"),
        ("create", "Create a session"),
        ("fork", "Fork a session"),
        ("rename", "Change titles"),
        ("archive", "Archive and restore"),
    ]
    .into_iter()
    .map(|(key, action)| {
        conditional(
            SettingSpec::new(
                format!("{direction}.{key}"),
                format!("{label} · {action}"),
                SettingKind::Boolean,
            ),
            gate,
            SettingValue::Boolean(true),
        )
    })
    .collect()
}

fn conditional(mut field: SettingSpec, key: &str, equals: SettingValue) -> SettingSpec {
    field.visible_if = Some(SettingCondition {
        key: key.into(),
        equals,
        one_of: Vec::new(),
    });
    field
}

fn text(key: &str, label: &str) -> SettingSpec {
    SettingSpec::new(
        key,
        label,
        SettingKind::Text {
            maximum_chars: None,
            secret: false,
            nullable: false,
        },
    )
}

fn toggle(key: &str, label: &str, summary: &str) -> SettingSpec {
    SettingSpec {
        summary: summary.into(),
        ..SettingSpec::new(key, label, SettingKind::Boolean)
    }
}

fn list(key: &str, label: &str) -> SettingSpec {
    SettingSpec::new(
        key,
        label,
        SettingKind::TextList {
            maximum_items: None,
            maximum_item_chars: None,
        },
    )
}
